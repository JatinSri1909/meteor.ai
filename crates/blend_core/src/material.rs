use crate::renderer::encode_rgba_png;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProceduralTexture {
    Image { width:u32, height:u32, rgba:std::sync::Arc<[u8]> },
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
        }
    }
}

impl Material {
    pub fn sample_color(&self, u: f32, v: f32) -> [f32; 3] {
        let c0 = [self.base_color[0], self.base_color[1], self.base_color[2]];
        let Some(tex) = &self.texture else {
            return c0;
        };
        match tex {
            ProceduralTexture::Image {width,height,rgba} => {
                if *width==0 || *height==0 || rgba.len()/4 / *width as usize != *height as usize {return c0;}
                let x=((u.rem_euclid(1.) * *width as f32) as u32).min(width-1);
                let y=height-1-((v.rem_euclid(1.) * *height as f32) as u32).min(height-1);
                let i=4*(y as usize * *width as usize+x as usize);
                std::array::from_fn(|j|rgba[i+j] as f32/255.)
            }
            ProceduralTexture::Wood {
                secondary_color,
                ring_scale,
                grain_scale,
            } => {
                // Organic multi-frequency wood grain & growth rings
                let warp = (v * *grain_scale * 2.1).sin() * 0.18
                    + (v * *grain_scale * 5.3 + u * 2.0).sin() * 0.06;
                let ring = ((u * *ring_scale + warp) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                let fine_fiber = ((u * *ring_scale * 4.7 + v * 1.5).sin() * 0.5 + 0.5) * 0.25;
                let t = (ring * 0.75 + fine_fiber).clamp(0.0, 1.0);
                [
                    c0[0] + (secondary_color[0] - c0[0]) * t,
                    c0[1] + (secondary_color[1] - c0[1]) * t,
                    c0[2] + (secondary_color[2] - c0[2]) * t,
                ]
            }
            ProceduralTexture::Checker {
                secondary_color,
                scale,
            } => {
                let ix = (u * *scale).floor() as i32;
                let iy = (v * *scale).floor() as i32;
                if (ix + iy).rem_euclid(2) == 0 {
                    c0
                } else {
                    *secondary_color
                }
            }
        }
    }

    pub fn bake_texture_png(&self, size: u32) -> Option<Vec<u8>> {
        if let ProceduralTexture::Image {width,height,rgba}=self.texture.as_ref()? {
            if (*width as usize).checked_mul(*height as usize)?.checked_mul(4)? != rgba.len(){return None;}
            return Some(encode_rgba_png(*width,*height,rgba))
        }
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            let v = y as f32 / size as f32;
            for x in 0..size {
                let u = x as f32 / size as f32;
                let c = self.sample_color(u, v);
                rgba.push((c[0].clamp(0.0, 1.0) * 255.0) as u8);
                rgba.push((c[1].clamp(0.0, 1.0) * 255.0) as u8);
                rgba.push((c[2].clamp(0.0, 1.0) * 255.0) as u8);
                rgba.push(255);
            }
        }
        Some(encode_rgba_png(size, size, &rgba))
    }
}
