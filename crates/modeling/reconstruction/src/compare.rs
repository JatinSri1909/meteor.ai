use super::*;
use image::{Rgba, RgbaImage};
use render::diagnostic::Hit;

#[derive(Clone, Serialize)]
pub struct Score {
    pub view: String,
    pub iou: f32,
    pub contour_px: f32,
    pub holdout: bool,
}
impl Score {
    pub fn loss(&self, n: usize) -> f32 {
        1. - self.iou + self.contour_px / n as f32
    }
}
pub fn measure(v: &View, hits: &[Hit]) -> Score {
    let n = v.img.width() as usize;
    let mut both = 0;
    let mut either = 0;
    let mut contour = 0.;
    let mut edges = 0;
    for (i, h) in hits.iter().enumerate() {
        let a = h.face.is_some();
        let b = v.field[i] < 0.;
        both += (a && b) as usize;
        either += (a || b) as usize;
        if a && (i < n
            || i >= n * n - n
            || i % n == 0
            || i % n == n - 1
            || [i - 1, i + 1, i + n, i - n]
                .iter()
                .any(|&j| hits[j].face.is_none()))
        {
            contour += (v.field[i] + 0.5).abs();
            edges += 1;
        }
    }
    Score {
        view: v.name.clone(),
        iou: both as f32 / either.max(1) as f32,
        contour_px: contour / edges.max(1) as f32,
        holdout: v.holdout,
    }
}
pub fn diagnostic(model: &Model, v: &View, pass: &str) -> Result<(RgbaImage, Option<f32>), String> {
    if !matches!(
        pass,
        "error"
            | "overlay"
            | "silhouette"
            | "uv"
            | "depth"
            | "normal"
            | "object_id"
            | "albedo"
            | "color"
            | "color_error"
    ) {
        return Err("Unknown diagnostic pass".into());
    }
    let n = v.img.width() as usize;
    let hits = raster(&model.mesh, v.camera, n);
    let mut img = RgbaImage::new(n as u32, n as u32);
    let mut error = 0.;
    let mut samples = 0;
    for (i, out) in img.pixels_mut().enumerate() {
        let h = hits[i];
        let src = &v.img.as_raw()[i * 4..i * 4 + 4];
        let fg = v.field[i] < 0.;
        if h.face.is_none() {
            if fg {
                *out = match pass {
                    "error" | "color_error" => Rgba([36, 181, 255, 255]),
                    "overlay" => Rgba([src[0], src[1], src[2], 140]),
                    _ => Rgba([0; 4]),
                }
            }
            continue;
        }
        let norm = h.normal;
        let unit = |t: f32| (t.clamp(0., 1.) * 255.) as u8;
        let color = if let Some(a) = &model.atlas {
            let x = (h.uv.x * a.width as f32) as usize;
            let y = ((1. - h.uv.y) * a.height as f32) as usize;
            let pos =
                4 * (y.min(a.height as usize - 1) * a.width as usize + x.min(a.width as usize - 1));
            if fg {
                for c in 0..3 {
                    error += src[c].abs_diff(a.rgba[pos + c]) as f32
                }
                samples += 3
            }
            [a.rgba[pos], a.rgba[pos + 1], a.rgba[pos + 2]]
        } else {
            [190; 3]
        };
        let shade = 0.4 + 0.6 * norm.dot(v.camera.eye).abs();
        let rgb = match pass {
            "color_error" if !fg => [255, 87, 56],
            "color_error" if model.atlas.is_some() => {
                let error = (0..3)
                    .map(|i| color[i].abs_diff(src[i]) as f32)
                    .sum::<f32>()
                    / (3. * 255.);
                [
                    unit(error * 3.),
                    unit(error * 0.8),
                    unit((1. - error * 3.) * 0.22),
                ]
            }
            "color_error" => [54, 68, 78],
            "error" => {
                if !fg {
                    [255, 87, 56]
                } else {
                    [54, 68, 78]
                }
            }
            "overlay" => std::array::from_fn(|c| ((color[c] as u16 + src[c] as u16) / 2) as u8),
            "silhouette" => [255; 3],
            "uv" => [unit(h.uv.x), unit(h.uv.y), 0],
            "depth" => [unit(h.depth * 0.5 + 0.5); 3],
            "normal" => norm.to_array().map(|x| unit((x + 1.) * 0.5)),
            "object_id" => [1, 0, 0],
            "albedo" => color,
            "color" => color.map(|c| (c as f32 * shade) as u8),
            _ => return Err("Unknown diagnostic pass".into()),
        };
        *out = Rgba([rgb[0], rgb[1], rgb[2], 255]);
    }
    Ok((img, (samples > 0).then(|| error / (samples as f32 * 255.))))
}
