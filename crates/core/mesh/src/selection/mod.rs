use crate::bmesh::{BMesh, EdgeId, FaceId, SelectMode, VertId};
use math::{Aabb, Axis, Mat4, Vec3};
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

fn default_angle_30() -> f32 {
    30.0
}
fn default_tol() -> f32 {
    0.01
}
fn default_one() -> usize {
    1
}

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
                let all_e = bm
                    .face_edges(fid)
                    .iter()
                    .all(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false));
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
                let all_v = bm
                    .face_verts(fid)
                    .iter()
                    .all(|&vid| bm.vert(vid).map(|v| v.select).unwrap_or(false));
                if let Some(f) = bm.face_mut(fid) {
                    f.select = all_v;
                }
            }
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

mod spatial;
pub use spatial::*;

mod topological;
pub use topological::*;
