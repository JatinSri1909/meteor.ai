use super::*;
pub fn merge_vertices(
    bm: &mut BMesh,
    mode: MergeMode,
    cursor_local: Vec3,
) -> Result<SelectionSummary, String> {
    let sel_verts: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
        .collect();
    if sel_verts.len() < 2 {
        return Err("Select at least 2 vertices to merge".into());
    }

    match mode {
        MergeMode::ByDistance { threshold } => {
            let t2 = threshold * threshold;
            let mut parent: HashMap<VertId, VertId> = sel_verts.iter().map(|&v| (v, v)).collect();
            for i in 0..sel_verts.len() {
                for j in (i + 1)..sel_verts.len() {
                    let vi = sel_verts[i];
                    let vj = sel_verts[j];
                    if let (Some(a), Some(b)) = (bm.vert(vi), bm.vert(vj)) {
                        if a.pos.distance_sq(b.pos) <= t2 {
                            let root = parent[&vi];
                            parent.insert(vj, root);
                        }
                    }
                }
            }
            // Group by root
            let mut groups: HashMap<VertId, Vec<VertId>> = HashMap::new();
            for (v, root) in parent {
                groups.entry(root).or_default().push(v);
            }
            for (keep, group) in groups {
                if group.len() < 2 {
                    continue;
                }
                let avg: Vec3 = group
                    .iter()
                    .filter_map(|&v| bm.vert(v).map(|x| x.pos))
                    .fold(Vec3::ZERO, |a, b| a + b)
                    / (group.len() as f32);
                if let Some(kv) = bm.vert_mut(keep) {
                    kv.pos = avg;
                }
                for v in group {
                    if v != keep {
                        weld_vert_into(bm, keep, v);
                    }
                }
            }
        }
        MergeMode::Center | MergeMode::Cursor | MergeMode::First | MergeMode::Last => {
            let keep = match mode {
                MergeMode::Last => *sel_verts.last().unwrap(),
                _ => sel_verts[0],
            };
            let target_pos = match mode {
                MergeMode::Center => {
                    let sum: Vec3 = sel_verts
                        .iter()
                        .map(|&v| bm.vert(v).unwrap().pos)
                        .fold(Vec3::ZERO, |a, b| a + b);
                    sum / (sel_verts.len() as f32)
                }
                MergeMode::Cursor => cursor_local,
                MergeMode::First => bm.vert(sel_verts[0]).unwrap().pos,
                MergeMode::Last => bm.vert(*sel_verts.last().unwrap()).unwrap().pos,
                _ => unreachable!(),
            };
            if let Some(kv) = bm.vert_mut(keep) {
                kv.pos = target_pos;
                kv.select = true;
            }
            for v in sel_verts {
                if v != keep {
                    weld_vert_into(bm, keep, v);
                }
            }
        }
    }

    bm.recompute_normals();
    flush_selection(bm);
    Ok(summarize_selection(bm))
}

pub(super) fn weld_vert_into(bm: &mut BMesh, keep: VertId, discard: VertId) {
    if keep == discard || bm.vert(keep).is_none() || bm.vert(discard).is_none() {
        return;
    }
    let inc_faces = bm.vert_faces(discard);
    struct Rebuilt {
        verts: Vec<VertId>,
        uvs: Vec<Vec2>,
        mat: usize,
        smooth: bool,
        select: bool,
        group: Option<String>,
    }
    let mut to_readd = Vec::new();
    for fid in inc_faces {
        let f = bm.face(fid).unwrap().clone();
        let fv = bm.face_verts(fid);
        let fuv = bm.face_uvs(fid);
        let mut new_v = Vec::with_capacity(fv.len());
        let mut new_uv = Vec::with_capacity(fv.len());
        for i in 0..fv.len() {
            let mapped = if fv[i] == discard { keep } else { fv[i] };
            if new_v.last().copied() != Some(mapped) {
                new_v.push(mapped);
                new_uv.push(fuv[i]);
            }
        }
        if new_v.len() > 1 && new_v.first() == new_v.last() {
            new_v.pop();
            new_uv.pop();
        }
        bm.remove_face(fid, false);
        if new_v.len() >= 3 {
            to_readd.push(Rebuilt {
                verts: new_v,
                uvs: new_uv,
                mat: f.material_index,
                smooth: f.smooth,
                select: f.select,
                group: f.face_group,
            });
        }
    }
    // Also rewire wire edges touching `discard`
    let inc_edges = bm
        .vert(discard)
        .map(|v| v.edges.clone())
        .unwrap_or_default();
    let mut wire_targets = Vec::new();
    for eid in inc_edges {
        if let Some(e) = bm.edge(eid) {
            if e.loops.is_empty() {
                if let Some(ov) = e.other_vert(discard) {
                    if ov != keep {
                        wire_targets.push(ov);
                    }
                }
            }
        }
    }
    bm.remove_vert(discard);
    for r in to_readd {
        if let Ok(nf) = bm.add_face_with_uvs(&r.verts, &r.uvs, r.mat, r.smooth) {
            if let Some(f) = bm.face_mut(nf) {
                f.select = r.select;
                f.face_group = r.group;
            }
        }
    }
    for ov in wire_targets {
        let _ = bm.ensure_edge(keep, ov);
    }
}

pub fn delete_selected(bm: &mut BMesh, target: DeleteTarget) -> Result<SelectionSummary, String> {
    match target {
        DeleteTarget::Vertices => {
            let verts: Vec<VertId> = bm
                .vert_ids()
                .into_iter()
                .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
                .collect();
            for v in verts {
                bm.remove_vert(v);
            }
        }
        DeleteTarget::Edges => {
            let edges: Vec<EdgeId> = bm
                .edge_ids()
                .into_iter()
                .filter(|&e| bm.edge(e).map(|x| x.select).unwrap_or(false))
                .collect();
            for e in edges {
                bm.remove_edge(e, true);
            }
        }
        DeleteTarget::Faces => {
            let faces: Vec<FaceId> = bm
                .face_ids()
                .into_iter()
                .filter(|&f| bm.face(f).map(|x| x.select).unwrap_or(false))
                .collect();
            for f in faces {
                bm.remove_face(f, true);
            }
        }
        DeleteTarget::OnlyFaces => {
            let faces: Vec<FaceId> = bm
                .face_ids()
                .into_iter()
                .filter(|&f| bm.face(f).map(|x| x.select).unwrap_or(false))
                .collect();
            for f in faces {
                bm.remove_face(f, false);
            }
        }
        DeleteTarget::Dissolve => {
            dissolve_selected_edges(bm);
        }
    }
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

pub(super) fn dissolve_selected_edges(bm: &mut BMesh) {
    let edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&e| bm.edge(e).map(|x| x.select).unwrap_or(false))
        .collect();

    for eid in edges {
        let Some(edge) = bm.edge(eid).cloned() else {
            continue;
        };
        let adj = bm.edge_faces(eid);
        if adj.len() != 2 {
            continue;
        }
        let f1 = adj[0];
        let f2 = adj[1];
        let v1_list = bm.face_verts(f1);
        let uv1_list = bm.face_uvs(f1);
        let v2_list = bm.face_verts(f2);
        let uv2_list = bm.face_uvs(f2);
        let f1_data = bm.face(f1).unwrap().clone();

        // Find directed edge (a -> b) in f1 and (b -> a) in f2
        let n1 = v1_list.len();
        let n2 = v2_list.len();
        let Some(p1) = (0..n1).find(|&i| {
            let a = v1_list[i];
            let b = v1_list[(i + 1) % n1];
            (a == edge.v1 && b == edge.v2) || (a == edge.v2 && b == edge.v1)
        }) else {
            continue;
        };
        let a = v1_list[p1];
        let b = v1_list[(p1 + 1) % n1];
        let Some(p2) = (0..n2).find(|&i| v2_list[i] == b && v2_list[(i + 1) % n2] == a) else {
            continue;
        };

        // Splice f1 + f2 omitting shared edge (a, b)
        let mut merged_v = Vec::new();
        let mut merged_uv = Vec::new();
        // Start from b in f1 around to a
        for step in 1..n1 {
            let idx = (p1 + step) % n1;
            merged_v.push(v1_list[idx]);
            merged_uv.push(uv1_list[idx]);
        }
        // Continue from a in f2 (which is p2+1) around to b (exclusive)
        for step in 1..n2 {
            let idx = (p2 + step) % n2;
            if idx == p2 {
                break;
            }
            if step > 1 {
                merged_v.push(v2_list[idx]);
                merged_uv.push(uv2_list[idx]);
            }
        }

        // Deduplicate any repeated vertices
        let mut unique_check = HashSet::new();
        if merged_v.len() >= 3 && merged_v.iter().all(|v| unique_check.insert(*v)) {
            bm.remove_face(f1, false);
            bm.remove_face(f2, false);
            bm.remove_edge(eid, false);
            if let Ok(nf) = bm.add_face_with_uvs(
                &merged_v,
                &merged_uv,
                f1_data.material_index,
                f1_data.smooth,
            ) {
                if let Some(f) = bm.face_mut(nf) {
                    f.select = true;
                    f.face_group = f1_data.face_group;
                }
            }
        }
    }
}
