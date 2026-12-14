use crate::bmesh::{BMesh, EdgeId, FaceId, SelectMode, VertId};
use crate::math::{Aabb, Axis, Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectAction {
    Set,
    Add,
    Subtract,
    Toggle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtremeKind {
    Max,
    Min,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "query", rename_all = "snake_case")]
pub enum SelectionQuery {
    All,
    None,
    Invert,
    ByIds {
        ids: Vec<u32>,
    },
    Box {
        min: [f32; 3],
        max: [f32; 3],
        #[serde(default)]
        world_space: bool,
    },
    Sphere {
        center: [f32; 3],
        radius: f32,
        #[serde(default)]
        world_space: bool,
    },
    ByNormal {
        direction: [f32; 3],
        #[serde(default = "default_angle_30")]
        max_angle_deg: f32,
        #[serde(default)]
        world_space: bool,
    },
    Extreme {
        axis: Axis,
        direction: ExtremeKind,
        #[serde(default = "default_tol")]
        tolerance: f32,
        #[serde(default)]
        world_space: bool,
    },
    ClosestTo {
        point: [f32; 3],
        #[serde(default = "default_one")]
        count: usize,
        #[serde(default)]
        world_space: bool,
    },
    EdgeLoop {
        #[serde(default)]
        seed_edge: Option<u32>,
    },
    EdgeRing {
        #[serde(default)]
        seed_edge: Option<u32>,
    },
    Linked,
    More,
    Less,
    Boundary,
    FaceGroup {
        name: String,
    },
}

fn default_angle_30() -> f32 { 30.0 }
fn default_tol() -> f32 { 0.01 }
fn default_one() -> usize { 1 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectionSummary {
    pub mode: SelectMode,
    pub selected_verts: usize,
    pub selected_edges: usize,
    pub selected_faces: usize,
    pub centroid: [f32; 3],
    pub average_normal: [f32; 3],
    pub aabb: Option<Aabb>,
    pub vert_ids: Vec<u32>,
    pub edge_ids: Vec<u32>,
    pub face_ids: Vec<u32>,
}

pub fn set_select_mode(bm: &mut BMesh, mode: SelectMode) {
    bm.select_mode = mode;
}

pub fn clear_selection(bm: &mut BMesh) {
    for v in bm.verts.iter_mut().flatten() {
        v.select = false;
    }
    for e in bm.edges.iter_mut().flatten() {
        e.select = false;
    }
    for f in bm.faces.iter_mut().flatten() {
        f.select = false;
    }
}

/// Propagates selection downward (faces -> edges -> verts, edges -> verts)
/// and upward (if all verts of edge are selected -> edge selected; if all edges of face -> face selected).
pub fn flush_selection(bm: &mut BMesh) {
    match bm.select_mode {
        SelectMode::Face => {
            for fid in bm.face_ids() {
                if bm.face(fid).map(|f| f.select).unwrap_or(false) {
                    let edges = bm.face_edges(fid);
                    let verts = bm.face_verts(fid);
                    for eid in edges {
                        if let Some(e) = bm.edge_mut(eid) {
                            e.select = true;
                        }
                    }
                    for vid in verts {
                        if let Some(v) = bm.vert_mut(vid) {
                            v.select = true;
                        }
                    }
                }
            }
        }
        SelectMode::Edge => {
            for eid in bm.edge_ids() {
                if let Some(e) = bm.edge(eid) {
                    if e.select {
                        let (v1, v2) = (e.v1, e.v2);
                        if let Some(v) = bm.vert_mut(v1) {
                            v.select = true;
                        }
                        if let Some(v) = bm.vert_mut(v2) {
                            v.select = true;
                        }
                    }
                }
            }
            for fid in bm.face_ids() {
                let all_e = bm.face_edges(fid).iter().all(|&eid| {
                    bm.edge(eid).map(|e| e.select).unwrap_or(false)
                });
                if let Some(f) = bm.face_mut(fid) {
                    f.select = all_e;
                }
            }
        }
        SelectMode::Vertex => {
            for eid in bm.edge_ids() {
                if let Some(e) = bm.edge(eid) {
                    let both = bm.vert(e.v1).map(|v| v.select).unwrap_or(false)
                        && bm.vert(e.v2).map(|v| v.select).unwrap_or(false);
                    if let Some(em) = bm.edge_mut(eid) {
                        em.select = both;
                    }
                }
            }
            for fid in bm.face_ids() {
                let all_v = bm.face_verts(fid).iter().all(|&vid| {
                    bm.vert(vid).map(|v| v.select).unwrap_or(false)
                });
                if let Some(f) = bm.face_mut(fid) {
                    f.select = all_v;
                }
            }
        }
    }
}

fn apply_flag(cur: bool, hit: bool, action: SelectAction) -> bool {
    match action {
        SelectAction::Set => hit,
        SelectAction::Add => cur || hit,
        SelectAction::Subtract => cur && !hit,
        SelectAction::Toggle => if hit { !cur } else { cur },
    }
}

pub fn apply_selection_query(
    bm: &mut BMesh,
    query: &SelectionQuery,
    action: SelectAction,
    object_matrix: &Mat4,
) -> Result<SelectionSummary, String> {
    match query {
        SelectionQuery::All => {
            for v in bm.verts.iter_mut().flatten() { v.select = true; }
            for e in bm.edges.iter_mut().flatten() { e.select = true; }
            for f in bm.faces.iter_mut().flatten() { f.select = true; }
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::None => {
            clear_selection(bm);
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::Invert => {
            match bm.select_mode {
                SelectMode::Vertex => {
                    for v in bm.verts.iter_mut().flatten() { v.select = !v.select; }
                }
                SelectMode::Edge => {
                    for e in bm.edges.iter_mut().flatten() { e.select = !e.select; }
                }
                SelectMode::Face => {
                    for f in bm.faces.iter_mut().flatten() { f.select = !f.select; }
                }
            }
            if matches!(bm.select_mode, SelectMode::Face | SelectMode::Edge) {
                for v in bm.verts.iter_mut().flatten() { v.select = false; }
                if bm.select_mode == SelectMode::Face {
                    for e in bm.edges.iter_mut().flatten() { e.select = false; }
                }
            }
            flush_selection(bm);
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::Linked => {
            select_linked(bm);
            flush_selection(bm);
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::More => {
            select_more(bm);
            flush_selection(bm);
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::Less => {
            select_less(bm);
            flush_selection(bm);
            return Ok(summarize_selection(bm));
        }
        _ => {}
    }

    if action == SelectAction::Set {
        clear_selection(bm);
    } else if matches!(bm.select_mode, SelectMode::Face | SelectMode::Edge) {
        // Re-flush cleanly after editing active mode flags
    }

    match query {
        SelectionQuery::ByIds { ids } => {
            let set: HashSet<u32> = ids.iter().copied().collect();
            match bm.select_mode {
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let hit = set.contains(&vid.0);
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    for eid in bm.edge_ids() {
                        let hit = set.contains(&eid.0);
                        let e = bm.edge_mut(eid).unwrap();
                        e.select = apply_flag(e.select, hit, action);
                    }
                }
                SelectMode::Face => {
                    for fid in bm.face_ids() {
                        let hit = set.contains(&fid.0);
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::Box { min, max, world_space } => {
            let b = Aabb {
                min: Vec3::from_array(*min),
                max: Vec3::from_array(*max),
            };
            let xf = |p: Vec3| if *world_space { object_matrix.transform_point(p) } else { p };
            match bm.select_mode {
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let p = xf(bm.vert(vid).unwrap().pos);
                        let hit = b.contains(p, 1e-5);
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    for eid in bm.edge_ids() {
                        let e = bm.edge(eid).unwrap();
                        let mid = (xf(bm.vert(e.v1).unwrap().pos) + xf(bm.vert(e.v2).unwrap().pos)) * 0.5;
                        let hit = b.contains(mid, 1e-5);
                        let em = bm.edge_mut(eid).unwrap();
                        em.select = apply_flag(em.select, hit, action);
                    }
                }
                SelectMode::Face => {
                    for fid in bm.face_ids() {
                        let c = xf(bm.face_centroid(fid));
                        let hit = b.contains(c, 1e-5);
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::Sphere { center, radius, world_space } => {
            let c0 = Vec3::from_array(*center);
            let r2 = radius * radius;
            let xf = |p: Vec3| if *world_space { object_matrix.transform_point(p) } else { p };
            match bm.select_mode {
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let hit = xf(bm.vert(vid).unwrap().pos).distance_sq(c0) <= r2;
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    for eid in bm.edge_ids() {
                        let e = bm.edge(eid).unwrap();
                        let mid = (xf(bm.vert(e.v1).unwrap().pos) + xf(bm.vert(e.v2).unwrap().pos)) * 0.5;
                        let hit = mid.distance_sq(c0) <= r2;
                        let em = bm.edge_mut(eid).unwrap();
                        em.select = apply_flag(em.select, hit, action);
                    }
                }
                SelectMode::Face => {
                    for fid in bm.face_ids() {
                        let hit = xf(bm.face_centroid(fid)).distance_sq(c0) <= r2;
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::ByNormal { direction, max_angle_deg, world_space } => {
            let target = Vec3::from_array(*direction).normalized_or(Vec3::Z);
            let cos_thresh = max_angle_deg.to_radians().cos();
            let xf_n = |n: Vec3| {
                if *world_space {
                    object_matrix.transform_normal(n)
                } else {
                    n.normalized()
                }
            };
            match bm.select_mode {
                SelectMode::Face => {
                    for fid in bm.face_ids() {
                        let n = xf_n(bm.face(fid).unwrap().normal);
                        let hit = n.dot(target) >= cos_thresh;
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let n = xf_n(bm.vert(vid).unwrap().normal);
                        let hit = n.dot(target) >= cos_thresh;
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    for eid in bm.edge_ids() {
                        let faces = bm.edge_faces(eid);
                        let hit = if faces.is_empty() {
                            false
                        } else {
                            let avg: Vec3 = faces
                                .iter()
                                .filter_map(|&fid| bm.face(fid).map(|f| f.normal))
                                .fold(Vec3::ZERO, |a, b| a + b);
                            xf_n(avg).dot(target) >= cos_thresh
                        };
                        let e = bm.edge_mut(eid).unwrap();
                        e.select = apply_flag(e.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::Extreme { axis, direction, tolerance, world_space } => {
            let xf = |p: Vec3| if *world_space { object_matrix.transform_point(p) } else { p };
            match bm.select_mode {
                SelectMode::Vertex => {
                    let vals: Vec<(VertId, f32)> = bm.vert_ids().into_iter().map(|vid| {
                        (vid, xf(bm.vert(vid).unwrap().pos).get(*axis))
                    }).collect();
                    if let Some(ext) = extreme_val(vals.iter().map(|x| x.1), *direction) {
                        for (vid, val) in vals {
                            let hit = (val - ext).abs() <= *tolerance;
                            let v = bm.vert_mut(vid).unwrap();
                            v.select = apply_flag(v.select, hit, action);
                        }
                    }
                }
                SelectMode::Edge => {
                    let vals: Vec<(EdgeId, f32)> = bm.edge_ids().into_iter().map(|eid| {
                        let e = bm.edge(eid).unwrap();
                        let mid = (xf(bm.vert(e.v1).unwrap().pos) + xf(bm.vert(e.v2).unwrap().pos)) * 0.5;
                        (eid, mid.get(*axis))
                    }).collect();
                    if let Some(ext) = extreme_val(vals.iter().map(|x| x.1), *direction) {
                        for (eid, val) in vals {
                            let hit = (val - ext).abs() <= *tolerance;
                            let e = bm.edge_mut(eid).unwrap();
                            e.select = apply_flag(e.select, hit, action);
                        }
                    }
                }
                SelectMode::Face => {
                    let vals: Vec<(FaceId, f32)> = bm.face_ids().into_iter().map(|fid| {
                        (fid, xf(bm.face_centroid(fid)).get(*axis))
                    }).collect();
                    if let Some(ext) = extreme_val(vals.iter().map(|x| x.1), *direction) {
                        for (fid, val) in vals {
                            let hit = (val - ext).abs() <= *tolerance;
                            let f = bm.face_mut(fid).unwrap();
                            f.select = apply_flag(f.select, hit, action);
                        }
                    }
                }
            }
        }
        SelectionQuery::ClosestTo { point, count, world_space } => {
            let target = Vec3::from_array(*point);
            let k = (*count).max(1);
            let xf = |p: Vec3| if *world_space { object_matrix.transform_point(p) } else { p };
            match bm.select_mode {
                SelectMode::Vertex => {
                    let mut dists: Vec<(VertId, f32)> = bm.vert_ids().into_iter().map(|vid| {
                        (vid, xf(bm.vert(vid).unwrap().pos).distance_sq(target))
                    }).collect();
                    dists.sort_by(|a, b| a.1.total_cmp(&b.1));
                    let chosen: HashSet<VertId> = dists.into_iter().take(k).map(|x| x.0).collect();
                    for vid in bm.vert_ids() {
                        let hit = chosen.contains(&vid);
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    let mut dists: Vec<(EdgeId, f32)> = bm.edge_ids().into_iter().map(|eid| {
                        let e = bm.edge(eid).unwrap();
                        let mid = (xf(bm.vert(e.v1).unwrap().pos) + xf(bm.vert(e.v2).unwrap().pos)) * 0.5;
                        (eid, mid.distance_sq(target))
                    }).collect();
                    dists.sort_by(|a, b| a.1.total_cmp(&b.1));
                    let chosen: HashSet<EdgeId> = dists.into_iter().take(k).map(|x| x.0).collect();
                    for eid in bm.edge_ids() {
                        let hit = chosen.contains(&eid);
                        let e = bm.edge_mut(eid).unwrap();
                        e.select = apply_flag(e.select, hit, action);
                    }
                }
                SelectMode::Face => {
                    let mut dists: Vec<(FaceId, f32)> = bm.face_ids().into_iter().map(|fid| {
                        (fid, xf(bm.face_centroid(fid)).distance_sq(target))
                    }).collect();
                    dists.sort_by(|a, b| a.1.total_cmp(&b.1));
                    let chosen: HashSet<FaceId> = dists.into_iter().take(k).map(|x| x.0).collect();
                    for fid in bm.face_ids() {
                        let hit = chosen.contains(&fid);
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::EdgeLoop { seed_edge } => {
            let seeds: Vec<EdgeId> = if let Some(id) = seed_edge {
                vec![EdgeId(*id)]
            } else {
                bm.edge_ids()
                    .into_iter()
                    .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
                    .collect()
            };
            if seeds.is_empty() {
                return Err("No seed edge specified or selected for EdgeLoop".into());
            }
            let mut hit_edges = HashSet::new();
            for s in seeds {
                for eid in collect_edge_loop(bm, s) {
                    hit_edges.insert(eid);
                }
            }
            bm.select_mode = SelectMode::Edge;
            for eid in bm.edge_ids() {
                let hit = hit_edges.contains(&eid);
                let e = bm.edge_mut(eid).unwrap();
                e.select = apply_flag(e.select, hit, action);
            }
        }
        SelectionQuery::EdgeRing { seed_edge } => {
            let seeds: Vec<EdgeId> = if let Some(id) = seed_edge {
                vec![EdgeId(*id)]
            } else {
                bm.edge_ids()
                    .into_iter()
                    .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
                    .collect()
            };
            if seeds.is_empty() {
                return Err("No seed edge specified or selected for EdgeRing".into());
            }
            let mut hit_edges = HashSet::new();
            for s in seeds {
                for eid in collect_edge_ring(bm, s) {
                    hit_edges.insert(eid);
                }
            }
            bm.select_mode = SelectMode::Edge;
            for eid in bm.edge_ids() {
                let hit = hit_edges.contains(&eid);
                let e = bm.edge_mut(eid).unwrap();
                e.select = apply_flag(e.select, hit, action);
            }
        }
        SelectionQuery::Boundary => {
            let mut boundary_edges = HashSet::new();
            let mut boundary_verts = HashSet::new();
            for eid in bm.edge_ids() {
                if let Some(e) = bm.edge(eid) {
                    if e.loops.len() == 1 {
                        boundary_edges.insert(eid);
                        boundary_verts.insert(e.v1);
                        boundary_verts.insert(e.v2);
                    }
                }
            }
            match bm.select_mode {
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let hit = boundary_verts.contains(&vid);
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge | SelectMode::Face => {
                    bm.select_mode = SelectMode::Edge;
                    for eid in bm.edge_ids() {
                        let hit = boundary_edges.contains(&eid);
                        let e = bm.edge_mut(eid).unwrap();
                        e.select = apply_flag(e.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::FaceGroup { name } => {
            bm.select_mode = SelectMode::Face;
            for fid in bm.face_ids() {
                let hit = bm.face(fid).and_then(|f| f.face_group.as_deref()) == Some(name.as_str());
                let f = bm.face_mut(fid).unwrap();
                f.select = apply_flag(f.select, hit, action);
            }
        }
        _ => {}
    }

    // If subtracting or toggling in face/edge mode, reset dependent lower dims before re-flushing
    if action != SelectAction::Set && action != SelectAction::Add {
        match bm.select_mode {
            SelectMode::Face => {
                for v in bm.verts.iter_mut().flatten() { v.select = false; }
                for e in bm.edges.iter_mut().flatten() { e.select = false; }
            }
            SelectMode::Edge => {
                for v in bm.verts.iter_mut().flatten() { v.select = false; }
            }
            SelectMode::Vertex => {}
        }
    }

    flush_selection(bm);
    Ok(summarize_selection(bm))
}

fn extreme_val<I: Iterator<Item = f32>>(iter: I, kind: ExtremeKind) -> Option<f32> {
    match kind {
        ExtremeKind::Max => iter.reduce(f32::max),
        ExtremeKind::Min => iter.reduce(f32::min),
    }
}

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

fn step_edge_loop(bm: &BMesh, edge_id: EdgeId, vert_id: VertId) -> Option<EdgeId> {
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

fn select_linked(bm: &mut BMesh) {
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
        let sel = bm.edge(eid).map(|e| {
            bm.vert(e.v1).map(|v| v.select).unwrap_or(false)
                && bm.vert(e.v2).map(|v| v.select).unwrap_or(false)
        }).unwrap_or(false);
        if let Some(e) = bm.edge_mut(eid) { e.select = sel; }
    }
    for fid in bm.face_ids() {
        let sel = bm.face_verts(fid).iter().all(|&vid| bm.vert(vid).map(|v| v.select).unwrap_or(false));
        if let Some(f) = bm.face_mut(fid) { f.select = sel; }
    }
}

fn select_more(bm: &mut BMesh) {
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
                if let Some(v) = bm.vert_mut(vid) { v.select = true; }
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
                if let Some(f) = bm.face_mut(fid) { f.select = true; }
            }
        }
    }
}

fn select_less(bm: &mut BMesh) {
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
                if let Some(v) = bm.vert_mut(vid) { v.select = false; }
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
                        adj.len() < 2 || adj.iter().any(|&nf| !bm.face(nf).map(|f| f.select).unwrap_or(false))
                    });
                    if has_unselected_adj {
                        to_deselect.push(fid);
                    }
                }
            }
            for fid in to_deselect {
                if let Some(f) = bm.face_mut(fid) { f.select = false; }
            }
            for v in bm.verts.iter_mut().flatten() { v.select = false; }
            for e in bm.edges.iter_mut().flatten() { e.select = false; }
        }
    }
}

pub fn summarize_selection(bm: &BMesh) -> SelectionSummary {
    let mut vert_ids = Vec::new();
    let mut edge_ids = Vec::new();
    let mut face_ids = Vec::new();
    let mut box_ = Aabb::empty();
    let mut sum_pos = Vec3::ZERO;
    let mut sum_norm = Vec3::ZERO;

    for vid in bm.vert_ids() {
        let v = bm.vert(vid).unwrap();
        if v.select {
            vert_ids.push(vid.0);
            box_.expand_point(v.pos);
            sum_pos += v.pos;
            sum_norm += v.normal;
        }
    }
    for eid in bm.edge_ids() {
        if bm.edge(eid).unwrap().select {
            edge_ids.push(eid.0);
        }
    }
    for fid in bm.face_ids() {
        let f = bm.face(fid).unwrap();
        if f.select {
            face_ids.push(fid.0);
        }
    }

    let centroid = if !vert_ids.is_empty() {
        sum_pos / (vert_ids.len() as f32)
    } else {
        Vec3::ZERO
    };
    let avg_norm = if !face_ids.is_empty() {
        let fsum: Vec3 = face_ids
            .iter()
            .filter_map(|&id| bm.face(FaceId(id)).map(|f| f.normal))
            .fold(Vec3::ZERO, |a, b| a + b);
        fsum.normalized_or(Vec3::Z)
    } else {
        sum_norm.normalized_or(Vec3::Z)
    };

    SelectionSummary {
        mode: bm.select_mode,
        selected_verts: vert_ids.len(),
        selected_edges: edge_ids.len(),
        selected_faces: face_ids.len(),
        centroid: centroid.to_array(),
        average_normal: avg_norm.to_array(),
        aabb: if box_.is_valid() { Some(box_) } else { None },
        vert_ids,
        edge_ids,
        face_ids,
    }
}
