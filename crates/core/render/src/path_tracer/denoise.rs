use math::Vec3;

#[derive(Clone, Copy, Default)]
pub(super) struct Guide {
    pub albedo: Vec3,
    pub normal: Vec3,
    pub depth: f32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Pixel {
    pub color: Vec3,
    pub guide: Guide,
    pub variance: f32,
    pub luma_sq_mean: f32,
}

pub(super) fn luminance(value: Vec3) -> f32 {
    value.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

pub(super) fn filter(pixels: &[Pixel], w: usize, h: usize, workers: usize) -> Vec<Vec3> {
    let mut input: Vec<_> = pixels.iter().map(|p| p.color).collect();
    let mut output = vec![Vec3::ZERO; pixels.len()];
    for step in [1isize, 2, 4] {
        std::thread::scope(|scope| {
            let rows = h.div_ceil(workers);
            for (block, out) in output.chunks_mut(rows * w).enumerate() {
                let input = &input;
                scope.spawn(move || {
                    for (offset, value) in out.iter_mut().enumerate() {
                        let i = block * rows * w + offset;
                        let x = (i % w) as isize;
                        let y = (i / w) as isize;
                        let center = pixels[i];
                        let c = input[i];
                        let mut sum = c * 4.0;
                        let mut total = 4.0;
                        for dy in -1isize..=1 {
                            for dx in -1isize..=1 {
                                if dx == 0 && dy == 0 {
                                    continue;
                                }
                                let nx = x + dx * step;
                                let ny = y + dy * step;
                                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                                    continue;
                                }
                                let j = ny as usize * w + nx as usize;
                                let neighbor = pixels[j];
                                let a = center.guide;
                                let b = neighbor.guide;
                                if (a.depth == 0.0) != (b.depth == 0.0) {
                                    continue;
                                }
                                let normal = if a.depth == 0.0 {
                                    1.0
                                } else {
                                    a.normal.dot(b.normal).clamp(0.0, 1.0).powi(24)
                                };
                                let depth = (a.depth - b.depth).abs()
                                    / (0.001 + 0.025 * a.depth * step as f32);
                                let albedo = (a.albedo - b.albedo).length() * 12.0;
                                let lc = luminance(c);
                                let ln = luminance(input[j]);
                                let sigma = (center.variance + neighbor.variance).sqrt();
                                let color =
                                    (lc - ln).abs() / (0.02 + 0.12 * lc.max(ln) + 3.0 * sigma);
                                let kernel = if dx == 0 || dy == 0 { 2.0 } else { 1.0 };
                                let weight = kernel * normal * (-(depth + albedo + color)).exp();
                                sum += input[j] * weight;
                                total += weight;
                            }
                        }
                        *value = sum / total;
                    }
                });
            }
        });
        std::mem::swap(&mut input, &mut output);
    }
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduces_noise_without_blending_across_a_silhouette() {
        let w = 24;
        let h = 12;
        let pixels: Vec<_> = (0..w * h)
            .map(|i| {
                if i % w >= w / 2 {
                    return Pixel::default();
                }
                let color = if i % 2 == 0 { 0.8 } else { 1.2 };
                Pixel {
                    color: Vec3::new(color, color, color),
                    guide: Guide {
                        albedo: Vec3::X,
                        normal: Vec3::Z,
                        depth: 2.0,
                    },
                    variance: 0.1,
                    luma_sq_mean: 0.0,
                }
            })
            .collect();
        let filtered = filter(&pixels, w, h, 3);
        for (i, color) in filtered.into_iter().enumerate() {
            if i % w >= w / 2 {
                assert_eq!(color, Vec3::ZERO);
            } else {
                assert!((color.x - 1.0).abs() < 0.1);
            }
        }
    }
}
