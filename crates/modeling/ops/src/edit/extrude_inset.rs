use super::*;
pub fn extrude_region(
    bm: &mut BMesh,
    along_normal: f32,
    offset: Option<[f32; 3]>,
    scale: Option<f32>,
) -> Result<SelectionSummary, String> {
    extrude_region_opts(bm, along_normal, offset, scale, false)
}

pub fn extrude_region_opts(
    bm: &mut BMesh,
    along_normal: f32,
    offset: Option<[f32; 3]>,
    scale: Option<f32>,
    individual: bool,
) -> Result<SelectionSummary, String> {
    let sel_faces: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&fid| bm.face(fid).map(|f| f.select).unwrap_or(false))
        .collect();

    if !sel_faces.is_empty() {
        if individual && sel_faces.len() > 1 {
            return extrude_individual_faces(bm, &sel_faces, along_normal, offset, scale);
        }
        return extrude_face_region(bm, &sel_faces, along_normal, offset, scale);
    }

    let sel_edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();
    if !sel_edges.is_empty() {
        return extrude_edge_region(bm, &sel_edges, along_normal, offset);
    }

    let sel_verts: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&vid| bm.vert(vid).map(|v| v.select).unwrap_or(false))
        .collect();
    if !sel_verts.is_empty() {
        return extrude_vert_region(bm, &sel_verts, offset.unwrap_or([0.0, 0.0, along_normal]));
    }

    Err("Nothing selected to extrude".into())
}

pub(super) fn extrude_face_region(
    bm: &mut BMesh,
    sel_faces: &[FaceId],
    along_normal: f32,
    offset: Option<[f32; 3]>,
    scale: Option<f32>,
) -> Result<SelectionSummary, String> {
    let sel_set: HashSet<FaceId> = sel_faces.iter().copied().collect();

    // Average normal of selected faces
    let mut avg_norm = Vec3::ZERO;
    for &fid in sel_faces {
        if let Some(f) = bm.face(fid) {
            avg_norm += f.normal;
        }
    }
    avg_norm = avg_norm.normalized_or(Vec3::Z);

    // Collect directed boundary edges from selected faces
    // An edge (va -> vb) in a selected face is on the region boundary if no OTHER selected face uses that edge.
    struct BoundaryEdge {
        va: VertId,
        vb: VertId,
        uva: Vec2,
        uvb: Vec2,
        mat: usize,
        smooth: bool,
    }
    let mut boundary_edges = Vec::new();
    let mut region_verts = HashSet::new();

    struct OldFaceData {
        verts: Vec<VertId>,
        uvs: Vec<Vec2>,
        mat: usize,
        smooth: bool,
        group: Option<String>,
    }
    let mut old_faces = Vec::with_capacity(sel_faces.len());

    for &fid in sel_faces {
        let f = bm.face(fid).unwrap().clone();
        let verts = bm.face_verts(fid);
        let uvs = bm.face_uvs(fid);
        let edges = bm.face_edges(fid);
        for &v in &verts {
            region_verts.insert(v);
        }
        for i in 0..verts.len() {
            let eid = edges[i];
            let adj_selected = bm
                .edge_faces(eid)
                .into_iter()
                .filter(|nf| sel_set.contains(nf))
                .count();
            if adj_selected == 1 {
                let va = verts[i];
                let vb = verts[(i + 1) % verts.len()];
                boundary_edges.push(BoundaryEdge {
                    va,
                    vb,
                    uva: uvs[i],
                    uvb: uvs[(i + 1) % verts.len()],
                    mat: f.material_index,
                    smooth: f.smooth,
                });
            }
        }
        old_faces.push(OldFaceData {
            verts,
            uvs,
            mat: f.material_index,
            smooth: f.smooth,
            group: f.face_group,
        });
    }

    // Compute centroid of region vertices for optional scale
    let centroid = {
        let sum: Vec3 = region_verts
            .iter()
            .map(|&v| bm.vert(v).unwrap().pos)
            .fold(Vec3::ZERO, |a, b| a + b);
        sum / (region_verts.len().max(1) as f32)
    };

    let move_vec = match offset {
        Some(o) => Vec3::from_array(o) + avg_norm * along_normal,
        None => avg_norm * along_normal,
    };
    let s_factor = scale.unwrap_or(1.0);

    // Create extruded duplicate vertices
    let mut v_map: HashMap<VertId, VertId> = HashMap::with_capacity(region_verts.len());
    for &old_v in &region_verts {
        let p = bm.vert(old_v).unwrap().pos;
        let scaled = centroid + (p - centroid) * s_factor;
        let new_p = scaled + move_vec;
        let new_v = bm.add_vert(new_p);
        v_map.insert(old_v, new_v);
    }

    // Remove original selected faces (keep boundary vertices/edges!)
    for &fid in sel_faces {
        bm.remove_face(fid, false);
    }

    clear_selection(bm);

    // Create side wall quads along boundary edges
    for be in boundary_edges {
        let nva = v_map[&be.va];
        let nvb = v_map[&be.vb];
        let _ = bm.add_face_with_uvs(
            &[be.va, be.vb, nvb, nva],
            &[be.uva, be.uvb, be.uvb, be.uva],
            be.mat,
            be.smooth,
        );
    }

    // Create new cap faces
    for of in old_faces {
        let new_verts: Vec<VertId> = of.verts.iter().map(|v| v_map[v]).collect();
        if let Ok(nf) = bm.add_face_with_uvs(&new_verts, &of.uvs, of.mat, of.smooth) {
            if let Some(f) = bm.face_mut(nf) {
                f.select = true;
                f.face_group = of.group;
            }
        }
    }

    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

pub(super) fn extrude_individual_faces(
    bm: &mut BMesh,
    sel_faces: &[FaceId],
    along_normal: f32,
    offset: Option<[f32; 3]>,
    scale: Option<f32>,
) -> Result<SelectionSummary, String> {
    let mut all_caps = Vec::new();
    for &fid in sel_faces {
        if bm.face(fid).is_none() {
            continue;
        }
        let sum = extrude_face_region(bm, &[fid], along_normal, offset, scale)?;
        for id in sum.face_ids {
            all_caps.push(FaceId(id));
        }
    }
    clear_selection(bm);
    for fid in all_caps {
        if let Some(f) = bm.face_mut(fid) {
            f.select = true;
        }
    }
    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

pub(super) fn extrude_edge_region(
    bm: &mut BMesh,
    sel_edges: &[EdgeId],
    along_normal: f32,
    offset: Option<[f32; 3]>,
) -> Result<SelectionSummary, String> {
    let mut verts = HashSet::new();
    for &eid in sel_edges {
        if let Some(e) = bm.edge(eid) {
            verts.insert(e.v1);
            verts.insert(e.v2);
        }
    }
    let avg_norm: Vec3 = verts
        .iter()
        .map(|&v| bm.vert(v).unwrap().normal)
        .fold(Vec3::ZERO, |a, b| a + b)
        .normalized_or(Vec3::Z);
    let move_vec = offset.map(Vec3::from_array).unwrap_or(Vec3::ZERO) + avg_norm * along_normal;

    let mut v_map = HashMap::new();
    for &old_v in &verts {
        let p = bm.vert(old_v).unwrap().pos;
        v_map.insert(old_v, bm.add_vert(p + move_vec));
    }

    let edge_pairs: Vec<(VertId, VertId)> = sel_edges
        .iter()
        .filter_map(|&eid| bm.edge(eid).map(|e| (e.v1, e.v2)))
        .collect();

    clear_selection(bm);

    let mut new_edges = Vec::new();
    for (v1, v2) in edge_pairs {
        let nv1 = v_map[&v1];
        let nv2 = v_map[&v2];
        let _ = bm.add_face(&[v1, v2, nv2, nv1]);
        if let Some(ne) = bm.find_edge(nv1, nv2) {
            new_edges.push(ne);
        }
    }
    for eid in new_edges {
        if let Some(e) = bm.edge_mut(eid) {
            e.select = true;
        }
    }
    bm.select_mode = SelectMode::Edge;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

pub(super) fn extrude_vert_region(
    bm: &mut BMesh,
    sel_verts: &[VertId],
    move_vec: [f32; 3],
) -> Result<SelectionSummary, String> {
    let delta = Vec3::from_array(move_vec);
    clear_selection(bm);
    for &vid in sel_verts {
        let p = bm.vert(vid).unwrap().pos;
        let nv = bm.add_vert(p + delta);
        let _ = bm.ensure_edge(vid, nv);
        if let Some(v) = bm.vert_mut(nv) {
            v.select = true;
        }
    }
    bm.select_mode = SelectMode::Vertex;
    flush_selection(bm);
    Ok(summarize_selection(bm))
}

pub fn inset_faces(
    bm: &mut BMesh,
    thickness: f32,
    depth: f32,
    individual: bool,
) -> Result<SelectionSummary, String> {
    let sel_faces: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&fid| bm.face(fid).map(|f| f.select).unwrap_or(false))
        .collect();
    if sel_faces.is_empty() {
        return Err("No faces selected for inset".into());
    }

    if individual || sel_faces.len() == 1 {
        let mut new_inner_faces = Vec::new();
        for fid in sel_faces {
            let f = bm.face(fid).unwrap().clone();
            let verts = bm.face_verts(fid);
            let uvs = bm.face_uvs(fid);
            let pts: Vec<Vec3> = verts.iter().map(|&v| bm.vert(v).unwrap().pos).collect();
            let center = polygon_centroid(&pts);
            let normal = f.normal;

            // Compute inward offset per vertex using edge normals + miter bisector
            let n = pts.len();
            let mut inner_verts = Vec::with_capacity(n);
            let mut inner_uvs = Vec::with_capacity(n);
            let center_uv = uvs.iter().fold(Vec2::ZERO, |a, b| a + *b) * (1.0 / n as f32);

            for i in 0..n {
                let p_prev = pts[(i + n - 1) % n];
                let p_curr = pts[i];
                let p_next = pts[(i + 1) % n];
                let e1 = (p_curr - p_prev).normalized();
                let e2 = (p_next - p_curr).normalized();
                let in1 = normal.cross(e1).normalized();
                let in2 = normal.cross(e2).normalized();
                let bisector = in1 + in2;
                let bis_len_sq = bisector.length_sq();
                let inset_vec = if bis_len_sq > 1e-6 {
                    let dir = bisector / bis_len_sq.sqrt();
                    let denom = dir.dot(in1).max(0.25);
                    dir * (thickness / denom)
                } else {
                    (center - p_curr).normalized() * thickness
                };
                // Clamp so inset doesn't overshoot past centroid
                let to_center = center - p_curr;
                let clamped = if inset_vec.length() > to_center.length() * 0.95 {
                    to_center * 0.95
                } else {
                    inset_vec
                };
                let new_pos = p_curr + clamped + normal * depth;
                inner_verts.push(bm.add_vert(new_pos));

                let ratio = (clamped.length() / to_center.length().max(1e-6)).clamp(0.0, 0.95);
                inner_uvs.push(uvs[i].lerp(center_uv, ratio));
            }

            bm.remove_face(fid, false);

            for i in 0..n {
                let j = (i + 1) % n;
                let _ = bm.add_face_with_uvs(
                    &[verts[i], verts[j], inner_verts[j], inner_verts[i]],
                    &[uvs[i], uvs[j], inner_uvs[j], inner_uvs[i]],
                    f.material_index,
                    f.smooth,
                );
            }
            if let Ok(inner_fid) =
                bm.add_face_with_uvs(&inner_verts, &inner_uvs, f.material_index, f.smooth)
            {
                if let Some(nf) = bm.face_mut(inner_fid) {
                    nf.face_group = f.face_group;
                }
                new_inner_faces.push(inner_fid);
            }
        }

        clear_selection(bm);
        for fid in new_inner_faces {
            if let Some(f) = bm.face_mut(fid) {
                f.select = true;
            }
        }
        bm.select_mode = SelectMode::Face;
        flush_selection(bm);
        bm.recompute_normals();
        Ok(summarize_selection(bm))
    } else {
        // Region inset: compute inward offset along boundary edges only, keeping internal topology!
        // Simplest robust approach: extrude_region with 0 normal offset, then shrink boundary verts inward!
        let sel_set: HashSet<FaceId> = sel_faces.iter().copied().collect();
        let mut avg_norm = Vec3::ZERO;
        for &fid in &sel_faces {
            avg_norm += bm.face(fid).unwrap().normal;
        }
        avg_norm = avg_norm.normalized_or(Vec3::Z);

        // Identify boundary vertices of the selected face region
        let mut boundary_verts = HashSet::new();
        for &fid in &sel_faces {
            for eid in bm.face_edges(fid) {
                let adj_sel = bm
                    .edge_faces(eid)
                    .into_iter()
                    .filter(|nf| sel_set.contains(nf))
                    .count();
                if adj_sel == 1 {
                    let e = bm.edge(eid).unwrap();
                    boundary_verts.insert(e.v1);
                    boundary_verts.insert(e.v2);
                }
            }
        }

        let summary_before = extrude_face_region(bm, &sel_faces, depth, None, None)?;
        let new_faces: Vec<FaceId> = summary_before
            .face_ids
            .iter()
            .map(|&id| FaceId(id))
            .collect();
        let mut region_verts = HashSet::new();
        for &fid in &new_faces {
            for v in bm.face_verts(fid) {
                region_verts.insert(v);
            }
        }
        let center = {
            let sum: Vec3 = region_verts
                .iter()
                .map(|&v| bm.vert(v).unwrap().pos)
                .fold(Vec3::ZERO, |a, b| a + b);
            sum / (region_verts.len().max(1) as f32)
        };
        for vid in region_verts {
            let p = bm.vert(vid).unwrap().pos;
            let mut dir = center - p;
            // Project onto plane perpendicular to avg_norm
            dir -= avg_norm * dir.dot(avg_norm);
            let len = dir.length();
            if len > 1e-6 {
                let step = thickness.min(len * 0.95);
                bm.vert_mut(vid).unwrap().pos = p + (dir / len) * step;
            }
        }
        bm.recompute_normals();
        Ok(summarize_selection(bm))
    }
}
