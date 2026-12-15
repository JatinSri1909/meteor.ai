use super::*;
/// Walks a quad-topology edge loop starting from `seed`.
pub fn collect_edge_loop(bm: &BMesh, seed: EdgeId) -> Vec<EdgeId> {
    let Some(start) = bm.edge(seed) else {
        return Vec::new();
    };
    let mut visited = HashSet::new();
    visited.insert(seed);
    let mut ordered = VecDeque::new();
    ordered.push_back(seed);

    for (push_front, start_v) in [(true, start.v1), (false, start.v2)] {
        let mut curr_edge = seed;
        let mut curr_vert = start_v;
        while let Some(next_e) = step_edge_loop(bm, curr_edge, curr_vert) {
            if !visited.insert(next_e) {
                break;
            }
            if push_front {
                ordered.push_front(next_e);
            } else {
                ordered.push_back(next_e);
            }
            let e_data = bm.edge(next_e).unwrap();
            curr_vert = e_data.other_vert(curr_vert).unwrap_or(e_data.v1);
            curr_edge = next_e;
        }
    }
    ordered.into_iter().collect()
}

pub(super) fn step_edge_loop(bm: &BMesh, edge_id: EdgeId, vert_id: VertId) -> Option<EdgeId> {
    let v = bm.vert(vert_id)?;
    // On a 4-valence manifold vertex, find incident edge that shares NO face with `edge_id`
    let edge_faces: HashSet<FaceId> = bm.edge_faces(edge_id).into_iter().collect();
    if v.edges.len() == 4 {
        let candidates: Vec<EdgeId> = v
            .edges
            .iter()
            .copied()
            .filter(|&eid| {
                if eid == edge_id {
                    return false;
                }
                let fset: HashSet<FaceId> = bm.edge_faces(eid).into_iter().collect();
                edge_faces.is_disjoint(&fset)
            })
            .collect();
        if candidates.len() == 1 {
            return Some(candidates[0]);
        }
    }
    // Boundary loop walk: if edge_id is boundary (1 face) and vert has another boundary edge
    if edge_faces.len() == 1 {
        for &eid in &v.edges {
            if eid != edge_id && bm.edge_faces(eid).len() == 1 {
                return Some(eid);
            }
        }
    }
    None
}

/// Walks a quad-strip edge ring starting from `seed`.
pub fn collect_edge_ring(bm: &BMesh, seed: EdgeId) -> Vec<EdgeId> {
    if bm.edge(seed).is_none() {
        return Vec::new();
    }
    let mut visited = HashSet::new();
    visited.insert(seed);
    let mut ring = vec![seed];
    let mut queue = VecDeque::new();
    queue.push_back(seed);

    while let Some(eid) = queue.pop_front() {
        for fid in bm.edge_faces(eid) {
            let f_edges = bm.face_edges(fid);
            if f_edges.len() == 4 {
                if let Some(pos) = f_edges.iter().position(|&x| x == eid) {
                    let opp = f_edges[(pos + 2) % 4];
                    if visited.insert(opp) {
                        ring.push(opp);
                        queue.push_back(opp);
                    }
                }
            }
        }
    }
    ring
}

pub(super) fn select_linked(bm: &mut BMesh) {
    let mut queue = VecDeque::new();
    let mut visited_verts = HashSet::new();
    for vid in bm.vert_ids() {
        if bm.vert(vid).map(|v| v.select).unwrap_or(false) {
            visited_verts.insert(vid);
            queue.push_back(vid);
        }
    }
    while let Some(vid) = queue.pop_front() {
        let edges = bm.vert(vid).map(|v| v.edges.clone()).unwrap_or_default();
        for eid in edges {
            if let Some(e) = bm.edge(eid) {
                if let Some(other) = e.other_vert(vid) {
                    if visited_verts.insert(other) {
                        queue.push_back(other);
                    }
                }
            }
        }
    }
    for vid in visited_verts {
        if let Some(v) = bm.vert_mut(vid) {
            v.select = true;
        }
    }
    for eid in bm.edge_ids() {
        let sel = bm
            .edge(eid)
            .map(|e| {
                bm.vert(e.v1).map(|v| v.select).unwrap_or(false)
                    && bm.vert(e.v2).map(|v| v.select).unwrap_or(false)
            })
            .unwrap_or(false);
        if let Some(e) = bm.edge_mut(eid) {
            e.select = sel;
        }
    }
    for fid in bm.face_ids() {
        let sel = bm
            .face_verts(fid)
            .iter()
            .all(|&vid| bm.vert(vid).map(|v| v.select).unwrap_or(false));
        if let Some(f) = bm.face_mut(fid) {
            f.select = sel;
        }
    }
}

pub(super) fn select_more(bm: &mut BMesh) {
    match bm.select_mode {
        SelectMode::Vertex | SelectMode::Edge => {
            let mut to_select = HashSet::new();
            for vid in bm.vert_ids() {
                if bm.vert(vid).map(|v| v.select).unwrap_or(false) {
                    to_select.insert(vid);
                    for eid in &bm.vert(vid).unwrap().edges {
                        if let Some(e) = bm.edge(*eid) {
                            to_select.insert(e.v1);
                            to_select.insert(e.v2);
                        }
                    }
                }
            }
            for vid in to_select {
                if let Some(v) = bm.vert_mut(vid) {
                    v.select = true;
                }
            }
            let prev_mode = bm.select_mode;
            bm.select_mode = SelectMode::Vertex;
            flush_selection(bm);
            bm.select_mode = prev_mode;
        }
        SelectMode::Face => {
            let mut to_select = HashSet::new();
            for fid in bm.face_ids() {
                if bm.face(fid).map(|f| f.select).unwrap_or(false) {
                    to_select.insert(fid);
                    for vid in bm.face_verts(fid) {
                        for nf in bm.vert_faces(vid) {
                            to_select.insert(nf);
                        }
                    }
                }
            }
            for fid in to_select {
                if let Some(f) = bm.face_mut(fid) {
                    f.select = true;
                }
            }
        }
    }
}

pub(super) fn select_less(bm: &mut BMesh) {
    match bm.select_mode {
        SelectMode::Vertex | SelectMode::Edge => {
            let mut to_deselect = Vec::new();
            for vid in bm.vert_ids() {
                if bm.vert(vid).map(|v| v.select).unwrap_or(false) {
                    let has_unselected_neighbor = bm.vert(vid).unwrap().edges.iter().any(|&eid| {
                        bm.edge(eid)
                            .and_then(|e| e.other_vert(vid))
                            .and_then(|ov| bm.vert(ov))
                            .map(|v| !v.select)
                            .unwrap_or(false)
                    });
                    if has_unselected_neighbor {
                        to_deselect.push(vid);
                    }
                }
            }
            for vid in to_deselect {
                if let Some(v) = bm.vert_mut(vid) {
                    v.select = false;
                }
            }
            let prev_mode = bm.select_mode;
            bm.select_mode = SelectMode::Vertex;
            flush_selection(bm);
            bm.select_mode = prev_mode;
        }
        SelectMode::Face => {
            let mut to_deselect = Vec::new();
            for fid in bm.face_ids() {
                if bm.face(fid).map(|f| f.select).unwrap_or(false) {
                    let has_unselected_adj = bm.face_edges(fid).iter().any(|&eid| {
                        let adj = bm.edge_faces(eid);
                        adj.len() < 2
                            || adj
                                .iter()
                                .any(|&nf| !bm.face(nf).map(|f| f.select).unwrap_or(false))
                    });
                    if has_unselected_adj {
                        to_deselect.push(fid);
                    }
                }
            }
            for fid in to_deselect {
                if let Some(f) = bm.face_mut(fid) {
                    f.select = false;
                }
            }
            for v in bm.verts.iter_mut().flatten() {
                v.select = false;
            }
            for e in bm.edges.iter_mut().flatten() {
                e.select = false;
            }
        }
    }
}
