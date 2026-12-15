use super::*;
/// Inserts `cuts` edge loops across the quad strip defined by `seed_edge` (or closest edge to `near_point`).
pub fn loop_cut(
    bm: &mut BMesh,
    seed_edge: Option<u32>,
    near_point: Option<[f32; 3]>,
    cuts: usize,
    slide: f32,
) -> Result<SelectionSummary, String> {
    let n_cuts = cuts.clamp(1, 32);
    let seed = if let Some(eid) = seed_edge {
        EdgeId(eid)
    } else if let Some(pt) = near_point {
        let target = Vec3::from_array(pt);
        bm.edge_ids()
            .into_iter()
            .min_by(|&a, &b| {
                let ea = bm.edge(a).unwrap();
                let eb = bm.edge(b).unwrap();
                let ma = (bm.vert(ea.v1).unwrap().pos + bm.vert(ea.v2).unwrap().pos) * 0.5;
                let mb = (bm.vert(eb.v1).unwrap().pos + bm.vert(eb.v2).unwrap().pos) * 0.5;
                ma.distance_sq(target).total_cmp(&mb.distance_sq(target))
            })
            .ok_or("Mesh has no edges")?
    } else {
        bm.edge_ids()
            .into_iter()
            .find(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
            .ok_or("Specify seed_edge, near_point, or select an edge for loop_cut")?
    };

    let ring = collect_edge_ring(bm, seed);
    if ring.is_empty() {
        return Err("Invalid seed edge for loop_cut".into());
    }

    // Collect all quad faces along the ring BEFORE splitting edges
    let mut ring_quads: HashSet<FaceId> = HashSet::new();
    for &eid in &ring {
        for fid in bm.edge_faces(eid) {
            if bm.face_verts(fid).len() == 4 {
                ring_quads.insert(fid);
            }
        }
    }

    // Record consistent orientation across the ring so `slide` shifts the entire loop uniformly!
    let mut edge_dir: HashMap<EdgeId, (VertId, VertId)> = HashMap::new();
    if let Some(e0) = bm.edge(seed) {
        edge_dir.insert(seed, (e0.v1, e0.v2));
    }
    // BFS propagate orientation across quads
    let mut queue = std::collections::VecDeque::new();
    queue.push_back(seed);
    while let Some(eid) = queue.pop_front() {
        let (va, vb) = edge_dir[&eid];
        for fid in bm.edge_faces(eid) {
            if !ring_quads.contains(&fid) {
                continue;
            }
            let fverts = bm.face_verts(fid);
            let fedges = bm.face_edges(fid);
            if let Some(pos) = fedges.iter().position(|&x| x == eid) {
                let opp_eid = fedges[(pos + 2) % 4];
                if let std::collections::hash_map::Entry::Vacant(entry) = edge_dir.entry(opp_eid) {
                    // Check winding of eid vs opp_eid in quad [0,1,2,3]:
                    // edge[0] = (0->1), edge[2] = (2->3). Opposite has reversed winding (3->2 matches 0->1)!
                    let cur_v_start = fverts[pos];
                    let opp_v_start = fverts[(pos + 2) % 4];
                    let opp_v_end = fverts[(pos + 3) % 4];
                    let aligned = if cur_v_start == va {
                        (opp_v_end, opp_v_start)
                    } else {
                        (opp_v_start, opp_v_end)
                    };
                    let _ = vb;
                    entry.insert(aligned);
                    queue.push_back(opp_eid);
                }
            }
        }
    }

    // Split each ring edge into `n_cuts + 1` pieces and store the `n_cuts` newly inserted verts ordered from start->end
    let slide_clamped = slide.clamp(-0.95, 0.95);
    let mut edge_split_verts: HashMap<EdgeId, Vec<VertId>> = HashMap::new();
    for &eid in &ring {
        let (v_start, v_end) = edge_dir.get(&eid).copied().unwrap_or_else(|| {
            let e = bm.edge(eid).unwrap();
            (e.v1, e.v2)
        });

        let mut split_vs = Vec::with_capacity(n_cuts);
        let mut cur_eid = eid;
        let mut prev_t = 0.0f32;
        for c in 0..n_cuts {
            let base_t = (c + 1) as f32 / (n_cuts + 1) as f32;
            let shifted_t = if slide_clamped >= 0.0 {
                base_t + (1.0 - base_t) * slide_clamped * 0.5
            } else {
                base_t * (1.0 + slide_clamped * 0.5)
            };
            let local_t = ((shifted_t - prev_t) / (1.0 - prev_t)).clamp(0.01, 0.99);
            // Note: split_edge interpolates from edge.v1 to edge.v2!
            let e_data = bm.edge(cur_eid).unwrap();
            let forward = e_data.v1 == v_start || (c > 0 && e_data.v2 == v_end);
            let t_for_split = if forward { local_t } else { 1.0 - local_t };
            let (mid_v, e_a, e_b) = bm.split_edge(cur_eid, t_for_split)?;
            split_vs.push(mid_v);
            cur_eid = if forward { e_b } else { e_a };
            prev_t = shifted_t;
        }
        edge_split_verts.insert(eid, split_vs);
    }

    // Now split every quad face in `ring_quads` across matching split vertex pairs!
    let mut new_loop_edges = Vec::new();
    for fid in ring_quads {
        // Find the two original edges of `fid` that were in `ring`
        // Note: `fid` now has 4 + 2*n_cuts vertices! Let's find the two `edge_split_verts` chains on `fid`'s boundary.
        let mut chains: Vec<(usize, Vec<VertId>)> = Vec::new();
        let fverts = bm.face_verts(fid);
        for (&orig_eid, split_vs) in &edge_split_verts {
            if let Some(pos0) = fverts.iter().position(|&v| v == split_vs[0]) {
                chains.push((pos0, split_vs.clone()));
                let _ = orig_eid;
            }
        }
        if chains.len() != 2 {
            continue;
        }
        // Align orientation along face boundary: chain1 goes forward around face, chain2 goes backward (opposite)!
        let c1 = &chains[0].1;
        let mut c2 = chains[1].1.clone();
        // Check whether c1[0] -> c1[last] moves in opposite direction to c2[0] -> c2[last] along `fverts`
        // Because `edge_dir` gave c1 and c2 the SAME ring direction, along the quad's CCW perimeter one goes forward and the other goes backward,
        // meaning c1[0] matches c2[0]! Wait: let's verify!
        // In quad [0, 1, 2, 3]: edge0 is 0->1, edge2 is 3->2 (in same ring direction!).
        // On perimeter: 0 -> c1[0] -> ... -> 1 -> 2 -> c2[last] -> ... -> c2[0] -> 3.
        // YES! c1[k] connects directly across to c2[k]!
        // Let's double check by checking if c1[0] and c2[0] are on the same end (adjacent to the non-ring edge 3->0):
        let p_c1_0 = fverts.iter().position(|&v| v == c1[0]).unwrap();
        let p_c2_0 = fverts.iter().position(|&v| v == c2[0]).unwrap();
        let n_fv = fverts.len();
        // If `c1` goes 0->1, then `fverts[(p_c1_0 + n_fv - 1) % n_fv]` is 0, and `fverts[(p_c2_0 + 1) % n_fv]` is 3 (connected to 0!).
        // Check if `edge_dir` was unknown (non-BFS fallback): compare distance!
        if c1.len() == 1 {
            // Only 1 cut, no ambiguity!
        } else {
            let p_c1_1 = fverts.iter().position(|&v| v == c1[1]).unwrap();
            let c1_fwd = (p_c1_0 + 1) % n_fv == p_c1_1;
            let p_c2_1 = fverts.iter().position(|&v| v == c2[1]).unwrap();
            let c2_fwd = (p_c2_0 + 1) % n_fv == p_c2_1;
            if c1_fwd == c2_fwd {
                c2.reverse();
            }
        }

        let mut curr_fid = fid;
        for k in 0..n_cuts {
            let va = c1[k];
            let vb = c2[k];
            if let Ok((f1, f2, chord)) = bm.split_face(curr_fid, va, vb) {
                new_loop_edges.push(chord);
                // Pick whichever sub-face still contains the remaining cuts (if k+1 < n_cuts)
                if k + 1 < n_cuts {
                    let next_v = c1[k + 1];
                    curr_fid = if bm.face_verts(f1).contains(&next_v) {
                        f1
                    } else {
                        f2
                    };
                }
            }
        }
    }

    clear_selection(bm);
    for eid in new_loop_edges {
        if let Some(e) = bm.edge_mut(eid) {
            e.select = true;
        }
    }
    bm.select_mode = SelectMode::Edge;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

pub fn subdivide(bm: &mut BMesh, cuts: usize, smoothness: f32) -> Result<SelectionSummary, String> {
    let n_cuts = cuts.clamp(1, 8);
    let sel_faces: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&fid| bm.face(fid).map(|f| f.select).unwrap_or(false))
        .collect();
    if sel_faces.is_empty() {
        return Err("No faces selected for subdivide".into());
    }

    let sel_set: HashSet<FaceId> = sel_faces.iter().copied().collect();
    // Collect unique edges of selected faces
    let mut target_edges = HashSet::new();
    for &fid in &sel_faces {
        for eid in bm.face_edges(fid) {
            target_edges.insert(eid);
        }
    }

    struct OrigFaceInfo {
        corners: Vec<VertId>,
        uvs: Vec<Vec2>,
        mat: usize,
        smooth: bool,
        group: Option<String>,
        normal: Vec3,
    }
    let mut face_infos = Vec::with_capacity(sel_faces.len());
    for &fid in &sel_faces {
        let f = bm.face(fid).unwrap().clone();
        face_infos.push((
            fid,
            OrigFaceInfo {
                corners: bm.face_verts(fid),
                uvs: bm.face_uvs(fid),
                mat: f.material_index,
                smooth: f.smooth,
                group: f.face_group,
                normal: f.normal,
            },
        ));
    }

    // Split each target edge into `n_cuts + 1` sub-segments, caching `(v_a, v_b) -> vec of intermediate verts`
    let mut edge_mids: HashMap<(u32, u32), Vec<VertId>> = HashMap::new();
    for eid in target_edges {
        let e = bm.edge(eid).unwrap().clone();
        let p1 = bm.vert(e.v1).unwrap().pos;
        let p2 = bm.vert(e.v2).unwrap().pos;
        let n1 = bm.vert(e.v1).unwrap().normal;
        let n2 = bm.vert(e.v2).unwrap().normal;
        let edge_len = p1.distance(p2);

        let mut mids = Vec::with_capacity(n_cuts);
        let mut cur_eid = eid;
        for c in 0..n_cuts {
            let t_total = (c + 1) as f32 / (n_cuts + 1) as f32;
            let prev_t = c as f32 / (n_cuts + 1) as f32;
            let local_t = (t_total - prev_t) / (1.0 - prev_t);
            let cur_e = bm.edge(cur_eid).unwrap();
            let forward = cur_e.v1 == e.v1 || (c > 0 && cur_e.v2 == e.v2);
            let t_split = if forward { local_t } else { 1.0 - local_t };
            let (mv, ea, eb) = bm.split_edge(cur_eid, t_split)?;
            if smoothness > 0.0 {
                // Bulge slightly outward along average normal
                let avg_n = (n1 + n2).normalized_or(Vec3::Z);
                let bulge = (t_total * std::f32::consts::PI).sin() * edge_len * 0.15 * smoothness;
                bm.vert_mut(mv).unwrap().pos += avg_n * bulge;
            }
            mids.push(mv);
            cur_eid = if forward { eb } else { ea };
        }
        edge_mids.insert((e.v1.0, e.v2.0), mids.clone());
        mids.reverse();
        edge_mids.insert((e.v2.0, e.v1.0), mids);
    }

    let mut created_faces = Vec::new();
    let step_n = n_cuts + 1;

    for (fid, info) in face_infos {
        let k = info.corners.len();
        if k == 4 {
            // Build (step_n + 1) x (step_n + 1) quad grid
            let c0 = info.corners[0];
            let c1 = info.corners[1];
            let c2 = info.corners[2];
            let c3 = info.corners[3];

            let bot = edge_mids[&(c0.0, c1.0)].clone(); // length n_cuts, c0->c1
            let right = edge_mids[&(c1.0, c2.0)].clone(); // c1->c2
            let top = edge_mids[&(c3.0, c2.0)].clone(); // c3->c2
            let left = edge_mids[&(c0.0, c3.0)].clone(); // c0->c3

            let mut grid = vec![vec![VertId(0); step_n + 1]; step_n + 1];
            grid[0][0] = c0;
            grid[0][step_n] = c1;
            grid[step_n][step_n] = c2;
            grid[step_n][0] = c3;
            for i in 1..step_n {
                grid[0][i] = bot[i - 1];
                grid[step_n][i] = top[i - 1];
                grid[i][0] = left[i - 1];
                grid[i][step_n] = right[i - 1];
            }

            let p0 = bm.vert(c0).unwrap().pos;
            let p1 = bm.vert(c1).unwrap().pos;
            let p2 = bm.vert(c2).unwrap().pos;
            let p3 = bm.vert(c3).unwrap().pos;
            let diag = p0.distance(p2);

            for (iy_idx, row) in grid[1..step_n].iter_mut().enumerate() {
                let v_t = (iy_idx + 1) as f32 / step_n as f32;
                for (ix_idx, cell) in row[1..step_n].iter_mut().enumerate() {
                    let u_t = (ix_idx + 1) as f32 / step_n as f32;
                    let pos = p0.lerp(p1, u_t).lerp(p3.lerp(p2, u_t), v_t)
                        + info.normal
                            * ((u_t * std::f32::consts::PI).sin()
                                * (v_t * std::f32::consts::PI).sin()
                                * diag
                                * 0.12
                                * smoothness);
                    *cell = bm.add_vert(pos);
                }
            }

            bm.remove_face(fid, false);

            for iy in 0..step_n {
                let v0 = iy as f32 / step_n as f32;
                let v1 = (iy + 1) as f32 / step_n as f32;
                for ix in 0..step_n {
                    let u0 = ix as f32 / step_n as f32;
                    let u1 = (ix + 1) as f32 / step_n as f32;
                    let uv00 = info.uvs[0]
                        .lerp(info.uvs[1], u0)
                        .lerp(info.uvs[3].lerp(info.uvs[2], u0), v0);
                    let uv10 = info.uvs[0]
                        .lerp(info.uvs[1], u1)
                        .lerp(info.uvs[3].lerp(info.uvs[2], u1), v0);
                    let uv11 = info.uvs[0]
                        .lerp(info.uvs[1], u1)
                        .lerp(info.uvs[3].lerp(info.uvs[2], u1), v1);
                    let uv01 = info.uvs[0]
                        .lerp(info.uvs[1], u0)
                        .lerp(info.uvs[3].lerp(info.uvs[2], u0), v1);
                    if let Ok(nf) = bm.add_face_with_uvs(
                        &[
                            grid[iy][ix],
                            grid[iy][ix + 1],
                            grid[iy + 1][ix + 1],
                            grid[iy + 1][ix],
                        ],
                        &[uv00, uv10, uv11, uv01],
                        info.mat,
                        info.smooth,
                    ) {
                        if let Some(f) = bm.face_mut(nf) {
                            f.face_group.clone_from(&info.group);
                        }
                        created_faces.push(nf);
                    }
                }
            }
        } else {
            // General n-gon / triangle: split into quads around center vertex (when n_cuts == 1) or fan
            let pts: Vec<Vec3> = info
                .corners
                .iter()
                .map(|&v| bm.vert(v).unwrap().pos)
                .collect();
            let center_pos = polygon_centroid(&pts);
            let center_v = bm.add_vert(center_pos);
            let center_uv = info.uvs.iter().fold(Vec2::ZERO, |a, b| a + *b) * (1.0 / k as f32);

            let fverts_now = bm.face_verts(fid);
            let fuvs_now = bm.face_uvs(fid);
            bm.remove_face(fid, false);

            // Create quad per original corner when n_cuts == 1, or triangles from boundary verts to center
            if n_cuts == 1 {
                for i in 0..k {
                    let corner = info.corners[i];
                    let next_c = info.corners[(i + 1) % k];
                    let prev_c = info.corners[(i + k - 1) % k];
                    let mid_next = edge_mids[&(corner.0, next_c.0)][0];
                    let mid_prev = edge_mids[&(prev_c.0, corner.0)][0];
                    if let Ok(nf) = bm.add_face_with_uvs(
                        &[corner, mid_next, center_v, mid_prev],
                        &[info.uvs[i], info.uvs[i], center_uv, info.uvs[i]],
                        info.mat,
                        info.smooth,
                    ) {
                        created_faces.push(nf);
                    }
                }
            } else {
                let m = fverts_now.len();
                for i in 0..m {
                    let j = (i + 1) % m;
                    if let Ok(nf) = bm.add_face_with_uvs(
                        &[fverts_now[i], fverts_now[j], center_v],
                        &[fuvs_now[i], fuvs_now[j], center_uv],
                        info.mat,
                        info.smooth,
                    ) {
                        created_faces.push(nf);
                    }
                }
            }
        }
    }

    let _ = sel_set;
    clear_selection(bm);
    for fid in created_faces {
        if let Some(f) = bm.face_mut(fid) {
            f.select = true;
        }
    }
    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

// ============================================================================
// Edge Slide & Vertex Slide
// ============================================================================

/// Slides selected edges along their adjacent non-selected rail edges without distorting the silhouette.
pub fn edge_slide(bm: &mut BMesh, factor: f32, clamp: bool) -> Result<SelectionSummary, String> {
    let f = if clamp {
        factor.clamp(-1.0, 1.0)
    } else {
        factor
    };
    let sel_edges: HashSet<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();
    if sel_edges.is_empty() {
        return Err("No edges selected for edge_slide".into());
    }

    let mut sel_verts: HashSet<VertId> = HashSet::new();
    let mut adj_sel: HashMap<VertId, Vec<VertId>> = HashMap::new();
    for &eid in &sel_edges {
        let Some(e) = bm.edge(eid) else { continue };
        sel_verts.insert(e.v1);
        sel_verts.insert(e.v2);
        adj_sel.entry(e.v1).or_default().push(e.v2);
        adj_sel.entry(e.v2).or_default().push(e.v1);
    }

    // For each vertex, find its two most-opposite non-selected rail neighbors: (pos_rail, neg_rail)
    let mut rails: HashMap<VertId, (Option<VertId>, Option<VertId>)> = HashMap::new();
    for &vid in &sel_verts {
        let Some(v) = bm.vert(vid) else { continue };
        let non_sel: Vec<VertId> = v
            .edges
            .iter()
            .filter(|eid| !sel_edges.contains(eid))
            .filter_map(|&eid| bm.edge(eid).and_then(|e| e.other_vert(vid)))
            .collect();
        if non_sel.is_empty() {
            continue;
        }
        if non_sel.len() == 1 {
            rails.insert(vid, (Some(non_sel[0]), None));
        } else {
            let mut best_pair = (non_sel[0], non_sel[1]);
            let mut min_dot = f32::INFINITY;
            for i in 0..non_sel.len() {
                let d1 = (bm.vert(non_sel[i]).unwrap().pos - v.pos).normalized_or(Vec3::X);
                for j in (i + 1)..non_sel.len() {
                    let d2 = (bm.vert(non_sel[j]).unwrap().pos - v.pos).normalized_or(Vec3::Y);
                    let dp = d1.dot(d2);
                    if dp < min_dot {
                        min_dot = dp;
                        best_pair = (non_sel[i], non_sel[j]);
                    }
                }
            }
            rails.insert(vid, (Some(best_pair.0), Some(best_pair.1)));
        }
    }

    // Propagate consistent positive-side rail direction across connected selected edge chains
    let mut visited = HashSet::new();
    let mut oriented: HashMap<VertId, (Option<VertId>, Option<VertId>)> = HashMap::new();
    let vert_list: Vec<VertId> = sel_verts.iter().copied().collect();
    for start in vert_list {
        if visited.contains(&start) || !rails.contains_key(&start) {
            continue;
        }
        let mut queue = std::collections::VecDeque::new();
        visited.insert(start);
        oriented.insert(start, rails[&start]);
        queue.push_back(start);

        while let Some(cur) = queue.pop_front() {
            let cur_pos = bm.vert(cur).unwrap().pos;
            let (c_pos_v, c_neg_v) = oriented[&cur];
            let cur_dir = match (c_pos_v, c_neg_v) {
                (Some(pv), _) => (bm.vert(pv).unwrap().pos - cur_pos).normalized_or(Vec3::Z),
                (None, Some(nv)) => (cur_pos - bm.vert(nv).unwrap().pos).normalized_or(Vec3::Z),
                _ => Vec3::Z,
            };

            if let Some(nbs) = adj_sel.get(&cur) {
                for &nb in nbs {
                    if visited.contains(&nb) {
                        continue;
                    }
                    let Some(&(r0, r1)) = rails.get(&nb) else {
                        continue;
                    };
                    let nb_pos = bm.vert(nb).unwrap().pos;
                    let d0 = r0
                        .map(|v| (bm.vert(v).unwrap().pos - nb_pos).normalized_or(Vec3::ZERO))
                        .unwrap_or(Vec3::ZERO);
                    let d1 = r1
                        .map(|v| (bm.vert(v).unwrap().pos - nb_pos).normalized_or(Vec3::ZERO))
                        .unwrap_or(Vec3::ZERO);
                    let pair = if d1.dot(cur_dir) > d0.dot(cur_dir) {
                        (r1, r0)
                    } else {
                        (r0, r1)
                    };
                    visited.insert(nb);
                    oriented.insert(nb, pair);
                    queue.push_back(nb);
                }
            }
        }
    }

    let mut updates = Vec::new();
    for (vid, (pos_v, neg_v)) in oriented {
        let p = bm.vert(vid).unwrap().pos;
        let target = if f >= 0.0 { pos_v } else { neg_v };
        if let Some(tv) = target {
            let tp = bm.vert(tv).unwrap().pos;
            updates.push((vid, p + (tp - p) * f.abs()));
        } else if let Some(ov) = if f >= 0.0 { neg_v } else { pos_v } {
            // Extrapolate opposite if only one rail exists and not clamped
            if !clamp {
                let op = bm.vert(ov).unwrap().pos;
                updates.push((vid, p - (op - p) * f.abs()));
            }
        }
    }
    for (vid, np) in updates {
        if let Some(v) = bm.vert_mut(vid) {
            v.pos = np;
        }
    }
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

/// Slides selected vertices strictly along their incident edges (optionally guided by `direction`).
pub fn vert_slide(
    bm: &mut BMesh,
    factor: f32,
    clamp: bool,
    direction: Option<[f32; 3]>,
) -> Result<SelectionSummary, String> {
    let f = if clamp {
        factor.clamp(-1.0, 1.0)
    } else {
        factor
    };
    let sel_verts: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&vid| bm.vert(vid).map(|v| v.select).unwrap_or(false))
        .collect();
    if sel_verts.is_empty() {
        return Err("No vertices selected for vert_slide".into());
    }
    let dir_hint = direction.map(|d| Vec3::from_array(d).normalized_or(Vec3::X));

    let mut updates = Vec::new();
    for vid in sel_verts {
        let Some(v) = bm.vert(vid) else { continue };
        let nbs: Vec<VertId> = v
            .edges
            .iter()
            .filter_map(|&eid| bm.edge(eid).and_then(|e| e.other_vert(vid)))
            .collect();
        if nbs.is_empty() {
            continue;
        }
        let chosen = if let Some(hint) = dir_hint {
            let target_dir = if f >= 0.0 { hint } else { -hint };
            nbs.into_iter().max_by(|&a, &b| {
                let da = (bm.vert(a).unwrap().pos - v.pos)
                    .normalized_or(Vec3::ZERO)
                    .dot(target_dir);
                let db = (bm.vert(b).unwrap().pos - v.pos)
                    .normalized_or(Vec3::ZERO)
                    .dot(target_dir);
                da.total_cmp(&db)
            })
        } else if f >= 0.0 {
            Some(nbs[0])
        } else {
            Some(*nbs.last().unwrap())
        };
        if let Some(tv) = chosen {
            let tp = bm.vert(tv).unwrap().pos;
            updates.push((vid, v.pos + (tp - v.pos) * f.abs()));
        }
    }
    for (vid, np) in updates {
        if let Some(v) = bm.vert_mut(vid) {
            v.pos = np;
        }
    }
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}
