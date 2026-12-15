use crate::bmesh::{BMesh, EdgeId, FaceId, VertId};
use crate::math::{ear_clip_triangulate, Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SculptBrush {
    Draw,
    Clay,
    Crease,
    Grab,
    SnakeHook,
    Inflate,
    Flatten,
    Pinch,
    Smooth,
    Mask,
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
    #[serde(default)]
    pub snap_to_surface: bool,
    #[serde(default)]
    pub ray_origin: Option<[f32; 3]>,
    #[serde(default)]
    pub dyntopo: bool,
    #[serde(default)]
    pub dyntopo_detail: f32,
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
    let mut local_pts: Vec<Vec3> = params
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

    let local_ray_origin = params.ray_origin.map(|ro| {
        let v = Vec3::from_array(ro);
        if params.world_space {
            inv_world.transform_point(v)
        } else {
            v
        }
    });

    bm.recompute_normals();

    // Surface-Ray Snapping: snap input points onto the mesh surface
    let do_snap = params.snap_to_surface || local_ray_origin.is_some();
    let snap_tris = if do_snap {
        build_triangle_soup(bm)
    } else {
        Vec::new()
    };
    if do_snap && !snap_tris.is_empty() {
        if params.brush == SculptBrush::Grab {
            local_pts[0] = snap_point_to_mesh(local_pts[0], local_ray_origin, &snap_tris);
        } else {
            for p in &mut local_pts {
                *p = snap_point_to_mesh(*p, local_ray_origin, &snap_tris);
            }
        }
    }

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

    if params.brush == SculptBrush::SnakeHook {
        if local_pts.len() < 2 {
            return Err("SnakeHook brush requires at least 2 points".into());
        }
        let dyntopo_detail = if params.dyntopo_detail > 1e-5 {
            params.dyntopo_detail
        } else {
            (radius * 0.28).max(0.005)
        };
        let mut dyntopo_budget = 2000usize;
        let step_len = (radius * 0.35).max(0.01);
        let mut total_affected = 0usize;
        let gain = params.strength.clamp(0.0, 2.0);

        for seg in local_pts.windows(2) {
            let a = seg[0];
            let b = seg[1];
            let dist = a.distance(b);
            let n_steps = (dist / step_len).ceil().max(1.0) as usize;
            for i in 0..n_steps {
                let p0 = a.lerp(b, i as f32 / n_steps as f32);
                let p1 = a.lerp(b, (i + 1) as f32 / n_steps as f32);
                let delta = (p1 - p0) * gain;

                if params.dyntopo && dyntopo_budget > 0 {
                    let s1 = dyntopo_remesh_dab(
                        bm,
                        p0,
                        radius,
                        dyntopo_detail,
                        dyntopo_budget.min(256),
                        params.symmetry_x,
                    );
                    dyntopo_budget = dyntopo_budget.saturating_sub(s1);
                    if params.symmetry_x && p0.x.abs() > 1e-4 && dyntopo_budget > 0 {
                        let mp0 = Vec3::new(-p0.x, p0.y, p0.z);
                        let s2 = dyntopo_remesh_dab(
                            bm,
                            mp0,
                            radius,
                            dyntopo_detail,
                            dyntopo_budget.min(256),
                            true,
                        );
                        dyntopo_budget = dyntopo_budget.saturating_sub(s2);
                    }
                }

                total_affected += apply_grab_dab(bm, p0, delta, radius, params.symmetry_x);
                if params.symmetry_x && p0.x.abs() > 1e-4 {
                    let mp0 = Vec3::new(-p0.x, p0.y, p0.z);
                    let m_delta = Vec3::new(-delta.x, delta.y, delta.z);
                    total_affected += apply_grab_dab(bm, mp0, m_delta, radius, true);
                }
            }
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

    if do_snap && !snap_tris.is_empty() && dabs.len() > 2 {
        for p in &mut dabs {
            *p = snap_point_to_mesh(*p, None, &snap_tris);
        }
    }

    let dab_scale = if dabs.len() > 1 {
        (1.0 / (dabs.len() as f32).sqrt()).clamp(0.45, 1.0)
    } else {
        1.0
    };

    let dyntopo_detail = if params.dyntopo_detail > 1e-5 {
        params.dyntopo_detail
    } else {
        (radius * 0.28).max(0.005)
    };
    let mut dyntopo_budget = 2000usize;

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

            if params.dyntopo && params.brush != SculptBrush::Mask && dyntopo_budget > 0 {
                let ops = dyntopo_remesh_dab(
                    bm,
                    dab,
                    radius,
                    dyntopo_detail,
                    dyntopo_budget.min(256),
                    params.symmetry_x,
                );
                if ops > 0 {
                    dyntopo_budget = dyntopo_budget.saturating_sub(ops);
                    bm.recompute_normals();
                }
            }

            total_affected += apply_surface_dab(
                bm,
                params.brush,
                dab,
                radius,
                strength * dab_scale,
                params.symmetry_x,
            );
            if params.dyntopo && params.brush != SculptBrush::Mask {
                let collapsed = dyntopo_collapse_dab(bm, dab, radius, dyntopo_detail * 0.4, 24, params.symmetry_x);
                let flipped = dyntopo_flip_sliver_edges(bm, dab, radius, 24, params.symmetry_x);
                dyntopo_relax_slivers(bm, dab, radius, params.symmetry_x);
                if collapsed > 0 || flipped > 0 {
                    bm.recompute_normals();
                }
            }
        }
        bm.recompute_normals();
    }

    Ok(total_affected)
}

pub(crate) fn build_triangle_soup(bm: &BMesh) -> Vec<([Vec3; 3], Vec3)> {
    let mut tris = Vec::new();
    for fid in bm.face_ids() {
        let Some(f) = bm.face(fid) else { continue };
        let pts: Vec<Vec3> = bm
            .face_verts(fid)
            .into_iter()
            .filter_map(|v| bm.vert(v).map(|bmv| bmv.pos))
            .collect();
        if pts.len() < 3 {
            continue;
        }
        for tri in ear_clip_triangulate(&pts, f.normal) {
            let a = pts[tri[0]];
            let b = pts[tri[1]];
            let c = pts[tri[2]];
            let n = (b - a).cross(c - a).normalized_or(f.normal);
            tris.push(([a, b, c], n));
        }
    }
    tris
}

fn snap_point_to_mesh(
    pt: Vec3,
    ray_origin: Option<Vec3>,
    tris: &[([Vec3; 3], Vec3)],
) -> Vec3 {
    if let Some(origin) = ray_origin {
        let dir = (pt - origin).normalized_or(Vec3::Z);
        let mut best_t = f32::INFINITY;
        for (tri, _) in tris {
            if let Some(t) = ray_triangle_intersect(origin, dir, tri[0], tri[1], tri[2]) {
                if t > 1e-5 && t < best_t {
                    best_t = t;
                }
            }
        }
        if best_t.is_finite() {
            return origin + dir * best_t;
        }
    }

    let mut best_d2 = f32::INFINITY;
    let mut best_pt = pt;
    for (tri, _) in tris {
        let cp = closest_point_on_triangle(pt, tri[0], tri[1], tri[2]);
        let d2 = cp.distance_sq(pt);
        if d2 < best_d2 {
            best_d2 = d2;
            best_pt = cp;
        }
    }
    best_pt
}

pub(crate) fn ray_triangle_intersect(
    orig: Vec3,
    dir: Vec3,
    v0: Vec3,
    v1: Vec3,
    v2: Vec3,
) -> Option<f32> {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let h = dir.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-7 {
        return None;
    }
    let f = 1.0 / a;
    let s = orig - v0;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * dir.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * e2.dot(q);
    if t > 1e-6 {
        Some(t)
    } else {
        None
    }
}

/// Subdivides long edges and collapses tiny edges inside the dab radius.
/// Normalized triangle shape quality in `[0, 1]` (`1.0` = equilateral, `< 0.15` = sliver).
#[inline]
fn tri_quality(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let ab = b - a;
    let bc = c - b;
    let ca = a - c;
    let denom = ab.length_sq() + bc.length_sq() + ca.length_sq();
    if denom <= 1e-12 {
        return 0.0;
    }
    let area2 = ab.cross(c - a).length();
    // 4 * sqrt(3) * area / (a^2 + b^2 + c^2) = 2 * sqrt(3) * area2 / denom
    (3.464_101_6 * area2 / denom).clamp(0.0, 1.0)
}

/// Returns `(sliver_count, min_quality)` across all triangular faces of `bm`.
pub fn mesh_sliver_stats(bm: &BMesh, quality_threshold: f32) -> (usize, f32) {
    let mut slivers = 0usize;
    let mut min_q = 1.0f32;
    let mut seen_any = false;
    for fid in bm.face_ids() {
        let fv = bm.face_verts(fid);
        if fv.len() != 3 {
            continue;
        }
        let (Some(a), Some(b), Some(c)) = (bm.vert(fv[0]), bm.vert(fv[1]), bm.vert(fv[2])) else {
            continue;
        };
        let q = tri_quality(a.pos, b.pos, c.pos);
        seen_any = true;
        if q < min_q {
            min_q = q;
        }
        if q < quality_threshold {
            slivers += 1;
        }
    }
    (slivers, if seen_any { min_q } else { 1.0 })
}

fn dyntopo_remesh_dab(
    bm: &mut BMesh,
    dab: Vec3,
    radius: f32,
    detail: f32,
    max_ops: usize,
    symmetry_x: bool,
) -> usize {
    let splits = dyntopo_subdivide_dab(bm, dab, radius, detail, max_ops);
    let rem = max_ops.saturating_sub(splits);
    let collapses = if rem > 0 {
        dyntopo_collapse_dab(bm, dab, radius, detail * 0.4, rem.min(64), symmetry_x)
    } else {
        0
    };
    let flips = dyntopo_flip_sliver_edges(bm, dab, radius, 32, symmetry_x);
    dyntopo_relax_slivers(bm, dab, radius, symmetry_x);
    splits + collapses + flips
}

fn dyntopo_subdivide_dab(
    bm: &mut BMesh,
    dab: Vec3,
    radius: f32,
    detail: f32,
    max_splits: usize,
) -> usize {
    let r2 = radius * radius;
    let detail2 = detail * detail;

    // 1. Triangulate any quads/ngons touching the dab region first
    let local_faces: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&fid| {
            let fv = bm.face_verts(fid);
            fv.len() > 3
                && fv.iter().any(|&vid| {
                    bm.vert(vid)
                        .map(|v| v.pos.distance_sq(dab) <= r2 * 1.6)
                        .unwrap_or(false)
                })
        })
        .collect();

    for fid in local_faces {
        let mut cur_fid = fid;
        loop {
            let verts = bm.face_verts(cur_fid);
            if verts.len() <= 3 {
                break;
            }
            if let Ok((_, f_next, _)) = bm.split_face(cur_fid, verts[0], verts[2]) {
                cur_fid = f_next;
            } else {
                break;
            }
        }
    }

    // 2. Iteratively split edges longer than `detail` within the dab radius
    let mut splits = 0usize;
    while splits < max_splits {
        let mut candidates: Vec<(EdgeId, f32)> = Vec::new();
        for eid in bm.edge_ids() {
            let Some(e) = bm.edge(eid) else { continue };
            let (Some(v1), Some(v2)) = (bm.vert(e.v1), bm.vert(e.v2)) else {
                continue;
            };
            if v1.mask >= 0.999 && v2.mask >= 0.999 {
                continue;
            }
            let in_dab = v1.pos.distance_sq(dab) <= r2 || v2.pos.distance_sq(dab) <= r2;
            if !in_dab {
                continue;
            }
            let len2 = v1.pos.distance_sq(v2.pos);
            if len2 > detail2 {
                candidates.push((eid, len2));
            }
        }
        if candidates.is_empty() {
            break;
        }
        candidates.sort_by(|a, b| b.1.total_cmp(&a.1));

        let mut split_any = false;
        let batch_limit = (max_splits - splits).min(32);
        for (eid, _) in candidates.into_iter().take(batch_limit) {
            let Some(e) = bm.edge(eid) else { continue };
            let (m1, m2) = (
                bm.vert(e.v1).map(|v| v.mask).unwrap_or(0.0),
                bm.vert(e.v2).map(|v| v.mask).unwrap_or(0.0),
            );
            let adj_faces = bm.edge_faces(eid);
            let Ok((mid_v, _, _)) = bm.split_edge(eid, 0.5) else {
                continue;
            };
            if let Some(mv) = bm.vert_mut(mid_v) {
                mv.mask = 0.5 * (m1 + m2);
            }
            // Keep split triangles as triangles by connecting mid_v to opposite vertex
            for fid in adj_faces {
                let fv = bm.face_verts(fid);
                if fv.len() == 4 {
                    if let Some(pos) = fv.iter().position(|&v| v == mid_v) {
                        let opp = fv[(pos + 2) % 4];
                        let _ = bm.split_face(fid, mid_v, opp);
                    }
                }
            }
            splits += 1;
            split_any = true;
            if splits >= max_splits {
                break;
            }
        }
        if !split_any {
            break;
        }
    }

    splits
}

fn dyntopo_collapse_dab(
    bm: &mut BMesh,
    dab: Vec3,
    radius: f32,
    min_detail: f32,
    max_collapses: usize,
    symmetry_x: bool,
) -> usize {
    let r2 = radius * radius;
    let min2 = min_detail * min_detail;
    let mut collapses = 0usize;

    while collapses < max_collapses {
        let mut candidates: Vec<(EdgeId, f32)> = Vec::new();
        for eid in bm.edge_ids() {
            let Some(e) = bm.edge(eid) else { continue };
            let (Some(v1), Some(v2)) = (bm.vert(e.v1), bm.vert(e.v2)) else {
                continue;
            };
            if v1.mask >= 0.999 || v2.mask >= 0.999 {
                continue;
            }
            if v1.pos.distance_sq(dab) > r2 && v2.pos.distance_sq(dab) > r2 {
                continue;
            }
            let len2 = v1.pos.distance_sq(v2.pos);
            let mut is_sliver_short_edge = false;
            if len2 < min2 * 2.25 {
                for fid in bm.edge_faces(eid) {
                    let fv = bm.face_verts(fid);
                    if fv.len() == 3 {
                        if let (Some(a), Some(b), Some(c)) =
                            (bm.vert(fv[0]), bm.vert(fv[1]), bm.vert(fv[2]))
                        {
                            if tri_quality(a.pos, b.pos, c.pos) < 0.12 {
                                is_sliver_short_edge = true;
                                break;
                            }
                        }
                    }
                }
            }
            if len2 < min2 || is_sliver_short_edge {
                candidates.push((eid, len2));
            }
        }
        if candidates.is_empty() {
            break;
        }
        candidates.sort_by(|a, b| a.1.total_cmp(&b.1));

        let mut collapsed_any = false;
        for (eid, _) in candidates {
            if collapses >= max_collapses {
                break;
            }
            let Some(e) = bm.edge(eid).cloned() else { continue };
            let (v1, v2) = (e.v1, e.v2);
            let adj_faces = bm.edge_faces(eid);
            if adj_faces.len() != 2 {
                continue;
            }
            if adj_faces.iter().any(|&fid| bm.face_verts(fid).len() != 3) {
                continue;
            }

            let (Some(bv1), Some(bv2)) = (bm.vert(v1), bm.vert(v2)) else {
                continue;
            };
            let v1_seam = symmetry_x && bv1.pos.x.abs() < 1e-4;
            let v2_seam = symmetry_x && bv2.pos.x.abs() < 1e-4;
            if v1_seam != v2_seam {
                continue;
            }

            let n1: HashSet<VertId> = bv1
                .edges
                .iter()
                .filter_map(|&oe| bm.edge(oe).and_then(|x| x.other_vert(v1)))
                .collect();
            let n2: HashSet<VertId> = bv2
                .edges
                .iter()
                .filter_map(|&oe| bm.edge(oe).and_then(|x| x.other_vert(v2)))
                .collect();
            if n1.intersection(&n2).count() != 2 {
                continue;
            }

            let v1_faces = bm.vert_faces(v1);
            let v2_faces = bm.vert_faces(v2);
            if v2_faces.iter().any(|&fid| bm.face_verts(fid).len() != 3) {
                continue;
            }
            let is_boundary_vert = |vid: VertId| -> bool {
                bm.vert(vid)
                    .map(|v| v.edges.iter().any(|&oe| bm.edge_faces(oe).len() <= 1))
                    .unwrap_or(false)
            };
            // Never collapse an interior edge connecting two boundary vertices (pinches boundary)
            // or an edge whose removal would delete all incident faces (e.g. a 2-triangle patch).
            if (is_boundary_vert(v1) && is_boundary_vert(v2))
                || (v1_faces.iter().all(|f| adj_faces.contains(f))
                    && v2_faces.iter().all(|f| adj_faces.contains(f)))
            {
                continue;
            }

            let mut mid_pos = bv1.pos.lerp(bv2.pos, 0.5);
            if v1_seam && v2_seam {
                mid_pos.x = 0.0;
            }
            let mid_mask = 0.5 * (bv1.mask + bv2.mask);

            let mut flips = false;
            let mut min_old_q = 1.0f32;
            let mut min_new_q = 1.0f32;
            for &fid in bm.vert_faces(v1).iter().chain(v2_faces.iter()) {
                if adj_faces.contains(&fid) {
                    continue;
                }
                let fverts = bm.face_verts(fid);
                if fverts.len() != 3 {
                    flips = true;
                    break;
                }
                let orig_n = bm.face(fid).map(|f| f.normal).unwrap_or(Vec3::Z);
                let old_p: [Vec3; 3] = [
                    bm.vert(fverts[0]).unwrap().pos,
                    bm.vert(fverts[1]).unwrap().pos,
                    bm.vert(fverts[2]).unwrap().pos,
                ];
                let p: [Vec3; 3] = [
                    if fverts[0] == v1 || fverts[0] == v2 { mid_pos } else { old_p[0] },
                    if fverts[1] == v1 || fverts[1] == v2 { mid_pos } else { old_p[1] },
                    if fverts[2] == v1 || fverts[2] == v2 { mid_pos } else { old_p[2] },
                ];
                let old_q = tri_quality(old_p[0], old_p[1], old_p[2]);
                let new_q = tri_quality(p[0], p[1], p[2]);
                let old_cross = (old_p[1] - old_p[0]).cross(old_p[2] - old_p[0]);
                let new_n = (p[1] - p[0]).cross(p[2] - p[0]);
                if new_n.length_sq() < 1e-12 {
                    flips = true;
                    break;
                }
                // Only reject normal flip when the original triangle was non-degenerate
                if old_cross.length_sq() > 1e-10 && new_n.dot(orig_n) <= 0.0 {
                    flips = true;
                    break;
                }
                min_old_q = min_old_q.min(old_q);
                min_new_q = min_new_q.min(new_q);
            }
            if flips || (min_new_q < 0.12 && min_new_q + 1e-3 < min_old_q) {
                continue;
            }

            let mut restitch = Vec::new();
            for fid in v2_faces {
                if adj_faces.contains(&fid) {
                    continue;
                }
                let Some(f) = bm.face(fid).cloned() else { continue };
                let fverts = bm.face_verts(fid);
                let fuvs = bm.face_uvs(fid);
                let new_verts: Vec<VertId> = fverts
                    .into_iter()
                    .map(|vid| if vid == v2 { v1 } else { vid })
                    .collect();
                restitch.push((new_verts, fuvs, f.material_index, f.smooth, f.face_group));
            }

            if let Some(m1) = bm.vert_mut(v1) {
                m1.pos = mid_pos;
                m1.mask = mid_mask;
            }
            bm.remove_vert(v2);
            for (nverts, nuvs, mat_idx, smooth, fg) in restitch {
                if let Ok(nfid) = bm.add_face_with_uvs(&nverts, &nuvs, mat_idx, smooth) {
                    if let Some(nf) = bm.face_mut(nfid) {
                        nf.face_group = fg;
                    }
                }
            }
            collapses += 1;
            collapsed_any = true;
        }
        if !collapsed_any {
            break;
        }
    }
    collapses
}

/// Flips interior edges inside the dab radius when doing so strictly improves the minimum
/// triangle quality of the adjacent pair without folding normals or crossing sharp ridges.
fn dyntopo_flip_sliver_edges(
    bm: &mut BMesh,
    dab: Vec3,
    radius: f32,
    max_flips: usize,
    symmetry_x: bool,
) -> usize {
    let r2 = radius * radius * 1.25;
    let mut flips = 0usize;
    let eids = bm.edge_ids();

    for eid in eids {
        if flips >= max_flips {
            break;
        }
        let Some(e) = bm.edge(eid).cloned() else { continue };
        let (v1, v2) = (e.v1, e.v2);
        let (Some(bv1), Some(bv2)) = (bm.vert(v1), bm.vert(v2)) else {
            continue;
        };
        if bv1.mask >= 0.999 || bv2.mask >= 0.999 {
            continue;
        }
        if bv1.pos.distance_sq(dab) > r2 && bv2.pos.distance_sq(dab) > r2 {
            continue;
        }
        if symmetry_x && (bv1.pos.x.abs() < 1e-4 || bv2.pos.x.abs() < 1e-4) {
            continue;
        }
        let adj = bm.edge_faces(eid);
        if adj.len() != 2 {
            continue;
        }
        let (f1, f2) = (adj[0], adj[1]);
        let fv1 = bm.face_verts(f1);
        let fv2 = bm.face_verts(f2);
        if fv1.len() != 3 || fv2.len() != 3 {
            continue;
        }

        // Find opposite vertices c (in f1) and d (in f2) and preserve winding
        let Some(pos1) = fv1.iter().position(|&v| v == v1) else { continue };
        let (a, b, c) = if fv1[(pos1 + 1) % 3] == v2 {
            (v1, v2, fv1[(pos1 + 2) % 3])
        } else if fv1[(pos1 + 2) % 3] == v2 {
            (v2, v1, fv1[(pos1 + 1) % 3])
        } else {
            continue;
        };
        let Some(&d) = fv2.iter().find(|&&v| v != a && v != b) else {
            continue;
        };
        if c == d || bm.find_edge(c, d).is_some() {
            continue;
        }
        let (Some(ba), Some(bb), Some(bc), Some(bd)) =
            (bm.vert(a), bm.vert(b), bm.vert(c), bm.vert(d))
        else {
            continue;
        };
        if bc.mask >= 0.999 || bd.mask >= 0.999 {
            continue;
        }
        let (pa, pb, pc, pd) = (ba.pos, bb.pos, bc.pos, bd.pos);

        // Preserve sharp creases/ridges: only flip across smooth dihedral angles
        let n1 = (pb - pa).cross(pc - pa);
        let n2 = (pa - pb).cross(pd - pb);
        if n1.length_sq() < 1e-12 || n2.length_sq() < 1e-12 {
            continue;
        }
        let n1u = n1.normalized();
        let n2u = n2.normalized();
        if n1u.dot(n2u) < 0.30 {
            continue;
        }

        let old_q = tri_quality(pa, pb, pc).min(tri_quality(pb, pa, pd));
        if old_q >= 0.35 {
            continue;
        }

        // Candidate flipped triangles: (a, d, c) and (d, b, c)
        let nf1 = (pd - pa).cross(pc - pa);
        let nf2 = (pb - pd).cross(pc - pd);
        if nf1.length_sq() < 1e-12 || nf2.length_sq() < 1e-12 {
            continue;
        }
        let avg_n = (n1u + n2u).normalized_or(n1u);
        if nf1.normalized().dot(avg_n) <= 0.25 || nf2.normalized().dot(avg_n) <= 0.25 {
            continue;
        }
        let new_q = tri_quality(pa, pd, pc).min(tri_quality(pd, pb, pc));
        if new_q <= old_q + 0.08 {
            continue;
        }

        let Some(f1_meta) = bm.face(f1).cloned() else { continue };
        let Some(f2_meta) = bm.face(f2).cloned() else { continue };
        let uvs1 = bm.face_uvs(f1);
        let uvs2 = bm.face_uvs(f2);
        let uv_of = |vid: VertId| -> crate::math::Vec2 {
            if let Some(i) = fv1.iter().position(|&v| v == vid) {
                uvs1.get(i).copied().unwrap_or(crate::math::Vec2::ZERO)
            } else if let Some(i) = fv2.iter().position(|&v| v == vid) {
                uvs2.get(i).copied().unwrap_or(crate::math::Vec2::ZERO)
            } else {
                crate::math::Vec2::ZERO
            }
        };
        let (uva, uvb, uvc, uvd) = (uv_of(a), uv_of(b), uv_of(c), uv_of(d));

        bm.remove_face(f1, false);
        bm.remove_face(f2, false);
        bm.remove_edge(eid, false);
        if let Ok(nfid1) = bm.add_face_with_uvs(&[a, d, c], &[uva, uvd, uvc], f1_meta.material_index, f1_meta.smooth) {
            if let Some(nf) = bm.face_mut(nfid1) {
                nf.face_group = f1_meta.face_group;
            }
        }
        if let Ok(nfid2) = bm.add_face_with_uvs(&[d, b, c], &[uvd, uvb, uvc], f2_meta.material_index, f2_meta.smooth) {
            if let Some(nf) = bm.face_mut(nfid2) {
                nf.face_group = f2_meta.face_group;
            }
        }
        flips += 1;
    }
    flips
}

/// Applies tangential relaxation to vertices belonging to sliver triangles (`quality < 0.25`)
/// inside the dab radius, preserving ridge silhouette height while untangling pinched vertices.
fn dyntopo_relax_slivers(bm: &mut BMesh, dab: Vec3, radius: f32, symmetry_x: bool) {
    let r2 = radius * radius * 1.44;
    for _ in 0..2 {
        let mut sliver_verts: HashMap<VertId, f32> = HashMap::new();
        for fid in bm.face_ids() {
            let fv = bm.face_verts(fid);
            if fv.len() != 3 {
                continue;
            }
            let (Some(a), Some(b), Some(c)) = (bm.vert(fv[0]), bm.vert(fv[1]), bm.vert(fv[2])) else {
                continue;
            };
            if a.pos.distance_sq(dab) > r2 && b.pos.distance_sq(dab) > r2 && c.pos.distance_sq(dab) > r2 {
                continue;
            }
            let q = tri_quality(a.pos, b.pos, c.pos);
            if q < 0.25 {
                for &vid in &fv {
                    sliver_verts
                        .entry(vid)
                        .and_modify(|prev| *prev = prev.min(q))
                        .or_insert(q);
                }
            }
        }
        if sliver_verts.is_empty() {
            return;
        }

        let mut updates: Vec<(VertId, Vec3)> = Vec::with_capacity(sliver_verts.len());
        for (vid, worst_q) in sliver_verts {
            let Some(v) = bm.vert(vid) else { continue };
            let unmasked = 1.0 - v.mask.clamp(0.0, 1.0);
            if unmasked <= 1e-4 {
                continue;
            }
            let is_boundary = v.edges.iter().any(|&eid| bm.edge_faces(eid).len() <= 1);
            if is_boundary {
                continue;
            }
            let mut sum = Vec3::ZERO;
            let mut cnt = 0usize;
            for &eid in &v.edges {
                if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                    if let Some(nb) = bm.vert(ov) {
                        sum += nb.pos;
                        cnt += 1;
                    }
                }
            }
            if cnt < 3 {
                continue;
            }
            let avg = sum / (cnt as f32);
            let delta = avg - v.pos;
            let n = v.normal.normalized_or(Vec3::Z);
            let tangent_delta = delta - n * delta.dot(n);
            // For severely pinched/degenerate triangles (q < 0.08), blend a small 3D Laplacian
            // component so overlapping vertices separate cleanly; otherwise stay purely tangential.
            let step = if worst_q < 0.08 {
                tangent_delta * 0.55 + delta * 0.25
            } else {
                tangent_delta * 0.45
            };
            let mut np = v.pos + step * unmasked;
            if symmetry_x && v.pos.x.abs() < 1e-4 {
                np.x = 0.0;
            }
            // Reject relaxation moves that would invert or degenerate an incident triangle.
            let mut safe = true;
            for fid in bm.vert_faces(vid) {
                let fv = bm.face_verts(fid);
                if fv.len() != 3 {
                    continue;
                }
                let (Some(p0), Some(p1), Some(p2)) = (bm.vert(fv[0]), bm.vert(fv[1]), bm.vert(fv[2])) else {
                    continue;
                };
                let old_n = (p1.pos - p0.pos).cross(p2.pos - p0.pos);
                let q0 = if fv[0] == vid { np } else { p0.pos };
                let q1 = if fv[1] == vid { np } else { p1.pos };
                let q2 = if fv[2] == vid { np } else { p2.pos };
                let new_n = (q1 - q0).cross(q2 - q0);
                if new_n.length_sq() < 1e-12 || (old_n.length_sq() > 1e-10 && new_n.dot(old_n) <= 0.0) {
                    safe = false;
                    break;
                }
            }
            if safe {
                updates.push((vid, np));
            }
        }
        for (vid, np) in updates {
            if let Some(v) = bm.vert_mut(vid) {
                v.pos = np;
            }
        }
    }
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
        let v = bm.vert(vid).unwrap();
        let unmasked = 1.0 - v.mask.clamp(0.0, 1.0);
        if unmasked <= 1e-4 {
            continue;
        }
        let pos = v.pos;
        let d = pos.distance(center);
        let w = smooth_falloff(d, radius) * unmasked;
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
            let base_w = smooth_falloff(d2.sqrt(), radius);
            let w = if brush == SculptBrush::Mask {
                base_w
            } else {
                base_w * (1.0 - v.mask.clamp(0.0, 1.0))
            };
            if w > 1e-5 {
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
        SculptBrush::Mask => {
            for &(vid, w, _, _) in &affected {
                if let Some(v) = bm.vert_mut(vid) {
                    v.mask = (v.mask + w * strength).clamp(0.0, 1.0);
                }
            }
        }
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
        SculptBrush::Grab | SculptBrush::SnakeHook => {}
    }

    affected.len()
}

// ============================================================================
// Sculpt Masking Utilities
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskOperation {
    Clear,
    Invert,
    Fill,
    Smooth,
}

pub fn apply_mask_operation(
    bm: &mut BMesh,
    op: MaskOperation,
    value: f32,
    iterations: usize,
) -> usize {
    let vids = bm.vert_ids();
    match op {
        MaskOperation::Clear => {
            for &vid in &vids {
                if let Some(v) = bm.vert_mut(vid) {
                    v.mask = 0.0;
                }
            }
        }
        MaskOperation::Invert => {
            for &vid in &vids {
                if let Some(v) = bm.vert_mut(vid) {
                    v.mask = (1.0 - v.mask).clamp(0.0, 1.0);
                }
            }
        }
        MaskOperation::Fill => {
            let val = value.clamp(0.0, 1.0);
            for &vid in &vids {
                if let Some(v) = bm.vert_mut(vid) {
                    v.mask = val;
                }
            }
        }
        MaskOperation::Smooth => {
            let iters = iterations.clamp(1, 20);
            for _ in 0..iters {
                let mut next_masks = Vec::with_capacity(vids.len());
                for &vid in &vids {
                    let v = bm.vert(vid).unwrap();
                    let mut sum = v.mask;
                    let mut cnt = 1usize;
                    for &eid in &v.edges {
                        if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                            if let Some(nb) = bm.vert(ov) {
                                sum += nb.mask;
                                cnt += 1;
                            }
                        }
                    }
                    next_masks.push((vid, (sum / cnt as f32).clamp(0.0, 1.0)));
                }
                for (vid, m) in next_masks {
                    if let Some(v) = bm.vert_mut(vid) {
                        v.mask = m;
                    }
                }
            }
        }
    }
    vids.len()
}

// ============================================================================
// Voxel Remesh (Spatial-Grid SDF + Surface Nets All-Quad Extraction)
// ============================================================================

pub fn voxel_remesh(
    bm: &mut BMesh,
    voxel_size: f32,
    smooth_iterations: usize,
) -> Result<(usize, usize), String> {
    voxel_remesh_with_options(bm, voxel_size, smooth_iterations, 0, 256)
}

pub fn voxel_remesh_with_blending(
    bm: &mut BMesh,
    voxel_size: f32,
    smooth_iterations: usize,
    blend_iterations: usize,
) -> Result<(usize, usize), String> {
    voxel_remesh_with_options(bm, voxel_size, smooth_iterations, blend_iterations, 256)
}

pub fn voxel_remesh_with_options(
    bm: &mut BMesh,
    voxel_size: f32,
    smooth_iterations: usize,
    blend_iterations: usize,
    max_resolution: usize,
) -> Result<(usize, usize), String> {
    let tris = build_triangle_soup(bm);
    if tris.is_empty() {
        return Err("Cannot voxel remesh an empty mesh".into());
    }
    let aabb = bm.aabb();
    if !aabb.is_valid() {
        return Err("Invalid mesh bounding box".into());
    }
    let max_res = max_resolution.clamp(16, 256);
    let diag = aabb.diagonal().max(1e-4);
    let aabb_extent = aabb.max - aabb.min;
    let max_dim = aabb_extent.x.max(aabb_extent.y).max(aabb_extent.z).max(1e-4);
    let pad_mult = if blend_iterations > 0 { 4.5 } else { 2.5 };
    // Ensure padded bounds fit within `max_res` grid points (`max_res - 1` cells) so
    // clamping `nx/ny/nz` to `max_res` never truncates the mesh.
    let interior_cells = ((max_res as f32) - 1.0 - 2.0 * pad_mult - 0.05).max(2.0);
    let min_vs = (diag / ((max_res as f32) - 12.0).max(16.0)).max(max_dim / interior_cells);
    let vs = voxel_size.max(min_vs).max(1e-4);
    let pad = vs * pad_mult;
    let min = aabb.min - Vec3::new(pad, pad, pad);
    let max = aabb.max + Vec3::new(pad, pad, pad);
    let extent = max - min;

    let nx = ((extent.x / vs).ceil() as usize + 1).clamp(4, max_res);
    let ny = ((extent.y / vs).ceil() as usize + 1).clamp(4, max_res);
    let nz = ((extent.z / vs).ceil() as usize + 1).clamp(4, max_res);
    let max_axis = nx.max(ny).max(nz);

    // Narrow-band mask: exact closest-point SDF is only needed near the surface (plus blend radius)
    let band_voxels = (3 + blend_iterations.min(8)) as isize;
    let far_dist = (band_voxels as f32 + 2.0) * vs;
    let mut near_surface = vec![false; nx * ny * nz];

    // Build 2D (Y, Z) triangle acceleration grid for +X ray parity
    let mut yz_buckets: Vec<Vec<usize>> = vec![Vec::new(); ny * nz];
    // Build dynamic coarse 3D grid (12..=32) for fast narrow-band closest-point queries
    let cdim = (max_axis / 6).clamp(12, 32);
    let csize = Vec3::new(
        (extent.x / cdim as f32).max(1e-5),
        (extent.y / cdim as f32).max(1e-5),
        (extent.z / cdim as f32).max(1e-5),
    );
    let mut coarse_cells: Vec<Vec<usize>> = vec![Vec::new(); cdim * cdim * cdim];

    for (ti, (tri, _)) in tris.iter().enumerate() {
        let tmin = Vec3::new(
            tri[0].x.min(tri[1].x).min(tri[2].x),
            tri[0].y.min(tri[1].y).min(tri[2].y),
            tri[0].z.min(tri[1].z).min(tri[2].z),
        );
        let tmax = Vec3::new(
            tri[0].x.max(tri[1].x).max(tri[2].x),
            tri[0].y.max(tri[1].y).max(tri[2].y),
            tri[0].z.max(tri[1].z).max(tri[2].z),
        );

        let iy0 = (((tmin.y - min.y) / vs).floor() as isize - 1).clamp(0, ny as isize - 1) as usize;
        let iy1 = (((tmax.y - min.y) / vs).ceil() as isize + 1).clamp(0, ny as isize - 1) as usize;
        let iz0 = (((tmin.z - min.z) / vs).floor() as isize - 1).clamp(0, nz as isize - 1) as usize;
        let iz1 = (((tmax.z - min.z) / vs).ceil() as isize + 1).clamp(0, nz as isize - 1) as usize;
        for iz in iz0..=iz1 {
            for iy in iy0..=iy1 {
                yz_buckets[iz * ny + iy].push(ti);
            }
        }

        let bx0 = (((tmin.x - min.x) / vs).floor() as isize - band_voxels).clamp(0, nx as isize - 1) as usize;
        let bx1 = (((tmax.x - min.x) / vs).ceil() as isize + band_voxels).clamp(0, nx as isize - 1) as usize;
        let by0 = (((tmin.y - min.y) / vs).floor() as isize - band_voxels).clamp(0, ny as isize - 1) as usize;
        let by1 = (((tmax.y - min.y) / vs).ceil() as isize + band_voxels).clamp(0, ny as isize - 1) as usize;
        let bz0 = (((tmin.z - min.z) / vs).floor() as isize - band_voxels).clamp(0, nz as isize - 1) as usize;
        let bz1 = (((tmax.z - min.z) / vs).ceil() as isize + band_voxels).clamp(0, nz as isize - 1) as usize;
        for bz in bz0..=bz1 {
            let z_off = bz * ny;
            for by in by0..=by1 {
                let row_off = (z_off + by) * nx;
                for bx in bx0..=bx1 {
                    near_surface[row_off + bx] = true;
                }
            }
        }

        let cx0 = (((tmin.x - min.x) / csize.x).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cx1 = (((tmax.x - min.x) / csize.x).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cy0 = (((tmin.y - min.y) / csize.y).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cy1 = (((tmax.y - min.y) / csize.y).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cz0 = (((tmin.z - min.z) / csize.z).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cz1 = (((tmax.z - min.z) / csize.z).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        for cz in cz0..=cz1 {
            for cy in cy0..=cy1 {
                for cx in cx0..=cx1 {
                    coarse_cells[(cz * cdim + cy) * cdim + cx].push(ti);
                }
            }
        }
    }

    let ray_dir = Vec3::new(1.0, 0.00137, 0.00291).normalized();
    let mut sdf = vec![far_dist; nx * ny * nz];
    let mut checked = vec![0u32; tris.len()];
    let mut stamp = 1u32;

    for iz in 0..nz {
        let pz = min.z + iz as f32 * vs;
        let cz = (((pz - min.z) / csize.z).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        for iy in 0..ny {
            let py = min.y + iy as f32 * vs;
            let cy = (((py - min.y) / csize.y).floor() as isize).clamp(0, cdim as isize - 1) as usize;
            let bucket = &yz_buckets[iz * ny + iy];
            let row_off = (iz * ny + iy) * nx;

            for ix in 0..nx {
                let idx = row_off + ix;
                let is_near = near_surface[idx];
                if !is_near && bucket.is_empty() {
                    // Fast O(1) skip for empty exterior space
                    continue;
                }

                let px = min.x + ix as f32 * vs;
                let p = Vec3::new(px, py, pz);

                // Inside/outside via normal-signed +X ray winding (solid union on overlapping shells)
                let mut winding = 0i32;
                for &ti in bucket {
                    let (tri, tri_n) = &tris[ti];
                    if ray_triangle_intersect(p, ray_dir, tri[0], tri[1], tri[2]).is_some() {
                        if tri_n.dot(ray_dir) >= 0.0 {
                            winding += 1;
                        } else {
                            winding -= 1;
                        }
                    }
                }
                let inside = winding > 0;

                if !is_near {
                    sdf[idx] = if inside { -far_dist } else { far_dist };
                    continue;
                }

                // Closest distance using coarse 3D neighborhood
                let cx = (((px - min.x) / csize.x).floor() as isize).clamp(0, cdim as isize - 1) as usize;
                let mut best_d2 = f32::INFINITY;
                stamp = stamp.wrapping_add(1).max(1);
                for dz in -1isize..=1 {
                    let ncz = cz as isize + dz;
                    if ncz < 0 || ncz >= cdim as isize {
                        continue;
                    }
                    for dy in -1isize..=1 {
                        let ncy = cy as isize + dy;
                        if ncy < 0 || ncy >= cdim as isize {
                            continue;
                        }
                        for dx in -1isize..=1 {
                            let ncx = cx as isize + dx;
                            if ncx < 0 || ncx >= cdim as isize {
                                continue;
                            }
                            for &ti in &coarse_cells[((ncz as usize) * cdim + (ncy as usize)) * cdim + (ncx as usize)] {
                                if checked[ti] == stamp {
                                    continue;
                                }
                                checked[ti] = stamp;
                                let tri = &tris[ti].0;
                                let cp = closest_point_on_triangle(p, tri[0], tri[1], tri[2]);
                                let d2 = cp.distance_sq(p);
                                if d2 < best_d2 {
                                    best_d2 = d2;
                                }
                            }
                        }
                    }
                }
                let dist = if best_d2.is_finite() {
                    best_d2.sqrt()
                } else {
                    far_dist
                };
                sdf[idx] = if inside { -dist } else { dist };
            }
        }
    }

    // Blend the implicit surface before extraction so seams between overlapping
    // pieces round over. Taubin smoothing after extraction preserves more volume.
    if blend_iterations > 0 {
        let mut scratch = vec![0.0; sdf.len()];
        for _ in 0..blend_iterations.min(8) {
            for (stride, count) in [(1, nx), (nx, ny), (nx * ny, nz)] {
                for (index, value) in scratch.iter_mut().enumerate() {
                    let axis_position = index / stride % count;
                    let prev = if axis_position > 0 { index - stride } else { index };
                    let next = if axis_position + 1 < count { index + stride } else { index };
                    *value = (sdf[prev] + 2.0 * sdf[index] + sdf[next]) * 0.25;
                }
                std::mem::swap(&mut sdf, &mut scratch);
            }
        }
    }
    let sdf_at = |x: usize, y: usize, z: usize| -> f32 { sdf[(z * ny + y) * nx + x] };

    // Surface Nets: 1 vertex per active cell
    let cnx = nx - 1;
    let cny = ny - 1;
    let cnz = nz - 1;
    let mut cell_verts: Vec<Option<VertId>> = vec![None; cnx * cny * cnz];
    let mut new_bm = BMesh::new();
    new_bm.select_mode = bm.select_mode;

    const CUBE_EDGES: [(usize, usize); 12] = [
        (0, 1), (2, 3), (4, 5), (6, 7),
        (0, 2), (1, 3), (4, 6), (5, 7),
        (0, 4), (1, 5), (2, 6), (3, 7),
    ];

    for cz in 0..cnz {
        for cy in 0..cny {
            for cx in 0..cnx {
                let mut corners = [Vec3::ZERO; 8];
                let mut vals = [0.0f32; 8];
                let mut mask = 0u8;
                for i in 0..8 {
                    let ox = i & 1;
                    let oy = (i >> 1) & 1;
                    let oz = (i >> 2) & 1;
                    let gx = cx + ox;
                    let gy = cy + oy;
                    let gz = cz + oz;
                    corners[i] = min + Vec3::new(gx as f32 * vs, gy as f32 * vs, gz as f32 * vs);
                    let v = sdf_at(gx, gy, gz);
                    vals[i] = v;
                    if v < 0.0 {
                        mask |= 1 << i;
                    }
                }
                if mask == 0 || mask == 0xFF {
                    continue;
                }

                let mut sum = Vec3::ZERO;
                let mut crossings = 0usize;
                for &(a, b) in &CUBE_EDGES {
                    if (vals[a] < 0.0) != (vals[b] < 0.0) {
                        let denom = vals[a] - vals[b];
                        let t = if denom.abs() > 1e-7 {
                            (vals[a] / denom).clamp(0.0, 1.0)
                        } else {
                            0.5
                        };
                        sum += corners[a].lerp(corners[b], t);
                        crossings += 1;
                    }
                }
                if crossings > 0 {
                    let vid = new_bm.add_vert(sum / crossings as f32);
                    cell_verts[(cz * cny + cy) * cnx + cx] = Some(vid);
                }
            }
        }
    }

    let cell_v = |x: usize, y: usize, z: usize| -> Option<VertId> {
        cell_verts[(z * cny + y) * cnx + x]
    };

    // Emit quads across sign-changing grid edges
    for cz in 1..cnz {
        for cy in 1..cny {
            for cx in 0..cnx {
                let d0 = sdf_at(cx, cy, cz);
                let d1 = sdf_at(cx + 1, cy, cz);
                if (d0 < 0.0) != (d1 < 0.0) {
                    if let (Some(v0), Some(v1), Some(v2), Some(v3)) = (
                        cell_v(cx, cy - 1, cz - 1),
                        cell_v(cx, cy, cz - 1),
                        cell_v(cx, cy, cz),
                        cell_v(cx, cy - 1, cz),
                    ) {
                        let quad = if d0 < 0.0 {
                            [v0, v1, v2, v3]
                        } else {
                            [v0, v3, v2, v1]
                        };
                        let _ = new_bm.add_face(&quad);
                    }
                }
            }
        }
    }
    for cz in 1..cnz {
        for cy in 0..cny {
            for cx in 1..cnx {
                let d0 = sdf_at(cx, cy, cz);
                let d1 = sdf_at(cx, cy + 1, cz);
                if (d0 < 0.0) != (d1 < 0.0) {
                    if let (Some(v0), Some(v1), Some(v2), Some(v3)) = (
                        cell_v(cx - 1, cy, cz - 1),
                        cell_v(cx - 1, cy, cz),
                        cell_v(cx, cy, cz),
                        cell_v(cx, cy, cz - 1),
                    ) {
                        let quad = if d0 < 0.0 {
                            [v0, v1, v2, v3]
                        } else {
                            [v0, v3, v2, v1]
                        };
                        let _ = new_bm.add_face(&quad);
                    }
                }
            }
        }
    }
    for cz in 0..cnz {
        for cy in 1..cny {
            for cx in 1..cnx {
                let d0 = sdf_at(cx, cy, cz);
                let d1 = sdf_at(cx, cy, cz + 1);
                if (d0 < 0.0) != (d1 < 0.0) {
                    if let (Some(v0), Some(v1), Some(v2), Some(v3)) = (
                        cell_v(cx - 1, cy - 1, cz),
                        cell_v(cx, cy - 1, cz),
                        cell_v(cx, cy, cz),
                        cell_v(cx - 1, cy, cz),
                    ) {
                        let quad = if d0 < 0.0 {
                            [v0, v1, v2, v3]
                        } else {
                            [v0, v3, v2, v1]
                        };
                        let _ = new_bm.add_face(&quad);
                    }
                }
            }
        }
    }

    // Optional Taubin smoothing to remove subtle voxel stepping while preserving volume
    let iters = smooth_iterations.min(10);
    for _ in 0..iters {
        taubin_step(&mut new_bm, 0.45);
        taubin_step(&mut new_bm, -0.47);
    }

    // Preserve smooth shading if original mesh was mostly smooth
    let was_smooth = bm.faces.iter().flatten().any(|f| f.smooth);
    if was_smooth {
        for f in new_bm.faces.iter_mut().flatten() {
            f.smooth = true;
        }
    }

    let stats = new_bm.stats();
    if stats.faces == 0 {
        return Err("Voxel remesh produced an empty mesh; try a smaller voxel_size or a closed mesh".into());
    }
    new_bm.recompute_normals();
    *bm = new_bm;
    Ok((stats.vertices, stats.faces))
}

fn taubin_step(bm: &mut BMesh, factor: f32) {
    let vids = bm.vert_ids();
    let mut updates = Vec::with_capacity(vids.len());
    for &vid in &vids {
        let Some(v) = bm.vert(vid) else { continue };
        let mut sum = Vec3::ZERO;
        let mut cnt = 0usize;
        let mut seen = HashSet::new();
        for &eid in &v.edges {
            if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                if seen.insert(ov) {
                    if let Some(nb) = bm.vert(ov) {
                        sum += nb.pos;
                        cnt += 1;
                    }
                }
            }
        }
        if cnt > 0 {
            let avg = sum / cnt as f32;
            updates.push((vid, v.pos + (avg - v.pos) * factor));
        }
    }
    for (vid, np) in updates {
        if let Some(v) = bm.vert_mut(vid) {
            v.pos = np;
        }
    }
}

/// Projects vertices of `bm` onto the closest surface points of `target_bm` + `offset`.
pub fn shrinkwrap_to_mesh(
    bm: &mut BMesh,
    target_bm: &BMesh,
    target_to_local: &Mat4,
    offset: f32,
    only_selected: bool,
) -> Result<usize, String> {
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
