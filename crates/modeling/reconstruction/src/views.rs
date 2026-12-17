use super::*;
use image::{Rgba, RgbaImage};
use math::Vec2;
use render::diagnostic::Projection;

#[derive(Clone, Serialize, Deserialize)]
pub struct Input {
    pub view: String,
    #[serde(default)]
    pub angle: f32,
    #[serde(default)]
    pub elevation: f32,
    #[serde(default)]
    pub crop: Option<[u32; 4]>,
    #[serde(default)]
    pub offset: [f32; 2],
    #[serde(default)]
    pub zoom: Option<f32>,
    #[serde(default)]
    pub threshold: Option<u8>,
    #[serde(default)]
    pub holdout: bool,
    /// Normalized mask edits. A negative radius erases foreground.
    #[serde(default)]
    pub strokes: Vec<[f32; 3]>,
    /// World xyz at unit height and corresponding original image xy in pixels.
    #[serde(default)]
    pub landmarks: Vec<[f32; 5]>,
    /// Matching names identify the same surface feature across views.
    #[serde(default)]
    pub features: std::collections::BTreeMap<String, [f32; 2]>,
    pub image: RgbaImageData,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct RgbaImageData {
    pub width: u32,
    pub height: u32,
    pub rgba: std::sync::Arc<Vec<u8>>,
}
impl From<RgbaImage> for RgbaImageData {
    fn from(im: RgbaImage) -> Self {
        Self {
            width: im.width(),
            height: im.height(),
            rgba: im.into_raw().into(),
        }
    }
}
impl Input {
    fn prepare(&self, n: usize) -> Result<(View, f32), String> {
        let im = &self.image;
        let [x, y, w, h] = self.crop.unwrap_or([0, 0, im.width, im.height]);
        if w < 2
            || h < 2
            || x.saturating_add(w) > im.width
            || y.saturating_add(h) > im.height
            || im.rgba.len() != im.width as usize * im.height as usize * 4
        {
            return Err("Invalid image crop".into());
        }
        let pixel = |i: u32, j: u32| {
            let start = 4 * (((y + j) * im.width + x + i) as usize);
            <&[u8; 4]>::try_from(&im.rgba[start..start + 4]).unwrap()
        };
        let bg = pixel(0, 0);
        let alpha = (0..h).any(|j| (0..w).any(|i| pixel(i, j)[3] < 128));
        let keep = |p: &[u8; 4]| {
            if alpha {
                p[3] >= 128
            } else {
                (0..3).any(|k| p[k].abs_diff(bg[k]) > self.threshold.unwrap_or(32))
            }
        };
        let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
        for j in 0..h {
            for i in 0..w {
                if keep(pixel(i, j)) {
                    l = l.min(i);
                    t = t.min(j);
                    r = r.max(i + 1);
                    b = b.max(j + 1);
                }
            }
        }
        if r <= l + 1 || b <= t + 1 {
            return Err(format!("No usable foreground in {}", self.view));
        }
        let (a, e) = match self.view.as_str() {
            "front" => (0., 0.),
            "back" => (180., 0.),
            "left" => (-90., 0.),
            "right" => (90., 0.),
            "top" => (0., 90.),
            "bottom" => (0., -90.),
            "custom" | "auto" => (self.angle, self.elevation),
            _ => return Err("Unknown view".into()),
        };
        let zoom = self.zoom.unwrap_or(1.);
        if !(0.1..=5.).contains(&zoom)
            || self.offset.iter().any(|x| x.abs() > 0.45)
            || !e.is_finite()
            || !a.is_finite()
        {
            return Err("Invalid view alignment".into());
        }
        let mut img = RgbaImage::new(n as u32, n as u32);
        let width = (r - l) as f32;
        let height = (b - t) as f32;
        let scale = n as f32 * 0.85 / width.max(height);
        for (i, j, out) in img.enumerate_pixels_mut() {
            let u = (i as f32 + 0.5 - n as f32 * 0.5) / scale + (l + r) as f32 * 0.5;
            let v = (j as f32 + 0.5 - n as f32 * 0.5) / scale + (t + b) as f32 * 0.5;
            if u >= 0. && v >= 0. && u < w as f32 && v < h as f32 {
                let p = pixel(u as u32, v as u32);
                if keep(p) {
                    *out = Rgba([p[0], p[1], p[2], 255]);
                }
            }
        }
        if !alpha {
            // A pale detail surrounded by foreground is often a highlight,
            // not a hole. Leave larger openings and explicit alpha untouched.
            let mut visited = vec![false; n * n];
            for start in 0..n * n {
                if visited[start] || img.as_raw()[start * 4 + 3] != 0 {
                    continue;
                }
                let mut region = vec![start];
                visited[start] = true;
                let mut cursor = 0;
                let mut exterior = false;
                while cursor < region.len() {
                    let i = region[cursor];
                    cursor += 1;
                    if i < n || i >= n * n - n || i % n == 0 || i % n == n - 1 {
                        exterior = true;
                        continue;
                    }
                    for k in [i - 1, i + 1, i - n, i + n] {
                        if !visited[k] && img.as_raw()[k * 4 + 3] == 0 {
                            visited[k] = true;
                            region.push(k);
                        }
                    }
                }
                if exterior || region.len() > n * n / 300 {
                    continue;
                }
                for i in region {
                    let u = ((i % n) as f32 + 0.5 - n as f32 * 0.5) / scale + (l + r) as f32 * 0.5;
                    let v = ((i / n) as f32 + 0.5 - n as f32 * 0.5) / scale + (t + b) as f32 * 0.5;
                    let p = pixel((u as u32).min(w - 1), (v as u32).min(h - 1));
                    img.put_pixel(
                        (i % n) as u32,
                        (i / n) as u32,
                        Rgba([p[0], p[1], p[2], 255]),
                    );
                }
            }
        }
        if self.strokes.len() > 4096 {
            return Err("Too many brush samples. Use a PNG with alpha".into());
        }
        for &[cx, cy, radius] in &self.strokes {
            if !(0.0..=1.).contains(&cx)
                || !(0.0..=1.).contains(&cy)
                || !(0.0..=0.08).contains(&radius.abs())
            {
                return Err("Invalid mask brush coordinates".into());
            }
            let cx = cx * n as f32;
            let cy = cy * n as f32;
            let rad = (radius.abs() * n as f32).max(0.75);
            for j in ((cy - rad) as u32).max(1)..((cy + rad).ceil() as u32).min(n as u32 - 1) {
                for i in ((cx - rad) as u32).max(1)..((cx + rad).ceil() as u32).min(n as u32 - 1) {
                    if (i as f32 + 0.5 - cx).hypot(j as f32 + 0.5 - cy) > rad {
                        continue;
                    }
                    let u = (i as f32 + 0.5 - n as f32 * 0.5) / scale + (l + r) as f32 * 0.5;
                    let v = (j as f32 + 0.5 - n as f32 * 0.5) / scale + (t + b) as f32 * 0.5;
                    let p = pixel((u as u32).min(w - 1), (v as u32).min(h - 1));
                    img.put_pixel(
                        i,
                        j,
                        if radius > 0. {
                            Rgba([p[0], p[1], p[2], 255])
                        } else {
                            Rgba([0; 4])
                        },
                    );
                }
            }
        }
        let field = distance(&img)?;
        let center = Vec2::new(
            n as f32 * (0.5 + self.offset[0]),
            n as f32 * (0.5 + self.offset[1]),
        );
        let initial = projection(a, e, scale * height * zoom, center);
        if self.landmarks.len() > 128 {
            return Err("Use at most 128 calibration landmarks".into());
        }
        let landmarks = self
            .landmarks
            .iter()
            .map(|&[px, py, pz, u, v]| {
                if !(x as f32..(x + w) as f32).contains(&u)
                    || !(y as f32..(y + h) as f32).contains(&v)
                {
                    return Err("Landmark outside crop");
                }
                Ok((
                    Vec3::new(px, py, pz),
                    Vec2::new(
                        (u - x as f32 - (l + r) as f32 * 0.5) * scale + n as f32 * 0.5,
                        (v - y as f32 - (t + b) as f32 * 0.5) * scale + n as f32 * 0.5,
                    ),
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let (camera, residual) = match (self.view.as_str(), landmarks.is_empty()) {
            ("auto", _) => {
                let (camera, error) = calibrate(&landmarks, n)?;
                (camera, Some(error))
            }
            (_, true) => (initial, None),
            (_, false) => {
                let offset = Vec2::new(self.offset[0] * n as f32, self.offset[1] * n as f32);
                let (camera, error) = fit_projection(initial, &landmarks, n, zoom, offset)
                    .ok_or("Inconsistent landmark scale or direction")?;
                (camera, Some(error))
            }
        };
        if self.features.len() > 64 {
            return Err("Use at most 64 surface features per view".into());
        }
        let features = self
            .features
            .iter()
            .map(|(name, &[u, v])| {
                if !(x as f32..(x + w) as f32).contains(&u)
                    || !(y as f32..(y + h) as f32).contains(&v)
                {
                    return Err(format!("Surface feature {name} is outside the crop"));
                }
                Ok((
                    name.clone(),
                    Vec2::new(
                        (u - x as f32 - (l + r) as f32 * 0.5) * scale + n as f32 * 0.5,
                        (v - y as f32 - (t + b) as f32 * 0.5) * scale + n as f32 * 0.5,
                    ),
                ))
            })
            .collect::<Result<_, _>>()?;
        Ok((
            View {
                name: self.view.clone(),
                camera,
                img,
                field,
                holdout: self.holdout,
                bounds: [x + l, y + t, r - l, b - t],
                landmark_rmse_px: residual,
                features,
            },
            width / height,
        ))
    }
}
fn projection(azimuth: f32, elevation: f32, scale: f32, center: Vec2) -> Projection {
    let (sa, ca) = azimuth.to_radians().sin_cos();
    let (se, ce) = elevation.to_radians().sin_cos();
    let eye = Vec3::new(sa * ce, -ca * ce, se);
    let right = Vec3::new(ca, sa, 0.);
    Projection {
        eye,
        right,
        down: right.cross(eye),
        scale,
        center,
    }
}

fn fit_projection(
    mut camera: Projection,
    landmarks: &[(Vec3, Vec2)],
    n: usize,
    zoom: f32,
    offset: Vec2,
) -> Option<(Projection, f32)> {
    let count = landmarks.len() as f32;
    let (mut world, mut image) = (Vec3::ZERO, Vec2::new(0., 0.));
    for &(point, pixel) in landmarks {
        world += point / count;
        image = image + pixel * (1. / count);
    }
    let (mut variance, mut covariance) = (0., 0.);
    for &(point, pixel) in landmarks {
        let p = point - world;
        let q = pixel - image;
        let x = p.dot(camera.right);
        let y = p.dot(camera.down);
        variance += x * x + y * y;
        covariance += x * q.x + y * q.y;
    }
    if landmarks.len() > 1 {
        if variance < 1e-8 {
            return None;
        }
        camera.scale = covariance / variance * zoom;
        if !(0.01..=10.).contains(&(camera.scale / n as f32)) {
            return None;
        }
    }
    camera.center =
        image - Vec2::new(world.dot(camera.right), world.dot(camera.down)) * camera.scale + offset;
    let error = landmarks
        .iter()
        .map(|&(point, pixel)| {
            let p = camera.project(point);
            (p.x - pixel.x).powi(2) + (p.y - pixel.y).powi(2)
        })
        .sum::<f32>();
    error
        .is_finite()
        .then_some((camera, (error / count).sqrt()))
}

fn calibrate(landmarks: &[(Vec3, Vec2)], n: usize) -> Result<(Projection, f32), String> {
    let Some(&(origin, _)) = landmarks.first() else {
        return Err("Auto angle needs four noncoplanar world landmarks".into());
    };
    let mut offsets = landmarks.iter().map(|&(p, _)| p - origin);
    let a = offsets
        .clone()
        .max_by(|a, b| a.dot(*a).total_cmp(&b.dot(*b)))
        .unwrap_or(Vec3::ZERO);
    let b = offsets
        .clone()
        .map(|b| a.cross(b))
        .max_by(|a, b| a.dot(*a).total_cmp(&b.dot(*b)))
        .unwrap_or(Vec3::ZERO);
    if !offsets.any(|p| p.dot(b).abs() > 1e-6) {
        return Err("Auto angle needs four noncoplanar world landmarks".into());
    }
    let mut best = None;
    let test = |az, el, best: &mut Option<(f32, f32, Projection, f32)>| {
        let init = projection(az, el, n as f32, Vec2::new(0., 0.));
        if let Some((cam, error)) = fit_projection(init, landmarks, n, 1., Vec2::new(0., 0.)) {
            if best.as_ref().is_none_or(|entry| error < entry.3) {
                *best = Some((az, el, cam, error))
            }
        }
    };
    for az in (0..360).step_by(15) {
        for el in (-90..=90).step_by(15) {
            test(az as f32, el as f32, &mut best);
        }
    }
    for step in [5., 1., 0.2, 0.04] {
        let (az, el, _, _) = best.ok_or("No upright orthographic camera matches the landmarks")?;
        for dx in -3..=3 {
            for dy in -3..=3 {
                test(
                    az + dx as f32 * step,
                    (el + dy as f32 * step).clamp(-90., 90.),
                    &mut best,
                );
            }
        }
    }
    let (_, _, cam, error) = best.unwrap();
    if error > n as f32 * 0.035 {
        return Err("Landmarks do not agree with an upright orthographic camera".into());
    }
    Ok((cam, error))
}

pub struct View {
    pub features: std::collections::BTreeMap<String, Vec2>,
    pub landmark_rmse_px: Option<f32>,
    pub name: String,
    pub camera: Projection,
    pub img: RgbaImage,
    pub field: Vec<f32>,
    pub holdout: bool,
    pub bounds: [u32; 4],
}
impl View {
    pub fn index(&self, p: Vec3) -> Option<usize> {
        let n = self.img.width() as usize;
        if p.x < 0. || p.y < 0. || p.x >= n as f32 || p.y >= n as f32 {
            None
        } else {
            Some(p.y as usize * n + p.x as usize)
        }
    }
    pub fn sample(&self, p: Vec3) -> f32 {
        self.index(p)
            .map(|i| self.field[i])
            .unwrap_or(self.img.width() as f32)
    }
}
pub fn prepare(inputs: &[Input], n: usize) -> Result<Vec<View>, String> {
    if inputs.is_empty() || inputs.len() > 16 || !(32..=1024).contains(&n) {
        return Err("Provide 1 to 16 views at a supported resolution".into());
    }
    let mut views = inputs
        .iter()
        .map(|s| s.prepare(n))
        .collect::<Result<Vec<_>, _>>()?;
    let aspect = views
        .iter()
        .find(|(v, _)| !v.holdout && matches!(v.name.as_str(), "front" | "back"))
        .map(|p| p.1)
        .unwrap_or(1.);
    for (v, ratio) in &mut views {
        if v.camera.eye.z.abs() > 0.999 && v.landmark_rmse_px.is_none() {
            v.camera.scale *= *ratio / aspect
        }
    }
    Ok(views.into_iter().map(|v| v.0).collect())
}

// Signed chamfer distance to the mask edge, in pixels. Negative inside.
fn distance(img: &RgbaImage) -> Result<Vec<f32>, String> {
    let n = img.width() as usize;
    let inside = |i: usize| img.as_raw()[4 * i + 3] > 0;
    let mut d = vec![n as f32; n * n];
    let mut count = 0;
    for i in n..n * n - n {
        if inside(i) {
            count += 1;
        }
        if [i - 1, i + 1, i - n, i + n]
            .iter()
            .any(|&j| inside(i) != inside(j))
        {
            d[i] = 0.5
        }
    }
    if count < 4 {
        return Err("Foreground too small".into());
    }
    for i in n + 1..n * n - 1 {
        d[i] = d[i]
            .min(d[i - 1].min(d[i - n]) + 1.)
            .min(d[i - n - 1].min(d[i - n + 1]) + std::f32::consts::SQRT_2)
    }
    for i in (1..n * n - n - 1).rev() {
        d[i] = d[i]
            .min(d[i + 1].min(d[i + n]) + 1.)
            .min(d[i + n - 1].min(d[i + n + 1]) + std::f32::consts::SQRT_2)
    }
    for (i, v) in d.iter_mut().enumerate() {
        if inside(i) {
            *v = -*v
        }
    }
    Ok(d)
}
