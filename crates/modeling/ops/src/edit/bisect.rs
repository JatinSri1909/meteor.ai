use super::*;
pub fn bisect_mesh(
    bm: &mut BMesh,
    plane_co: [f32; 3],
    plane_no: [f32; 3],
    clear_inner: bool,
    clear_outer: bool,
    fill: bool,
    only_selected: bool,
) -> Result<SelectionSummary, String> {
    let p0 = Vec3::from_array(plane_co);
    let n = Vec3::from_array(plane_no).normalized();
    if n.length_sq() < 1e-8 {
        return Err("Bisect plane normal cannot be zero".into());
    }
    let eps = 1e-5f32;

    let scoped_faces: HashSet<FaceId> = if only_selected {
        bm.face_ids()
            .into_iter()
            .filter(|&fid| bm.face(fid).map(|f| f.select).unwrap_or(false))
            .collect()
    } else {
        bm.face_ids().into_iter().collect()
    };
    if scoped_faces.is_empty() {
        return Err("No faces in scope for bisect".into());
    }

    // Collect edges belonging to scoped faces
    let mut scoped_edges = HashSet::new();
    for &fid in &scoped_faces {
        for eid in bm.face_edges(fid) {
            scoped_edges.insert(eid);
        }
    }

    let mut cut_verts: HashSet<VertId> = HashSet::new();
    for vid in bm.vert_ids() {
        if let Some(v) = bm.vert(vid) {
            if (v.pos - p0).dot(n).abs() <= eps {
                cut_verts.insert(vid);
            }
        }
    }

    // 1. Split every scoped edge that strictly straddles the plane
    let edge_list: Vec<EdgeId> = scoped_edges.into_iter().collect();
    for eid in edge_list {
        let Some(e) = bm.edge(eid) else { continue };
        let (Some(v1), Some(v2)) = (bm.vert(e.v1), bm.vert(e.v2)) else {
            continue;
        };
        let d1 = (v1.pos - p0).dot(n);
        let d2 = (v2.pos - p0).dot(n);
        if (d1 < -eps && d2 > eps) || (d1 > eps && d2 < -eps) {
            let t = (d1 / (d1 - d2)).clamp(1e-4, 1.0 - 1e-4);
            if let Ok((mid_v, _, _)) = bm.split_edge(eid, t) {
                cut_verts.insert(mid_v);
            }
        }
    }

    // 2. Split every face that contains 2+ vertices on the cut plane
    let mut cut_edges: HashSet<EdgeId> = HashSet::new();
    let mut face_queue: Vec<FaceId> = bm.face_ids();
    let mut processed_splits = 0usize;
    while let Some(fid) = face_queue.pop() {
        if processed_splits > 50_000 {
            break;
        }
        if only_selected && !scoped_faces.contains(&fid) {
            continue;
        }
        let fverts = bm.face_verts(fid);
        let fn_len = fverts.len();
        if fn_len < 4 {
            continue;
        }
        let on_plane: Vec<(usize, VertId)> = fverts
            .iter()
            .enumerate()
            .filter(|&(_, vid)| cut_verts.contains(vid))
            .map(|(idx, &vid)| (idx, vid))
            .collect();
        if on_plane.len() < 2 {
            continue;
        }

        // Find a pair of non-adjacent on-plane vertices that separates + and - vertices
        let mut chosen: Option<(VertId, VertId)> = None;
        'outer: for i in 0..on_plane.len() {
            for j in (i + 1)..on_plane.len() {
                let (ia, va) = on_plane[i];
                let (ib, vb) = on_plane[j];
                if (ia + 1) % fn_len == ib || (ib + 1) % fn_len == ia {
                    continue;
                }
                // Check if chord splits positive from negative side
                let mut side_a_pos = false;
                let mut side_a_neg = false;
                let mut k = (ia + 1) % fn_len;
                while k != ib {
                    let d = (bm.vert(fverts[k]).unwrap().pos - p0).dot(n);
                    if d > eps {
                        side_a_pos = true;
                    }
                    if d < -eps {
                        side_a_neg = true;
                    }
                    k = (k + 1) % fn_len;
                }
                if !(side_a_pos && side_a_neg) && (side_a_pos || side_a_neg) {
                    chosen = Some((va, vb));
                    break 'outer;
                }
            }
        }
        if let Some((va, vb)) = chosen {
            if let Ok((f1, f2, new_e)) = bm.split_face(fid, va, vb) {
                cut_edges.insert(new_e);
                processed_splits += 1;
                face_queue.push(f1);
                face_queue.push(f2);
            }
        }
    }

    // Also mark any existing edges whose endpoints are both on the cut plane
    for eid in bm.edge_ids() {
        if let Some(e) = bm.edge(eid) {
            if cut_verts.contains(&e.v1) && cut_verts.contains(&e.v2) {
                cut_edges.insert(eid);
            }
        }
    }

    // 3. Optionally clear inner (d < 0) or outer (d > 0) faces
    if clear_inner || clear_outer {
        let to_remove: Vec<FaceId> = bm
            .face_ids()
            .into_iter()
            .filter(|&fid| {
                let c = bm.face_centroid(fid);
                let d = (c - p0).dot(n);
                (clear_inner && d < -eps) || (clear_outer && d > eps)
            })
            .collect();
        for fid in to_remove {
            bm.remove_face(fid, true);
        }
    }

    // 4. Optionally fill boundary loops lying on the cut plane
    if fill {
        let boundary_edges: Vec<EdgeId> = bm
            .edge_ids()
            .into_iter()
            .filter(|&eid| {
                if let Some(e) = bm.edge(eid) {
                    e.loops.len() == 1 && cut_verts.contains(&e.v1) && cut_verts.contains(&e.v2)
                } else {
                    false
                }
            })
            .collect();

        let loops = trace_closed_edge_loops(bm, &boundary_edges);
        let desired_n = if clear_inner && !clear_outer { -n } else { n };
        for mut vloop in loops {
            if vloop.len() < 3 {
                continue;
            }
            let pts: Vec<Vec3> = vloop
                .iter()
                .filter_map(|&v| bm.vert(v).map(|bv| bv.pos))
                .collect();
            let fnorm = polygon_normal_newell(&pts);
            if fnorm.dot(desired_n) < 0.0 {
                vloop.reverse();
            }
            let _ = bm.add_face(&vloop);
        }
    }

    clear_selection(bm);
    for eid in cut_edges {
        if let Some(e) = bm.edge_mut(eid) {
            e.select = true;
            let (v1, v2) = (e.v1, e.v2);
            if let Some(bv1) = bm.vert_mut(v1) {
                bv1.select = true;
            }
            if let Some(bv2) = bm.vert_mut(v2) {
                bv2.select = true;
            }
        }
    }
    bm.select_mode = SelectMode::Edge;
    bm.recompute_normals();
    flush_selection(bm);
    Ok(summarize_selection(bm))
}
