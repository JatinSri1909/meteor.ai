use assets::hdr::Studio;
pub(super) fn finish(studio: &Studio, color: &mut [u8], depth: &[f32], w: usize, h: usize) {
    if studio.ao > 0. {
        let rows = h.div_ceil(
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(4),
        );
        std::thread::scope(|scope| {
            for (i, block) in color.chunks_mut(rows * w * 4).enumerate() {
                scope.spawn(move || {
                    for (dy, row) in block.chunks_mut(w * 4).enumerate() {
                        let y = i * rows + dy;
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
                            for channel in &mut row[x * 4..x * 4 + 3] {
                                *channel =
                                    (*channel as f32 * (1. - studio.ao * occlusion / 32.)) as u8;
                            }
                        }
                    }
                });
            }
        });
    }
    if studio.bloom > 0. {
        let mut bright = image::RgbImage::new(w as u32, h as u32);
        parallel_pixels(bright.as_mut(), 3, |i, p| {
            let c = &color[i * 4..i * 4 + 3];
            let k = ((c[0] as f32 + c[1] as f32 + c[2] as f32 - 607.) / 150.).clamp(0., 1.);
            for j in 0..3 {
                p[j] = (k * c[j] as f32) as u8;
            }
        });
        let blurred = image::imageops::blur(&bright, (h as f32 / 95.).max(1.));
        parallel_pixels(color, 4, |i, c| {
            let p = &blurred.as_raw()[i * 3..i * 3 + 3];
            for j in 0..3 {
                c[j] = (c[j] as f32 + studio.bloom * p[j] as f32).min(255.0) as u8;
            }
        });
    }
    let step = studio.pixel_size.clamp(1, 64);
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

fn parallel_pixels(data: &mut [u8], stride: usize, f: impl Fn(usize, &mut [u8]) + Sync) {
    let count = data.len() / stride;
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    if count < 262144 || workers == 1 {
        for (i, pixel) in data.chunks_exact_mut(stride).enumerate() {
            f(i, pixel)
        }
        return;
    }
    let size = count.div_ceil(workers);
    std::thread::scope(|scope| {
        for (chunk, block) in data.chunks_mut(size * stride).enumerate() {
            let f = &f;
            scope.spawn(move || {
                for (i, pixel) in block.chunks_exact_mut(stride).enumerate() {
                    f(chunk * size + i, pixel)
                }
            });
        }
    });
}
