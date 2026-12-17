use super::*;
pub(super) fn hash2u(ix: i32, iy: i32, seed: u32) -> u32 {
    let mut h = (ix as u32).wrapping_mul(374_761_393)
        ^ (iy as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

#[inline]
pub(super) fn hash2f(ix: i32, iy: i32, seed: u32) -> f32 {
    (hash2u(ix, iy, seed) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

pub(super) fn value_noise_2d(x: f32, y: f32, seed: u32) -> f32 {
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

pub(super) fn sample_procedural_rgba(
    tex: &ProceduralTexture,
    base_rgb: [f32; 3],
    base_a: f32,
    u: f32,
    v: f32,
) -> [f32; 4] {
    match tex {
        ProceduralTexture::Image {
            width,
            height,
            rgba,
        } => {
            if *width == 0 || *height == 0 || rgba.len() / 4 / (*width as usize) != *height as usize
            {
                return [base_rgb[0], base_rgb[1], base_rgb[2], base_a];
            }
            // UVs address texel centres. Wrap neighbours as well as the
            // central sample, including across the seam of a tiled image.
            let axis = |t: f32, size: u32| {
                let p = t.rem_euclid(1.0) * size as f32 - 0.5;
                let lo = (p.floor() as i64).rem_euclid(size as i64) as usize;
                (lo, (lo + 1) % size as usize, p - p.floor())
            };
            let (x0, x1, fx) = axis(u, *width);
            let (y0, y1, fy) = axis(-v, *height);
            let mut result = std::array::from_fn(|ch| {
                let row = |y: usize| {
                    let at = |x: usize| rgba[4 * (y * *width as usize + x) + ch] as f32;
                    at(x0) * (1.0 - fx) + at(x1) * fx
                };
                (row(y0) * (1.0 - fy) + row(y1) * fy) / 255.0
            });
            result[3] *= base_a;
            result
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

pub(super) fn sample_height(tex: &ProceduralTexture, u: f32, v: f32) -> f32 {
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

#[cfg(test)]
mod image_sampling {
    use super::*;
    #[test]
    fn filters_centred_texels_with_repeat_and_alpha() {
        let tex = ProceduralTexture::Image {
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 0, 255, 255, 255, 0,
            ]
            .into(),
        };
        let sample = |u, v| sample_procedural_rgba(&tex, [1.; 3], 0.5, u, v);
        assert_eq!(sample(0.25, 0.75), [1., 0., 0., 0.5]);
        assert_eq!(sample(-0.25, 0.75), [0., 1., 0., 0.5]);
        assert_eq!(sample(0.5, 0.5), [0.5, 0.5, 0.5, 0.25]);
        assert_eq!(sample(0., 1.), sample(0.5, 0.5));
    }
}
