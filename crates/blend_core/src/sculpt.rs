use crate::bmesh::{BMesh, VertId};
use crate::math::{ear_clip_triangulate, Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SculptBrush {
    Draw,
    Clay,
    Crease,
    Grab,
    Inflate,
    Flatten,
    Pinch,
    Smooth,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SculptStrokeParams {
    pub brush: SculptBrush,
    pub points: Vec<[f32; 3]>,
    #[serde(default = "default_radius")]
    pub radius: f32,
    #[serde(default = "default_strength")]
    pub strength: f32,
    #[serde(default)]
    pub invert: bool,
    #[serde(default = "default_true")]
    pub symmetry_x: bool,
    #[serde(default = "default_true")]
    pub world_space: bool,
}

fn default_radius() -> f32 {
    0.08
}
fn default_strength() -> f32 {
    0.5
}
fn default_true() -> bool {
    true
}

#[inline]
fn smooth_falloff(d: f32, radius: f32) -> f32 {
    if d >= radius || radius <= 1e-7 {
        return 0.0;
    }
    let t = 1.0 - d / radius;
    t * t * (3.0 - 2.0 * t)
}

pub fn apply_sculpt_stroke(
    bm: &mut BMesh,
    params: &SculptStrokeParams,
    world_mat: &Mat4,
) -> Result<usize, String> {
    if params.points.is_empty() {
        return Err("Sculpt stroke requires at least 1 point".into());
    }
    let radius = params.radius.max(1e-4);
    let sign = if params.invert { -1.0 } else { 1.0 };
    let strength = params.strength.clamp(-2.0, 2.0) * sign;

    let inv_world = world_mat.inverse().unwrap_or(Mat4::IDENTITY);
    let local_pts: Vec<Vec3> = params
        .points
        .iter()
        .map(|&p| {
            let v = Vec3::from_array(p);
            if params.world_space {
                inv_world.transform_point(v)
            } else {
                v
            }
        })
        .collect();

    bm.recompute_normals();

    if params.brush == SculptBrush::Grab {
        if local_pts.len() < 2 {
            return Err("Grab brush requires at least 2 points (start -> end)".into());
        }
        let mut total_affected = 0;
        let start = local_pts[0];
        let end = *local_pts.last().unwrap();
        let delta = (end - start) * params.strength.clamp(0.0, 2.0);
        total_affected += apply_grab_dab(bm, start, delta, radius, params.symmetry_x);
        if params.symmetry_x && start.x.abs() > 1e-4 {
            let m_start = Vec3::new(-start.x, start.y, start.z);
            let m_delta = Vec3::new(-delta.x, delta.y, delta.z);
            total_affected += apply_grab_dab(bm, m_start, m_delta, radius, true);
        }
        bm.recompute_normals();
        return Ok(total_affected);
    }

    // Resample polyline into smooth dabs
    let step = (radius * 0.25).max(0.005);
    let mut dabs = Vec::new();
    if local_pts.len() == 1 {
        dabs.push(local_pts[0]);
    } else {
        for seg in local_pts.windows(2) {
            let a = seg[0];
            let b = seg[1];
            let len = a.distance(b);
            let n = (len / step).ceil().max(1.0) as usize;
            for i in 0..n {
                dabs.push(a.lerp(b, i as f32 / n as f32));
            }
        }
        dabs.push(*local_pts.last().unwrap());
    }

    let dab_scale = if dabs.len() > 1 {
        (1.0 / (dabs.len() as f32).sqrt()).clamp(0.45, 1.0)
    } else {
        1.0
    };

    let mut total_affected = 0usize;
    let passes = if params.symmetry_x {
        vec![false, true]
    } else {
        vec![false]
    };

    for mirror in passes {
        for &raw_dab in &dabs {
            if mirror && raw_dab.x.abs() < 1e-4 {
                continue;
            }
            let dab = if mirror {
                Vec3::new(-raw_dab.x, raw_dab.y, raw_dab.z)
            } else {
                raw_dab
            };
            total_affected += apply_surface_dab(
                bm,
                params.brush,
                dab,
                radius,
                strength * dab_scale,
                params.symmetry_x,
            );
        }
        bm.recompute_normals();
    }

    Ok(total_affected)
}

fn apply_grab_dab(
    bm: &mut BMesh,
    center: Vec3,
    delta: Vec3,
    radius: f32,
    symmetry_x: bool,
) -> usize {
    let mut count = 0;
    for vid in bm.vert_ids() {
        let pos = bm.vert(vid).unwrap().pos;
        let d = pos.distance(center);
        let w = smooth_falloff(d, radius);
        if w > 0.0 {
            let mut np = pos + delta * w;
            if symmetry_x && pos.x.abs() < 1e-4 {
                np.x = 0.0;
            }
            bm.vert_mut(vid).unwrap().pos = np;
            count += 1;
        }
    }
    count
}

fn apply_surface_dab(
    bm: &mut BMesh,
    brush: SculptBrush,
    dab: Vec3,
    radius: f32,
    strength: f32,
    symmetry_x: bool,
) -> usize {
    let r2 = radius * radius;
    let mut affected: Vec<(VertId, f32, Vec3, Vec3)> = Vec::new();
    let mut avg_norm = Vec3::ZERO;
    let mut avg_pos = Vec3::ZERO;
    let mut w_sum = 0.0f32;

    for vid in bm.vert_ids() {
        let v = bm.vert(vid).unwrap();
        let d2 = v.pos.distance_sq(dab);
        if d2 < r2 {
            let w = smooth_falloff(d2.sqrt(), radius);
            if w > 0.0 {
                affected.push((vid, w, v.pos, v.normal));
                avg_norm += v.normal * w;
                avg_pos += v.pos * w;
                w_sum += w;
            }
        }
    }

    if affected.is_empty() || w_sum <= 1e-7 {
        return 0;
    }
    let plane_norm = avg_norm.normalized_or(Vec3::Z);
    let plane_pt = avg_pos / w_sum;

    match brush {
        SculptBrush::Smooth => {
            let mut updates = Vec::with_capacity(affected.len());
            for &(vid, w, pos, _) in &affected {
                let v = bm.vert(vid).unwrap();
                let mut sum = Vec3::ZERO;
                let mut cnt = 0usize;
                for &eid in &v.edges {
                    if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                        sum += bm.vert(ov).unwrap().pos;
                        cnt += 1;
                    }
                }
                if cnt > 0 {
                    let avg = sum / (cnt as f32);
                    let t = (w * strength.abs()).clamp(0.0, 0.85);
                    let mut np = pos.lerp(avg, t);
                    if symmetry_x && pos.x.abs() < 1e-4 {
                        np.x = 0.0;
                    }
                    updates.push((vid, np));
                }
            }
            for (vid, np) in updates {
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Draw => {
            let disp = plane_norm * (radius * 0.48 * strength);
            for &(vid, w, pos, _) in &affected {
                let mut np = pos + disp * w;
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Clay => {
            let target_pt = plane_pt + plane_norm * (radius * 0.32 * strength);
            for &(vid, w, pos, _) in &affected {
                let dist_to_plane = (pos - target_pt).dot(plane_norm);
                let flat_pos = pos - plane_norm * dist_to_plane;
                let t = (w * strength.abs() * 0.75).clamp(0.0, 0.92);
                let mut np = pos.lerp(flat_pos, t);
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Crease => {
            for &(vid, w, pos, norm) in &affected {
                // Pinch toward dab center + push inward along normal
                let to_center = dab - pos;
                let tangent_pull = to_center - plane_norm * to_center.dot(plane_norm);
                let pinch = tangent_pull * (w * 0.42 * strength.abs());
                let carve = norm * (-radius * 0.45 * strength * w * w);
                let mut np = pos + pinch + carve;
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Inflate => {
            for &(vid, w, pos, norm) in &affected {
                let mut np = pos + norm * (radius * 0.25 * strength * w);
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Flatten => {
            for &(vid, w, pos, _) in &affected {
                let dist = (pos - plane_pt).dot(plane_norm);
                let projected = pos - plane_norm * dist;
                let t = (w * strength.abs()).clamp(0.0, 0.95);
                let mut np = pos.lerp(projected, t);
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Pinch => {
            for &(vid, w, pos, _) in &affected {
                let to_center = dab - pos;
                let tangent_pull = to_center - plane_norm * to_center.dot(plane_norm);
                let mut np = pos + tangent_pull * (w * 0.4 * strength).clamp(-0.6, 0.6);
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Grab => {}
    }

    affected.len()
}

/// Projects vertices of `bm` onto the closest surface points of `target_bm` + `offset`.
pub fn shrinkwrap_to_mesh(
    bm: &mut BMesh,
    target_bm: &BMesh,
    target_to_local: &Mat4,
    offset: f32,
    only_selected: bool,
) -> Result<usize, String> {
    // Collect world-space (in bm's local space) triangles of target
    let mut tris: Vec<([Vec3; 3], Vec3)> = Vec::new();
    for fid in target_bm.face_ids() {
        let f = target_bm.face(fid).unwrap();
        let pts: Vec<Vec3> = target_bm
            .face_verts(fid)
            .into_iter()
            .map(|v| target_to_local.transform_point(target_bm.vert(v).unwrap().pos))
            .collect();
        if pts.len() < 3 {
            continue;
        }
        let fn_local = target_to_local.transform_normal(f.normal);
        for tri in ear_clip_triangulate(&pts, fn_local) {
            let a = pts[tri[0]];
            let b = pts[tri[1]];
            let c = pts[tri[2]];
            let n = (b - a).cross(c - a).normalized_or(fn_local);
            tris.push(([a, b, c], n));
        }
    }
    if tris.is_empty() {
        return Err("Target object has no faces for shrinkwrap".into());
    }

    let mut count = 0;
    let any_sel = only_selected
        && bm
            .vert_ids()
            .iter()
            .any(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false));

    for vid in bm.vert_ids() {
        let v = bm.vert(vid).unwrap();
        if any_sel && !v.select {
            continue;
        }
        let p = v.pos;
        let mut best_d2 = f32::INFINITY;
        let mut best_pt = p;
        let mut best_n = v.normal;

        for (tri, n) in &tris {
            let cp = closest_point_on_triangle(p, tri[0], tri[1], tri[2]);
            let d2 = cp.distance_sq(p);
            if d2 < best_d2 {
                best_d2 = d2;
                best_pt = cp;
                best_n = *n;
            }
        }
        bm.vert_mut(vid).unwrap().pos = best_pt + best_n * offset;
        count += 1;
    }
    bm.recompute_normals();
    Ok(count)
}

/// Symmetrizes mesh vertices across local X=0 (or blends -X/+X).
pub fn symmetrize_x(bm: &mut BMesh, positive_to_negative: bool) -> usize {
    let mut moved = 0;
    let positions: HashMap<VertId, Vec3> = bm
        .vert_ids()
        .into_iter()
        .map(|v| (v, bm.vert(v).unwrap().pos))
        .collect();

    for (&vid, &p) in &positions {
        if (positive_to_negative && p.x < -1e-4) || (!positive_to_negative && p.x > 1e-4) {
            let target = Vec3::new(-p.x, p.y, p.z);
            // Find closest opposite-side vertex
            if let Some((_, best_p)) = positions
                .iter()
                .filter(|(&ovid, &op)| {
                    ovid != vid
                        && ((positive_to_negative && op.x > 1e-4)
                            || (!positive_to_negative && op.x < -1e-4))
                })
                .min_by(|a, b| a.1.distance_sq(target).total_cmp(&b.1.distance_sq(target)))
            {
                let mirrored = Vec3::new(-best_p.x, best_p.y, best_p.z);
                bm.vert_mut(vid).unwrap().pos = mirrored;
                moved += 1;
            }
        }
    }
    bm.recompute_normals();
    moved
}

fn closest_point_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return a + ab * v;
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return a + ac * w;
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return b + (c - b) * w;
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}
