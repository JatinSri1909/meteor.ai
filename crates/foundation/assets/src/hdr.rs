use math::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraOptics {
    pub focus_distance: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub f_stop: Option<f32>,
    pub sensor_height_mm: f32,
}

impl Default for CameraOptics {
    fn default() -> Self {
        Self {
            focus_distance: 5.0,
            f_stop: None,
            sensor_height_mm: 24.0,
        }
    }
}

impl CameraOptics {
    #[inline]
    pub fn focal_length_mm(&self, fov_deg: f32) -> f32 {
        let half = (fov_deg.clamp(1.0, 178.9).to_radians() * 0.5)
            .tan()
            .max(1e-6);
        self.sensor_height_mm / (2.0 * half)
    }

    #[inline]
    pub fn focal_length_scene_units(&self, fov_deg: f32) -> f32 {
        self.focal_length_mm(fov_deg) * 0.001
    }

    #[inline]
    pub fn lens_radius(&self, fov_deg: f32) -> Option<f32> {
        let f_stop = self.f_stop?;
        if !f_stop.is_finite() || f_stop <= 0.0 {
            return None;
        }
        Some(self.focal_length_scene_units(fov_deg) / (2.0 * f_stop))
    }

    pub fn validate(&self, fov_deg: f32) -> Result<(), String> {
        if !self.sensor_height_mm.is_finite() || self.sensor_height_mm <= 0.0 {
            return Err("Camera sensor_height_mm must be finite and positive".into());
        }
        if !self.focus_distance.is_finite() || self.focus_distance <= 0.0 {
            return Err("Camera focus_distance must be finite and positive".into());
        }
        if let Some(f_stop) = self.f_stop {
            if !f_stop.is_finite() || f_stop <= 0.0 {
                return Err("Camera f_stop must be finite and positive".into());
            }
            let focal = self.focal_length_scene_units(fov_deg);
            if self.focus_distance <= focal {
                return Err(format!(
                    "Camera focus_distance ({:.4}) must exceed focal length ({:.4} scene units)",
                    self.focus_distance, focal
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderPass {
    Beauty,
    ObjectId,
    Depth,
    Normal,
    Albedo,
    Roughness,
    Uv,
}

impl RenderPass {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name.trim().to_ascii_lowercase().as_str() {
            "beauty" => Ok(Self::Beauty),
            "object_id" => Ok(Self::ObjectId),
            "depth" => Ok(Self::Depth),
            "normal" => Ok(Self::Normal),
            "albedo" => Ok(Self::Albedo),
            "roughness" => Ok(Self::Roughness),
            "uv" => Ok(Self::Uv),
            other => Err(format!(
                "Unknown render pass '{other}'. Expected one of: beauty, object_id, depth, normal, albedo, roughness, uv"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Beauty => "beauty",
            Self::ObjectId => "object_id",
            Self::Depth => "depth",
            Self::Normal => "normal",
            Self::Albedo => "albedo",
            Self::Roughness => "roughness",
            Self::Uv => "uv",
        }
    }

    pub fn is_diagnostic(self) -> bool {
        self != Self::Beauty
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VolumetricFog {
    pub enabled: bool,
    pub extinction: f32,
    pub albedo: [f32; 3],
    pub anisotropy: f32,
    pub max_distance: f32,
    pub heterogeneous: bool,
    pub noise_scale: f32,
    pub noise_octaves: u8,
    pub noise_contrast: f32,
    pub noise_seed: u32,
    pub max_steps: u32,
    pub step_size: f32,
}

impl Default for VolumetricFog {
    fn default() -> Self {
        Self {
            enabled: false,
            extinction: 0.05,
            albedo: [0.9, 0.92, 0.95],
            anisotropy: 0.0,
            max_distance: 50.0,
            heterogeneous: false,
            noise_scale: 0.5,
            noise_octaves: 3,
            noise_contrast: 0.5,
            noise_seed: 0,
            max_steps: 64,
            step_size: 0.5,
        }
    }
}

impl VolumetricFog {
    pub fn is_active(&self) -> bool {
        self.enabled && self.extinction > 0.0
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.extinction.is_finite() || self.extinction < 0.0 {
            return Err("Fog extinction must be finite and nonnegative".into());
        }
        if !self
            .albedo
            .iter()
            .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
        {
            return Err("Fog albedo channels must be finite and in 0..=1".into());
        }
        if !self.anisotropy.is_finite() || self.anisotropy <= -1.0 || self.anisotropy >= 1.0 {
            return Err("Fog anisotropy must be strictly between -1 and 1".into());
        }
        if !self.max_distance.is_finite() || self.max_distance <= 0.0 {
            return Err("Fog max_distance must be finite and positive".into());
        }
        if !self.noise_scale.is_finite() || self.noise_scale <= 0.0 {
            return Err("Fog noise_scale must be finite and positive".into());
        }
        if !self.noise_contrast.is_finite() || !(0.0..=1.0).contains(&self.noise_contrast) {
            return Err("Fog noise_contrast must be in 0..=1".into());
        }
        if !self.step_size.is_finite() || self.step_size <= 0.0 {
            return Err("Fog step_size must be finite and positive".into());
        }
        if !(1..=512).contains(&self.max_steps) {
            return Err("Fog max_steps must be between 1 and 512".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Camera {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    #[serde(default)]
    pub ortho_height: Option<f32>,
    #[serde(default = "fov")]
    pub fov_deg: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optics: Option<CameraOptics>,
}
fn fov() -> f32 {
    45.
}
fn default_motion_samples() -> u32 {
    8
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
    let height: usize = tokens[1].parse().map_err(|_| "Invalid HDR height")?;
    let width: usize = tokens[3].parse().map_err(|_| "Invalid HDR width")?;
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

#[derive(Clone, Debug, Serialize, Deserialize)]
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
    #[serde(default)]
    pub shutter_frames: f32,
    #[serde(default = "default_motion_samples")]
    pub motion_samples: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fog: Option<VolumetricFog>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passes: Vec<RenderPass>,
}

impl Default for Studio {
    fn default() -> Self {
        Self {
            camera: None,
            background: None,
            hdr_environment: None,
            lighting: false,
            shadows: false,
            ao: 0.0,
            bloom: 0.0,
            pixel_size: 0,
            shutter_frames: 0.0,
            motion_samples: default_motion_samples(),
            fog: None,
            passes: Vec::new(),
        }
    }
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
        if let Some(c) = &self.camera {
            if let Some(optics) = &c.optics {
                optics.validate(c.fov_deg)?;
            }
        }
        if !self.shutter_frames.is_finite()
            || self.shutter_frames < 0.0
            || self.shutter_frames > 16.0
        {
            return Err("Expected shutter_frames in 0..=16".into());
        }
        if !(1..=64).contains(&self.motion_samples) {
            return Err("Expected motion_samples in 1..=64".into());
        }
        if let Some(fog) = &self.fog {
            fog.validate()?;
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
}
