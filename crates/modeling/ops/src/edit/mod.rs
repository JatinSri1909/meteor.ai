use math::{ear_clip_triangulate, polygon_centroid, polygon_normal_newell, Axis, Mat4, Vec2, Vec3};
pub use mesh::bevel::bevel;
use mesh::bmesh::{BMesh, EdgeId, FaceId, SelectMode, VertId};
use mesh::selection::{
    clear_selection, collect_edge_ring, flush_selection, summarize_selection, SelectionSummary,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FalloffType {
    Smooth,
    Sphere,
    Root,
    Linear,
    Sharp,
    Constant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProportionalEdit {
    pub radius: f32,
    #[serde(default = "default_smooth_falloff")]
    pub falloff: FalloffType,
}

fn default_smooth_falloff() -> FalloffType {
    FalloffType::Smooth
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PivotMode {
    #[default]
    Median,
    IndividualOrigins,
    Origin,
    Cursor,
    Custom {
        point: [f32; 3],
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeleteTarget {
    Vertices,
    Edges,
    Faces,
    OnlyFaces,
    Dissolve,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum MergeMode {
    Center,
    Cursor,
    First,
    Last,
    ByDistance { threshold: f32 },
}

pub fn triangulate_selected(bm: &mut BMesh) -> SelectionSummary {
    let sel: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&f| bm.face(f).map(|x| x.select).unwrap_or(false))
        .collect();
    let targets = if sel.is_empty() { bm.face_ids() } else { sel };

    for fid in targets {
        let Some(f) = bm.face(fid).cloned() else {
            continue;
        };
        let fv = bm.face_verts(fid);
        if fv.len() <= 3 {
            continue;
        }
        let fuv = bm.face_uvs(fid);
        let pts: Vec<Vec3> = fv.iter().map(|&v| bm.vert(v).unwrap().pos).collect();
        let tris = ear_clip_triangulate(&pts, f.normal);
        bm.remove_face(fid, false);
        for [a, b, c] in tris {
            if let Ok(nf) = bm.add_face_with_uvs(
                &[fv[a], fv[b], fv[c]],
                &[fuv[a], fuv[b], fuv[c]],
                f.material_index,
                f.smooth,
            ) {
                if let Some(new_f) = bm.face_mut(nf) {
                    new_f.select = f.select;
                    new_f.face_group.clone_from(&f.face_group);
                }
            }
        }
    }
    bm.recompute_normals();
    summarize_selection(bm)
}

pub fn poke_faces(bm: &mut BMesh, offset: f32) -> Result<SelectionSummary, String> {
    let sel: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&f| bm.face(f).map(|x| x.select).unwrap_or(false))
        .collect();
    if sel.is_empty() {
        return Err("No faces selected for poke".into());
    }
    let mut new_verts = Vec::new();
    for fid in sel {
        let f = bm.face(fid).unwrap().clone();
        let fv = bm.face_verts(fid);
        let fuv = bm.face_uvs(fid);
        let pts: Vec<Vec3> = fv.iter().map(|&v| bm.vert(v).unwrap().pos).collect();
        let center = polygon_centroid(&pts) + f.normal * offset;
        let center_uv = fuv.iter().fold(Vec2::ZERO, |a, b| a + *b) * (1.0 / fv.len() as f32);
        let cv = bm.add_vert(center);
        new_verts.push(cv);
        bm.remove_face(fid, false);
        let n = fv.len();
        for i in 0..n {
            let j = (i + 1) % n;
            let _ = bm.add_face_with_uvs(
                &[fv[i], fv[j], cv],
                &[fuv[i], fuv[j], center_uv],
                f.material_index,
                f.smooth,
            );
        }
    }
    clear_selection(bm);
    for v in new_verts {
        if let Some(bmv) = bm.vert_mut(v) {
            bmv.select = true;
        }
    }
    bm.select_mode = SelectMode::Vertex;
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

/// Project UV coordinates across the entire mesh.
pub fn set_shade_smooth(bm: &mut BMesh, smooth: bool, only_selected: bool) {
    for fid in bm.face_ids() {
        if let Some(f) = bm.face_mut(fid) {
            if !only_selected || f.select {
                f.smooth = smooth;
            }
        }
    }
}

pub fn assign_material_to_selected(bm: &mut BMesh, material_index: usize) -> usize {
    let mut count = 0;
    let any_sel = bm
        .face_ids()
        .iter()
        .any(|&f| bm.face(f).map(|x| x.select).unwrap_or(false));
    for fid in bm.face_ids() {
        if let Some(f) = bm.face_mut(fid) {
            if !any_sel || f.select {
                f.material_index = material_index;
                count += 1;
            }
        }
    }
    count
}

pub fn assign_face_group(bm: &mut BMesh, group_name: &str) -> usize {
    let mut count = 0;
    for fid in bm.face_ids() {
        if let Some(f) = bm.face_mut(fid) {
            if f.select {
                f.face_group = Some(group_name.to_string());
                count += 1;
            }
        }
    }
    count
}

pub fn spin(
    bm: &mut BMesh,
    steps: usize,
    angle_deg: f32,
    axis: Axis,
    center: [f32; 3],
) -> Result<SelectionSummary, String> {
    // Lathe / spin selected vertices/edges around `axis` through `center`!
    // Extremely useful for vases, cups, wheels, bottles, chess pieces, columns!
    let sel_edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();
    if sel_edges.is_empty() {
        return Err("Select profile edges to spin/lathe".into());
    }
    let n_steps = steps.clamp(3, 128);
    let full_circle = (angle_deg.abs() - 360.0).abs() < 1e-3;
    let total_rad = angle_deg.to_radians();
    let c = Vec3::from_array(center);
    let ax = axis.unit_vec();

    // Collect unique profile verts
    let mut prof_verts = HashSet::new();
    for &eid in &sel_edges {
        let e = bm.edge(eid).unwrap();
        prof_verts.insert(e.v1);
        prof_verts.insert(e.v2);
    }

    let ring_count = if full_circle { n_steps } else { n_steps + 1 };
    let mut rings: Vec<HashMap<VertId, VertId>> = Vec::with_capacity(ring_count);
    let mut initial_map = HashMap::new();
    for &v in &prof_verts {
        initial_map.insert(v, v);
    }
    rings.push(initial_map);

    for s in 1..ring_count {
        let ang = total_rad * (s as f32 / n_steps as f32);
        let mut map = HashMap::new();
        for &v in &prof_verts {
            let p = bm.vert(v).unwrap().pos;
            let rotated = c + (p - c).rotate_around_axis(ax, ang);
            map.insert(v, bm.add_vert(rotated));
        }
        rings.push(map);
    }

    let edge_pairs: Vec<(VertId, VertId)> = sel_edges
        .iter()
        .map(|&eid| {
            let e = bm.edge(eid).unwrap();
            (e.v1, e.v2)
        })
        .collect();

    clear_selection(bm);
    let _ = full_circle;
    let quad_segs = n_steps;
    for s in 0..quad_segs {
        let s_next = (s + 1) % ring_count;
        for &(v1, v2) in &edge_pairs {
            let a1 = rings[s][&v1];
            let a2 = rings[s][&v2];
            let b1 = rings[s_next][&v1];
            let b2 = rings[s_next][&v2];
            if a1 != b1 && a2 != b2 {
                if let Ok(nf) = bm.add_face(&[a1, a2, b2, b1]) {
                    if let Some(f) = bm.face_mut(nf) {
                        f.smooth = true;
                        f.select = true;
                    }
                }
            }
        }
    }
    let _ = FRAC_PI_2;
    bm.recalculate_normals(false);
    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    Ok(summarize_selection(bm))
}

pub fn set_edge_crease(bm: &mut BMesh, crease: f32) -> usize {
    let val = crease.clamp(0.0, 1.0);
    let mut count = 0;
    for eid in bm.edge_ids() {
        if let Some(e) = bm.edge_mut(eid) {
            if e.select {
                e.crease = val;
                count += 1;
            }
        }
    }
    count
}

// ============================================================================
// Bisect & Knife Cut
// ============================================================================

/// Slices the mesh along a plane `(plane_co, plane_no)` with optional clearing of either side and capping.
mod transform;
pub use transform::*;

mod extrude_inset;
pub use extrude_inset::*;

mod cut_slide;
pub use cut_slide::*;

mod bridge_fill;
pub use bridge_fill::*;

mod cleanup;
pub use cleanup::*;

mod uv;
pub use uv::*;

mod bisect;
pub use bisect::*;

mod knife;
pub use knife::*;
