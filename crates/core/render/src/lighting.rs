use assets::material::{AlphaMode, Material};
use math::{Aabb, Mat4, Vec2, Vec3, Vec4};
use scene::{LightKind, ObjectData, Scene};

pub struct Light {
    pub(crate) position: Vec3,
    pub(crate) direction: Vec3,
    pub(crate) u_axis: Vec3,
    pub(crate) v_axis: Vec3,
    pub(crate) size_x: f32,
    pub(crate) size_y: f32,
    pub(crate) kind: LightKind,
    pub(crate) color: Vec3,
    pub(crate) energy: f32,
    shadow: Option<LightShadow>,
}

enum LightShadow {
    Planar(ShadowMap),
    Cube(Box<CubeShadowMap>),
    Area(Box<[ShadowMap; 9]>),
}

struct ShadowMap {
    size: usize,
    vp: Mat4,
    depth: Vec<f32>,
}

struct CubeShadowMap {
    origin: Vec3,
    faces: [ShadowMap; 6],
}

const PLANAR_SIZE: usize = 512;
const CUBE_SIZE: usize = 192;
const AREA_SHADOW_SIZE: usize = 192;
const AREA_OFFSETS: [f32; 3] = [-1.0 / 3.0, 0.0, 1.0 / 3.0];

impl ShadowMap {
    fn new(size: usize, vp: Mat4) -> Self {
        Self {
            size,
            vp,
            depth: vec![1.0; size * size],
        }
    }

    fn project(&self, p: Vec3) -> Vec3 {
        let q = self.vp.transform_point(p);
        let half = (self.size as f32) * 0.5;
        Vec3::new((q.x + 1.) * half, (q.y + 1.) * half, q.z)
    }

    fn project_with_inv_w(&self, p: Vec3) -> Option<(Vec3, f32)> {
        let clip = self.vp * Vec4::new(p.x, p.y, p.z, 1.0);
        if clip.w <= 1e-4 {
            return None;
        }
        let inv_w = 1.0 / clip.w;
        let ndc_x = clip.x * inv_w;
        let ndc_y = clip.y * inv_w;
        let ndc_z = clip.z * inv_w;
        let half = (self.size as f32) * 0.5;
        Some((
            Vec3::new((ndc_x + 1.) * half, (ndc_y + 1.) * half, ndc_z),
            inv_w,
        ))
    }

    fn triangle(&mut self, points: [Vec3; 3], uvs: [Vec2; 3], mat: &Material) {
        let alpha_cutoff = match mat.alpha_mode {
            AlphaMode::Mask { cutoff } => Some(cutoff),
            AlphaMode::Blend => Some(0.5),
            AlphaMode::Opaque => {
                if mat.base_color[3] < 0.01 && mat.texture.is_none() {
                    return;
                }
                None
            }
        };
        let (Some((a, iw0)), Some((b, iw1)), Some((c, iw2))) = (
            self.project_with_inv_w(points[0]),
            self.project_with_inv_w(points[1]),
            self.project_with_inv_w(points[2]),
        ) else {
            return;
        };
        if [a, b, c].iter().any(|p| p.z < -1. || p.z > 1.) {
            return;
        }
        let u = b - a;
        let v = c - a;
        let det = u.x * v.y - u.y * v.x;
        if det.abs() < 1e-7 {
            return;
        }
        let mut bounds = Aabb::empty();
        for p in [a, b, c] {
            bounds.expand_point(p);
        }
        let min_y = (bounds.min.y.floor() as isize).max(0) as usize;
        let max_y = (bounds.max.y.ceil() as isize).clamp(0, self.size as isize) as usize;
        let min_x = (bounds.min.x.floor() as isize).max(0) as usize;
        let max_x = (bounds.max.x.ceil() as isize).clamp(0, self.size as isize) as usize;
        for y in min_y..max_y {
            for x in min_x..max_x {
                let dx = x as f32 + 0.5 - a.x;
                let dy = y as f32 + 0.5 - a.y;
                let s = (dx * v.y - dy * v.x) / det;
                let t = (dy * u.x - dx * u.y) / det;
                if s >= 0. && t >= 0. && s + t <= 1. {
                    if let Some(cutoff) = alpha_cutoff {
                        let b0 = 1.0 - s - t;
                        let w0 = b0 * iw0;
                        let w1 = s * iw1;
                        let w2 = t * iw2;
                        let w_sum = w0 + w1 + w2;
                        if w_sum <= 1e-8 {
                            continue;
                        }
                        let tex_u = (uvs[0].x * w0 + uvs[1].x * w1 + uvs[2].x * w2) / w_sum;
                        let tex_v = (uvs[0].y * w0 + uvs[1].y * w1 + uvs[2].y * w2) / w_sum;
                        let alpha = mat.sample_rgba(tex_u, tex_v)[3].clamp(0.0, 1.0);
                        if alpha < cutoff {
                            continue;
                        }
                    }
                    let d = &mut self.depth[y * self.size + x];
                    *d = d.min(a.z + s * u.z + t * v.z);
                }
            }
        }
    }

    fn visibility(&self, p: Vec3) -> f32 {
        let q = self.project(p);
        let limit = (self.size as f32) - 2.0;
        if q.z.abs() > 1. || !(2.0..limit).contains(&q.x) || !(2.0..limit).contains(&q.y) {
            return 1.;
        }
        let mut hits = 0;
        let qy = q.y as usize;
        let qx = q.x as usize;
        for y in qy - 2..=qy + 2 {
            for x in qx - 2..=qx + 2 {
                if self.depth[y * self.size + x] + 0.003 < q.z {
                    hits += 1;
                }
            }
        }
        1. - hits as f32 * 0.032
    }
}

impl CubeShadowMap {
    fn new(origin: Vec3, near: f32, far: f32) -> Self {
        let proj = Mat4::perspective_rh(
            std::f32::consts::FRAC_PI_2,
            1.0,
            near.max(0.02),
            far.max(1.0),
        );
        // 6 faces: +X, -X, +Y, -Y, +Z, -Z
        let dirs = [
            (Vec3::X, Vec3::Z),
            (-Vec3::X, Vec3::Z),
            (Vec3::Y, Vec3::Z),
            (-Vec3::Y, Vec3::Z),
            (Vec3::Z, -Vec3::Y),
            (-Vec3::Z, Vec3::Y),
        ];
        let faces = std::array::from_fn(|i| {
            let (dir, up) = dirs[i];
            ShadowMap::new(CUBE_SIZE, proj * Mat4::look_at_rh(origin, origin + dir, up))
        });
        Self { origin, faces }
    }

    fn triangle(&mut self, points: [Vec3; 3], uvs: [Vec2; 3], mat: &Material) {
        for face in &mut self.faces {
            face.triangle(points, uvs, mat);
        }
    }

    fn visibility(&self, p: Vec3) -> f32 {
        let d = p - self.origin;
        let ax = d.x.abs();
        let ay = d.y.abs();
        let az = d.z.abs();
        let face_idx = if ax >= ay && ax >= az {
            if d.x >= 0.0 {
                0
            } else {
                1
            }
        } else if ay >= ax && ay >= az {
            if d.y >= 0.0 {
                2
            } else {
                3
            }
        } else if d.z >= 0.0 {
            4
        } else {
            5
        };
        self.faces[face_idx].visibility(p)
    }
}

impl Light {
    pub fn collect(scene: &Scene) -> Vec<Self> {
        if !scene.data.render.lighting {
            return Vec::new();
        }
        scene
            .data
            .objects
            .iter()
            .filter(|o| scene.is_object_visible(&o.name))
            .filter_map(|obj| {
                let ObjectData::Light {
                    light_kind,
                    color,
                    energy,
                    size,
                    size_y,
                } = obj.data
                else {
                    return None;
                };
                let world = scene.object_world_matrix(&obj.name);
                let position = world.transform_point(Vec3::ZERO);
                let direction = world.transform_vector(Vec3::Z).normalized_or(Vec3::Z);
                let raw_u = world.transform_vector(Vec3::X);
                let u_axis = (raw_u - direction * raw_u.dot(direction)).normalized_or(
                    if direction.z.abs() < 0.9 {
                        Vec3::Z.cross(direction).normalized_or(Vec3::X)
                    } else {
                        Vec3::X
                    },
                );
                let v_axis = direction.cross(u_axis).normalized_or(Vec3::Y);
                Some(Self {
                    position,
                    direction,
                    u_axis,
                    v_axis,
                    size_x: size.max(0.05),
                    size_y: size_y.unwrap_or(size).max(0.05),
                    kind: light_kind,
                    color: Vec3::from_array(color),
                    energy,
                    shadow: None,
                })
            })
            .collect()
    }

    pub fn build_shadows(lights: &mut [Self], scene: &Scene, center: Vec3, radius: f32) {
        if lights.is_empty() || !scene.data.render.shadows {
            return;
        }
        for l in lights.iter_mut() {
            match l.kind {
                LightKind::Point => {
                    let far = (l.position - center).length() + radius * 2.5;
                    l.shadow = Some(LightShadow::Cube(Box::new(CubeShadowMap::new(
                        l.position,
                        (radius * 0.015).max(0.02),
                        far,
                    ))));
                }
                LightKind::Sun => {
                    let origin = center + l.direction * radius * 2.;
                    let dir = (center - origin).normalized_or(-Vec3::Z);
                    let up = if dir.z.abs() > 0.98 { Vec3::Y } else { Vec3::Z };
                    let proj = Mat4::orthographic_rh(radius, radius, 0.01, radius * 4.);
                    l.shadow = Some(LightShadow::Planar(ShadowMap::new(
                        PLANAR_SIZE,
                        proj * Mat4::look_at_rh(origin, origin + dir, up),
                    )));
                }
                LightKind::Area => {
                    let dir = (-l.direction).normalized_or(-Vec3::Z);
                    let up = if dir.z.abs() > 0.98 { Vec3::Y } else { Vec3::Z };
                    let near = (radius * 0.015).max(0.02);
                    let maps: [ShadowMap; 9] = std::array::from_fn(|idx| {
                        let ou = AREA_OFFSETS[idx / 3];
                        let ov = AREA_OFFSETS[idx % 3];
                        let origin =
                            l.position + l.u_axis * (ou * l.size_x) + l.v_axis * (ov * l.size_y);
                        let far = (origin - center).length() + radius * 2.5;
                        let proj = Mat4::perspective_rh(2.6, 1.0, near, far);
                        ShadowMap::new(
                            AREA_SHADOW_SIZE,
                            proj * Mat4::look_at_rh(origin, origin + dir, up),
                        )
                    });
                    l.shadow = Some(LightShadow::Area(Box::new(maps)));
                }
            }
        }
        // Each worker owns independent depth maps. Keep triangle order per light.
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4);
        if lights.len() == 1 || workers == 1 {
            Self::rasterize_shadows(lights, scene);
        } else {
            let size = lights.len().div_ceil(workers);
            std::thread::scope(|scope| {
                for group in lights.chunks_mut(size) {
                    scope.spawn(move || Self::rasterize_shadows(group, scene));
                }
            });
        }
    }

    fn rasterize_shadows(lights: &mut [Self], scene: &Scene) {
        let default_mat = Material::default();
        for obj in scene
            .data
            .objects
            .iter()
            .filter(|o| scene.is_object_visible(&o.name))
        {
            let Some(rm) = scene.render_mesh(&obj.name) else {
                continue;
            };
            let model = scene.object_world_matrix(&obj.name);

            let mats: Vec<&Material> = obj
                .materials
                .iter()
                .map(|mn| scene.data.materials.get(mn).unwrap_or(&default_mat))
                .collect();
            for (t, tri) in rm.indices.chunks_exact(3).enumerate() {
                let i0 = tri[0] as usize;
                let i1 = tri[1] as usize;
                let i2 = tri[2] as usize;
                let pts = [
                    model.transform_point(Vec3::from_array(rm.positions[i0])),
                    model.transform_point(Vec3::from_array(rm.positions[i1])),
                    model.transform_point(Vec3::from_array(rm.positions[i2])),
                ];
                let uvs = [
                    Vec2::new(rm.uvs[i0][0], rm.uvs[i0][1]),
                    Vec2::new(rm.uvs[i1][0], rm.uvs[i1][1]),
                    Vec2::new(rm.uvs[i2][0], rm.uvs[i2][1]),
                ];
                let mat_idx = rm.material_indices.get(t).copied().unwrap_or(0);
                let mat = mats.get(mat_idx).copied().unwrap_or(&default_mat);
                for l in lights.iter_mut() {
                    match &mut l.shadow {
                        Some(LightShadow::Planar(s)) => s.triangle(pts, uvs, mat),
                        Some(LightShadow::Cube(c)) => c.triangle(pts, uvs, mat),
                        Some(LightShadow::Area(maps)) => {
                            for s in maps.iter_mut() {
                                s.triangle(pts, uvs, mat);
                            }
                        }
                        None => {}
                    }
                }
            }
        }
    }

    fn shadow_visibility(&self, p: Vec3) -> f32 {
        match &self.shadow {
            Some(LightShadow::Planar(s)) => s.visibility(p),
            Some(LightShadow::Cube(c)) => c.visibility(p),
            Some(LightShadow::Area(maps)) => {
                maps.iter().map(|s| s.visibility(p)).sum::<f32>() / 9.0
            }
            None => 1.0,
        }
    }

    pub fn shade(&self, p: Vec3, n: Vec3, view: Vec3, base: Vec3, metal: f32, rough: f32) -> Vec3 {
        self.shade_material(p, n, view, base, metal, rough, 0.0, Vec3::ZERO)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn shade_material(
        &self,
        p: Vec3,
        n: Vec3,
        view: Vec3,
        base: Vec3,
        metal: f32,
        rough: f32,
        subsurface: f32,
        sss_color: Vec3,
    ) -> Vec3 {
        let sss = subsurface.clamp(0.0, 1.0);

        // Physically sampled 3x3 rectangular area light integration with per-sample shadow visibility
        if self.kind == LightKind::Area {
            let mut accum = Vec3::ZERO;
            let spec_color = Vec3::new(0.04, 0.04, 0.04).lerp(base, metal);
            let shininess = 2.0 + 126.0 * (1.0 - rough).powi(2);

            for (iu, &ou) in AREA_OFFSETS.iter().enumerate() {
                for (iv, &ov) in AREA_OFFSETS.iter().enumerate() {
                    let sample_idx = iu * 3 + iv;
                    let sample_vis = match &self.shadow {
                        Some(LightShadow::Area(maps)) => maps[sample_idx].visibility(p),
                        Some(LightShadow::Planar(s)) => s.visibility(p),
                        Some(LightShadow::Cube(c)) => c.visibility(p),
                        None => 1.0,
                    };
                    if sample_vis <= 1e-4 {
                        continue;
                    }
                    let sample_pos = self.position
                        + self.u_axis * (ou * self.size_x)
                        + self.v_axis * (ov * self.size_y);
                    let delta = sample_pos - p;
                    let dist2 = delta.dot(delta);
                    let dir = delta.normalized_or(Vec3::Z);
                    // Emitter emits along -self.direction, so dir (surface->light) dots +self.direction
                    let emit_cos = self.direction.dot(dir).max(0.0);
                    if emit_cos <= 0.0 {
                        continue;
                    }
                    let atten = self.energy * emit_cos * sample_vis / (1.0 + dist2);
                    let facing = n.dot(dir).max(0.0);
                    if facing > 0.0 {
                        let half = (view + dir).normalized_or(n);
                        let gloss = n.dot(half).max(0.0).powf(shininess);
                        accum += self.color.comp_mul(
                            base * (1.0 - metal * 0.82) + spec_color * gloss * (2.0 - rough),
                        ) * (atten * facing);
                    }
                    if sss > 0.001 {
                        let wrap = ((n.dot(dir) + 0.5) / 1.5).max(0.0);
                        let back = (-dir).dot(view).max(0.0).powf(3.0);
                        accum += self.color.comp_mul(sss_color)
                            * (atten * sss * (wrap * 0.35 + back * 0.65));
                    }
                }
            }
            return accum / 9.0;
        }

        let vis = self.shadow_visibility(p);

        let delta = self.position - p;
        let sun = self.kind == LightKind::Sun;
        let dir = if sun {
            self.direction
        } else {
            delta.normalized_or(Vec3::Z)
        };
        let intensity = if sun {
            self.energy
        } else {
            self.energy / (1. + delta.dot(delta))
        } * vis;

        let facing = n.dot(dir).max(0.);
        let mut out = Vec3::ZERO;
        if facing > 0.0 {
            let half = (view + dir).normalized_or(n);
            let gloss = n.dot(half).max(0.).powf(2. + 126. * (1. - rough).powi(2));
            let spec = Vec3::new(0.04, 0.04, 0.04).lerp(base, metal);
            out += self
                .color
                .comp_mul(base * (1. - metal * 0.82) + spec * gloss * (2. - rough))
                * (intensity * facing);
        }
        if sss > 0.001 {
            let wrap = ((n.dot(dir) + 0.5) / 1.5).max(0.0);
            let back = (-dir).dot(view).max(0.0).powf(3.0);
            out += self.color.comp_mul(sss_color) * (intensity * sss * (wrap * 0.35 + back * 0.65));
        }
        out
    }
}
