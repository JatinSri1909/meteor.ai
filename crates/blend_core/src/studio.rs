use crate::material::{AlphaMode, Material};
use crate::math::{Aabb, Mat4, Vec2, Vec3, Vec4};
use crate::scene::{LightKind, ObjectData, Scene};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HdrImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Arc<[f32]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HdrEnvironment {
    #[serde(default = "default_hdr_zenith")]
    pub zenith_color: [f32; 3],
    #[serde(default = "default_hdr_horizon")]
    pub horizon_color: [f32; 3],
    #[serde(default = "default_hdr_ground")]
    pub ground_color: [f32; 3],
    #[serde(default = "default_hdr_sun_dir")]
    pub sun_direction: [f32; 3],
    #[serde(default = "default_hdr_sun_color")]
    pub sun_color: [f32; 3],
    #[serde(default = "default_one")]
    pub intensity: f32,
    #[serde(default = "default_one")]
    pub exposure: f32,
    #[serde(default)]
    pub rotation_deg: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equirectangular: Option<HdrImage>,
}

fn default_hdr_zenith() -> [f32; 3] {
    [0.28, 0.52, 0.95]
}
fn default_hdr_horizon() -> [f32; 3] {
    [0.82, 0.88, 0.96]
}
fn default_hdr_ground() -> [f32; 3] {
    [0.24, 0.22, 0.20]
}
fn default_hdr_sun_dir() -> [f32; 3] {
    [0.55, -0.45, 0.70]
}
fn default_hdr_sun_color() -> [f32; 3] {
    [6.0, 5.2, 4.0]
}
fn default_one() -> f32 {
    1.0
}

impl Default for HdrEnvironment {
    fn default() -> Self {
        Self {
            zenith_color: default_hdr_zenith(),
            horizon_color: default_hdr_horizon(),
            ground_color: default_hdr_ground(),
            sun_direction: default_hdr_sun_dir(),
            sun_color: default_hdr_sun_color(),
            intensity: 1.0,
            exposure: 1.0,
            rotation_deg: 0.0,
            equirectangular: None,
        }
    }
}

impl HdrEnvironment {
    pub fn sample(&self, dir: Vec3) -> Vec3 {
        let d0 = dir.normalized_or(Vec3::Z);
        let rad = self.rotation_deg.to_radians();
        let (s, c) = rad.sin_cos();
        let d = Vec3::new(d0.x * c - d0.y * s, d0.x * s + d0.y * c, d0.z);

        let base = if let Some(img) = &self.equirectangular {
            if img.width > 0
                && img.height > 0
                && img.rgb.len() == (img.width as usize) * (img.height as usize) * 3
            {
                let u = (d.y.atan2(d.x) / std::f32::consts::TAU + 0.5).rem_euclid(1.0);
                let v = (0.5 - d.z.clamp(-1.0, 1.0).asin() / std::f32::consts::PI).clamp(0.0, 1.0);
                let fx = u * (img.width as f32 - 1.0);
                let fy = v * (img.height as f32 - 1.0);
                let x0 = (fx.floor() as u32).min(img.width - 1);
                let y0 = (fy.floor() as u32).min(img.height - 1);
                let x1 = (x0 + 1).min(img.width - 1);
                let y1 = (y0 + 1).min(img.height - 1);
                let tx = fx - x0 as f32;
                let ty = fy - y0 as f32;
                let fetch = |x: u32, y: u32| -> Vec3 {
                    let i = ((y as usize) * (img.width as usize) + (x as usize)) * 3;
                    Vec3::new(img.rgb[i], img.rgb[i + 1], img.rgb[i + 2])
                };
                let c00 = fetch(x0, y0);
                let c10 = fetch(x1, y0);
                let c01 = fetch(x0, y1);
                let c11 = fetch(x1, y1);
                c00.lerp(c10, tx).lerp(c01.lerp(c11, tx), ty)
            } else {
                self.sample_procedural(d)
            }
        } else {
            self.sample_procedural(d)
        };
        base * self.intensity.max(0.0)
    }

    fn sample_procedural(&self, d: Vec3) -> Vec3 {
        let zen = Vec3::from_array(self.zenith_color);
        let hor = Vec3::from_array(self.horizon_color);
        let gnd = Vec3::from_array(self.ground_color);
        let sky = if d.z >= 0.0 {
            hor.lerp(zen, d.z.powf(0.55))
        } else {
            hor.lerp(gnd, (-d.z).powf(0.45))
        };
        let sun_dir = Vec3::from_array(self.sun_direction).normalized_or(Vec3::Z);
        let sun_dot = d.dot(sun_dir).max(0.0);
        let sun_glow = sun_dot.powf(32.0) * 0.25 + sun_dot.powf(512.0) * 1.0;
        sky + Vec3::from_array(self.sun_color) * sun_glow
    }

    /// Loads a Radiance `.hdr` (RGBE) file or standard PNG/JPEG panorama into linear HDR floats.
    pub fn load_equirectangular(bytes: &[u8]) -> Result<HdrImage, String> {
        if bytes.starts_with(b"#?RADIANCE") || bytes.starts_with(b"#?RGBE") {
            return parse_radiance_hdr(bytes);
        }
        let img = image::load_from_memory(bytes)
            .map_err(|e| format!("Failed to decode environment image: {}", e))?
            .to_rgb8();
        let (width, height) = img.dimensions();
        let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
        for p in img.pixels() {
            for ch in p.0 {
                let s = ch as f32 / 255.0;
                // Convert sRGB to linear
                rgb.push(s.powf(2.2));
            }
        }
        Ok(HdrImage {
            width,
            height,
            rgb: rgb.into(),
        })
    }
}

fn parse_radiance_hdr(bytes: &[u8]) -> Result<HdrImage, String> {
    // Locate end of header (blank line: \n\n or \r\n\r\n)
    let mut pos = 0usize;
    while pos + 1 < bytes.len() {
        if bytes[pos] == b'\n' && bytes[pos + 1] == b'\n' {
            pos += 2;
            break;
        }
        if pos + 3 < bytes.len()
            && bytes[pos] == b'\r'
            && bytes[pos + 1] == b'\n'
            && bytes[pos + 2] == b'\r'
            && bytes[pos + 3] == b'\n'
        {
            pos += 4;
            break;
        }
        pos += 1;
    }
    // Parse resolution line e.g. "-Y 512 +X 1024\n"
    let line_start = pos;
    while pos < bytes.len() && bytes[pos] != b'\n' {
        pos += 1;
    }
    if pos >= bytes.len() {
        return Err("Invalid Radiance HDR: missing resolution line".into());
    }
    let res_line = std::str::from_utf8(&bytes[line_start..pos])
        .map_err(|_| "Invalid UTF-8 in HDR resolution line")?
        .trim();
    pos += 1; // skip '\n'

    let tokens: Vec<&str> = res_line.split_whitespace().collect();
    if tokens.len() != 4 {
        return Err(format!("Unsupported HDR resolution line: '{}'", res_line));
    }
    let height: usize = tokens[1]
        .parse()
        .map_err(|_| "Invalid HDR height")?;
    let width: usize = tokens[3]
        .parse()
        .map_err(|_| "Invalid HDR width")?;
    if width == 0 || height == 0 || width > 8192 || height > 4096 {
        return Err("HDR dimensions out of supported range".into());
    }

    let mut rgb = vec![0.0f32; width * height * 3];
    let mut scanline = vec![0u8; width * 4];

    for y in 0..height {
        // Check for new-style adaptive RLE header: [2, 2, w_hi, w_lo]
        if pos + 4 <= bytes.len()
            && bytes[pos] == 2
            && bytes[pos + 1] == 2
            && ((bytes[pos + 2] as usize) << 8 | bytes[pos + 3] as usize) == width
        {
            pos += 4;
            for ch in 0..4 {
                let mut x = 0usize;
                while x < width {
                    if pos >= bytes.len() {
                        return Err("Truncated RLE scanline in HDR".into());
                    }
                    let count = bytes[pos] as usize;
                    pos += 1;
                    if count > 128 {
                        let run = count - 128;
                        if pos >= bytes.len() || x + run > width {
                            return Err("Corrupt RLE run in HDR".into());
                        }
                        let val = bytes[pos];
                        pos += 1;
                        for k in 0..run {
                            scanline[(x + k) * 4 + ch] = val;
                        }
                        x += run;
                    } else {
                        if pos + count > bytes.len() || x + count > width {
                            return Err("Corrupt literal run in HDR".into());
                        }
                        for k in 0..count {
                            scanline[(x + k) * 4 + ch] = bytes[pos + k];
                        }
                        pos += count;
                        x += count;
                    }
                }
            }
        } else {
            // Uncompressed RGBE scanline
            if pos + width * 4 > bytes.len() {
                return Err("Truncated uncompressed scanline in HDR".into());
            }
            scanline.copy_from_slice(&bytes[pos..pos + width * 4]);
            pos += width * 4;
        }

        for x in 0..width {
            let r = scanline[x * 4];
            let g = scanline[x * 4 + 1];
            let b = scanline[x * 4 + 2];
            let e = scanline[x * 4 + 3];
            let dst = (y * width + x) * 3;
            if e > 0 {
                let f = 2.0f32.powi((e as i32) - 128 - 8);
                rgb[dst] = (r as f32 + 0.5) * f;
                rgb[dst + 1] = (g as f32 + 0.5) * f;
                rgb[dst + 2] = (b as f32 + 0.5) * f;
            }
        }
    }

    Ok(HdrImage {
        width: width as u32,
        height: height as u32,
        rgb: rgb.into(),
    })
}

/// Narkowicz ACES Filmic tone mapping (HDR linear -> LDR sRGB `[0, 1]`).
#[inline]
pub fn aces_tonemap(hdr: Vec3, exposure: f32) -> Vec3 {
    let x = Vec3::new(
        (hdr.x * exposure).max(0.0),
        (hdr.y * exposure).max(0.0),
        (hdr.z * exposure).max(0.0),
    );
    let map = |v: f32| -> f32 {
        let mapped = ((v * (2.51 * v + 0.03)) / (v * (2.43 * v + 0.59) + 0.14)).clamp(0.0, 1.0);
        mapped.powf(1.0 / 2.2)
    };
    Vec3::new(map(x.x), map(x.y), map(x.z))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Studio {
    pub camera: Option<Camera>,
    pub background: Option<[[f32; 3]; 2]>,
    pub hdr_environment: Option<HdrEnvironment>,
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
        if let Some(env) = &self.hdr_environment {
            if !env.intensity.is_finite()
                || env.intensity < 0.0
                || !env.exposure.is_finite()
                || env.exposure <= 0.0
            {
                return Err("HDR environment requires intensity >= 0 and exposure > 0".into());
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
        self.background_fill_with_camera(color, w, h, None);
    }

    pub fn background_fill_with_camera(
        &self,
        color: &mut [u8],
        w: usize,
        h: usize,
        inv_vp: Option<Mat4>,
    ) {
        if let Some(env) = &self.hdr_environment {
            let wf = w.max(1) as f32;
            let hf = h.max(1) as f32;
            for y in 0..h {
                let ny = 1.0 - 2.0 * (y as f32 + 0.5) / hf;
                for x in 0..w {
                    let nx = 2.0 * (x as f32 + 0.5) / wf - 1.0;
                    let dir = if let Some(inv) = inv_vp {
                        let near = inv.transform_point(Vec3::new(nx, ny, -1.0));
                        let far = inv.transform_point(Vec3::new(nx, ny, 1.0));
                        (far - near).normalized_or(Vec3::Z)
                    } else {
                        Vec3::new(nx, 1.0, ny).normalized_or(Vec3::Z)
                    };
                    let mapped = aces_tonemap(env.sample(dir), env.exposure);
                    let idx = (y * w + x) * 4;
                    color[idx] = (mapped.x * 255.0) as u8;
                    color[idx + 1] = (mapped.y * 255.0) as u8;
                    color[idx + 2] = (mapped.z * 255.0) as u8;
                    color[idx + 3] = 255;
                }
            }
            return;
        }
        if let Some([a, b]) = self.background {
            for (i, p) in color.chunks_exact_mut(4).enumerate() {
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
            for (p, c) in bright.pixels_mut().zip(color.chunks_exact(4)) {
                let k = ((c[0] as f32 + c[1] as f32 + c[2] as f32 - 607.) / 150.).clamp(0., 1.);
                for j in 0..3 {
                    p[j] = (k * c[j] as f32) as u8;
                }
            }
            let blurred = image::imageops::blur(&bright, (h as f32 / 95.).max(1.));
            for (p, c) in blurred.pixels().zip(color.chunks_exact_mut(4)) {
                for j in 0..3 {
                    c[j] = (c[j] as f32 + self.bloom * p[j] as f32).min(255.0) as u8;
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
    u_axis: Vec3,
    v_axis: Vec3,
    size_x: f32,
    size_y: f32,
    kind: LightKind,
    color: Vec3,
    energy: f32,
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
        Some((Vec3::new((ndc_x + 1.) * half, (ndc_y + 1.) * half, ndc_z), inv_w))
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
        let proj = Mat4::perspective_rh(std::f32::consts::FRAC_PI_2, 1.0, near.max(0.02), far.max(1.0));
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
            if d.x >= 0.0 { 0 } else { 1 }
        } else if ay >= ax && ay >= az {
            if d.y >= 0.0 { 2 } else { 3 }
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
            .filter(|o| o.visible)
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
                let u_axis = (raw_u - direction * raw_u.dot(direction))
                    .normalized_or(if direction.z.abs() < 0.9 {
                        Vec3::Z.cross(direction).normalized_or(Vec3::X)
                    } else {
                        Vec3::X
                    });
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
                        let origin = l.position + l.u_axis * (ou * l.size_x) + l.v_axis * (ov * l.size_y);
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
        let default_mat = Material::default();
        for obj in scene.data.objects.iter().filter(|o| o.visible) {
            let Some(mesh) = scene.evaluated_mesh(&obj.name) else {
                continue;
            };
            let model = scene.object_world_matrix(&obj.name);
            let rm = mesh.to_render_mesh();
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
                        accum += self
                            .color
                            .comp_mul(base * (1.0 - metal * 0.82) + spec_color * gloss * (2.0 - rough))
                            * (atten * facing);
                    }
                    if sss > 0.001 {
                        let wrap = ((n.dot(dir) + 0.5) / 1.5).max(0.0);
                        let back = (-dir).dot(view).max(0.0).powf(3.0);
                        accum += self.color.comp_mul(sss_color) * (atten * sss * (wrap * 0.35 + back * 0.65));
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
