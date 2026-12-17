use crate::png::encode_rgba_png;
use math::Vec3;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absorption_color: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absorption_distance: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsurface_radius: Option<[f32; 3]>,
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
            absorption_color: None,
            absorption_distance: None,
            subsurface_radius: None,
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

        if active {
            Some(n)
        } else {
            None
        }
    }

    pub fn bake_texture_png(&self, size: u32) -> Option<Vec<u8>> {
        let tex = self.texture.as_ref()?;
        if let ProceduralTexture::Image {
            width,
            height,
            rgba,
        } = tex
        {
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

#[path = "procedural.rs"]
mod procedural;
pub use procedural::*;
