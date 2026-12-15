use crate::math::Vec3;
use crate::renderer::encode_rgba_png;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProceduralTexture {
    Image {
        width: u32,
        height: u32,
        rgba: std::sync::Arc<[u8]>,
    },
    Wood {
        #[serde(default = "default_wood_dark")]
        secondary_color: [f32; 3],
        #[serde(default = "default_ring_scale")]
        ring_scale: f32,
        #[serde(default = "default_grain_scale")]
        grain_scale: f32,
    },
    Checker {
        #[serde(default = "default_checker_dark")]
        secondary_color: [f32; 3],
        #[serde(default = "default_checker_scale")]
        scale: f32,
    },
    Noise {
        #[serde(default = "default_noise_dark")]
        secondary_color: [f32; 3],
        #[serde(default = "default_noise_scale")]
        scale: f32,
        #[serde(default = "default_noise_octaves")]
        octaves: u8,
        #[serde(default = "default_noise_roughness")]
        roughness: f32,
        #[serde(default)]
        seed: u32,
    },
    Voronoi {
        #[serde(default = "default_voronoi_dark")]
        secondary_color: [f32; 3],
        #[serde(default = "default_voronoi_scale")]
        scale: f32,
        #[serde(default = "default_one")]
        randomness: f32,
        #[serde(default)]
        seed: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AlphaMode {
    #[default]
    Opaque,
    Blend,
    Mask {
        #[serde(default = "default_alpha_cutoff")]
        cutoff: f32,
    },
}

fn default_wood_dark() -> [f32; 3] {
    [0.42, 0.25, 0.13]
}
fn default_ring_scale() -> f32 {
    14.0
}
fn default_grain_scale() -> f32 {
    4.0
}
fn default_checker_dark() -> [f32; 3] {
    [0.18, 0.18, 0.2]
}
fn default_checker_scale() -> f32 {
    8.0
}
fn default_noise_dark() -> [f32; 3] {
    [0.2, 0.2, 0.22]
}
fn default_noise_scale() -> f32 {
    6.0
}
fn default_noise_octaves() -> u8 {
    4
}
fn default_noise_roughness() -> f32 {
    0.55
}
fn default_voronoi_dark() -> [f32; 3] {
    [0.14, 0.16, 0.2]
}
fn default_voronoi_scale() -> f32 {
    6.0
}
fn default_alpha_cutoff() -> f32 {
    0.5
}
fn default_one() -> f32 {
    1.0
}
fn default_ior() -> f32 {
    1.45
}
fn default_sss_color() -> [f32; 3] {
    [1.0, 0.35, 0.25]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    #[serde(default = "default_base_color")]
    pub base_color: [f32; 4],
    #[serde(default)]
    pub metallic: f32,
    #[serde(default = "default_roughness")]
    pub roughness: f32,
    #[serde(default)]
    pub emissive: [f32; 3],
    #[serde(default)]
    pub texture: Option<ProceduralTexture>,
    #[serde(default)]
    pub normal_map: Option<ProceduralTexture>,
    #[serde(default = "default_one")]
    pub normal_strength: f32,
    #[serde(default)]
    pub bump_map: Option<ProceduralTexture>,
    #[serde(default)]
    pub bump_strength: f32,
    #[serde(default)]
    pub alpha_mode: AlphaMode,
    #[serde(default)]
    pub transmission: f32,
    #[serde(default = "default_ior")]
    pub ior: f32,
    #[serde(default)]
    pub subsurface: f32,
    #[serde(default = "default_sss_color")]
    pub subsurface_color: [f32; 3],
}

fn default_base_color() -> [f32; 4] {
    [0.8, 0.8, 0.8, 1.0]
}

fn default_roughness() -> f32 {
    0.5
}

impl Default for Material {
    fn default() -> Self {
        Self {
            name: "DefaultMat".to_string(),
            base_color: default_base_color(),
            metallic: 0.0,
            roughness: 0.5,
            emissive: [0.0, 0.0, 0.0],
            texture: None,
            normal_map: None,
            normal_strength: 1.0,
            bump_map: None,
            bump_strength: 0.0,
            alpha_mode: AlphaMode::Opaque,
            transmission: 0.0,
            ior: default_ior(),
            subsurface: 0.0,
            subsurface_color: default_sss_color(),
        }
    }
}

#[inline]
fn hash2u(ix: i32, iy: i32, seed: u32) -> u32 {
    let mut h = (ix as u32).wrapping_mul(374_761_393)
        ^ (iy as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

#[inline]
fn hash2f(ix: i32, iy: i32, seed: u32) -> f32 {
    (hash2u(ix, iy, seed) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn value_noise_2d(x: f32, y: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);

    let a = hash2f(ix, iy, seed);
    let b = hash2f(ix + 1, iy, seed);
    let c = hash2f(ix, iy + 1, seed);
    let d = hash2f(ix + 1, iy + 1, seed);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uy
}

pub fn fbm_noise_2d(u: f32, v: f32, scale: f32, octaves: u8, roughness: f32, seed: u32) -> f32 {
    let oct = octaves.clamp(1, 8);
    let rough = roughness.clamp(0.1, 0.95);
    let mut amp = 1.0f32;
    let mut freq = scale.max(0.01);
    let mut sum = 0.0f32;
    let mut norm = 0.0f32;
    for i in 0..oct {
        sum += amp * value_noise_2d(u * freq, v * freq, seed.wrapping_add(i as u32 * 97));
        norm += amp;
        amp *= rough;
        freq *= 2.03;
    }
    (sum / norm.max(1e-6)).clamp(0.0, 1.0)
}

pub fn voronoi_f1_2d(u: f32, v: f32, scale: f32, randomness: f32, seed: u32) -> f32 {
    let s = scale.max(0.01);
    let rnd = randomness.clamp(0.0, 1.0);
    let x = u * s;
    let y = v * s;
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let mut best_d2 = f32::INFINITY;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let cx = ix + dx;
            let cy = iy + dy;
            let jx = 0.5 + (hash2f(cx, cy, seed) - 0.5) * rnd;
            let jy = 0.5 + (hash2f(cx, cy, seed.wrapping_add(131)) - 0.5) * rnd;
            let px = cx as f32 + jx;
            let py = cy as f32 + jy;
            let d2 = (px - x) * (px - x) + (py - y) * (py - y);
            if d2 < best_d2 {
                best_d2 = d2;
            }
        }
    }
    best_d2.sqrt().clamp(0.0, 1.0)
}

fn sample_procedural_rgba(tex: &ProceduralTexture, base_rgb: [f32; 3], base_a: f32, u: f32, v: f32) -> [f32; 4] {
    match tex {
        ProceduralTexture::Image { width, height, rgba } => {
            if *width == 0
                || *height == 0
                || rgba.len() / 4 / (*width as usize) != *height as usize
            {
                return [base_rgb[0], base_rgb[1], base_rgb[2], base_a];
            }
            let x = ((u.rem_euclid(1.0) * *width as f32) as u32).min(width - 1);
            let y = height - 1 - ((v.rem_euclid(1.0) * *height as f32) as u32).min(height - 1);
            let i = 4 * (y as usize * *width as usize + x as usize);
            [
                rgba[i] as f32 / 255.0,
                rgba[i + 1] as f32 / 255.0,
                rgba[i + 2] as f32 / 255.0,
                (rgba[i + 3] as f32 / 255.0) * base_a,
            ]
        }
        ProceduralTexture::Wood {
            secondary_color,
            ring_scale,
            grain_scale,
        } => {
            let warp = (v * *grain_scale * 2.1).sin() * 0.18
                + (v * *grain_scale * 5.3 + u * 2.0).sin() * 0.06;
            let ring = ((u * *ring_scale + warp) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let fine_fiber = ((u * *ring_scale * 4.7 + v * 1.5).sin() * 0.5 + 0.5) * 0.25;
            let t = (ring * 0.75 + fine_fiber).clamp(0.0, 1.0);
            [
                base_rgb[0] + (secondary_color[0] - base_rgb[0]) * t,
                base_rgb[1] + (secondary_color[1] - base_rgb[1]) * t,
                base_rgb[2] + (secondary_color[2] - base_rgb[2]) * t,
                base_a,
            ]
        }
        ProceduralTexture::Checker {
            secondary_color,
            scale,
        } => {
            let ix = (u * *scale).floor() as i32;
            let iy = (v * *scale).floor() as i32;
            let c = if (ix + iy).rem_euclid(2) == 0 {
                base_rgb
            } else {
                *secondary_color
            };
            [c[0], c[1], c[2], base_a]
        }
        ProceduralTexture::Noise {
            secondary_color,
            scale,
            octaves,
            roughness,
            seed,
        } => {
            let t = fbm_noise_2d(u, v, *scale, *octaves, *roughness, *seed);
            [
                base_rgb[0] + (secondary_color[0] - base_rgb[0]) * t,
                base_rgb[1] + (secondary_color[1] - base_rgb[1]) * t,
                base_rgb[2] + (secondary_color[2] - base_rgb[2]) * t,
                base_a,
            ]
        }
        ProceduralTexture::Voronoi {
            secondary_color,
            scale,
            randomness,
            seed,
        } => {
            let t = voronoi_f1_2d(u, v, *scale, *randomness, *seed);
            [
                base_rgb[0] + (secondary_color[0] - base_rgb[0]) * t,
                base_rgb[1] + (secondary_color[1] - base_rgb[1]) * t,
                base_rgb[2] + (secondary_color[2] - base_rgb[2]) * t,
                base_a,
            ]
        }
    }
}

fn sample_height(tex: &ProceduralTexture, u: f32, v: f32) -> f32 {
    match tex {
        ProceduralTexture::Noise {
            scale,
            octaves,
            roughness,
            seed,
            ..
        } => fbm_noise_2d(u, v, *scale, *octaves, *roughness, *seed),
        ProceduralTexture::Voronoi {
            scale,
            randomness,
            seed,
            ..
        } => voronoi_f1_2d(u, v, *scale, *randomness, *seed),
        _ => {
            let c = sample_procedural_rgba(tex, [1.0, 1.0, 1.0], 1.0, u, v);
            0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
        }
    }
}

impl Material {
    pub fn is_transparent(&self) -> bool {
        matches!(self.alpha_mode, AlphaMode::Blend)
            || self.base_color[3] < 0.999
            || self.transmission > 0.001
    }

    pub fn sample_rgba(&self, u: f32, v: f32) -> [f32; 4] {
        let c0 = [self.base_color[0], self.base_color[1], self.base_color[2]];
        let a0 = self.base_color[3].clamp(0.0, 1.0);
        let Some(tex) = &self.texture else {
            return [c0[0], c0[1], c0[2], a0];
        };
        sample_procedural_rgba(tex, c0, a0, u, v)
    }

    pub fn sample_color(&self, u: f32, v: f32) -> [f32; 3] {
        let c = self.sample_rgba(u, v);
        [c[0], c[1], c[2]]
    }

    /// Samples the tangent-space surface normal perturbation from `normal_map` and/or `bump_map`.
    /// Returns `None` if neither map is active.
    pub fn sample_normal_tangent(&self, u: f32, v: f32) -> Option<Vec3> {
        let mut n = Vec3::new(0.0, 0.0, 1.0);
        let mut active = false;

        if let Some(nmap) = &self.normal_map {
            let ns = self.normal_strength.clamp(0.0, 2.0);
            if ns > 1e-4 {
                let c = sample_procedural_rgba(nmap, [0.5, 0.5, 1.0], 1.0, u, v);
                let tx = (c[0] * 2.0 - 1.0) * ns;
                let ty = (c[1] * 2.0 - 1.0) * ns;
                let tz = (c[2] * 2.0 - 1.0).max(0.05);
                n = Vec3::new(tx, ty, tz).normalized_or(Vec3::Z);
                active = true;
            }
        }

        if let Some(bmap) = &self.bump_map {
            let bs = if self.bump_strength > 1e-4 {
                self.bump_strength.clamp(0.0, 2.0)
            } else {
                0.5
            };
            let eps = 1.0 / 256.0;
            let h_c = sample_height(bmap, u, v);
            let h_u = sample_height(bmap, u + eps, v);
            let h_v = sample_height(bmap, u, v + eps);
            let du = (h_u - h_c) / eps * (bs * 0.06);
            let dv = (h_v - h_c) / eps * (bs * 0.06);
            n = Vec3::new(n.x - du, n.y - dv, n.z).normalized_or(Vec3::Z);
            active = true;
        }

        if active { Some(n) } else { None }
    }

    pub fn bake_texture_png(&self, size: u32) -> Option<Vec<u8>> {
        let tex = self.texture.as_ref()?;
        if let ProceduralTexture::Image { width, height, rgba } = tex {
            if (*width as usize)
                .checked_mul(*height as usize)?
                .checked_mul(4)?
                != rgba.len()
            {
                return None;
            }
            return Some(encode_rgba_png(*width, *height, rgba));
        }
        let rgb0 = [self.base_color[0], self.base_color[1], self.base_color[2]];
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            let v = y as f32 / size as f32;
            for x in 0..size {
                let u = x as f32 / size as f32;
                // Keep baked procedural texture alpha at 1.0 so glTF baseColorFactor[3] applies alpha once.
                let c = sample_procedural_rgba(tex, rgb0, 1.0, u, v);
                rgba.push((c[0].clamp(0.0, 1.0) * 255.0) as u8);
                rgba.push((c[1].clamp(0.0, 1.0) * 255.0) as u8);
                rgba.push((c[2].clamp(0.0, 1.0) * 255.0) as u8);
                rgba.push((c[3].clamp(0.0, 1.0) * 255.0) as u8);
            }
        }
        Some(encode_rgba_png(size, size, &rgba))
    }

    /// Bakes tangent-space normal map PNG from `normal_map` and/or `bump_map` for glTF export.
    pub fn bake_normal_png(&self, size: u32) -> Option<Vec<u8>> {
        if self.normal_map.is_none() && self.bump_map.is_none() {
            return None;
        }
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            let v = y as f32 / size as f32;
            for x in 0..size {
                let u = x as f32 / size as f32;
                let n = self.sample_normal_tangent(u, v).unwrap_or(Vec3::Z);
                rgba.push(((n.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8);
                rgba.push(((n.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8);
                rgba.push(((n.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8);
                rgba.push(255);
            }
        }
        Some(encode_rgba_png(size, size, &rgba))
    }
}
