use crate::png::encode_rgba_png;
use math::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureSlot {
    Color,
    Normal,
    Bump,
    Roughness,
    Metallic,
    Emissive,
    Ao,
}

impl TextureSlot {
    pub fn parse(slot: &str) -> Result<Self, String> {
        match slot {
            "color" | "base_color" => Ok(Self::Color),
            "normal" => Ok(Self::Normal),
            "bump" => Ok(Self::Bump),
            "roughness" => Ok(Self::Roughness),
            "metallic" => Ok(Self::Metallic),
            "emissive" => Ok(Self::Emissive),
            "ao" | "occlusion" => Ok(Self::Ao),
            other => Err(format!("Unknown texture slot '{other}'")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Normal => "normal",
            Self::Bump => "bump",
            Self::Roughness => "roughness",
            Self::Metallic => "metallic",
            Self::Emissive => "emissive",
            Self::Ao => "ao",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextureChannel {
    #[default]
    R,
    G,
    B,
    A,
    Luma,
}

impl TextureChannel {
    pub fn parse(channel: &str) -> Result<Self, String> {
        match channel.to_ascii_lowercase().as_str() {
            "r" | "red" => Ok(Self::R),
            "g" | "green" => Ok(Self::G),
            "b" | "blue" => Ok(Self::B),
            "a" | "alpha" => Ok(Self::A),
            "luma" | "luminance" => Ok(Self::Luma),
            other => Err(format!("Unknown texture channel '{other}'")),
        }
    }

    #[inline]
    pub fn extract(self, rgba: [f32; 4]) -> f32 {
        match self {
            Self::R => rgba[0],
            Self::G => rgba[1],
            Self::B => rgba[2],
            Self::A => rgba[3],
            Self::Luma => 0.2126 * rgba[0] + 0.7152 * rgba[1] + 0.0722 * rgba[2],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextureSlotConfig {
    pub uv_scale: [f32; 2],
    pub uv_offset: [f32; 2],
    pub channel: TextureChannel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiplier: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_multiplier: Option<[f32; 3]>,
}

impl Default for TextureSlotConfig {
    fn default() -> Self {
        Self {
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            channel: TextureChannel::R,
            multiplier: None,
            color_multiplier: None,
        }
    }
}

impl TextureSlotConfig {
    #[inline]
    pub fn apply_uv(&self, u: f32, v: f32) -> (f32, f32) {
        (
            u * self.uv_scale[0] + self.uv_offset[0],
            v * self.uv_scale[1] + self.uv_offset[1],
        )
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.uv_scale.iter().all(|v| v.is_finite()) {
            return Err("uv_scale values must be finite".into());
        }
        if !self.uv_offset.iter().all(|v| v.is_finite()) {
            return Err("uv_offset values must be finite".into());
        }
        if let Some(m) = self.multiplier {
            if !m.is_finite() || m < 0.0 {
                return Err("Texture multiplier must be finite and nonnegative".into());
            }
        }
        if let Some(cm) = self.color_multiplier {
            if !cm.iter().all(|v| v.is_finite() && *v >= 0.0) {
                return Err(
                    "Texture color_multiplier values must be finite and nonnegative".into(),
                );
            }
        }
        Ok(())
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampledSurface {
    pub base_color: [f32; 4],
    pub normal_tangent: Option<Vec3>,
    pub roughness: f32,
    pub metallic: f32,
    pub emissive: [f32; 3],
    pub ao: f32,
}

#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_map: Option<ProceduralTexture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic_map: Option<ProceduralTexture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive_map: Option<ProceduralTexture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ao_map: Option<ProceduralTexture>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub slot_configs: BTreeMap<TextureSlot, TextureSlotConfig>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<crate::shader_graph::MaterialGraph>,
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
            roughness_map: None,
            metallic_map: None,
            emissive_map: None,
            ao_map: None,
            slot_configs: BTreeMap::new(),
            alpha_mode: AlphaMode::Opaque,
            transmission: 0.0,
            ior: default_ior(),
            subsurface: 0.0,
            subsurface_color: default_sss_color(),
            absorption_color: None,
            absorption_distance: None,
            subsurface_radius: None,
            graph: None,
        }
    }
}

impl Material {
    pub fn is_transparent(&self) -> bool {
        matches!(self.alpha_mode, AlphaMode::Blend)
            || self.base_color[3] < 0.999
            || self.transmission > 0.001
    }

    pub fn has_any_map(&self) -> bool {
        self.texture.is_some()
            || self.normal_map.is_some()
            || self.bump_map.is_some()
            || self.roughness_map.is_some()
            || self.metallic_map.is_some()
            || self.emissive_map.is_some()
            || self.ao_map.is_some()
    }

    pub fn has_emissive(&self) -> bool {
        self.emissive_map.is_some()
            || self.emissive[0] > 0.0
            || self.emissive[1] > 0.0
            || self.emissive[2] > 0.0
    }

    pub fn slot_config(&self, slot: TextureSlot) -> TextureSlotConfig {
        self.slot_configs.get(&slot).copied().unwrap_or_default()
    }

    pub fn set_slot_config(&mut self, slot: TextureSlot, cfg: TextureSlotConfig) {
        if cfg.is_default() {
            self.slot_configs.remove(&slot);
        } else {
            self.slot_configs.insert(slot, cfg);
        }
    }

    pub fn slot_texture(&self, slot: TextureSlot) -> Option<&ProceduralTexture> {
        match slot {
            TextureSlot::Color => self.texture.as_ref(),
            TextureSlot::Normal => self.normal_map.as_ref(),
            TextureSlot::Bump => self.bump_map.as_ref(),
            TextureSlot::Roughness => self.roughness_map.as_ref(),
            TextureSlot::Metallic => self.metallic_map.as_ref(),
            TextureSlot::Emissive => self.emissive_map.as_ref(),
            TextureSlot::Ao => self.ao_map.as_ref(),
        }
    }

    pub fn set_slot_texture(&mut self, slot: TextureSlot, tex: Option<ProceduralTexture>) {
        match slot {
            TextureSlot::Color => self.texture = tex,
            TextureSlot::Normal => self.normal_map = tex,
            TextureSlot::Bump => self.bump_map = tex,
            TextureSlot::Roughness => self.roughness_map = tex,
            TextureSlot::Metallic => self.metallic_map = tex,
            TextureSlot::Emissive => self.emissive_map = tex,
            TextureSlot::Ao => self.ao_map = tex,
        }
    }

    pub fn clear_slot(&mut self, slot: TextureSlot) {
        self.set_slot_texture(slot, None);
        self.slot_configs.remove(&slot);
    }

    pub fn sample_rgba(&self, u: f32, v: f32) -> [f32; 4] {
        let c0 = [self.base_color[0], self.base_color[1], self.base_color[2]];
        let a0 = self.base_color[3].clamp(0.0, 1.0);
        let Some(tex) = &self.texture else {
            return [c0[0], c0[1], c0[2], a0];
        };
        let cfg = self.slot_config(TextureSlot::Color);
        let (su, sv) = cfg.apply_uv(u, v);
        let mut rgba = sample_procedural_rgba(tex, c0, a0, su, sv);
        if let Some(m) = cfg.multiplier {
            rgba[0] *= m;
            rgba[1] *= m;
            rgba[2] *= m;
        }
        if let Some(cm) = cfg.color_multiplier {
            rgba[0] *= cm[0];
            rgba[1] *= cm[1];
            rgba[2] *= cm[2];
        }
        rgba
    }

    pub fn sample_color(&self, u: f32, v: f32) -> [f32; 3] {
        let c = self.sample_rgba(u, v);
        [c[0], c[1], c[2]]
    }

    pub fn sample_roughness(&self, u: f32, v: f32) -> f32 {
        let Some(tex) = &self.roughness_map else {
            return self.roughness.clamp(0.0, 1.0);
        };
        let cfg = self.slot_config(TextureSlot::Roughness);
        let (su, sv) = cfg.apply_uv(u, v);
        let rgba = sample_procedural_rgba(tex, [1.0, 1.0, 1.0], 1.0, su, sv);
        let val = cfg.channel.extract(rgba) * cfg.multiplier.unwrap_or(1.0);
        val.clamp(0.0, 1.0)
    }

    pub fn sample_metallic(&self, u: f32, v: f32) -> f32 {
        let Some(tex) = &self.metallic_map else {
            return self.metallic.clamp(0.0, 1.0);
        };
        let cfg = self.slot_config(TextureSlot::Metallic);
        let (su, sv) = cfg.apply_uv(u, v);
        let rgba = sample_procedural_rgba(tex, [1.0, 1.0, 1.0], 1.0, su, sv);
        let val = cfg.channel.extract(rgba) * cfg.multiplier.unwrap_or(1.0);
        val.clamp(0.0, 1.0)
    }

    pub fn sample_emissive(&self, u: f32, v: f32) -> [f32; 3] {
        let Some(tex) = &self.emissive_map else {
            return [
                self.emissive[0].max(0.0),
                self.emissive[1].max(0.0),
                self.emissive[2].max(0.0),
            ];
        };
        let cfg = self.slot_config(TextureSlot::Emissive);
        let (su, sv) = cfg.apply_uv(u, v);
        let rgba = sample_procedural_rgba(tex, [1.0, 1.0, 1.0], 1.0, su, sv);
        let mult = cfg.multiplier.unwrap_or(1.0);
        let cm = cfg.color_multiplier.unwrap_or([1.0, 1.0, 1.0]);
        [
            (srgb_to_linear(rgba[0]) * cm[0] * mult).max(0.0),
            (srgb_to_linear(rgba[1]) * cm[1] * mult).max(0.0),
            (srgb_to_linear(rgba[2]) * cm[2] * mult).max(0.0),
        ]
    }

    pub fn sample_ao(&self, u: f32, v: f32) -> f32 {
        let Some(tex) = &self.ao_map else {
            return 1.0;
        };
        let cfg = self.slot_config(TextureSlot::Ao);
        let (su, sv) = cfg.apply_uv(u, v);
        let rgba = sample_procedural_rgba(tex, [1.0, 1.0, 1.0], 1.0, su, sv);
        let raw = cfg.channel.extract(rgba).clamp(0.0, 1.0);
        let strength = cfg.multiplier.unwrap_or(1.0).clamp(0.0, 1.0);
        (1.0 + strength * (raw - 1.0)).clamp(0.0, 1.0)
    }

    /// Samples the tangent-space surface normal perturbation from `normal_map` and/or `bump_map`.
    /// Returns `None` if neither map is active.
    pub fn sample_normal_tangent(&self, u: f32, v: f32) -> Option<Vec3> {
        let mut n = Vec3::new(0.0, 0.0, 1.0);
        let mut active = false;

        if let Some(nmap) = &self.normal_map {
            let cfg = self.slot_config(TextureSlot::Normal);
            let ns = (self.normal_strength * cfg.multiplier.unwrap_or(1.0)).clamp(0.0, 2.0);
            if ns > 1e-4 {
                let (su, sv) = cfg.apply_uv(u, v);
                let c = sample_procedural_rgba(nmap, [0.5, 0.5, 1.0], 1.0, su, sv);
                let tx = (c[0] * 2.0 - 1.0) * ns;
                let ty = (c[1] * 2.0 - 1.0) * ns;
                let tz = (c[2] * 2.0 - 1.0).max(0.05);
                n = Vec3::new(tx, ty, tz).normalized_or(Vec3::Z);
                active = true;
            }
        }

        if let Some(bmap) = &self.bump_map {
            let cfg = self.slot_config(TextureSlot::Bump);
            let base_bs = if self.bump_strength > 1e-4 {
                self.bump_strength
            } else {
                0.5
            };
            let bs = (base_bs * cfg.multiplier.unwrap_or(1.0)).clamp(0.0, 2.0);
            if bs > 1e-4 {
                let eps = 1.0 / 256.0;
                let (su, sv) = cfg.apply_uv(u, v);
                let (su_u, sv_u) = cfg.apply_uv(u + eps, v);
                let (su_v, sv_v) = cfg.apply_uv(u, v + eps);
                let h_c = sample_height(bmap, su, sv);
                let h_u = sample_height(bmap, su_u, sv_u);
                let h_v = sample_height(bmap, su_v, sv_v);
                let du = (h_u - h_c) / eps * (bs * 0.06);
                let dv = (h_v - h_c) / eps * (bs * 0.06);
                n = Vec3::new(n.x - du, n.y - dv, n.z).normalized_or(Vec3::Z);
                active = true;
            }
        }

        if active {
            Some(n)
        } else {
            None
        }
    }

    pub fn compile_graph(&self) -> Result<Option<crate::shader_graph::CompiledGraph>, String> {
        self.graph
            .as_ref()
            .map(|g| g.validate_and_compile())
            .transpose()
    }

    pub fn evaluate_surface(
        &self,
        compiled: Option<&crate::shader_graph::CompiledGraph>,
        input: &crate::shader_graph::GraphEvalInput,
        scratch: &mut crate::shader_graph::GraphScratch,
    ) -> SampledSurface {
        let base = self.sample_surface(input.uv[0], input.uv[1]);
        match compiled {
            Some(graph) => graph.evaluate(self, base, input, scratch),
            None => base,
        }
    }

    pub fn sample_surface(&self, u: f32, v: f32) -> SampledSurface {
        SampledSurface {
            base_color: self.sample_rgba(u, v),
            normal_tangent: self.sample_normal_tangent(u, v),
            roughness: self.sample_roughness(u, v),
            metallic: self.sample_metallic(u, v),
            emissive: self.sample_emissive(u, v),
            ao: self.sample_ao(u, v),
        }
    }

    /// Estimates mean linear emissive luminance across UV space for importance sampling weights.
    /// Scans all pixels for image textures so sparse bright features (e.g. a small LED) are never missed.
    pub fn estimated_emissive_luminance(&self) -> f32 {
        let luma = |rgb: [f32; 3]| (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).max(0.0);
        let Some(tex) = &self.emissive_map else {
            return luma(self.emissive);
        };
        let cfg = self.slot_config(TextureSlot::Emissive);
        let mult = cfg.multiplier.unwrap_or(1.0);
        let cm = cfg.color_multiplier.unwrap_or([1.0, 1.0, 1.0]);
        if mult <= 0.0 || (cm[0] <= 0.0 && cm[1] <= 0.0 && cm[2] <= 0.0) {
            return 0.0;
        }
        if let ProceduralTexture::Image {
            width,
            height,
            rgba,
        } = tex
        {
            let pixel_count = (*width as usize).saturating_mul(*height as usize);
            if pixel_count > 0 && rgba.len() >= pixel_count * 4 {
                let mut sum = 0.0f64;
                let mut max_l = 0.0f32;
                for px in rgba[..pixel_count * 4].as_chunks::<4>().0 {
                    if px[0] == 0 && px[1] == 0 && px[2] == 0 {
                        continue;
                    }
                    let em = [
                        (srgb_to_linear(px[0] as f32 / 255.0) * cm[0] * mult).max(0.0),
                        (srgb_to_linear(px[1] as f32 / 255.0) * cm[1] * mult).max(0.0),
                        (srgb_to_linear(px[2] as f32 / 255.0) * cm[2] * mult).max(0.0),
                    ];
                    let l = luma(em);
                    sum += f64::from(l);
                    max_l = max_l.max(l);
                }
                if max_l <= 0.0 {
                    return 0.0;
                }
                let mean = (sum / pixel_count as f64) as f32;
                // Keep a conservative positive floor when sparse bright pixels exist.
                return mean.max(max_l * 1e-3);
            }
        }
        const GRID: usize = 16;
        let mut sum = 0.0;
        let mut max_v = 0.0f32;
        for y in 0..GRID {
            let v = (y as f32 + 0.5) / GRID as f32;
            for x in 0..GRID {
                let u = (x as f32 + 0.5) / GRID as f32;
                let l = luma(self.sample_emissive(u, v));
                sum += l;
                max_v = max_v.max(l);
            }
        }
        let mean = sum / (GRID * GRID) as f32;
        if mean > 0.0 {
            mean
        } else {
            max_v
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

    /// Bakes glTF ORM (R=occlusion, G=roughness, B=metallic) PNG when any of those maps exist.
    pub fn bake_orm_png(&self, size: u32) -> Option<Vec<u8>> {
        if self.ao_map.is_none() && self.roughness_map.is_none() && self.metallic_map.is_none() {
            return None;
        }
        let (mut max_w, mut max_h) = (0u32, 0u32);
        for tex in [
            self.roughness_map.as_ref(),
            self.metallic_map.as_ref(),
            self.ao_map.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if let ProceduralTexture::Image { width, height, .. } = tex {
                if *width > 0 && *height > 0 {
                    max_w = max_w.max(*width);
                    max_h = max_h.max(*height);
                }
            }
        }
        let (w, h) = if max_w > 0 && max_h > 0 {
            (max_w.min(4096), max_h.min(4096))
        } else {
            (size, size)
        };
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            // glTF row 0 is v = 1 in Meteor's bottom-left UV convention (image sampling uses -v).
            let v = 1.0 - (y as f32 + 0.5) / h as f32;
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let ao = self.sample_ao(u, v);
                let rough = self.sample_roughness(u, v);
                let metal = self.sample_metallic(u, v);
                rgba.push((ao.clamp(0.0, 1.0) * 255.0).round() as u8);
                rgba.push((rough.clamp(0.0, 1.0) * 255.0).round() as u8);
                rgba.push((metal.clamp(0.0, 1.0) * 255.0).round() as u8);
                rgba.push(255);
            }
        }
        Some(encode_rgba_png(w, h, &rgba))
    }

    /// Bakes sRGB-encoded emissive PNG for glTF export.
    pub fn bake_emissive_png(&self, size: u32) -> Option<Vec<u8>> {
        let tex = self.emissive_map.as_ref()?;
        let (w, h) = match tex {
            ProceduralTexture::Image { width, height, .. } if *width > 0 && *height > 0 => {
                (*width, *height)
            }
            _ => (size, size),
        };
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let v = 1.0 - (y as f32 + 0.5) / h as f32;
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let em = self.sample_emissive(u, v);
                rgba.push((linear_to_srgb(em[0]) * 255.0).round() as u8);
                rgba.push((linear_to_srgb(em[1]) * 255.0).round() as u8);
                rgba.push((linear_to_srgb(em[2]) * 255.0).round() as u8);
                rgba.push(255);
            }
        }
        Some(encode_rgba_png(w, h, &rgba))
    }
}

#[path = "procedural.rs"]
mod procedural;
pub use procedural::*;
