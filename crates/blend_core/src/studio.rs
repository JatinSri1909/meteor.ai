use crate::math::{Aabb, Mat4, Vec3};
use crate::scene::{LightKind, ObjectData, Scene};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Camera {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    #[serde(default)]
    pub ortho_height: Option<f32>,
    #[serde(default = "fov")]
    pub fov_deg: f32,
}
fn fov() -> f32 {
    45.
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Studio {
    pub camera: Option<Camera>,
    pub background: Option<[[f32; 3]; 2]>,
    pub lighting: bool,
    pub shadows: bool,
    pub ao: f32,
    pub bloom: f32,
    pub pixel_size: usize,
}
impl Studio {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(c) = &self.camera {
            let delta = Vec3::from_array(c.eye) - Vec3::from_array(c.target);
            if !delta.length().is_finite()
                || delta.length() < 1e-5
                || !(1.0..179.0).contains(&c.fov_deg)
                || c.ortho_height.is_some_and(|h| !h.is_finite() || h <= 0.)
            {
                return Err("Invalid camera position, FOV or ortho_height".into());
            }
        }
        if self.pixel_size > 64
            || !(0.0..=1.).contains(&self.ao)
            || !(0.0..=4.).contains(&self.bloom)
        {
            return Err("Expected ao 0..1, bloom 0..4 and pixel_size 0..64".into());
        }
        Ok(())
    }
    pub fn background_fill(&self, color: &mut [u8], w: usize, h: usize) {
        if let Some([a, b]) = self.background {
            for (i, p) in color.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = (i % w) as f32 / w as f32 - 0.5;
                let y = (i / w) as f32 / h as f32 - 0.5;
                let t = (1.65 * x.hypot(y)).min(1.);
                for c in 0..3 {
                    p[c] = ((a[c] * (1. - t) + b[c] * t) * 255.) as u8;
                }
            }
        }
    }
    pub fn finish(&self, color: &mut [u8], depth: &[f32], w: usize, h: usize) {
        if self.ao > 0. {
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    if depth[i] >= 1. {
                        continue;
                    }
                    let mut occlusion = 0.;
                    for r in [2isize, 5, 10, 17] {
                        for (dx, dy) in [
                            (r, 0),
                            (-r, 0),
                            (0, r),
                            (0, -r),
                            (r, r),
                            (-r, -r),
                            (r, -r),
                            (-r, r),
                        ] {
                            let u = x.saturating_add_signed(dx).min(w - 1);
                            let v = y.saturating_add_signed(dy).min(h - 1);
                            let delta = depth[i] - depth[v * w + u];
                            if delta > 0.00004 {
                                occlusion += 1. / (1. + delta * 180.);
                            }
                        }
                    }
                    for channel in &mut color[i * 4..i * 4 + 3] {
                        *channel = (*channel as f32 * (1. - self.ao * occlusion / 32.)) as u8;
                    }
                }
            }
        }
        if self.bloom > 0. {
            let mut bright = image::RgbImage::new(w as u32, h as u32);
            for (p, c) in bright.pixels_mut().zip(color.as_chunks::<4>().0) {
                let k = ((c[0] as f32 + c[1] as f32 + c[2] as f32 - 607.) / 150.).clamp(0., 1.);
                for j in 0..3 {
                    p[j] = (k * c[j] as f32) as u8;
                }
            }
            let blurred = image::imageops::blur(&bright, (h as f32 / 95.).max(1.));
            for (p, c) in blurred.pixels().zip(color.as_chunks_mut::<4>().0) {
                for j in 0..3 {
                    c[j] = (c[j] as f32 + self.bloom * p[j] as f32) as u8;
                }
            }
        }
        let step = self.pixel_size.clamp(1, 64);
        if step > 1 {
            for y in (0..h).step_by(step) {
                for x in (0..w).step_by(step) {
                    let i = (y * w + x) * 4;
                    for v in y..(y + step).min(h) {
                        for u in x..(x + step).min(w) {
                            color.copy_within(i..i + 4, (v * w + u) * 4);
                        }
                    }
                }
            }
        }
    }
}

pub struct Light {
    position: Vec3,
    direction: Vec3,
    kind: LightKind,
    color: Vec3,
    energy: f32,
    shadow: Option<ShadowMap>,
}
struct ShadowMap {
    vp: Mat4,
    depth: Vec<f32>,
}
const SIZE: usize = 512;
impl ShadowMap {
    fn project(&self, p: Vec3) -> Vec3 {
        let q = self.vp.transform_point(p);
        Vec3::new((q.x + 1.) * 256., (q.y + 1.) * 256., q.z)
    }
    fn triangle(&mut self, points: [Vec3; 3]) {
        let [a, b, c] = points.map(|p| self.project(p));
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
        for y in bounds.min.y as usize..(bounds.max.y.ceil() as usize).min(SIZE) {
            for x in bounds.min.x as usize..(bounds.max.x.ceil() as usize).min(SIZE) {
                let dx = x as f32 + 0.5 - a.x;
                let dy = y as f32 + 0.5 - a.y;
                let s = (dx * v.y - dy * v.x) / det;
                let t = (dy * u.x - dx * u.y) / det;
                if s >= 0. && t >= 0. && s + t <= 1. {
                    let d = &mut self.depth[y * SIZE + x];
                    *d = d.min(a.z + s * u.z + t * v.z);
                }
            }
        }
    }
    fn visibility(&self, p: Vec3) -> f32 {
        let q = self.project(p);
        if q.z.abs() > 1. || !(2.0..510.).contains(&q.x) || !(2.0..510.).contains(&q.y) {
            return 1.;
        }
        let mut hits = 0;
        for y in q.y as usize - 2..=q.y as usize + 2 {
            for x in q.x as usize - 2..=q.x as usize + 2 {
                if self.depth[y * SIZE + x] + 0.003 < q.z {
                    hits += 1;
                }
            }
        }
        1. - hits as f32 * 0.032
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
            .filter(|o| o.visible)
            .filter_map(|obj| {
                let ObjectData::Light {
                    light_kind,
                    color,
                    energy,
                } = obj.data
                else {
                    return None;
                };
                let world = scene.object_world_matrix(&obj.name);
                let position = world.transform_point(Vec3::ZERO);
                let direction = world.transform_vector(Vec3::Z).normalized_or(Vec3::Z);
                Some(Self {
                    position,
                    direction,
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
            let sun = l.kind == LightKind::Sun;
            let origin = if sun {
                center + l.direction * radius * 2.
            } else {
                l.position
            };
            let aim = if sun {
                center
            } else if l.kind == LightKind::Area {
                origin - l.direction
            } else {
                center
            };
            let dir = (aim - origin).normalized_or(-Vec3::Z);
            let up = if dir.z.abs() > 0.98 { Vec3::Y } else { Vec3::Z };
            let projection = if sun {
                Mat4::orthographic_rh(radius, radius, 0.01, radius * 4.)
            } else {
                Mat4::perspective_rh(
                    2.7,
                    1.,
                    radius * 0.015,
                    (origin - center).length() + radius * 2.,
                )
            };
            l.shadow = Some(ShadowMap {
                vp: projection * Mat4::look_at_rh(origin, origin + dir, up),
                depth: vec![1.; SIZE * SIZE],
            });
        }
        for obj in scene.data.objects.iter().filter(|o| o.visible) {
            let Some(mesh) = scene.evaluated_mesh(&obj.name) else {
                continue;
            };
            let model = scene.object_world_matrix(&obj.name);
            let rm = mesh.to_render_mesh();
            for tri in rm.indices.as_chunks::<3>().0 {
                let pts = std::array::from_fn(|j| {
                    model.transform_point(Vec3::from_array(rm.positions[tri[j] as usize]))
                });
                for l in lights.iter_mut() {
                    if let Some(shadow) = &mut l.shadow {
                        shadow.triangle(pts);
                    }
                }
            }
        }
    }
    pub fn shade(&self, p: Vec3, n: Vec3, view: Vec3, base: Vec3, metal: f32, rough: f32) -> Vec3 {
        let delta = self.position - p;
        let sun = self.kind == LightKind::Sun;
        let dir = if sun {
            self.direction
        } else {
            delta.normalized_or(Vec3::Z)
        };
        let facing = n.dot(dir).max(0.);
        if facing == 0. {
            return Vec3::ZERO;
        }
        let mut intensity = if sun {
            self.energy
        } else {
            self.energy / (1. + delta.dot(delta))
        };
        if self.kind == LightKind::Area {
            intensity *= self.direction.dot(dir).max(0.);
        }
        if let Some(map) = &self.shadow {
            intensity *= map.visibility(p);
        }
        let half = (view + dir).normalized_or(n);
        let gloss = n.dot(half).max(0.).powf(2. + 126. * (1. - rough).powi(2));
        let spec = Vec3::new(0.04, 0.04, 0.04).lerp(base, metal);
        self.color
            .comp_mul(base * (1. - metal * 0.82) + spec * gloss * (2. - rough))
            * (intensity * facing)
    }
}
