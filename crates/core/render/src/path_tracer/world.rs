use super::{covered, epsilon, max_channel, mis, spawn, Rng};
use crate::studio::{HdrEnvironment, Light};
use assets::material::{Material, SampledSurface};
use assets::shader_graph::{CompiledGraph, GraphEvalInput, GraphScratch};
use math::{
    bvh::{Ray, TriangleBvh},
    orthonormal_basis, ray_triangle_intersect, Vec2, Vec3,
};
use scene::{LightKind, Scene};
use std::f32::consts::{PI, TAU};

pub(super) struct Triangle<'a> {
    positions: [Vec3; 3],
    object_positions: [Vec3; 3],
    normals: [Vec3; 3],
    uvs: [Vec2; 3],
    curvatures: [f32; 3],
    pub normal: Vec3,
    pub material: Option<&'a Material>,
    pub graph_index: Option<usize>,
    pub object: usize,
    pub closed: bool,
    pub emission: Vec3,
    pub emissive_weight: f32,
    area: f32,
    light_probability: f32,
}

pub(super) struct Hit<'a> {
    pub triangle: &'a Triangle<'a>,
    pub point: Vec3,
    pub distance: f32,
    bary: [f32; 3],
}

impl Hit<'_> {
    fn uv(&self) -> Vec2 {
        let [a, b, c] = self.triangle.uvs;
        a * self.bary[0] + b * self.bary[1] + c * self.bary[2]
    }

    pub fn color(&self) -> [f32; 4] {
        let uv = self.uv();
        self.triangle
            .material
            .map_or([1.0; 4], |material| material.sample_rgba(uv.x, uv.y))
    }

    pub fn object_position(&self) -> Vec3 {
        let [a, b, c] = self.triangle.object_positions;
        a * self.bary[0] + b * self.bary[1] + c * self.bary[2]
    }

    pub fn curvature(&self) -> f32 {
        let [a, b, c] = self.triangle.curvatures;
        a * self.bary[0] + b * self.bary[1] + c * self.bary[2]
    }

    pub fn smooth_normal(&self, geom: Vec3) -> Vec3 {
        let [a, b, c] = self.triangle.normals;
        let mut n = (a * self.bary[0] + b * self.bary[1] + c * self.bary[2]).normalized_or(geom);
        if n.dot(geom) < 0.0 {
            n = -n;
        }
        n
    }

    pub fn surface_with(
        &self,
        world: &World<'_>,
        view: Vec3,
        geom: Vec3,
        scratch: &mut GraphScratch,
    ) -> SampledSurface {
        let uv = self.uv();
        let Some(material) = self.triangle.material else {
            return SampledSurface {
                base_color: [1.0; 4],
                normal_tangent: None,
                roughness: 0.5,
                metallic: 0.0,
                emissive: self.triangle.emission.to_array(),
                ao: 1.0,
            };
        };
        let compiled = self
            .triangle
            .graph_index
            .and_then(|idx| world.compiled_graphs.get(idx));
        if compiled.is_some() {
            let input = GraphEvalInput {
                uv: [uv.x, uv.y],
                object_position: self.object_position(),
                normal: self.smooth_normal(geom),
                view,
                curvature: self.curvature(),
            };
            material.evaluate_surface(compiled, &input, scratch)
        } else {
            material.sample_surface(uv.x, uv.y)
        }
    }

    pub fn emission_with(
        &self,
        world: &World<'_>,
        view: Vec3,
        geom: Vec3,
        scratch: &mut GraphScratch,
    ) -> Vec3 {
        if let Some(material) = self.triangle.material {
            if self.triangle.graph_index.is_some() {
                let surface = self.surface_with(world, view, geom, scratch);
                return Vec3::from_array(surface.emissive).max(Vec3::ZERO);
            }
            let uv = self.uv();
            Vec3::from_array(material.sample_emissive(uv.x, uv.y)).max(Vec3::ZERO)
        } else {
            self.triangle.emission
        }
    }

    pub fn shading_normal_with(&self, geom: Vec3, tangent_normal: Option<Vec3>) -> Vec3 {
        let [a, b, c] = self.triangle.normals;
        let mut n = (a * self.bary[0] + b * self.bary[1] + c * self.bary[2]).normalized_or(geom);
        if n.dot(geom) < 0.0 {
            n = -n;
        }
        let Some(tangent_normal) = tangent_normal else {
            return n;
        };
        let [a, b, c] = self.triangle.positions;
        let [u, v, w] = self.triangle.uvs;
        let du = v - u;
        let dv = w - u;
        let determinant = du.perp_dot(dv);
        let (t, bitangent) = if determinant.abs() > 1e-8 {
            let t = ((b - a) * dv.y - (c - a) * du.y) / determinant;
            let b = ((c - a) * du.x - (b - a) * dv.x) / determinant;
            let t = (t - n * n.dot(t)).normalized_or(orthonormal_basis(n).0);
            let cross = n.cross(t);
            (t, cross * cross.dot(b).signum())
        } else {
            orthonormal_basis(n)
        };
        let perturbed =
            (t * tangent_normal.x + bitangent * tangent_normal.y + n * tangent_normal.z)
                .normalized_or(n);
        if perturbed.dot(geom) > 0.0 {
            perturbed
        } else {
            n
        }
    }
}

fn luminance(rgb: Vec3) -> f32 {
    rgb.dot(Vec3::new(0.2126, 0.7152, 0.0722)).max(0.0)
}

struct Distribution {
    cdf: Vec<f64>,
    total: f64,
}

impl Distribution {
    fn new(weights: impl IntoIterator<Item = f32>) -> Self {
        let mut total = 0.0;
        let cdf = weights
            .into_iter()
            .map(|weight| {
                total += f64::from(weight.clamp(0.0, f32::MAX).max(0.0));
                total
            })
            .collect();
        Self { cdf, total }
    }

    fn probability(&self, index: usize) -> f32 {
        let start = if index == 0 { 0.0 } else { self.cdf[index - 1] };
        ((self.cdf[index] - start) / self.total) as f32
    }

    fn sample(&self, rng: &mut Rng) -> Option<(usize, f32)> {
        if self.total <= 0.0 {
            return None;
        }
        let value = f64::from(rng.next()) * self.total;
        let index = self.cdf.partition_point(|threshold| *threshold <= value);
        Some((index, self.probability(index)))
    }
}

const COLS: usize = 256;
const ROWS: usize = 128;
const BIN_ANGLE: f32 = 4.0 * PI / (COLS * ROWS) as f32;

struct Sky {
    hdr: HdrEnvironment,
    bins: Distribution,
}

impl Sky {
    fn new(hdr: HdrEnvironment) -> Self {
        let bins = Distribution::new(
            (0..COLS * ROWS).map(|i| luminance(hdr.sample(Self::direction(i, 0.5, 0.5))) + 1e-5),
        );
        Self { hdr, bins }
    }

    // Uniform in azimuth and elevation sine, so every cell has equal solid angle.
    fn direction(index: usize, u: f32, v: f32) -> Vec3 {
        let phi = TAU * (index % COLS) as f32 / COLS as f32 + TAU * u / COLS as f32;
        let z = 2.0 * ((index / COLS) as f32 + v) / ROWS as f32 - 1.0;
        let r = (1.0 - z * z).max(0.0).sqrt();
        Vec3::new(r * phi.cos(), r * phi.sin(), z)
    }

    fn pdf(&self, direction: Vec3) -> f32 {
        let phi = direction.y.atan2(direction.x).rem_euclid(TAU);
        let x = ((phi / TAU * COLS as f32) as usize).min(COLS - 1);
        let y = (((direction.z + 1.0) * 0.5 * ROWS as f32) as usize).min(ROWS - 1);
        self.bins.probability(y * COLS + x) / BIN_ANGLE
    }
}

enum Source {
    Sky,
    Delta(Light),
    Triangle(usize),
}

pub(super) struct LightSample {
    pub direction: Vec3,
    pub distance: f32,
    pub radiance: Vec3,
    pub pdf: f32,
    pub delta: bool,
}

pub(super) struct World<'a> {
    triangles: Vec<Triangle<'a>>,
    compiled_graphs: Vec<CompiledGraph>,
    tree: TriangleBvh,
    sky: Option<Sky>,
    sources: Vec<Source>,
    distribution: Distribution,
    pub fog: Option<assets::hdr::VolumetricFog>,
}

impl<'a> World<'a> {
    pub fn new(scene: &'a Scene) -> Self {
        static DEFAULT: std::sync::LazyLock<Material> = std::sync::LazyLock::new(Material::default);
        let mut triangles = Vec::new();
        let mut compiled_graphs: Vec<CompiledGraph> = Vec::new();
        let mut graph_cache: std::collections::HashMap<*const Material, Option<usize>> =
            std::collections::HashMap::new();
        let mut emissive_cache: std::collections::HashMap<*const Material, f32> =
            std::collections::HashMap::new();
        for (object, obj) in scene.data.objects.iter().enumerate() {
            if !scene.is_object_visible(&obj.name) {
                continue;
            }
            let host_world = scene.object_world_matrix(&obj.name);
            let mut draw_items: Vec<(
                std::sync::Arc<mesh::bmesh::RenderMesh>,
                math::Mat4,
                Vec<String>,
                String,
            )> = Vec::new();
            if let Some(mesh) = scene.render_mesh(&obj.name) {
                if !mesh.indices.is_empty() {
                    draw_items.push((
                        mesh,
                        host_world,
                        scene.evaluated_materials(&obj.name),
                        obj.name.clone(),
                    ));
                }
            }
            for inst in scene.generated_instances(&obj.name) {
                if let Some(inst_mesh) = scene.render_mesh(&inst.source) {
                    let mut inst_mats = scene.evaluated_materials(&inst.source);
                    if inst_mats.is_empty() {
                        inst_mats = scene.evaluated_materials(&obj.name);
                    }
                    draw_items.push((
                        inst_mesh,
                        host_world * inst.matrix(),
                        inst_mats,
                        inst.source,
                    ));
                }
            }
            for (mesh, matrix, mat_names, mat_owner) in draw_items {
                let materials: Vec<_> = mat_names
                    .iter()
                    .map(|name| scene.data.materials.get(name).unwrap_or(&DEFAULT))
                    .collect();
                let volume = materials
                    .iter()
                    .any(|m| m.transmission > 0.0 || m.subsurface > 0.0);
                let closed = volume
                    && scene
                        .evaluated_mesh(&mat_owner)
                        .is_some_and(|bm| bm.has_closed_edges());
                let orientation = matrix
                    .transform_vector(Vec3::X)
                    .cross(matrix.transform_vector(Vec3::Y))
                    .dot(matrix.transform_vector(Vec3::Z))
                    .signum();
                for (face, indices) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
                    let indices = indices.map(|index| index as usize);
                    let positions = indices
                        .map(|i| matrix.transform_point(Vec3::from_array(mesh.positions[i])));
                    let [a, b, c] = positions;
                    let normal = (b - a).cross(c - a);
                    let area = 0.5 * normal.length();
                    if !area.is_finite() || area <= 0.0 {
                        continue;
                    }
                    let material = materials
                        .get(mesh.material_indices.get(face).copied().unwrap_or(0))
                        .copied()
                        .unwrap_or(&DEFAULT);
                    let graph_index = *graph_cache
                        .entry(std::ptr::from_ref(material))
                        .or_insert_with(|| {
                            material.compile_graph().ok().flatten().map(|g| {
                                let idx = compiled_graphs.len();
                                compiled_graphs.push(g);
                                idx
                            })
                        });
                    let object_positions = indices.map(|i| Vec3::from_array(mesh.positions[i]));
                    let curvatures =
                        indices.map(|i| mesh.curvatures.get(i).copied().unwrap_or(0.0));
                    let mut emissive_weight = *emissive_cache
                        .entry(std::ptr::from_ref(material))
                        .or_insert_with(|| material.estimated_emissive_luminance());
                    if let Some(g_idx) = graph_index {
                        if compiled_graphs[g_idx].emissive_connected {
                            emissive_weight = emissive_weight.max(1.0);
                        }
                    }
                    triangles.push(Triangle {
                        positions,
                        object_positions,
                        normals: indices
                            .map(|i| matrix.transform_normal(Vec3::from_array(mesh.normals[i]))),
                        uvs: indices.map(|i| Vec2::new(mesh.uvs[i][0], mesh.uvs[i][1])),
                        curvatures,
                        normal: normal * (orientation / (2.0 * area)),
                        material: Some(material),
                        graph_index,
                        object,
                        closed,
                        emission: Vec3::from_array(material.emissive).max(Vec3::ZERO),
                        emissive_weight,
                        area,
                        light_probability: 0.0,
                    });
                }
            }
        }
        let lights = Light::collect(scene);
        let has_lights = lights.iter().any(|light| light.energy > 0.0)
            || triangles.iter().any(|t| t.emissive_weight > 0.0);
        let sky = scene
            .data
            .render
            .hdr_environment
            .clone()
            .or_else(|| (!has_lights).then(HdrEnvironment::default))
            .map(Sky::new);
        let mut sources = Vec::new();
        let mut weights = Vec::new();
        if let Some(sky) = &sky {
            sources.push(Source::Sky);
            weights.push((sky.bins.total * f64::from(BIN_ANGLE)) as f32);
        }
        for light in lights {
            if light.energy <= 0.0 {
                continue;
            }
            if light.kind == LightKind::Area {
                let u = light.u_axis * (light.size_x * 0.5);
                let v = light.v_axis * (light.size_y * 0.5);
                let p = light.position;
                for positions in [
                    [p - u - v, p - u + v, p + u + v],
                    [p - u - v, p + u + v, p + u - v],
                ] {
                    triangles.push(Triangle {
                        positions,
                        object_positions: positions,
                        normals: [-light.direction; 3],
                        uvs: [Vec2::ZERO; 3],
                        curvatures: [0.0; 3],
                        normal: -light.direction,
                        material: None,
                        graph_index: None,
                        object: usize::MAX,
                        closed: false,
                        emission: light.color * light.energy,
                        emissive_weight: luminance(light.color * light.energy),
                        area: light.size_x * light.size_y * 0.5,
                        light_probability: 0.0,
                    });
                }
            } else {
                weights.push(luminance(light.color) * light.energy);
                sources.push(Source::Delta(light));
            }
        }
        let tree = TriangleBvh::build_by(&mut triangles, |t| t.positions);
        for (i, triangle) in triangles.iter().enumerate() {
            let weight = triangle.emissive_weight * triangle.area;
            if weight > 0.0 {
                weights.push(weight);
                sources.push(Source::Triangle(i));
            }
        }
        let distribution = Distribution::new(weights);
        for (index, source) in sources.iter().enumerate() {
            if let Source::Triangle(i) = source {
                triangles[*i].light_probability = distribution.probability(index);
            }
        }
        let fog = scene.data.render.fog.clone().filter(|f| f.is_active());
        Self {
            triangles,
            compiled_graphs,
            tree,
            sky,
            sources,
            distribution,
            fog,
        }
    }

    pub fn environment(&self, direction: Vec3) -> Vec3 {
        self.sky
            .as_ref()
            .map_or(Vec3::ZERO, |sky| sky.hdr.sample(direction))
    }

    pub fn environment_pdf(&self, direction: Vec3) -> f32 {
        self.sky.as_ref().map_or(0.0, |sky| {
            self.distribution.probability(0) * sky.pdf(direction)
        })
    }

    pub fn emitter_pdf(&self, origin: Vec3, hit: &Hit<'_>) -> f32 {
        self.area_pdf(hit.triangle, hit.point - origin)
    }

    fn area_pdf(&self, triangle: &Triangle<'_>, delta: Vec3) -> f32 {
        if triangle.light_probability <= 0.0 {
            return 0.0;
        }
        let cosine = triangle.normal.dot(-delta.normalized());
        let cosine = if triangle.material.is_some() {
            cosine.abs()
        } else {
            cosine.max(0.0)
        };
        if cosine <= 0.0 {
            return 0.0;
        }
        triangle.light_probability * delta.length_sq() / (triangle.area * cosine)
    }

    fn candidate(&self, ray: &Ray, i: usize, far: f32) -> Option<Hit<'_>> {
        let triangle = &self.triangles[i];
        let [a, b, c] = triangle.positions;
        let (distance, u, v) = ray_triangle_intersect(ray.origin, ray.direction, a, b, c)?;
        (distance < far).then_some(Hit {
            triangle,
            distance,
            point: ray.origin + ray.direction * distance,
            bary: [1.0 - u - v, u, v],
        })
    }

    fn closest(&self, ray: &Ray, mut far: f32, object: Option<usize>) -> Option<Hit<'_>> {
        let mut result = None;
        self.tree.traverse(ray, &mut far, &mut |range, far| {
            for i in range {
                if object.is_none_or(|o| self.triangles[i].object == o) {
                    if let Some(hit) = self.candidate(ray, i, *far) {
                        *far = hit.distance;
                        result = Some(hit);
                    }
                }
            }
            false
        });
        result
    }

    pub fn intersect(&self, ray: &Ray, far: f32) -> Option<Hit<'_>> {
        self.closest(ray, far, None)
    }

    pub fn boundary(&self, ray: &Ray, far: f32, object: usize) -> Option<Hit<'_>> {
        self.closest(ray, far, Some(object))
    }

    fn sample(
        &self,
        origin: Vec3,
        rng: &mut Rng,
        scratch: &mut GraphScratch,
    ) -> Option<LightSample> {
        let (index, probability) = self.distribution.sample(rng)?;
        match &self.sources[index] {
            Source::Sky => {
                let sky = self.sky.as_ref()?;
                let (bin, _) = sky.bins.sample(rng)?;
                let direction = Sky::direction(bin, rng.next(), rng.next());
                Some(LightSample {
                    direction,
                    distance: f32::INFINITY,
                    radiance: self.environment(direction),
                    pdf: self.environment_pdf(direction),
                    delta: false,
                })
            }
            Source::Delta(light) => {
                let (direction, distance, attenuation) = if light.kind == LightKind::Sun {
                    (light.direction, f32::INFINITY, 1.0)
                } else {
                    let delta = light.position - origin;
                    let distance = delta.length();
                    if distance <= epsilon(origin) {
                        return None;
                    }
                    (delta / distance, distance, 1.0 / distance.powi(2))
                };
                Some(LightSample {
                    direction,
                    distance,
                    radiance: light.color * (light.energy * attenuation),
                    pdf: probability,
                    delta: true,
                })
            }
            Source::Triangle(i) => {
                let triangle = &self.triangles[*i];
                let r = rng.next().sqrt();
                let s = rng.next();
                let bary = [1.0 - r, r * (1.0 - s), r * s];
                let [a, b, c] = triangle.positions;
                let point = a * bary[0] + b * bary[1] + c * bary[2];
                let delta = point - origin;
                let distance = delta.length();
                let hit = Hit {
                    triangle,
                    point,
                    distance,
                    bary,
                };
                if distance <= epsilon(origin) || !covered(&hit, rng) {
                    return None;
                }
                let dir = delta / distance;
                let light_geom = if dir.dot(triangle.normal) < 0.0 {
                    triangle.normal
                } else {
                    -triangle.normal
                };
                let radiance = hit.emission_with(self, -dir, light_geom, scratch);
                if max_channel(radiance) <= 0.0 {
                    return None;
                }
                Some(LightSample {
                    direction: delta / distance,
                    distance,
                    radiance,
                    pdf: self.area_pdf(triangle, delta),
                    delta: false,
                })
            }
        }
    }

    pub fn direct(
        &self,
        point: Vec3,
        geom: Vec3,
        in_world_air: bool,
        rng: &mut Rng,
        scratch: &mut GraphScratch,
        eval: impl FnOnce(Vec3) -> (Vec3, f32),
    ) -> Vec3 {
        let Some(sample) = self.sample(point, rng, scratch) else {
            return Vec3::ZERO;
        };
        let (value, bsdf_pdf) = eval(sample.direction);
        if sample.pdf <= 0.0 || !sample.pdf.is_finite() || max_channel(value) <= 0.0 {
            return Vec3::ZERO;
        }
        let ray = spawn(point, geom, sample.direction);
        let mut far = sample.distance - 4.0 * epsilon(point);
        let blocked = self.tree.traverse(&ray, &mut far, &mut |range, far| {
            range.into_iter().any(|i| {
                self.candidate(&ray, i, *far)
                    .is_some_and(|hit| covered(&hit, rng))
            })
        });
        if blocked {
            return Vec3::ZERO;
        }
        let w = if sample.delta {
            1.0
        } else {
            mis(sample.pdf, bsdf_pdf)
        };
        let fog_tr = if in_world_air {
            self.fog.as_ref().map_or(1.0, |fog| {
                super::fog_light_transmittance(fog, point, sample.direction, sample.distance)
            })
        } else {
            1.0
        };
        sample.radiance.comp_mul(value) * (w * fog_tr / sample.pdf)
    }

    /// Samples a light at a world-space volume point and checks shadow visibility.
    pub fn sample_volume_light(
        &self,
        point: Vec3,
        rng: &mut Rng,
        scratch: &mut GraphScratch,
    ) -> Option<LightSample> {
        let sample = self.sample(point, rng, scratch)?;
        if sample.pdf <= 0.0 || !sample.pdf.is_finite() || max_channel(sample.radiance) <= 0.0 {
            return None;
        }
        let ray = Ray {
            origin: point,
            direction: sample.direction,
        };
        let mut far = sample.distance - 4.0 * epsilon(point);
        let blocked = self.tree.traverse(&ray, &mut far, &mut |range, far| {
            range.into_iter().any(|i| {
                self.candidate(&ray, i, *far)
                    .is_some_and(|hit| covered(&hit, rng))
            })
        });
        if blocked {
            return None;
        }
        Some(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::path_tracer::{bsdf::cosine, WHITE};

    #[test]
    fn mis_reduces_error_for_a_concentrated_light_at_equal_sample_counts() {
        let mut scene = Scene::new();
        scene.data.render.hdr_environment = Some(HdrEnvironment {
            zenith_color: [0.0; 3],
            horizon_color: [0.0; 3],
            ground_color: [0.0; 3],
            sun_direction: [0.0, 0.0, 1.0],
            sun_color: [1.0; 3],
            ..HdrEnvironment::default()
        });
        let world = World::new(&scene);
        // Integrate the procedural sun's two power lobes against a white Lambertian surface.
        let reference = 0.5 / 34.0 + 2.0 / 514.0;
        let mut bsdf_error = 0.0;
        let mut mis_error = 0.0;
        for seed in 0..32 {
            let mut rng = Rng(seed);
            let mut bsdf_sum = 0.0;
            let mut mis_sum = 0.0;
            for _ in 0..32 {
                let direction = cosine(Vec3::Z, &mut rng);
                let radiance = world.environment(direction).x;
                bsdf_sum += radiance + world.environment(cosine(Vec3::Z, &mut rng)).x;
                mis_sum += radiance * mis(direction.z / PI, world.environment_pdf(direction));
                let mut scratch = GraphScratch::new();
                mis_sum += world
                    .direct(Vec3::ZERO, Vec3::Z, true, &mut rng, &mut scratch, |wi| {
                        let pdf = wi.z.max(0.0) / PI;
                        (WHITE * pdf, pdf)
                    })
                    .x;
            }
            bsdf_error += (bsdf_sum / 64.0 - reference).powi(2);
            mis_error += (mis_sum / 32.0 - reference).powi(2);
        }
        assert!(mis_error < bsdf_error * 0.5, "{mis_error} vs {bsdf_error}");
    }

    #[test]
    fn sky_pdf_is_normalized_and_matches_the_sampled_bins() {
        let sky = Sky::new(HdrEnvironment {
            rotation_deg: 51.0,
            ..HdrEnvironment::default()
        });
        let integral: f32 = (0..ROWS * COLS)
            .map(|i| sky.pdf(Sky::direction(i, 0.5, 0.5)) * BIN_ANGLE)
            .sum();
        assert!((integral - 1.0).abs() < 1e-4);
        let mut rng = Rng(27);
        for _ in 0..1024 {
            let (i, probability) = sky.bins.sample(&mut rng).unwrap();
            let direction =
                Sky::direction(i, 0.001 + 0.998 * rng.next(), 0.001 + 0.998 * rng.next());
            assert!((sky.pdf(direction) * BIN_ANGLE - probability).abs() < 1e-6);
        }
    }
}

#[cfg(feature = "gpu")]
impl World<'_> {
    pub(super) fn gpu_scene(&self) -> Result<super::gpu::PackedScene, String> {
        use super::gpu::PackedScene;
        if self.fog.is_some() {
            return Err(
                "GPU path tracing does not support volumetric fog. Use CPU or auto.".into(),
            );
        }
        let v = |v: Vec3, w| [v.x, v.y, v.z, w];
        let mut order: Vec<_> = (0..self.triangles.len()).collect();
        let nodes =
            TriangleBvh::build_sah(|i| self.triangles[i].positions, &mut order).linear_nodes();
        let mut remap = vec![0; order.len()];
        let mut data = Vec::new();
        let mut lookup = std::collections::HashMap::new();
        let mut maps: Vec<(&Material, Option<usize>, [f32; 4], Vec<usize>)> = Vec::new();
        for (index, original) in order.into_iter().enumerate() {
            remap[original] = index;
            let tri = &self.triangles[original];
            if let Some(g_idx) = tri.graph_index {
                if !self.compiled_graphs[g_idx].is_uv_only() {
                    return Err(
                        "GPU path tracing does not support view-, position-, normal-, or curvature-dependent shader graphs. Use CPU or auto."
                            .into(),
                    );
                }
            }
            let mat = tri.material;
            let start = data.len();
            if let Some(m) = mat.filter(|m| m.has_any_map() || tri.graph_index.is_some()) {
                let index = *lookup.entry(std::ptr::from_ref(m)).or_insert_with(|| {
                    maps.push((
                        m,
                        tri.graph_index,
                        [
                            f32::INFINITY,
                            f32::INFINITY,
                            f32::NEG_INFINITY,
                            f32::NEG_INFINITY,
                        ],
                        Vec::new(),
                    ));
                    maps.len() - 1
                });
                let (_, _, limits, triangle_offsets) = &mut maps[index];
                for uv in tri.uvs {
                    limits[0] = limits[0].min(uv.x);
                    limits[1] = limits[1].min(uv.y);
                    limits[2] = limits[2].max(uv.x);
                    limits[3] = limits[3].max(uv.y);
                }
                triangle_offsets.push(start);
            }
            data.extend(tri.positions.map(|p| v(p, 0.0)));
            data.extend(tri.normals.map(|n| v(n, 0.0)));
            data.push(v(tri.normal, f32::from_bits(tri.object as u32)));
            data.push(mat.map_or([1.0; 4], |m| m.base_color));
            data.push(v(tri.emission, tri.area));
            data.push(mat.map_or([0.0; 4], |m| {
                [m.roughness, m.metallic, m.transmission, m.ior]
            }));
            data.push(mat.map_or([1.0; 4], |m| {
                v(
                    Vec3::from_array(m.absorption_color.unwrap_or([1.0; 3])),
                    m.absorption_distance.unwrap_or(1.0),
                )
            }));
            data.push(mat.map_or([0.0; 4], |m| {
                v(Vec3::from_array(m.subsurface_color), m.subsurface)
            }));
            let cutoff = match mat.map(|m| m.alpha_mode) {
                Some(assets::material::AlphaMode::Mask { cutoff }) => cutoff,
                Some(assets::material::AlphaMode::Blend) => -2.0,
                _ => -1.0,
            };
            data.push(mat.map_or([0.0; 4], |m| {
                v(
                    Vec3::from_array(m.subsurface_radius.unwrap_or([0.1; 3])),
                    cutoff,
                )
            }));
            data.push([
                tri.light_probability,
                f32::from(tri.closed as u8),
                f32::from(mat.is_none() as u8),
                0.0,
            ]);
            let [a, b, c] = tri.uvs;
            data.push([a.x, a.y, b.x, b.y]);
            data.push([c.x, c.y, 0.0, 0.0]);
        }
        let node_start = data.len() as u32;
        for node in &nodes {
            data.push(v(node.bounds.min, f32::from_bits(node.next as u32)));
            data.push(v(node.bounds.max, f32::from_bits(node.start as u32)));
            data.push([f32::from_bits(node.count as u32), 0.0, 0.0, 0.0]);
        }
        let source_start = data.len() as u32;
        for (index, source) in self.sources.iter().enumerate() {
            let end = (self.distribution.cdf[index] / self.distribution.total) as f32;
            let probability = self.distribution.probability(index);
            match source {
                Source::Sky => data.extend([[end, probability, 0.0, 0.0], [0.0; 4], [0.0; 4]]),
                Source::Triangle(i) => data.extend([
                    [end, probability, 1.0, f32::from_bits(remap[*i] as u32)],
                    [0.0; 4],
                    [0.0; 4],
                ]),
                Source::Delta(light) => {
                    let sun = light.kind == LightKind::Sun;
                    data.extend([
                        [end, probability, if sun { 2.0 } else { 3.0 }, 0.0],
                        v(if sun { light.direction } else { light.position }, 0.0),
                        v(light.color * light.energy, 0.0),
                    ]);
                }
            }
        }
        let sky_start = data.len() as u32;
        if let Some(sky) = &self.sky {
            for i in 0..ROWS * COLS {
                let direction = Sky::direction(i, 0.5, 0.5);
                let cdf = (sky.bins.cdf[i] / sky.bins.total) as f32;
                data.push(v(sky.hdr.sample(direction), cdf));
            }
        }
        const MAP_SIZE: usize = 256;
        let is_unit_periodic = |m: &Material, has_graph: bool| -> bool {
            if has_graph {
                return false;
            }
            use assets::material::{ProceduralTexture, TextureSlot};
            let slots = [
                (TextureSlot::Color, m.texture.as_ref()),
                (TextureSlot::Normal, m.normal_map.as_ref()),
                (TextureSlot::Bump, m.bump_map.as_ref()),
                (TextureSlot::Roughness, m.roughness_map.as_ref()),
                (TextureSlot::Metallic, m.metallic_map.as_ref()),
                (TextureSlot::Emissive, m.emissive_map.as_ref()),
            ];
            for (slot, tex) in slots {
                let Some(tex) = tex else { continue };
                if !matches!(tex, ProceduralTexture::Image { .. }) {
                    return false;
                }
                let cfg = m.slot_config(slot);
                for s in cfg.uv_scale {
                    if s.abs() < 1.0 - 1e-4 || (s - s.round()).abs() > 1e-4 {
                        return false;
                    }
                }
            }
            true
        };
        let mut scratch = GraphScratch::new();
        for (material, graph_index, [u0, v0, u1, v1], triangles) in maps {
            let unit_repeat = is_unit_periodic(material, graph_index.is_some());
            let du = (u1 - u0).max(1e-6);
            let dv = (v1 - v0).max(1e-6);
            if !unit_repeat && du.max(dv) > 4.0 {
                return Err(
                    "GPU path tracing cannot accurately bake fractional-scale or non-periodic textures spanning more than 4 UV units. Use CPU or auto."
                        .into(),
                );
            }
            let max_img_dim = [
                material.texture.as_ref(),
                material.normal_map.as_ref(),
                material.roughness_map.as_ref(),
                material.metallic_map.as_ref(),
                material.emissive_map.as_ref(),
            ]
            .into_iter()
            .flatten()
            .filter_map(|t| match t {
                assets::material::ProceduralTexture::Image { width, height, .. } => {
                    Some((*width).max(*height) as usize)
                }
                _ => None,
            })
            .max()
            .unwrap_or(MAP_SIZE);
            let desired = if max_img_dim > MAP_SIZE {
                512
            } else {
                MAP_SIZE
            };
            let map_size = if data.len() + 1 + 3 * desired * desired <= (128 << 20) / 16 {
                desired
            } else {
                MAP_SIZE
            };
            if data.len() + 1 + 3 * map_size * map_size > (128 << 20) / 16 {
                return Err("GPU scene texture tables exceed 128 MiB. Select CPU or auto".into());
            }
            let offset = f32::from_bits(data.len() as u32);
            // Positive w = unit [0, 1] repeat-wrapped mode; negative w = exact [u0..u1, v0..v1] domain mode.
            let mode_size = if unit_repeat {
                map_size as f32
            } else {
                -(map_size as f32)
            };
            for start in triangles {
                data[start + 15][2] = offset;
                data[start + 15][3] = mode_size;
            }
            if unit_repeat {
                data.push([0.0, 0.0, 1.0, 1.0]);
            } else {
                data.push([u0, v0, du, dv]);
            }
            let compiled = graph_index.and_then(|idx| self.compiled_graphs.get(idx));
            for y in 0..map_size {
                for x in 0..map_size {
                    let (u, v_coord) = if unit_repeat {
                        (
                            (x as f32 + 0.5) / map_size as f32,
                            (y as f32 + 0.5) / map_size as f32,
                        )
                    } else {
                        (
                            u0 + du * x as f32 / (map_size - 1) as f32,
                            v0 + dv * y as f32 / (map_size - 1) as f32,
                        )
                    };
                    let surface = if let Some(graph) = compiled {
                        let input = GraphEvalInput {
                            uv: [u, v_coord],
                            object_position: Vec3::ZERO,
                            normal: Vec3::Z,
                            view: Vec3::Z,
                            curvature: 0.0,
                        };
                        material.evaluate_surface(Some(graph), &input, &mut scratch)
                    } else {
                        material.sample_surface(u, v_coord)
                    };
                    data.push(surface.base_color);
                    let normal = surface.normal_tangent.unwrap_or(Vec3::Z);
                    data.push(v(normal, surface.roughness));
                    data.push(v(Vec3::from_array(surface.emissive), surface.metallic));
                }
            }
        }
        if data.is_empty() {
            data.push([0.0; 4]);
        }
        Ok(PackedScene {
            data,
            offsets: [
                node_start,
                nodes.len() as u32,
                source_start,
                self.sources.len() as u32,
            ],
            sky: [
                sky_start,
                if self.sky.is_some() {
                    (ROWS * COLS) as u32
                } else {
                    0
                },
                0,
                0,
            ],
        })
    }
}
