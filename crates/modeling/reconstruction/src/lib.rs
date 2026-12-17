//! Orthographic visual hull reconstruction. Working space is Z-up, one unit high.
mod compare;
mod features;
mod texture;
mod views;
pub use compare::*;
pub use features::{surface_features, SurfaceFeature};
use math::Vec3;
use mesh::bmesh::BMesh;
use render::diagnostic::raster;
use serde::{Deserialize, Serialize};
pub use texture::*;
pub use views::*;

#[derive(Clone, Serialize, Deserialize)]
pub struct Model {
    pub mesh: BMesh,
    pub atlas: Option<RgbaImageData>,
    pub missing: usize,
}
pub fn normalize(mut mesh: BMesh) -> Result<Model, String> {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for v in mesh.verts.iter().flatten() {
        for (i, x) in v.pos.to_array().into_iter().enumerate() {
            lo[i] = lo[i].min(x);
            hi[i] = hi[i].max(x)
        }
    }
    let height = hi[2] - lo[2];
    if height <= 1e-6 || mesh.stats().faces == 0 {
        return Err("Mesh must have faces and nonzero height".into());
    }
    let mid = (Vec3::from_array(lo) + Vec3::from_array(hi)) * 0.5;
    for v in mesh.verts.iter_mut().flatten() {
        v.pos = (v.pos - mid) / height;
    }
    mesh.recompute_normals();
    Ok(Model {
        mesh,
        atlas: None,
        missing: 0,
    })
}
pub fn hull(
    views: &[View],
    resolution: usize,
    budget: usize,
    rounded: bool,
    check: &impl Fn() -> Result<(), String>,
) -> Result<Model, String> {
    let active: Vec<_> = views.iter().filter(|v| !v.holdout).collect();
    if !active.iter().any(|a| {
        active
            .iter()
            .any(|b| a.camera.eye.dot(b.camera.eye).abs() < 0.98)
    }) {
        return Err("Provide at least two non-parallel fitting views, e.g. front and right".into());
    }
    let extent = active
        .iter()
        .map(|v| v.img.width() as f32 * 0.5 / v.camera.scale)
        .fold(0.6_f32, f32::max);
    let mut n = resolution.clamp(12, 256);
    loop {
        let step = 2. * extent / (n - 3) as f32;
        let min = Vec3::new(-1., -1., -1.) * (extent + step);
        let mut sdf = vec![step; n * n * n];
        for z in 1..n - 1 {
            check()?;
            for y in 1..n - 1 {
                for x in 1..n - 1 {
                    let p = min + Vec3::new(x as f32, y as f32, z as f32) * step;
                    let mut d = f32::NEG_INFINITY;
                    for v in &active {
                        d = d.max(v.sample(v.camera.project(p)) / v.camera.scale);
                        if d > 2. * step {
                            break;
                        }
                    }
                    sdf[(z * n + y) * n + x] = d;
                }
            }
        }
        check()?;
        if rounded {
            round_sections(&mut sdf, n, step);
        }
        resolve_saddles(&mut sdf, n);
        let mut mesh = mesh::nets::surface_nets(&sdf, [n; 3], min, step)?;
        let stats = mesh.stats();
        if stats.faces == 0 {
            return Err("Empty intersection. Check masks and alignment".into());
        }
        if stats.faces > budget {
            if n <= 12 {
                return Err("Polygon budget too small".into());
            }
            n = ((n as f32 * (budget as f32 / stats.faces as f32).sqrt() * 0.95) as usize)
                .clamp(12, n - 1);
            continue;
        }
        if stats.non_manifold_edges > 0 || stats.boundary_edges > 0 {
            if n <= 12 {
                return Err("Ambiguous mask intersections. Adjust masks or resolution".into());
            }
            n = (n * 4 / 5).max(12);
            continue;
        }
        for face in mesh.faces.iter_mut().flatten() {
            face.smooth = true
        }
        mesh.recompute_normals();
        mesh.validate().map_err(|e| e.join(", "))?;
        return Ok(Model {
            mesh,
            atlas: None,
            missing: 0,
        });
    }
}

// Optional rounded prior for organic objects. Measure each separate run in
// the XY slice so narrow, disconnected limbs don't inherit the torso depth.
fn round_sections(field: &mut [f32], n: usize, step: f32) {
    let mut radii = vec![[0.; 2]; n * n];
    let mut centers = radii.clone();
    for slice in field.chunks_exact_mut(n * n) {
        for axis in 0..2 {
            for row in 0..n {
                let idx = |i: usize| if axis == 0 { row * n + i } else { i * n + row };
                let mut x = 0;
                while x < n {
                    if slice[idx(x)] >= 0. {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < n && slice[idx(x)] < 0. {
                        x += 1
                    }
                    for k in start..x {
                        radii[idx(k)][axis] = (x - start) as f32 * 0.5;
                        centers[idx(k)][axis] = (start + x - 1) as f32 * 0.5;
                    }
                }
            }
        }
        for (i, val) in slice.iter_mut().enumerate() {
            if *val >= 0. {
                continue;
            }
            let [a, b] = radii[i];
            let [cx, cy] = centers[i];
            let dx = (i % n) as f32 - cx;
            let dy = (i / n) as f32 - cy;
            let ry = b.min((a * 1.45).max(1.5));
            let distance = ((dx / a).hypot(dy / ry) - 1.) * a.min(ry) * step;
            *val = val.max(distance - 0.12 * step);
        }
    }
}

// Four crossings on a single lattice square would emit four faces sharing
// one edge. Join diagonal interior samples at the nearest outside corner.
fn resolve_saddles(sdf: &mut [f32], n: usize) {
    for _ in 0..8 {
        let mut changed = false;
        for z in 1..n - 1 {
            for y in 1..n - 1 {
                for x in 1..n - 1 {
                    let i = (z * n + y) * n + x;
                    for (u, v) in [(1, n), (1, n * n), (n, n * n)] {
                        let a = sdf[i] < 0.;
                        if (sdf[i + u] < 0.) == a
                            || (sdf[i + v] < 0.) == a
                            || (sdf[i + u + v] < 0.) != a
                        {
                            continue;
                        }
                        let (j, k) = if a { (i + u, i + v) } else { (i, i + u + v) };
                        let idx = if sdf[j] < sdf[k] { j } else { k };
                        sdf[idx] = -sdf[idx].max(1e-6) * 0.25;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
}

pub struct Evaluation {
    pub scores: Vec<Score>,
    pub loss: f32,
    delta: Vec<Vec3>,
    pub feature_rmse: Option<f32>,
}

/// Allocate detail to the contour quads with the largest residual, never
/// remeshing the interior. The candidate is discarded unless fitting helps.
pub fn adaptive_detail(
    model: &mut Model,
    views: &[View],
    budget: usize,
    check: &impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let mesh = &model.mesh;
    let count = mesh.stats().faces;
    let limit = (budget.saturating_sub(count) / 3).min(256);
    if limit == 0 {
        return Ok(());
    }
    let before = evaluate(mesh, views);
    let mut ranked = Vec::new();
    for (id, face) in mesh.faces.iter().enumerate() {
        let Some(face) = face else { continue };
        if face.loops.len() != 4 {
            continue;
        }
        let error = face
            .loops
            .iter()
            .map(|&l| {
                let vertex = mesh.loop_data(l).unwrap().vert;
                before.delta[vertex.0 as usize].length()
            })
            .fold(0.0f32, f32::max);
        if error > 0.003 {
            ranked.push((error, id));
        }
    }
    if ranked.is_empty() {
        return Ok(());
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut candidate = model.clone();
    for f in candidate.mesh.faces.iter_mut().flatten() {
        f.select = false
    }
    for (_, id) in ranked.into_iter().take(limit) {
        candidate.mesh.faces[id].as_mut().unwrap().select = true
    }
    check()?;
    ops::edit::subdivide(&mut candidate.mesh, 1, 0.)?;
    let stats = candidate.mesh.stats();
    if stats.faces > budget
        || stats.non_manifold_edges > 0
        || stats.boundary_edges > 0
        || candidate.mesh.validate().is_err()
    {
        return Ok(());
    }
    refine(&mut candidate, views, 4, |_, _, _| check())?;
    let after = evaluate(&candidate.mesh, views);
    if after.loss < before.loss
        && after
            .scores
            .iter()
            .zip(before.scores)
            .all(|(a, b)| a.holdout || a.iou >= b.iou)
    {
        for f in candidate.mesh.faces.iter_mut().flatten() {
            f.select = false
        }
        *model = candidate;
    }
    Ok(())
}
pub fn evaluate(mesh: &BMesh, views: &[View]) -> Evaluation {
    let constraints = features::triangulate(views);
    evaluate_with_features(mesh, views, &constraints)
}
fn evaluate_with_features(
    mesh: &BMesh,
    views: &[View],
    constraints: &[features::Constraint],
) -> Evaluation {
    let mut scores = vec![];
    let mut delta = vec![Vec3::ZERO; mesh.verts.len()];
    let mut weights = vec![0f32; mesh.verts.len()];
    let mut loss = 0.;
    let mut feature_errors = 0.;
    let mut feature_count = 0;
    for (view_index, view) in views.iter().enumerate() {
        let n = view.img.width() as usize;
        let hits = raster(mesh, view.camera, n);
        let score = measure(view, &hits);
        if !view.holdout {
            loss += score.loss(n);
            for y in 1..n - 1 {
                for x in 1..n - 1 {
                    let i = y * n + x;
                    let Some(id) = hits[i].face else { continue };
                    if [i + 1, i - 1, i + n, i - n]
                        .iter()
                        .all(|&k| hits[k].face.is_some())
                    {
                        continue;
                    }
                    let d = view.field[i] + 0.5;
                    let grad = view.camera.right * (view.field[i + 1] - view.field[i - 1])
                        + view.camera.down * (view.field[i + n] - view.field[i - n]);
                    let step = grad.normalized_or(Vec3::ZERO)
                        * (-d / view.camera.scale).clamp(-0.05, 0.05);
                    for &l in &mesh.faces[id as usize].as_ref().unwrap().loops {
                        let k = mesh.loop_data(l).unwrap().vert.0 as usize;
                        delta[k] += step;
                        weights[k] += 1.;
                    }
                }
            }
            for constraint in constraints
                .iter()
                .filter(|target| target.views.contains(&view_index))
            {
                let projected = view.camera.project(constraint.position);
                // A profile outline can locate a feature in 3D without
                // establishing which surface is visible along its own ray.
                if view.sample(projected) > -(n as f32 * 0.008).max(1.) {
                    continue;
                }
                let hit = view.index(projected).and_then(|i| hits.get(i));
                let residual = hit
                    .filter(|hit| hit.face.is_some())
                    .map_or(0.08, |hit| projected.z - hit.depth);
                feature_errors += residual * residual;
                feature_count += 1;
                if let Some(hit) = hit {
                    if let Some(face) = hit.face {
                        let surface = view.camera.point(projected.x, projected.y, hit.depth);
                        features::add_local_displacement(
                            mesh,
                            mesh::bmesh::FaceId(face),
                            surface,
                            view.camera.eye * residual.clamp(-0.04, 0.04),
                            &mut delta,
                            &mut weights,
                        );
                    }
                }
            }
        }
        scores.push(score);
    }
    for (v, w) in delta.iter_mut().zip(weights) {
        *v = *v / w.max(1.)
    }
    let feature_rmse = (feature_count > 0).then(|| (feature_errors / feature_count as f32).sqrt());
    loss += feature_rmse.unwrap_or(0.) * 2.5;
    Evaluation {
        scores,
        loss,
        delta,
        feature_rmse,
    }
}

/// Backtracking line search. Keep masked vertices fixed and reject face flips.
pub fn refine(
    model: &mut Model,
    views: &[View],
    iterations: usize,
    mut progress: impl FnMut(usize, &Model, &Evaluation) -> Result<(), String>,
) -> Result<(), String> {
    let constraints = features::triangulate(views);
    let mut best = evaluate_with_features(&model.mesh, views, &constraints);
    let baseline = best.scores.clone();
    let mut rate = 0.65;
    for i in 0..iterations {
        progress(i, model, &best)?;
        if best.loss < 1e-6 || rate < 0.025 {
            break;
        }
        let mesh = &model.mesh;
        let mut trial = mesh.clone();
        for (j, v) in trial.verts.iter_mut().enumerate() {
            let Some(v) = v else { continue };
            let mut neighbors = Vec3::ZERO;
            let mut lap = Vec3::ZERO;
            for &edge in &v.edges {
                let k = mesh
                    .edge(edge)
                    .unwrap()
                    .other_vert(mesh::bmesh::VertId(j as u32))
                    .unwrap();
                neighbors += best.delta[k.0 as usize];
                lap += mesh.vert(k).unwrap().pos - v.pos;
            }
            let count = v.edges.len().max(1) as f32;
            let shift = best.delta[j] * 0.75 + neighbors * (0.25 / count) + lap * (0.035 / count);
            v.pos += shift * (rate * (1. - v.mask.clamp(0., 1.)));
        }
        trial.recompute_normals();
        if trial
            .faces
            .iter()
            .flatten()
            .zip(mesh.faces.iter().flatten())
            .all(|(a, b)| a.normal.dot(b.normal) > 0.1)
        {
            let test = evaluate_with_features(&trial, views, &constraints);
            if test.loss + 1e-7 < best.loss
                && test
                    .scores
                    .iter()
                    .zip(best.scores.iter().zip(&baseline))
                    .all(|(a, (b, start))| {
                        a.holdout || (a.iou + 0.002 >= b.iou && a.iou + 0.01 >= start.iou)
                    })
            {
                model.mesh = trial;
                best = test;
                continue;
            }
        }
        rate *= 0.5;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
