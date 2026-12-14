use crate::bmesh::{BMesh, EdgeId, FaceId, SelectMode, VertId};
use crate::math::{
    ear_clip_triangulate, polygon_centroid, polygon_normal_newell, Axis, Mat4, Vec2, Vec3,
};
use crate::selection::{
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
    Custom { point: [f32; 3] },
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

fn falloff_weight(d: f32, radius: f32, kind: FalloffType) -> f32 {
    if radius <= 1e-8 || d >= radius {
        return 0.0;
    }
    let t = 1.0 - (d / radius).clamp(0.0, 1.0);
    match kind {
        FalloffType::Smooth => 3.0 * t * t - 2.0 * t * t * t,
        FalloffType::Sphere => (1.0 - (1.0 - t) * (1.0 - t)).max(0.0).sqrt(),
        FalloffType::Root => t.sqrt(),
        FalloffType::Linear => t,
        FalloffType::Sharp => t * t,
        FalloffType::Constant => 1.0,
    }
}

pub fn transform_selection(
    bm: &mut BMesh,
    translate: [f32; 3],
    rotate_deg: [f32; 3],
    scale: [f32; 3],
    pivot_mode: PivotMode,
    cursor_local: Vec3,
    proportional: Option<ProportionalEdit>,
) -> Result<SelectionSummary, String> {
    let selected_verts: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
        .collect();
    if selected_verts.is_empty() {
        return Err("No vertices selected for transform".into());
    }

    let t_vec = Vec3::from_array(translate);
    let r_mat = Mat4::from_euler_xyz_deg(Vec3::from_array(rotate_deg));
    let s_vec = Vec3::from_array(scale);

    if pivot_mode == PivotMode::IndividualOrigins && proportional.is_none() {
        let sel_set: HashSet<VertId> = selected_verts.iter().copied().collect();
        let mut visited = HashSet::new();
        for &start in &selected_verts {
            if !visited.insert(start) {
                continue;
            }
            let mut island = vec![start];
            let mut queue = std::collections::VecDeque::new();
            queue.push_back(start);
            while let Some(v) = queue.pop_front() {
                if let Some(bmv) = bm.vert(v) {
                    for &eid in &bmv.edges {
                        if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(v)) {
                            if sel_set.contains(&ov) && visited.insert(ov) {
                                island.push(ov);
                                queue.push_back(ov);
                            }
                        }
                    }
                }
            }
            let pivot: Vec3 = island
                .iter()
                .map(|&v| bm.vert(v).unwrap().pos)
                .fold(Vec3::ZERO, |a, b| a + b)
                / (island.len() as f32);
            let local_xf = Mat4::translation(pivot)
                * r_mat
                * Mat4::scale(s_vec)
                * Mat4::translation(-pivot);
            for vid in island {
                let old_pos = bm.vert(vid).unwrap().pos;
                bm.vert_mut(vid).unwrap().pos = local_xf.transform_point(old_pos) + t_vec;
            }
        }
        bm.recompute_normals();
        return Ok(summarize_selection(bm));
    }

    let pivot = match pivot_mode {
        PivotMode::Median | PivotMode::IndividualOrigins => {
            let sum: Vec3 = selected_verts
                .iter()
                .map(|&v| bm.vert(v).unwrap().pos)
                .fold(Vec3::ZERO, |a, b| a + b);
            sum / (selected_verts.len() as f32)
        }
        PivotMode::Origin => Vec3::ZERO,
        PivotMode::Cursor => cursor_local,
        PivotMode::Custom { point } => Vec3::from_array(point),
    };

    let local_xf = Mat4::translation(pivot)
        * r_mat
        * Mat4::scale(s_vec)
        * Mat4::translation(-pivot);

    if let Some(prop) = proportional {
        let sel_set: HashSet<VertId> = selected_verts.iter().copied().collect();
        let sel_positions: Vec<Vec3> = selected_verts
            .iter()
            .map(|&v| bm.vert(v).unwrap().pos)
            .collect();

        for vid in bm.vert_ids() {
            let old_pos = bm.vert(vid).unwrap().pos;
            let w = if sel_set.contains(&vid) {
                1.0
            } else {
                let min_d = sel_positions
                    .iter()
                    .map(|&sp| sp.distance(old_pos))
                    .reduce(f32::min)
                    .unwrap_or(f32::INFINITY);
                falloff_weight(min_d, prop.radius, prop.falloff)
            };
            if w > 0.0 {
                let target_pos = local_xf.transform_point(old_pos) + t_vec;
                bm.vert_mut(vid).unwrap().pos = old_pos.lerp(target_pos, w);
            }
        }
    } else {
        for vid in selected_verts {
            let old_pos = bm.vert(vid).unwrap().pos;
            bm.vert_mut(vid).unwrap().pos = local_xf.transform_point(old_pos) + t_vec;
        }
    }

    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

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

fn extrude_face_region(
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

fn extrude_individual_faces(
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

fn extrude_edge_region(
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

fn extrude_vert_region(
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
        let new_faces: Vec<FaceId> = summary_before.face_ids.iter().map(|&id| FaceId(id)).collect();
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

/// Bevels selected edges (or vertices if in Vertex mode with no edges selected).
pub fn bevel(
    bm: &mut BMesh,
    offset: f32,
    segments: usize,
    _profile: f32,
) -> Result<SelectionSummary, String> {
    let segs = segments.max(1).min(16);
    if offset <= 1e-6 {
        return Err("Bevel offset must be positive".into());
    }

    let sel_edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();

    if sel_edges.is_empty() {
        if bm.select_mode == SelectMode::Vertex {
            return bevel_vertices(bm, offset);
        }
        return Err("No edges selected for bevel".into());
    }

    let bev_set: HashSet<EdgeId> = sel_edges.iter().copied().collect();

    // Snapshot original topology so we can construct clean bevel strips, trimmed original faces, and corner patches
    #[derive(Clone)]
    struct OrigFace {
        verts: Vec<VertId>,
        uvs: Vec<Vec2>,
        mat: usize,
        smooth: bool,
        group: Option<String>,
    }
    let mut orig_faces: HashMap<FaceId, OrigFace> = HashMap::new();
    for fid in bm.face_ids() {
        let f = bm.face(fid).unwrap().clone();
        orig_faces.insert(
            fid,
            OrigFace {
                verts: bm.face_verts(fid),
                uvs: bm.face_uvs(fid),
                mat: f.material_index,
                smooth: f.smooth,
                group: f.face_group,
            },
        );
    }

    // Collect vertices touched by beveled edges
    let mut touched_verts: HashSet<VertId> = HashSet::new();
    for &eid in &sel_edges {
        if let Some(e) = bm.edge(eid) {
            touched_verts.insert(e.v1);
            touched_verts.insert(e.v2);
        }
    }

    // For each (face, vertex) pair where face touches a beveled edge at vertex, compute the inset corner position(s).
    // Specifically, for a face F with ordered vertices [..., v_prev, v, v_next, ...]:
    // edge_in = (v_prev, v), edge_out = (v, v_next).
    // If edge_in is beveled, the corner shifts away from edge_in into F along edge_out (or perp to edge_in).
    // If edge_out is beveled, the corner shifts away from edge_out into F.
    // Let's compute a clean corner point `corner_vert[(fid, vid, side)]` where:
    //   - if both edges at `vid` in `fid` are NOT beveled -> reuse `vid`
    //   - if one or both are beveled -> create offset vertex inside `fid`!
    // And if BOTH `edge_in` and `edge_out` are beveled at `vid`, or `k >= 2` beveled edges meet at `vid`:
    //   Each edge-side `(eid, fid)` gets a unique vertex at `(vid, eid, fid)` OR shared across corner when `k == 2` non-beveled!
    // Wait: let's trace the exact vertex-to-face-corner mapping! It's super clean:
    // For each `(fid, vid)` in a face adjacent to any beveled edge:
    //   If `fid` has edge_in = (v_prev, v) and edge_out = (v, v_next):
    //   - Displacement from `edge_in` into `fid`: if `edge_in` is beveled, move along `(p_next - p_v)` normalized (or in-plane perp to `edge_in`) by `offset` (clamped to half edge length).
    //   - Displacement from `edge_out` into `fid`: if `edge_out` is beveled, move along `(p_prev - p_v)` normalized by `offset` (clamped).
    //   Wait: if `edge_in` is NOT beveled and `edge_out` IS beveled, the point stays ON `edge_in`! So it slides along `edge_in` by `offset`!
    //   Let's check: for a single beveled edge on a cube (e.g. top-front edge), its two faces are TOP and FRONT.
    //   At corner `v` (top-front-right):
    //     - In TOP face: `edge_in` = top-front (beveled), `edge_out` = top-right (NOT beveled). Point slides along top-right by `offset`!
    //     - In FRONT face: `edge_in` = front-right (NOT beveled), `edge_out` = top-front (beveled). Point slides along front-right by `offset`!
    //     - In RIGHT face: neither `edge_in` nor `edge_out` is beveled! Wait — RIGHT face STILL touches `v`! And `v` got split into two points: one along top-right and one along front-right! So in RIGHT face, `v` must be replaced by `[front_right_pt, top_right_pt]` (a chamfer triangle/notch on RIGHT face)!
    //   THAT'S the exact insight that makes B-Mesh bevel 100% manifold in all cases!

    // Let's generalize that insight cleanly:
    // Order the faces around each touched vertex `v` in cyclic fan order (or walk edges around `v`).
    // For each edge `e` incident to `v`:
    //   - If `e` is NOT beveled, AND `v` is touched by >= 1 beveled edge:
    //     Does `e` slide? Only if `e` lies between two beveled faces? No:
    //     Around `v`, look at each face-corner `(fid, v)` with incoming edge `e_in` and outgoing edge `e_out`:
    //     Case A: Neither `e_in` nor `e_out` is beveled. Wait: if `v` has beveled edges elsewhere, the corner `(fid, v)` has two endpoints corresponding to `e_in` and `e_out` ONLY if those edges were moved. Wait: on the RIGHT face above, `e_in` = front-right (not beveled), `e_out` = top-right (not beveled), yet BOTH `front-right` and `top-right` had a beveled edge at their OTHER end? No, at `v` itself!
    //     Because `top-front` was beveled, every face adjacent to `top-front` (TOP and FRONT) moved its boundary away from `top-front`!
    //     That pulled the vertex `v` along `top-right` (in TOP) and along `front-right` (in FRONT).
    //     Therefore, in RIGHT face, `v` split into TWO points: the point on `front-right` and the point on `top-right`!

    // Let's represent every point created around `v` cleanly by `(v, face_id)` or `(v, edge_id)`!
    // Look how clean this is:
    // For each touched vertex `v`, and each face `fid` containing `v`:
    //   Let `e_in` and `e_out` be the two edges of `fid` meeting at `v`.
    //   Let `d_in = beveled(e_in) ? offset : 0` and `d_out = beveled(e_out) ? offset : 0`.
    //   Wait: what if `d_in == 0 && d_out == 0`?
    //     Then `fid` itself has NO beveled edges at `v`, BUT `e_in` or `e_out` might be shared with ANOTHER face that DOES have a beveled edge!
    //     Specifically: for each non-beveled edge `e` incident to `v`, if ANY face adjacent to `e` has a beveled edge at `v`, then `e` gets ONE split point `split_on_edge[(v, e)]` at distance `offset` from `v` along `e`!
    //     And for each beveled edge `e` incident to `v`, `e` separates two faces `f_left` and `f_right`. Each of those faces creates a point at `(v, e, fid)`!
    //     Wait: if `f_left` has `e_in` beveled and `e_out` NOT beveled, its point for `e_in` IS `split_on_edge[(v, e_out)]`!
    //     And if `f_left` has BOTH `e_in` and `e_out` beveled, its single corner point in `f_left` is offset inward along BOTH `e_in` and `e_out`!

    // Let's write this out cleanly:
    // 1. For every `(fid, vid)` where `vid` is in `touched_verts`:
    //    Compute the 1 or 2 replacement vertices for `vid` inside `fid`!
    //    Wait: how many vertices replace `vid` inside `fid`?
    //    - If `e_in` is beveled AND `e_out` is beveled -> 1 vertex inside `fid` (offset along both edges into `fid`)!
    //    - If `e_in` is beveled AND `e_out` is NOT beveled -> 1 vertex on `e_out` at distance `offset` from `vid`!
    //    - If `e_in` is NOT beveled AND `e_out` is beveled -> 1 vertex on `e_in` at distance `offset` from `vid`!
    //    - If NEITHER `e_in` nor `e_out` is beveled ->
    //        - if `e_in` has a split point (because the other face of `e_in` beveled at `vid`), use `split_on_edge[(vid, e_in)]`; else use `vid`? Wait: if `e_in` has a split point AND `e_out` has a split point (like RIGHT face of cube!), replace `vid` in `fid` with `[pt(e_in), pt(e_out)]`!
    //        - if only `e_in` has a split point, replace `vid` with `[pt(e_in), vid]`? Wait: around a manifold vertex `v`, a non-beveled edge `e` only gets split if the other edge of the adjacent face at `v` was beveled — meaning `v` IS replaced on the non-beveled edge! If `e_out` was NOT split, `vid` still exists at its original position? No, if `v` has ANY beveled edge, does `v` survive? Only if `v` has degree >= 3 and an unsplit edge has NO beveled face! Wait: in that case `vid` itself can sit at `v_pos`, so `[pt(e_in), vid]` connects `pt(e_in)` to `vid`!

    let mut non_bev_split: HashMap<(VertId, EdgeId), VertId> = HashMap::new();
    let mut face_corner_vert: HashMap<(FaceId, VertId), VertId> = HashMap::new();

    // Snapshot vertex positions so we can freely mutate `bm` while reading original coordinates
    let orig_pos: HashMap<VertId, Vec3> = bm
        .vert_ids()
        .into_iter()
        .map(|vid| (vid, bm.vert(vid).unwrap().pos))
        .collect();

    // Step 1: Identify every non-beveled edge `e` touching `touched_verts` that borders a face with a beveled edge at `v`.
    for &eid in &bm.edge_ids() {
        if bev_set.contains(&eid) {
            continue;
        }
        let e = bm.edge(eid).unwrap().clone();
        for (v_here, v_other) in [(e.v1, e.v2), (e.v2, e.v1)] {
            if !touched_verts.contains(&v_here) {
                continue;
            }
            let touches_bev_in_adj = bm.edge_faces(eid).into_iter().any(|fid| {
                let fe = bm.face_edges(fid);
                fe.iter().any(|&oe| {
                    oe != eid
                        && bev_set.contains(&oe)
                        && bm.edge(oe).map(|x| x.contains_vert(v_here)).unwrap_or(false)
                })
            });
            if touches_bev_in_adj {
                let p0 = orig_pos[&v_here];
                let p1 = orig_pos[&v_other];
                let dir = p1 - p0;
                let len = dir.length();
                let d = offset.min(len * 0.45);
                let new_v = bm.add_vert(p0 + dir.normalized_or(Vec3::Z) * d);
                non_bev_split.insert((v_here, eid), new_v);
            }
        }
    }

    // Step 2: Create `face_corner_vert[(fid, vid)]` for every face that has at least one beveled edge at `vid`.
    let face_ids_all: Vec<FaceId> = orig_faces.keys().copied().collect();
    for &fid in &face_ids_all {
        let of = &orig_faces[&fid];
        let n = of.verts.len();
        for i in 0..n {
            let v = of.verts[i];
            if !touched_verts.contains(&v) {
                continue;
            }
            let v_prev = of.verts[(i + n - 1) % n];
            let v_next = of.verts[(i + 1) % n];
            let e_in = bm.find_edge(v_prev, v).unwrap();
            let e_out = bm.find_edge(v, v_next).unwrap();
            let b_in = bev_set.contains(&e_in);
            let b_out = bev_set.contains(&e_out);

            match (b_in, b_out) {
                (true, true) => {
                    let pv = orig_pos[&v];
                    let dir_prev = orig_pos[&v_prev] - pv;
                    let dir_next = orig_pos[&v_next] - pv;
                    let d1 = offset.min(dir_prev.length() * 0.45);
                    let d2 = offset.min(dir_next.length() * 0.45);
                    let new_pos = pv
                        + dir_prev.normalized_or(Vec3::X) * d1
                        + dir_next.normalized_or(Vec3::Y) * d2;
                    let nv = bm.add_vert(new_pos);
                    face_corner_vert.insert((fid, v), nv);
                }
                (true, false) => {
                    // Point lies on non-beveled edge `e_out`
                    let nv = *non_bev_split
                        .entry((v, e_out))
                        .or_insert_with(|| {
                            let pv = orig_pos[&v];
                            let dir = orig_pos[&v_next] - pv;
                            let d = offset.min(dir.length() * 0.45);
                            bm.add_vert(pv + dir.normalized_or(Vec3::Z) * d)
                        });
                    face_corner_vert.insert((fid, v), nv);
                }
                (false, true) => {
                    // Point lies on non-beveled edge `e_in`
                    let nv = *non_bev_split
                        .entry((v, e_in))
                        .or_insert_with(|| {
                            let pv = orig_pos[&v];
                            let dir = orig_pos[&v_prev] - pv;
                            let d = offset.min(dir.length() * 0.45);
                            bm.add_vert(pv + dir.normalized_or(Vec3::Z) * d)
                        });
                    face_corner_vert.insert((fid, v), nv);
                }
                (false, false) => {}
            }
        }
    }

    // Snapshot beveled edge data before mutating faces
    struct BevEdgeData {
        v1: VertId,
        v2: VertId,
        adj_faces: Vec<FaceId>,
    }
    let mut bev_edges_data = Vec::with_capacity(sel_edges.len());
    for &eid in &sel_edges {
        let e = bm.edge(eid).unwrap().clone();
        bev_edges_data.push(BevEdgeData {
            v1: e.v1,
            v2: e.v2,
            adj_faces: bm.edge_faces(eid),
        });
    }

    // Track which vertices are completely replaced (all incident faces used replacement verts)
    let mut faces_to_rebuild = Vec::new();
    for &fid in &face_ids_all {
        let of = &orig_faces[&fid];
        if of.verts.iter().any(|v| touched_verts.contains(v)) {
            faces_to_rebuild.push(fid);
        }
    }

    // Build replacement vertex loops for each affected face
    struct NewFaceSpec {
        verts: Vec<VertId>,
        uvs: Vec<Vec2>,
        mat: usize,
        smooth: bool,
        group: Option<String>,
    }
    let mut rebuilt_faces = Vec::with_capacity(faces_to_rebuild.len());
    for &fid in &faces_to_rebuild {
        let of = &orig_faces[&fid];
        let n = of.verts.len();
        let mut new_verts = Vec::with_capacity(n + 2);
        let mut new_uvs = Vec::with_capacity(n + 2);
        for i in 0..n {
            let v = of.verts[i];
            if let Some(&cv) = face_corner_vert.get(&(fid, v)) {
                new_verts.push(cv);
                new_uvs.push(of.uvs[i]);
            } else if touched_verts.contains(&v) {
                let v_prev = of.verts[(i + n - 1) % n];
                let v_next = of.verts[(i + 1) % n];
                let e_in = bm.find_edge(v_prev, v).unwrap();
                let e_out = bm.find_edge(v, v_next).unwrap();
                match (
                    non_bev_split.get(&(v, e_in)).copied(),
                    non_bev_split.get(&(v, e_out)).copied(),
                ) {
                    (Some(a), Some(b)) => {
                        new_verts.push(a);
                        new_uvs.push(of.uvs[i]);
                        if a != b {
                            new_verts.push(b);
                            new_uvs.push(of.uvs[i]);
                        }
                    }
                    (Some(a), None) => {
                        new_verts.push(a);
                        new_uvs.push(of.uvs[i]);
                        new_verts.push(v);
                        new_uvs.push(of.uvs[i]);
                    }
                    (None, Some(b)) => {
                        new_verts.push(v);
                        new_uvs.push(of.uvs[i]);
                        new_verts.push(b);
                        new_uvs.push(of.uvs[i]);
                    }
                    (None, None) => {
                        new_verts.push(v);
                        new_uvs.push(of.uvs[i]);
                    }
                }
            } else {
                new_verts.push(v);
                new_uvs.push(of.uvs[i]);
            }
        }
        rebuilt_faces.push((fid, NewFaceSpec {
            verts: new_verts,
            uvs: new_uvs,
            mat: of.mat,
            smooth: of.smooth,
            group: of.group.clone(),
        }));
    }

    // Remove affected faces and beveled edges
    for (fid, _) in &rebuilt_faces {
        bm.remove_face(*fid, false);
    }
    for &eid in &sel_edges {
        bm.remove_edge(eid, false);
    }

    clear_selection(bm);

    // Re-add rebuilt original faces
    for (_, spec) in rebuilt_faces {
        if spec.verts.len() >= 3 {
            if let Ok(nf) = bm.add_face_with_uvs(&spec.verts, &spec.uvs, spec.mat, spec.smooth) {
                if let Some(f) = bm.face_mut(nf) {
                    f.face_group = spec.group;
                }
            }
        }
    }

    // Build bevel strip faces along each beveled edge (with `segs` rounded profile subdivisions!)
    let mut created_bevel_faces = Vec::new();
    // Also record edge-end pairs at each vertex `v` for building corner patches when >= 3 beveled edges meet
    let mut vert_corner_loops: HashMap<VertId, Vec<Vec<VertId>>> = HashMap::new();

    for bed in &bev_edges_data {
        if bed.adj_faces.len() != 2 {
            continue;
        }
        let f_a = bed.adj_faces[0];
        let f_b = bed.adj_faces[1];

        // Determine orientation of (v1 -> v2) in f_a so bevel strip matches outward winding
        let of_a = &orig_faces[&f_a];
        let pos_v1 = of_a.verts.iter().position(|&v| v == bed.v1).unwrap();
        let pos_v2 = of_a.verts.iter().position(|&v| v == bed.v2).unwrap();
        let n_a = of_a.verts.len();
        let f_a_forward = (pos_v1 + 1) % n_a == pos_v2;
        // In f_a, the edge was traversed v1->v2 if forward, so bevel face connects:
        //   if f_a_forward: [a1, a2, b2, b1] ? Let's check!
        //   Wait: f_a was on the left of v1->v2, and we removed v1->v2 and shifted f_a inward to (a1 -> a2).
        //   So the exposed boundary edge of f_a goes in the OPPOSITE direction (a2 -> a1) or same (a1 -> a2)?
        //   In f_a, loop had (v1 -> v2). Replacing v1 with a1 and v2 with a2 gives (a1 -> a2) inside f_a!
        //   Therefore the adjacent bevel strip must traverse (a2 -> a1) along f_a, and (b1 -> b2) along f_b!
        //   So bevel quad is [a1, b1, b2, a2] when f_a_forward! Let's verify:
        //   Shared edge with f_a: f_a has a1->a2, bevel quad [a1, b1, b2, a2] has a2->a1! Opposite = manifold!
        //   Shared edge with f_b: f_b had v2->v1 (b2->b1), bevel quad has b1->b2! Opposite = manifold!
        let (a1, a2, b1, b2) = if f_a_forward {
            (
                face_corner_vert[&(f_a, bed.v1)],
                face_corner_vert[&(f_a, bed.v2)],
                face_corner_vert[&(f_b, bed.v1)],
                face_corner_vert[&(f_b, bed.v2)],
            )
        } else {
            (
                face_corner_vert[&(f_b, bed.v1)],
                face_corner_vert[&(f_b, bed.v2)],
                face_corner_vert[&(f_a, bed.v1)],
                face_corner_vert[&(f_a, bed.v2)],
            )
        };

        let p1_orig = orig_pos[&bed.v1];
        let p2_orig = orig_pos[&bed.v2];
        let pa1 = bm.vert(a1).unwrap().pos;
        let pb1 = bm.vert(b1).unwrap().pos;
        let pa2 = bm.vert(a2).unwrap().pos;
        let pb2 = bm.vert(b2).unwrap().pos;

        // Build `segs + 1` rails between a and b using quadratic/circular interpolation around original edge!
        let mut rails_v1 = Vec::with_capacity(segs + 1);
        let mut rails_v2 = Vec::with_capacity(segs + 1);
        rails_v1.push(a1);
        rails_v2.push(a2);

        for s in 1..segs {
            let t = s as f32 / segs as f32;
            let pos1 = arc_lerp(pa1, pb1, p1_orig, t);
            let pos2 = arc_lerp(pa2, pb2, p2_orig, t);
            rails_v1.push(bm.add_vert(pos1));
            rails_v2.push(bm.add_vert(pos2));
        }
        rails_v1.push(b1);
        rails_v2.push(b2);

        vert_corner_loops
            .entry(bed.v1)
            .or_default()
            .push(rails_v1.clone());
        let mut rev_v2 = rails_v2.clone();
        rev_v2.reverse();
        vert_corner_loops
            .entry(bed.v2)
            .or_default()
            .push(rev_v2);

        let mat = of_a.mat;
        let smooth = segs > 1 || of_a.smooth;
        for s in 0..segs {
            if let Ok(nf) = bm.add_face_with_uvs(
                &[rails_v1[s], rails_v1[s + 1], rails_v2[s + 1], rails_v2[s]],
                &[
                    Vec2::new(s as f32 / segs as f32, 0.0),
                    Vec2::new((s + 1) as f32 / segs as f32, 0.0),
                    Vec2::new((s + 1) as f32 / segs as f32, 1.0),
                    Vec2::new(s as f32 / segs as f32, 1.0),
                ],
                mat,
                smooth,
            ) {
                created_bevel_faces.push(nf);
            }
        }
    }

    // Step 3: Fill corner patches at vertices where >= 2 bevel strips meet!
    // Each entry in `vert_corner_loops[v]` is an open boundary chain `[r0, ..., r_segs]`.
    // Wait: when 2 beveled edges meet at `v` (e.g., cylinder rim), their chains share endpoints `a1 == a2` or are connected across the faces!
    // Actually, for `k >= 2` beveled edges meeting at `v`, collect the boundary loop of the open hole around `v`!
    for (&vid, chains) in &vert_corner_loops {
        // Every edge in a chain is currently a boundary edge (1 face) or we can stitch chains together
        // by chaining endpoints that match OR have a single edge connecting them in bm!
        let mut hole_verts: Vec<VertId> = Vec::new();
        let mut chain_pts: HashSet<VertId> = HashSet::new();
        for ch in chains {
            for &cv in ch {
                chain_pts.insert(cv);
            }
        }

        // Collect all boundary edges touching `chain_pts` that belong to a created bevel face or rebuilt face
        let mut adj_map: HashMap<VertId, Vec<VertId>> = HashMap::new();
        for eid in bm.edge_ids() {
            if let Some(e) = bm.edge(eid) {
                if e.loops.len() == 1 && chain_pts.contains(&e.v1) && chain_pts.contains(&e.v2) {
                    adj_map.entry(e.v1).or_default().push(e.v2);
                    adj_map.entry(e.v2).or_default().push(e.v1);
                }
            }
        }

        // If `chains.len() >= 3` (true corner, e.g. cube corner!), stitch the open loop into a corner face!
        // (When `chains.len() == 2` on a manifold ring, the two strips already share the split vertex on the non-beveled cross edge if segs==1, OR if segs>1 there's a small triangle/fan hole between the rails!)
        if let Some(&start) = adj_map.keys().min() {
            let mut curr = start;
            let mut prev = None;
            for _ in 0..=chain_pts.len() + 2 {
                hole_verts.push(curr);
                let next_opt = adj_map
                    .get(&curr)
                    .and_then(|nbrs| nbrs.iter().copied().find(|&n| Some(n) != prev && (n == start && hole_verts.len() >= 3 || !hole_verts.contains(&n))));
                match next_opt {
                    Some(nxt) if nxt == start => break,
                    Some(nxt) => {
                        prev = Some(curr);
                        curr = nxt;
                    }
                    None => break,
                }
            }
            if hole_verts.len() >= 3 {
                // Ensure outward normal points roughly like original vertex normal
                let v_orig_norm = bm.vert(vid).map(|v| v.normal).unwrap_or(Vec3::Z);
                let pts: Vec<Vec3> = hole_verts.iter().map(|&v| bm.vert(v).unwrap().pos).collect();
                let n = crate::math::polygon_normal_newell(&pts);
                if n.dot(v_orig_norm) < 0.0 {
                    hole_verts.reverse();
                }
                let uvs = vec![Vec2::ZERO; hole_verts.len()];
                if let Ok(cf) = bm.add_face_with_uvs(&hole_verts, &uvs, 0, segs > 1) {
                    created_bevel_faces.push(cf);
                }
            }
        }
    }

    // Remove isolated original vertices that now have 0 edges
    for vid in touched_verts {
        if let Some(v) = bm.vert(vid) {
            if v.edges.is_empty() {
                bm.remove_vert(vid);
            }
        }
    }

    for fid in created_bevel_faces {
        if let Some(f) = bm.face_mut(fid) {
            f.select = true;
        }
    }
    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

fn arc_lerp(pa: Vec3, pb: Vec3, corner: Vec3, t: f32) -> Vec3 {
    // Circular/quadratic Bezier blend around `corner` for smooth rounded bevel
    let va = pa - corner;
    let vb = pb - corner;
    let angle = va.angle_between(vb);
    if angle > 0.05 && angle < std::f32::consts::PI - 0.05 {
        // Slerp-like quadratic Bezier with mid control at corner * 0.55 + mid * 0.45
        let mid = (pa + pb) * 0.5;
        let ctrl = corner.lerp(mid, 0.25);
        let u = 1.0 - t;
        pa * (u * u) + ctrl * (2.0 * u * t) + pb * (t * t)
    } else {
        pa.lerp(pb, t)
    }
}

fn bevel_vertices(bm: &mut BMesh, offset: f32) -> Result<SelectionSummary, String> {
    let sel_verts: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&vid| bm.vert(vid).map(|v| v.select).unwrap_or(false))
        .collect();
    if sel_verts.is_empty() {
        return Err("No vertices selected for vertex bevel".into());
    }
    for vid in sel_verts {
        let Some(v) = bm.vert(vid).cloned() else { continue };
        let inc_faces = bm.vert_faces(vid);
        if inc_faces.is_empty() {
            continue;
        }
        // Create one chamfer vert per incident edge
        let mut edge_to_new: HashMap<EdgeId, VertId> = HashMap::new();
        for &eid in &v.edges {
            if let Some(e) = bm.edge(eid) {
                if let Some(ov) = e.other_vert(vid) {
                    let op = bm.vert(ov).unwrap().pos;
                    let dir = op - v.pos;
                    let d = offset.min(dir.length() * 0.45);
                    let nv = bm.add_vert(v.pos + dir.normalized_or(Vec3::Z) * d);
                    edge_to_new.insert(eid, nv);
                }
            }
        }
        let mut cap_edges: Vec<(VertId, VertId)> = Vec::new();
        for fid in inc_faces {
            let f = bm.face(fid).unwrap().clone();
            let fverts = bm.face_verts(fid);
            let fuvs = bm.face_uvs(fid);
            let n = fverts.len();
            let pos = fverts.iter().position(|&x| x == vid).unwrap();
            let v_prev = fverts[(pos + n - 1) % n];
            let v_next = fverts[(pos + 1) % n];
            let e_in = bm.find_edge(v_prev, vid).unwrap();
            let e_out = bm.find_edge(vid, v_next).unwrap();
            let n1 = edge_to_new[&e_in];
            let n2 = edge_to_new[&e_out];
            cap_edges.push((n2, n1));

            let mut new_fv = Vec::with_capacity(n + 1);
            let mut new_fuv = Vec::with_capacity(n + 1);
            for i in 0..n {
                if i == pos {
                    new_fv.push(n1);
                    new_fuv.push(fuvs[i]);
                    new_fv.push(n2);
                    new_fuv.push(fuvs[i]);
                } else {
                    new_fv.push(fverts[i]);
                    new_fuv.push(fuvs[i]);
                }
            }
            bm.remove_face(fid, false);
            let _ = bm.add_face_with_uvs(&new_fv, &new_fuv, f.material_index, f.smooth);
        }
        bm.remove_vert(vid);

        // Stitch cap polygon from `cap_edges`
        if let Some(ordered) = order_directed_loop(&cap_edges) {
            let uvs = vec![Vec2::ZERO; ordered.len()];
            let _ = bm.add_face_with_uvs(&ordered, &uvs, 0, false);
        }
    }
    bm.recompute_normals();
    flush_selection(bm);
    Ok(summarize_selection(bm))
}

fn order_directed_loop(pairs: &[(VertId, VertId)]) -> Option<Vec<VertId>> {
    if pairs.len() < 3 {
        return None;
    }
    let map: HashMap<VertId, VertId> = pairs.iter().copied().collect();
    let start = pairs[0].0;
    let mut out = vec![start];
    let mut curr = start;
    for _ in 0..pairs.len() {
        let nxt = *map.get(&curr)?;
        if nxt == start {
            return if out.len() >= 3 { Some(out) } else { None };
        }
        out.push(nxt);
        curr = nxt;
    }
    None
}

/// Inserts `cuts` edge loops across the quad strip defined by `seed_edge` (or closest edge to `near_point`).
pub fn loop_cut(
    bm: &mut BMesh,
    seed_edge: Option<u32>,
    near_point: Option<[f32; 3]>,
    cuts: usize,
    slide: f32,
) -> Result<SelectionSummary, String> {
    let n_cuts = cuts.max(1).min(32);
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
        let (v_start, v_end) = edge_dir
            .get(&eid)
            .copied()
            .unwrap_or_else(|| {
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

pub fn subdivide(
    bm: &mut BMesh,
    cuts: usize,
    smoothness: f32,
) -> Result<SelectionSummary, String> {
    let n_cuts = cuts.max(1).min(8);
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
                    let uv00 = info.uvs[0].lerp(info.uvs[1], u0).lerp(info.uvs[3].lerp(info.uvs[2], u0), v0);
                    let uv10 = info.uvs[0].lerp(info.uvs[1], u1).lerp(info.uvs[3].lerp(info.uvs[2], u1), v0);
                    let uv11 = info.uvs[0].lerp(info.uvs[1], u1).lerp(info.uvs[3].lerp(info.uvs[2], u1), v1);
                    let uv01 = info.uvs[0].lerp(info.uvs[1], u0).lerp(info.uvs[3].lerp(info.uvs[2], u0), v1);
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
            let pts: Vec<Vec3> = info.corners.iter().map(|&v| bm.vert(v).unwrap().pos).collect();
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

/// Bridges two selected disconnected edge loops with quad faces.
pub fn bridge_edge_loops(
    bm: &mut BMesh,
    segments: usize,
    twist: i32,
) -> Result<SelectionSummary, String> {
    // If two disconnected faces (or face islands) are selected in Face mode,
    // automatically open them and bridge their boundary loops!
    let sel_faces: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&fid| bm.face(fid).map(|f| f.select).unwrap_or(false))
        .collect();
    if sel_faces.len() >= 2 {
        let sel_face_set: HashSet<FaceId> = sel_faces.iter().copied().collect();
        // Group selected faces into connected islands (sharing an edge)
        let mut visited_f = HashSet::new();
        let mut islands: Vec<Vec<FaceId>> = Vec::new();
        for &sf in &sel_faces {
            if !visited_f.insert(sf) {
                continue;
            }
            let mut island = vec![sf];
            let mut q = std::collections::VecDeque::new();
            q.push_back(sf);
            while let Some(cf) = q.pop_front() {
                for eid in bm.face_edges(cf) {
                    for nf in bm.edge_faces(eid) {
                        if sel_face_set.contains(&nf) && visited_f.insert(nf) {
                            island.push(nf);
                            q.push_back(nf);
                        }
                    }
                }
            }
            islands.push(island);
        }

        if islands.len() == 2 {
            let mut boundary_edges = Vec::new();
            for island in &islands {
                let iset: HashSet<FaceId> = island.iter().copied().collect();
                for &fid in island {
                    for eid in bm.face_edges(fid) {
                        let adj_in_island = bm
                            .edge_faces(eid)
                            .into_iter()
                            .filter(|nf| iset.contains(nf))
                            .count();
                        if adj_in_island == 1 {
                            boundary_edges.push(eid);
                        }
                    }
                }
            }
            for fid in sel_faces {
                bm.remove_face(fid, false);
            }
            clear_selection(bm);
            for eid in boundary_edges {
                if let Some(e) = bm.edge_mut(eid) {
                    e.select = true;
                }
            }
            bm.select_mode = SelectMode::Edge;
        }
    }

    let sel_edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();
    if sel_edges.len() < 6 {
        return Err("Select two edge loops (>= 3 edges each) to bridge".into());
    }

    // Partition selected edges into connected components
    let mut adj: HashMap<VertId, Vec<VertId>> = HashMap::new();
    for &eid in &sel_edges {
        let e = bm.edge(eid).unwrap();
        adj.entry(e.v1).or_default().push(e.v2);
        adj.entry(e.v2).or_default().push(e.v1);
    }

    let mut visited = HashSet::new();
    let mut loops: Vec<Vec<VertId>> = Vec::new();
    for &start in adj.keys() {
        if visited.contains(&start) {
            continue;
        }
        let mut ordered = Vec::new();
        let mut curr = start;
        let mut prev = None;
        loop {
            if !visited.insert(curr) {
                break;
            }
            ordered.push(curr);
            let next_opt = adj
                .get(&curr)
                .and_then(|nbrs| nbrs.iter().copied().find(|&n| Some(n) != prev && !visited.contains(&n)));
            match next_opt {
                Some(n) => {
                    prev = Some(curr);
                    curr = n;
                }
                None => break,
            }
        }
        if ordered.len() >= 3 {
            loops.push(ordered);
        }
    }

    if loops.len() != 2 {
        return Err(format!(
            "Expected exactly 2 selected edge loops to bridge, found {}",
            loops.len()
        ));
    }

    let loop_a = &loops[0];
    let mut loop_b = loops[1].clone();
    if loop_a.len() != loop_b.len() {
        return Err(format!(
            "Bridge requires equal vertex count on both loops ({} vs {})",
            loop_a.len(),
            loop_b.len()
        ));
    }
    let n = loop_a.len();

    // Align winding of loop_b to match loop_a (relative to axis between centroids)
    let ca = polygon_centroid(&loop_a.iter().map(|&v| bm.vert(v).unwrap().pos).collect::<Vec<_>>());
    let cb = polygon_centroid(&loop_b.iter().map(|&v| bm.vert(v).unwrap().pos).collect::<Vec<_>>());
    let axis = (cb - ca).normalized_or(Vec3::Z);

    let na = polygon_normal_newell(&loop_a.iter().map(|&v| bm.vert(v).unwrap().pos).collect::<Vec<_>>());
    let nb = polygon_normal_newell(&loop_b.iter().map(|&v| bm.vert(v).unwrap().pos).collect::<Vec<_>>());
    if na.dot(axis) * nb.dot(axis) < 0.0 {
        loop_b.reverse();
    }

    // Rotate loop_b to minimize sum of edge lengths to loop_a
    let mut best_shift = 0usize;
    let mut best_dist = f32::INFINITY;
    for shift in 0..n {
        let d: f32 = (0..n)
            .map(|i| {
                bm.vert(loop_a[i])
                    .unwrap()
                    .pos
                    .distance_sq(bm.vert(loop_b[(i + shift) % n]).unwrap().pos)
            })
            .sum();
        if d < best_dist {
            best_dist = d;
            best_shift = shift;
        }
    }
    let total_shift = (best_shift as isize + twist as isize).rem_euclid(n as isize) as usize;
    loop_b.rotate_left(total_shift);

    // Check outward winding against centroid
    let segs = segments.max(1).min(32);
    let mut rings: Vec<Vec<VertId>> = Vec::with_capacity(segs + 1);
    rings.push(loop_a.clone());
    for s in 1..segs {
        let t = s as f32 / segs as f32;
        let ring: Vec<VertId> = (0..n)
            .map(|i| {
                let pa = bm.vert(loop_a[i]).unwrap().pos;
                let pb = bm.vert(loop_b[i]).unwrap().pos;
                bm.add_vert(pa.lerp(pb, t))
            })
            .collect();
        rings.push(ring);
    }
    rings.push(loop_b);

    // Determine if bridge quads should be [r0[i], r0[i+1], r1[i+1], r1[i]] or reversed so normal faces outward from bridge axis
    let mid_center = (ca + cb) * 0.5;
    let p00 = bm.vert(rings[0][0]).unwrap().pos;
    let p01 = bm.vert(rings[0][1 % n]).unwrap().pos;
    let p10 = bm.vert(rings[1][0]).unwrap().pos;
    let test_norm = (p01 - p00).cross(p10 - p00);
    let outward = p00 - mid_center;
    let flip_quad = test_norm.dot(outward) < 0.0;

    clear_selection(bm);
    for s in 0..segs {
        for i in 0..n {
            let j = (i + 1) % n;
            let quad = if flip_quad {
                [rings[s][j], rings[s][i], rings[s + 1][i], rings[s + 1][j]]
            } else {
                [rings[s][i], rings[s][j], rings[s + 1][j], rings[s + 1][i]]
            };
            if let Ok(nf) = bm.add_face(&quad) {
                if let Some(f) = bm.face_mut(nf) {
                    f.select = true;
                }
            }
        }
    }

    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

/// Fills selected boundary edges or selected vertices into a new face (`F` key).
pub fn make_face(bm: &mut BMesh) -> Result<SelectionSummary, String> {
    let sel_edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();

    let ordered_verts = if sel_edges.len() >= 3 {
        let mut adj: HashMap<VertId, Vec<VertId>> = HashMap::new();
        for &eid in &sel_edges {
            let e = bm.edge(eid).unwrap();
            adj.entry(e.v1).or_default().push(e.v2);
            adj.entry(e.v2).or_default().push(e.v1);
        }
        let start = *adj.keys().min().unwrap();
        let mut out = Vec::new();
        let mut visited = HashSet::new();
        let mut curr = start;
        let mut prev = None;
        loop {
            if !visited.insert(curr) {
                break;
            }
            out.push(curr);
            let next_opt = adj
                .get(&curr)
                .and_then(|nbrs| nbrs.iter().copied().find(|&n| Some(n) != prev && !visited.contains(&n)));
            match next_opt {
                Some(n) => {
                    prev = Some(curr);
                    curr = n;
                }
                None => break,
            }
        }
        out
    } else {
        // Order selected vertices cyclically around their centroid
        let sel_v: Vec<VertId> = bm
            .vert_ids()
            .into_iter()
            .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
            .collect();
        if sel_v.len() < 3 {
            return Err("Select at least 3 vertices or edges to make_face".into());
        }
        let pts: Vec<Vec3> = sel_v.iter().map(|&v| bm.vert(v).unwrap().pos).collect();
        let center = polygon_centroid(&pts);
        let normal = polygon_normal_newell(&pts);
        let (u, v) = crate::math::orthonormal_basis(normal);
        let mut with_angle: Vec<(VertId, f32)> = sel_v
            .into_iter()
            .map(|vid| {
                let d = bm.vert(vid).unwrap().pos - center;
                (vid, d.dot(v).atan2(d.dot(u)))
            })
            .collect();
        with_angle.sort_by(|a, b| a.1.total_cmp(&b.1));
        with_angle.into_iter().map(|x| x.0).collect()
    };

    if ordered_verts.len() < 3 {
        return Err("Selected elements do not form a valid polygon".into());
    }

    let fid = bm.add_face(&ordered_verts)?;
    clear_selection(bm);
    if let Some(f) = bm.face_mut(fid) {
        f.select = true;
    }
    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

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

fn weld_vert_into(bm: &mut BMesh, keep: VertId, discard: VertId) {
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
    let inc_edges = bm.vert(discard).map(|v| v.edges.clone()).unwrap_or_default();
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

fn dissolve_selected_edges(bm: &mut BMesh) {
    let edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&e| bm.edge(e).map(|x| x.select).unwrap_or(false))
        .collect();

    for eid in edges {
        let Some(edge) = bm.edge(eid).cloned() else { continue };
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

pub fn smooth_vertices(bm: &mut BMesh, iterations: usize, factor: f32) -> SelectionSummary {
    let sel: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
        .collect();
    let targets = if sel.is_empty() { bm.vert_ids() } else { sel };

    for _ in 0..iterations.max(1) {
        let mut new_positions = Vec::with_capacity(targets.len());
        for &vid in &targets {
            let v = bm.vert(vid).unwrap();
            let mut sum = Vec3::ZERO;
            let mut count = 0usize;
            for &eid in &v.edges {
                if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                    if let Some(op) = bm.vert(ov) {
                        sum += op.pos;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                let avg = sum / (count as f32);
                new_positions.push((vid, v.pos.lerp(avg, factor.clamp(0.0, 1.0))));
            }
        }
        for (vid, np) in new_positions {
            if let Some(v) = bm.vert_mut(vid) {
                v.pos = np;
            }
        }
    }
    bm.recompute_normals();
    summarize_selection(bm)
}

pub fn to_sphere(bm: &mut BMesh, factor: f32, radius: Option<f32>) -> Result<SelectionSummary, String> {
    let sel: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
        .collect();
    if sel.is_empty() {
        return Err("No vertices selected for to_sphere".into());
    }
    let center = sel
        .iter()
        .map(|&v| bm.vert(v).unwrap().pos)
        .fold(Vec3::ZERO, |a, b| a + b)
        / (sel.len() as f32);
    let avg_r = radius.unwrap_or_else(|| {
        sel.iter()
            .map(|&v| bm.vert(v).unwrap().pos.distance(center))
            .sum::<f32>()
            / (sel.len() as f32)
    });
    let t = factor.clamp(0.0, 1.0);
    for vid in sel {
        let p = bm.vert(vid).unwrap().pos;
        let dir = (p - center).normalized_or(Vec3::Z);
        let sphere_p = center + dir * avg_r;
        bm.vert_mut(vid).unwrap().pos = p.lerp(sphere_p, t);
    }
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

pub fn flatten(bm: &mut BMesh, axis: Axis) -> Result<SelectionSummary, String> {
    let sel: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
        .collect();
    if sel.is_empty() {
        return Err("No vertices selected for flatten".into());
    }
    let avg = sel
        .iter()
        .map(|&v| bm.vert(v).unwrap().pos.get(axis))
        .sum::<f32>()
        / (sel.len() as f32);
    for vid in sel {
        bm.vert_mut(vid).unwrap().pos.set(axis, avg);
    }
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

pub fn triangulate_selected(bm: &mut BMesh) -> SelectionSummary {
    let sel: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&f| bm.face(f).map(|x| x.select).unwrap_or(false))
        .collect();
    let targets = if sel.is_empty() { bm.face_ids() } else { sel };

    for fid in targets {
        let Some(f) = bm.face(fid).cloned() else { continue };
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

/// Auto box-projection UV unwrap for selected (or all) faces so textured materials map cleanly.
pub fn box_project_uvs(bm: &mut BMesh, scale: f32) {
    let any_sel = bm.face_ids().iter().any(|&f| bm.face(f).map(|x| x.select).unwrap_or(false));
    for fid in bm.face_ids() {
        let f = bm.face(fid).unwrap().clone();
        if any_sel && !f.select {
            continue;
        }
        let n = f.normal;
        let ax = n.x.abs();
        let ay = n.y.abs();
        let az = n.z.abs();
        for lid in f.loops {
            let lp = bm.loop_data(lid).unwrap().clone();
            let p = bm.vert(lp.vert).unwrap().pos * scale;
            let uv = if az >= ax && az >= ay {
                Vec2::new(p.x, p.y)
            } else if ay >= ax && ay >= az {
                Vec2::new(p.x, p.z)
            } else {
                Vec2::new(p.y, p.z)
            };
            bm.loop_mut(lid).unwrap().uv = uv;
        }
    }
}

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
    let any_sel = bm.face_ids().iter().any(|&f| bm.face(f).map(|x| x.select).unwrap_or(false));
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
    let n_steps = steps.max(3).min(128);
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
