mod bsdf;
mod denoise;
#[cfg(feature = "gpu")]
mod gpu;

use denoise::{Guide, Pixel};
mod world;

use super::{viewport::viewport_camera, CameraView, RenderOptions, ShadingMode};
use crate::studio::aces_tonemap;
use assets::material::AlphaMode;
use bsdf::{cosine, hemisphere, Bsdf, Event};
use math::{bvh::Ray, Vec3};
use scene::Scene;
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use world::{Hit, World};

const WHITE: Vec3 = Vec3::new(1.0, 1.0, 1.0);

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct PathTraceOptions {
    pub samples: u32,
    pub max_bounces: u32,
    pub seed: u32,
    pub backend: PathTraceBackend,
    pub denoise: bool,
}

impl Default for PathTraceOptions {
    fn default() -> Self {
        Self {
            samples: 32,
            max_bounces: 8,
            seed: 0,
            backend: PathTraceBackend::Cpu,
            denoise: false,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathTraceBackend {
    #[default]
    Cpu,
    Auto,
    Gpu,
}

pub struct PathTraceOutput {
    pub png: Vec<u8>,
    pub backend: PathTraceBackend,
    pub fallback: Option<String>,
    pub gpu_timings: Option<GpuTimings>,
    pub preparation_ms: f64,
    pub png_ms: f64,
}

#[derive(Debug, Serialize)]
pub struct GpuTimings {
    pub adapter: String,
    pub pack_ms: f64,
    pub wait_ms: f64,
    pub trace_ms: Option<f64>,
    pub filter_ms: Option<f64>,
    pub finish_ms: Option<f64>,
}

pub fn render_path_traced_png(
    scene: &Scene,
    view: &RenderOptions,
    options: PathTraceOptions,
) -> Result<Vec<u8>, String> {
    Ok(render_path_traced(scene, view, options)?.png)
}

pub fn render_path_traced(
    scene: &Scene,
    view: &RenderOptions,
    options: PathTraceOptions,
) -> Result<PathTraceOutput, String> {
    if view.view == CameraView::Quad || view.shading != ShadingMode::Solid {
        return Err("Path tracing requires a single view and solid shading".into());
    }
    if !(1..=4096).contains(&options.samples) || !(1..=64).contains(&options.max_bounces) {
        return Err("Path tracing requires 1–4096 samples and 1–64 max_bounces".into());
    }
    let preparation = std::time::Instant::now();
    let mut view = view.clone();
    view.width = view.width.clamp(128, 2048);
    view.height = view.height.clamp(128, 2048);
    let w = view.width;
    let h = view.height;
    let inverse = viewport_camera(scene, &view)
        .0
        .inverse()
        .ok_or("Invalid render camera")?;
    let world = World::new(scene);
    let preparation_ms = preparation.elapsed().as_secs_f64() * 1000.0;
    let mut studio = scene.data.render.clone();
    let exposure = studio
        .hdr_environment
        .as_ref()
        .map_or(1.0, |env| env.exposure);
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let workers = workers.saturating_sub(1).max(1);
    let mut backend = PathTraceBackend::Cpu;
    let mut fallback = None;
    let mut gpu_pixels = None;
    let mut gpu_timings = None;
    if options.backend != PathTraceBackend::Cpu {
        #[cfg(feature = "gpu")]
        let result = gpu::render(&world, inverse, w, h, options, exposure);
        #[cfg(not(feature = "gpu"))]
        let result: Result<(Vec<u8>, GpuTimings), String> =
            Err("GPU support requires a build with --features gpu".into());
        match result {
            Ok((pixels, timings)) => {
                gpu_timings = Some(timings);
                backend = PathTraceBackend::Gpu;
                gpu_pixels = Some(pixels);
            }
            Err(error) if options.backend == PathTraceBackend::Auto => fallback = Some(error),
            Err(error) => return Err(error),
        }
    }
    let mut pixels = gpu_pixels.unwrap_or_else(|| {
        if options.denoise {
            let mut pixels = vec![Pixel::default(); w * h];
            trace_pixels(&world, inverse, w, options, workers, &mut pixels, |pixel| {
                pixel
            });
            denoise::filter(&pixels, w, h, workers)
                .into_iter()
                .flat_map(|color| rgba(color, exposure))
                .collect()
        } else {
            render_pixels(&world, inverse, w, h, options, exposure, workers)
        }
    });
    studio.ao = 0.0;
    crate::postfx::finish(&studio, &mut pixels, &[], w, h);
    let png_start = std::time::Instant::now();
    Ok(PathTraceOutput {
        png: assets::png::encode_rgba_png(w as u32, h as u32, &pixels),
        backend,
        fallback,
        gpu_timings,
        preparation_ms,
        png_ms: png_start.elapsed().as_secs_f64() * 1000.0,
    })
}

fn render_pixels(
    world: &World<'_>,
    inverse: math::Mat4,
    w: usize,
    h: usize,
    options: PathTraceOptions,
    exposure: f32,
    workers: usize,
) -> Vec<u8> {
    let mut pixels = vec![[0; 4]; w * h];
    trace_pixels(world, inverse, w, options, workers, &mut pixels, |pixel| {
        rgba(pixel.color, exposure)
    });
    pixels.into_flattened()
}

fn rgba(color: Vec3, exposure: f32) -> [u8; 4] {
    let [r, g, b] = aces_tonemap(color, exposure)
        .to_array()
        .map(|v| (v * 255.0 + 0.5) as u8);
    [r, g, b, 255]
}

fn trace_pixels<T: Send>(
    world: &World<'_>,
    inverse: math::Mat4,
    w: usize,
    options: PathTraceOptions,
    workers: usize,
    pixels: &mut [T],
    finish: impl Fn(Pixel) -> T + Sync,
) {
    let h = pixels.len() / w;
    std::thread::scope(|scope| {
        let rows = h.div_ceil(workers);
        for (block, output) in pixels.chunks_mut(rows * w).enumerate() {
            let finish = &finish;
            scope.spawn(move || {
                for (offset, pixel) in output.iter_mut().enumerate() {
                    let index = block * rows * w + offset;
                    let mut rng = Rng(((options.seed as u64) << 32) | index as u64);
                    let mut sum = Vec3::ZERO;
                    let mut guide = Guide::default();
                    let mut luminance_square = 0.0;
                    for sample in 0..options.samples {
                        let x =
                            2.0 * (index % w) as f32 / w as f32 + 2.0 * rng.next() / w as f32 - 1.0;
                        let y =
                            1.0 - 2.0 * (index / w) as f32 / h as f32 - 2.0 * rng.next() / h as f32;
                        let near = inverse.transform_point(Vec3::new(x, y, -1.0));
                        let far = inverse.transform_point(Vec3::new(x, y, 1.0));
                        let ray = Ray {
                            origin: near,
                            direction: (far - near).normalized(),
                        };
                        let value = trace(
                            world,
                            ray,
                            (far - near).length(),
                            options.max_bounces,
                            &mut rng,
                            (options.denoise && sample == 0).then_some(&mut guide),
                        );
                        if value.to_array().iter().all(|v| v.is_finite()) {
                            sum += value;
                            if options.denoise {
                                luminance_square += denoise::luminance(value).powi(2);
                            }
                        }
                    }
                    let n = options.samples as f32;
                    let color = sum / n;
                    let variance = ((luminance_square / n - denoise::luminance(color).powi(2))
                        / (n - 1.0).max(1.0))
                    .max(0.0);
                    *pixel = finish(Pixel {
                        color,
                        guide,
                        variance,
                    });
                }
            });
        }
    });
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) >> 40) as f32 / 16777216.0
    }
}

fn max_channel(value: Vec3) -> f32 {
    value.x.max(value.y).max(value.z)
}

fn epsilon(point: Vec3) -> f32 {
    let scale = point
        .to_array()
        .into_iter()
        .map(f32::abs)
        .fold(1.0, f32::max);
    (8.0 * f32::EPSILON * scale).max(2e-6)
}

fn spawn(point: Vec3, normal: Vec3, direction: Vec3) -> Ray {
    let sign = if direction.dot(normal) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    Ray {
        origin: point + normal * (sign * epsilon(point)),
        direction,
    }
}

fn mis(a: f32, b: f32) -> f32 {
    let scale = a.max(b);
    if scale <= 0.0 {
        return 0.0;
    }
    let a = a / scale;
    let b = b / scale;
    a * a / (a * a + b * b)
}

#[derive(Clone, Copy)]
struct Medium {
    object: usize,
    ior: f32,
    color: Vec3,
    distance: f32,
}

fn absorption(medium: Medium, distance: f32) -> Vec3 {
    let exponent = distance / medium.distance;
    Vec3::from_array(
        medium
            .color
            .to_array()
            .map(|c| c.clamp(0.0, 1.0).powf(exponent)),
    )
}

fn covered(hit: &Hit<'_>, rng: &mut Rng) -> bool {
    let Some(mat) = hit.triangle.material else {
        return true;
    };
    match mat.alpha_mode {
        AlphaMode::Mask { cutoff } => hit.color()[3] >= cutoff,
        AlphaMode::Blend => rng.next() < hit.color()[3],
        AlphaMode::Opaque if mat.base_color[3] < 0.999 => rng.next() < hit.color()[3],
        AlphaMode::Opaque => true,
    }
}

fn trace(
    world: &World<'_>,
    mut ray: Ray,
    mut far: f32,
    bounces: u32,
    rng: &mut Rng,
    mut guide: Option<&mut Guide>,
) -> Vec3 {
    let mut radiance = Vec3::ZERO;
    let mut throughput = WHITE;
    let mut media = [None::<Medium>; 64];
    let mut depth = 0usize;
    let mut previous = None;
    let mut alpha_skips = 0;

    for bounce in 0..=bounces {
        let hit = loop {
            let hit = world.intersect(&ray, far);
            if let Some(hit) = &hit {
                if alpha_skips < 256 && !covered(hit, rng) {
                    alpha_skips += 1;
                    let advance = hit.distance + epsilon(hit.point);
                    ray.origin += ray.direction * advance;
                    far -= advance;
                    if depth > 0 {
                        throughput =
                            throughput.comp_mul(absorption(media[depth - 1].unwrap(), advance));
                    }
                    continue;
                }
            }
            break hit;
        };
        let Some(hit) = hit else {
            if depth == 0 {
                let weight = previous.map_or(1.0, |(_, pdf)| {
                    mis(pdf, world.environment_pdf(ray.direction))
                });
                radiance += throughput.comp_mul(world.environment(ray.direction)) * weight;
            }
            break;
        };
        if depth > 0 {
            throughput = throughput.comp_mul(absorption(media[depth - 1].unwrap(), hit.distance));
        }
        let front = ray.direction.dot(hit.triangle.normal) < 0.0;
        let object = hit.triangle.object;
        let geom = if front {
            hit.triangle.normal
        } else {
            -hit.triangle.normal
        };
        if let Some(guide) = guide.take() {
            let [r, g, b, _] = hit.color();
            *guide = Guide {
                albedo: Vec3::new(r, g, b),
                normal: hit.shading_normal(geom),
                depth: hit.distance,
            };
        }
        if front || hit.triangle.material.is_some() {
            let weight =
                previous.map_or(1.0, |(point, pdf)| mis(pdf, world.emitter_pdf(point, &hit)));
            radiance += throughput.comp_mul(hit.triangle.emission) * weight;
        }
        let Some(mat) = hit.triangle.material else {
            break;
        };
        if bounce == bounces {
            break;
        }

        let exiting = (0..depth)
            .rev()
            .find(|&i| media[i].unwrap().object == object);
        let current_ior = if depth > 0 {
            media[depth - 1].unwrap().ior
        } else {
            1.0
        };
        let ior = mat.ior.clamp(1.0, 3.0);
        let (eta_i, eta_t) = match (front, exiting) {
            (true, _) => (current_ior, ior),
            (false, Some(i)) if i + 1 < depth => (current_ior, current_ior),
            (false, Some(i)) if i > 0 => (current_ior, media[i - 1].unwrap().ior),
            (false, _) => (ior, 1.0),
        };
        let [r, g, b, _] = hit.color();
        let wo = -ray.direction;
        let mut n = hit.shading_normal(geom);
        if n.dot(wo) <= 0.0 {
            n = geom;
        }
        let bsdf = Bsdf {
            n,
            geom,
            wo,
            color: Vec3::new(r, g, b).max(Vec3::ZERO).min(WHITE),
            roughness: mat.roughness.clamp(0.0, 1.0),
            metal: mat.metallic.clamp(0.0, 1.0),
            transmission: mat.transmission.clamp(0.0, 1.0),
            subsurface: if front && hit.triangle.closed {
                mat.subsurface.clamp(0.0, 1.0)
            } else {
                0.0
            },
            eta: if hit.triangle.closed {
                eta_i / eta_t
            } else {
                current_ior / ior
            },
            thin: !hit.triangle.closed,
        };
        let direct = world.direct(hit.point, geom, rng, |direction| bsdf.eval(direction));
        radiance += throughput.comp_mul(direct);
        match bsdf.sample(rng) {
            Some(Event::Surface {
                direction,
                weight,
                pdf,
                refracted,
            }) => {
                if refracted && hit.triangle.closed {
                    if front && depth < media.len() {
                        media[depth] = Some(Medium {
                            object,
                            ior,
                            color: Vec3::from_array(mat.absorption_color.unwrap_or([1.0; 3])),
                            distance: mat
                                .absorption_distance
                                .unwrap_or(1.0)
                                .max(f32::MIN_POSITIVE),
                        });
                        depth += 1;
                    } else if let Some(i) = exiting {
                        media.copy_within(i + 1..depth, i);
                        depth -= 1;
                    }
                }
                throughput = throughput.comp_mul(weight);
                ray = spawn(hit.point, geom, direction);
                previous = (pdf > 0.0).then_some((hit.point, pdf));
            }
            Some(Event::Subsurface { weight }) => {
                let Some((point, normal, attenuation)) = walk(world, &hit, geom, rng) else {
                    break;
                };
                throughput = throughput.comp_mul(weight).comp_mul(attenuation);
                radiance += throughput.comp_mul(world.direct(point, normal, rng, |wi| {
                    let pdf = normal.dot(wi).max(0.0) / std::f32::consts::PI;
                    (WHITE * pdf, pdf)
                }));
                let direction = cosine(normal, rng);
                previous = Some((point, normal.dot(direction).max(0.0) / std::f32::consts::PI));
                ray = spawn(point, normal, direction);
            }
            None => break,
        }
        far = f32::INFINITY;
        let strength = max_channel(throughput);
        if !strength.is_finite() || strength <= 0.0 {
            break;
        }
        if bounce >= 3 {
            let survival = strength.clamp(0.05, 0.95);
            if rng.next() >= survival {
                break;
            }
            throughput = throughput / survival;
        }
    }
    radiance
}

fn walk(
    world: &World<'_>,
    entry: &Hit<'_>,
    normal: Vec3,
    rng: &mut Rng,
) -> Option<(Vec3, Vec3, Vec3)> {
    let mat = entry.triangle.material?;
    // Sample one spectral channel so every free flight uses the correct extinction.
    let channel = (3.0 * rng.next()) as usize;
    let radius = mat.subsurface_radius.unwrap_or([0.1; 3])[channel].max(1e-6);
    let albedo = mat.subsurface_color[channel].clamp(0.0, 1.0);
    let mut ray = spawn(entry.point, normal, cosine(-normal, rng));
    for _ in 0..64 {
        let distance = -(1.0 - rng.next()).ln() * radius;
        if let Some(exit) = world.boundary(&ray, distance, entry.triangle.object) {
            let mut rgb = [0.0; 3];
            rgb[channel] = 3.0;
            return Some((exit.point, exit.triangle.normal, Vec3::from_array(rgb)));
        }
        if rng.next() >= albedo {
            return None;
        }
        ray.origin += ray.direction * distance;
        ray.direction = hemisphere(Vec3::Z, 2.0 * rng.next() - 1.0, TAU * rng.next());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use math::Mat4;

    #[test]
    fn fresnel_and_absorption_match_analytic_values() {
        let (reflection, _) = bsdf::fresnel(1.0, 1.0 / 1.5);
        assert!((reflection - 0.04).abs() < 1e-6);
        assert_eq!(bsdf::fresnel(0.5, 1.5), (1.0, 0.0));
        let medium = Medium {
            object: 0,
            ior: 1.5,
            color: Vec3::new(0.25, 0.5, 1.0),
            distance: 2.0,
        };
        assert_eq!(absorption(medium, 4.0), Vec3::new(0.0625, 0.25, 1.0));
        assert!((mis(0.1, 0.2) + mis(0.2, 0.1) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn image_seed_is_independent_of_worker_count() {
        let scene = Scene::new();
        let world = World::new(&scene);
        // Unproject from a perspective camera so every pixel has a different sky ray.
        let view = RenderOptions {
            view: CameraView::Perspective,
            ..RenderOptions::default()
        };
        let inverse: Mat4 = viewport_camera(&scene, &view).0.inverse().unwrap();
        let settings = PathTraceOptions {
            samples: 3,
            max_bounces: 2,
            seed: 42,
            ..PathTraceOptions::default()
        };
        let serial = render_pixels(&world, inverse, 17, 13, settings, 1.0, 1);
        assert_eq!(
            serial,
            render_pixels(&world, inverse, 17, 13, settings, 1.0, 4)
        );
        assert_ne!(
            serial,
            render_pixels(
                &world,
                inverse,
                17,
                13,
                PathTraceOptions {
                    seed: 43,
                    ..settings
                },
                1.0,
                4
            )
        );
    }
}
