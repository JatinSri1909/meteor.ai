use super::*;
/// Subdivides long edges and collapses tiny edges inside the dab radius.
/// Normalized triangle shape quality in `[0, 1]` (`1.0` = equilateral, `< 0.15` = sliver).
#[inline]
pub(super) fn tri_quality(a: Vec3, b: Vec3, c: Vec3) -> f32 {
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

pub(super) fn dyntopo_remesh_dab(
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

pub(super) fn dyntopo_subdivide_dab(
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

pub(super) fn dyntopo_collapse_dab(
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
            let Some(e) = bm.edge(eid).cloned() else {
                continue;
            };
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
                    if fverts[0] == v1 || fverts[0] == v2 {
                        mid_pos
                    } else {
                        old_p[0]
                    },
                    if fverts[1] == v1 || fverts[1] == v2 {
                        mid_pos
                    } else {
                        old_p[1]
                    },
                    if fverts[2] == v1 || fverts[2] == v2 {
                        mid_pos
                    } else {
                        old_p[2]
                    },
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
                let Some(f) = bm.face(fid).cloned() else {
                    continue;
                };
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
pub(super) fn dyntopo_flip_sliver_edges(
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
        let Some(e) = bm.edge(eid).cloned() else {
            continue;
        };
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
        let Some(pos1) = fv1.iter().position(|&v| v == v1) else {
            continue;
        };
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

        let Some(f1_meta) = bm.face(f1).cloned() else {
            continue;
        };
        let Some(f2_meta) = bm.face(f2).cloned() else {
            continue;
        };
        let uvs1 = bm.face_uvs(f1);
        let uvs2 = bm.face_uvs(f2);
        let uv_of = |vid: VertId| -> math::Vec2 {
            if let Some(i) = fv1.iter().position(|&v| v == vid) {
                uvs1.get(i).copied().unwrap_or(math::Vec2::ZERO)
            } else if let Some(i) = fv2.iter().position(|&v| v == vid) {
                uvs2.get(i).copied().unwrap_or(math::Vec2::ZERO)
            } else {
                math::Vec2::ZERO
            }
        };
        let (uva, uvb, uvc, uvd) = (uv_of(a), uv_of(b), uv_of(c), uv_of(d));

        bm.remove_face(f1, false);
        bm.remove_face(f2, false);
        bm.remove_edge(eid, false);
        if let Ok(nfid1) = bm.add_face_with_uvs(
            &[a, d, c],
            &[uva, uvd, uvc],
            f1_meta.material_index,
            f1_meta.smooth,
        ) {
            if let Some(nf) = bm.face_mut(nfid1) {
                nf.face_group = f1_meta.face_group;
            }
        }
        if let Ok(nfid2) = bm.add_face_with_uvs(
            &[d, b, c],
            &[uvd, uvb, uvc],
            f2_meta.material_index,
            f2_meta.smooth,
        ) {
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
pub(super) fn dyntopo_relax_slivers(bm: &mut BMesh, dab: Vec3, radius: f32, symmetry_x: bool) {
    let r2 = radius * radius * 1.44;
    for _ in 0..2 {
        let mut sliver_verts: HashMap<VertId, f32> = HashMap::new();
        for fid in bm.face_ids() {
            let fv = bm.face_verts(fid);
            if fv.len() != 3 {
                continue;
            }
            let (Some(a), Some(b), Some(c)) = (bm.vert(fv[0]), bm.vert(fv[1]), bm.vert(fv[2]))
            else {
                continue;
            };
            if a.pos.distance_sq(dab) > r2
                && b.pos.distance_sq(dab) > r2
                && c.pos.distance_sq(dab) > r2
            {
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
                let (Some(p0), Some(p1), Some(p2)) =
                    (bm.vert(fv[0]), bm.vert(fv[1]), bm.vert(fv[2]))
                else {
                    continue;
                };
                let old_n = (p1.pos - p0.pos).cross(p2.pos - p0.pos);
                let q0 = if fv[0] == vid { np } else { p0.pos };
                let q1 = if fv[1] == vid { np } else { p1.pos };
                let q2 = if fv[2] == vid { np } else { p2.pos };
                let new_n = (q1 - q0).cross(q2 - q0);
                if new_n.length_sq() < 1e-12
                    || (old_n.length_sq() > 1e-10 && new_n.dot(old_n) <= 0.0)
                {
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
