use super::*;
use image::{Rgba, RgbaImage};
use math::Vec2;

/// Assign each polygon to the most front-facing visible photograph. Project
/// that photograph into an atlas tile, blending overlapping visible samples.
pub fn bake(
    model: &mut Model,
    views: &[View],
    size: usize,
    estimate: bool,
    check: &impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let views: Vec<_> = views.iter().filter(|v| !v.holdout).collect();
    if views.is_empty() || !(64..=4096).contains(&size) {
        return Err("Invalid views or texture size".into());
    }
    let cols = ((views.len() + 1) as f32).sqrt().ceil() as usize;
    let tile = size / cols;
    let n = views[0].img.width() as usize;
    let mesh = &mut model.mesh;
    let mut depths = vec![];
    let mut rank = vec![(-1., None); mesh.faces.len()];
    for (k, v) in views.iter().enumerate() {
        check()?;
        let hits = raster(mesh, v.camera, n);
        for (i, hit) in hits.iter().enumerate() {
            if let Some(id) = hit.face {
                if v.field[i] > 0. {
                    continue;
                }
                let weight = hit.normal.dot(v.camera.eye);
                if weight > 0.01 && rank[id as usize].0 < weight {
                    rank[id as usize] = (weight, Some(k))
                }
            }
        }
        depths.push(hits.into_iter().map(|h| h.depth).collect::<Vec<_>>());
    }
    let mut atlas = RgbaImage::from_pixel(size as u32, size as u32, Rgba([154, 154, 154, 255]));
    let mut tile_pixels = vec![None; tile * tile];
    for (k, v) in views.iter().enumerate() {
        let ox = k % cols * tile;
        let oy = k / cols * tile;
        let hits = raster(mesh, v.camera, n);
        tile_pixels.fill(None);
        for y in 0..tile {
            if y % 32 == 0 {
                check()?
            }
            for x in 0..tile {
                let px = (x as f32 + 0.5) * n as f32 / tile as f32;
                let py = (y as f32 + 0.5) * n as f32 / tile as f32;
                let u = px as usize;
                let w = py as usize;
                let i = w * n + u;
                let pixel = &mut tile_pixels[y * tile + x];
                *pixel = foreground_sample(v, px, py);
                if hits[i].face.is_none() || pixel.is_none() {
                    continue;
                }
                let p = v
                    .camera
                    .point(u as f32 + 0.5, w as f32 + 0.5, hits[i].depth);
                let normal = hits[i].normal;
                let mut sum = [0.; 3];
                let mut total = 0.;
                for (j, src) in views.iter().enumerate() {
                    let q = src.camera.project(p);
                    let Some(idx) = src.index(q) else { continue };
                    if (depths[j][idx] - q.z).abs() > 2. / src.camera.scale {
                        continue;
                    }
                    let Some(color) = foreground_sample(src, q.x, q.y) else {
                        continue;
                    };
                    let edge_confidence = (-src.field[idx] / 3.).clamp(0., 1.);
                    let weight = normal.dot(src.camera.eye).max(0.).powi(4) * edge_confidence;
                    total += weight;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += to_linear(color[c]) * weight
                    }
                }
                if total > 0. {
                    *pixel = Some(sum.map(|channel| from_linear(channel / total)));
                }
            }
        }
        pad_tile(&mut tile_pixels, tile);
        for (i, color) in tile_pixels.iter().enumerate() {
            if let Some([r, g, b]) = *color {
                atlas.put_pixel(
                    (ox + i % tile) as u32,
                    (oy + i / tile) as u32,
                    Rgba([r, g, b, 255]),
                );
            }
        }
    }
    model.missing = 0;
    for (i, (_, best)) in rank.into_iter().enumerate() {
        let Some(face) = mesh.faces[i].as_mut() else {
            continue;
        };
        face.material_index = 0;
        let loops = face.loops.clone();
        if best.is_none() {
            model.missing += 1
        }
        // Estimate color only when requested. Prefer a reflected sample
        // supported by the measured surface over an occluded projection.
        let best = best.map(|k| (k, false)).or_else(|| {
            if !estimate {
                return None;
            }
            let normal = mesh.faces[i].as_ref()?.normal;
            let center = loops.iter().fold(Vec3::ZERO, |p, &l| {
                p + mesh.vert(mesh.loop_data(l).unwrap().vert).unwrap().pos
            }) / loops.len() as f32;
            let mirrored = reflect_x(center);
            let reflected_normal = reflect_x(normal);
            let mirror_view = views
                .iter()
                .enumerate()
                .filter_map(|(k, v)| {
                    let p = v.camera.project(mirrored);
                    let pixel = v.index(p)?;
                    let weight = reflected_normal.dot(v.camera.eye);
                    (weight > 0.25
                        && v.field[pixel] < -1.
                        && (depths[k][pixel] - p.z).abs() < 0.018)
                        .then_some((k, weight))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((k, _)) = mirror_view {
                return Some((k, true));
            }
            views
                .iter()
                .enumerate()
                .filter_map(|(k, v)| {
                    let pos = v.camera.project(center);
                    (v.sample(pos) < 0.).then_some((k, normal.dot(v.camera.eye)))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(k, _)| (k, false))
        });
        for l in loops {
            let pos = mesh.vert(mesh.loop_data(l).unwrap().vert).unwrap().pos;
            let uv = if let Some((k, mirrored)) = best {
                let q = views[k]
                    .camera
                    .project(if mirrored { reflect_x(pos) } else { pos });
                let coord = |t: f32, o: usize| {
                    (o as f32 * tile as f32
                        + (t / n as f32 * tile as f32).clamp(0.5, tile as f32 - 0.5))
                        / size as f32
                };
                Vec2::new(coord(q.x, k % cols), 1. - coord(q.y, k / cols))
            } else {
                Vec2::new(0.999, 0.001)
            };
            {
                let lp = mesh.loops[l.0 as usize].as_mut().unwrap();
                lp.uv = uv;
                lp.has_uv = true;
            }
        }
    }
    model.atlas = Some(atlas.into());
    Ok(())
}

fn reflect_x(p: Vec3) -> Vec3 {
    Vec3::new(-p.x, p.y, p.z)
}

fn foreground_sample(view: &View, x: f32, y: f32) -> Option<[u8; 3]> {
    let x = x - 0.5;
    let y = y - 0.5;
    let tx = x - x.floor();
    let ty = y - y.floor();
    let mut sum = [0.; 3];
    let mut total = 0.;
    for (dy, wy) in [(0., 1. - ty), (1., ty)] {
        for (dx, wx) in [(0., 1. - tx), (1., tx)] {
            let Some(index) = view.index(Vec3::new(x.floor() + dx, y.floor() + dy, 0.)) else {
                continue;
            };
            if view.field[index] >= 0. {
                continue;
            }
            let weight = wx * wy;
            total += weight;
            for (channel, s) in sum.iter_mut().enumerate() {
                *s += view.img.as_raw()[4 * index + channel] as f32 * weight;
            }
        }
    }
    (total > 0.001).then(|| sum.map(|value| (value / total).round() as u8))
}

fn to_linear(c: u8) -> f32 {
    // Square-root transfer is a close approximation for averaging sRGB.
    (c as f32 / 255.).powi(2)
}
fn from_linear(c: f32) -> u8 {
    (c.sqrt() * 255.).round() as u8
}

fn pad_tile(pixels: &mut [Option<[u8; 3]>], n: usize) {
    let mut shell = Vec::new();
    let neighbors = |i: usize| {
        [
            (i % n > 0).then(|| i - 1),
            (i % n + 1 < n).then(|| i + 1),
            i.checked_sub(n),
            (i + n < n * n).then(|| i + n),
        ]
    };
    for i in 0..pixels.len() {
        if pixels[i].is_none()
            && neighbors(i)
                .into_iter()
                .flatten()
                .any(|j| pixels[j].is_some())
        {
            shell.push(i);
        }
    }
    for _ in 0..6 {
        let mut filled = Vec::with_capacity(shell.len());
        for i in shell.drain(..) {
            if let Some(color) = neighbors(i).into_iter().flatten().find_map(|j| pixels[j]) {
                filled.push((i, color));
            }
        }
        for (i, color) in filled {
            pixels[i] = Some(color);
            shell.extend(
                neighbors(i)
                    .into_iter()
                    .flatten()
                    .filter(|&j| pixels[j].is_none()),
            );
        }
        shell.sort_unstable();
        shell.dedup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn padding_extends_color_without_overwriting_observations() {
        let n = 20;
        let mut tile = vec![None; n * n];
        tile[5 * n + 5] = Some([240, 10, 50]);
        tile[5 * n + 6] = Some([10, 180, 40]);
        pad_tile(&mut tile, n);
        assert_eq!(tile[5 * n + 5], Some([240, 10, 50]));
        assert_eq!(tile[5 * n + 12], Some([10, 180, 40]));
        assert_eq!(tile[5 * n + 13], None);
    }
}
