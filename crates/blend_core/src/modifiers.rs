use crate::bmesh::{BMesh, EdgeId, FaceId, VertId};
use crate::edit_ops;
use crate::math::{
    ear_clip_triangulate, polygon_centroid, polygon_normal_newell, Axis, Mat4, Vec2, Vec3,
};
use crate::selection::clear_selection;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BooleanOp {
    Union,
    Difference,
    Intersection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Modifier {
    Mirror {
        #[serde(default = "default_true")]
        axis_x: bool,
        #[serde(default)]
        axis_y: bool,
        #[serde(default)]
        axis_z: bool,
        #[serde(default = "default_merge")]
        merge_threshold: f32,
        #[serde(default)]
        bisect: bool,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    SubdivisionSurface {
        #[serde(default = "default_1")]
        levels: u8,
        #[serde(default = "default_true")]
        smooth: bool,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Solidify {
        #[serde(default = "default_thick")]
        thickness: f32,
        #[serde(default = "default_neg1")]
        offset: f32,
        #[serde(default = "default_true")]
        fill_rim: bool,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Array {
        #[serde(default = "default_count_3")]
        count: usize,
        #[serde(default = "default_rel_x")]
        relative_offset: [f32; 3],
        #[serde(default)]
        constant_offset: [f32; 3],
        #[serde(default)]
        radial_angle_deg: f32,
        #[serde(default)]
        radial_axis: Option<Axis>,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Bevel {
        #[serde(default = "default_bev")]
        width: f32,
        #[serde(default = "default_count_2")]
        segments: usize,
        #[serde(default = "default_angle_30")]
        angle_limit_deg: f32,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Boolean {
        operation: BooleanOp,
        target_object: String,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Multires {
        #[serde(default = "default_1")]
        levels: u8,
        #[serde(default = "default_1")]
        sculpt_level: u8,
        #[serde(default = "default_true")]
        smooth: bool,
        #[serde(default)]
        displacements: HashMap<u8, Vec<[f32; 3]>>,
        #[serde(default)]
        masks: HashMap<u8, Vec<f32>>,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Armature {
        armature: String,
        #[serde(default = "default_true")]
        enabled: bool,
    },
}

fn default_true() -> bool { true }
fn default_1() -> u8 { 1 }
fn default_merge() -> f32 { 0.001 }
fn default_thick() -> f32 { 0.05 }
fn default_neg1() -> f32 { -1.0 }
fn default_count_2() -> usize { 2 }
fn default_count_3() -> usize { 3 }
fn default_rel_x() -> [f32; 3] { [1.0, 0.0, 0.0] }
fn default_bev() -> f32 { 0.02 }
fn default_angle_30() -> f32 { 30.0 }

impl Modifier {
    pub fn name(&self) -> &'static str {
        match self {
            Modifier::Mirror { .. } => "Mirror",
            Modifier::SubdivisionSurface { .. } => "SubdivisionSurface",
            Modifier::Solidify { .. } => "Solidify",
            Modifier::Array { .. } => "Array",
            Modifier::Bevel { .. } => "Bevel",
            Modifier::Boolean { .. } => "Boolean",
            Modifier::Multires { .. } => "Multires",
            Modifier::Armature { .. } => "Armature",
        }
    }

    pub fn is_enabled(&self) -> bool {
        match *self {
            Modifier::Mirror { enabled, .. }
            | Modifier::SubdivisionSurface { enabled, .. }
            | Modifier::Solidify { enabled, .. }
            | Modifier::Array { enabled, .. }
            | Modifier::Bevel { enabled, .. }
            | Modifier::Boolean { enabled, .. }
            | Modifier::Multires { enabled, .. }
            | Modifier::Armature { enabled, .. } => enabled,
        }
    }
}

/// Evaluates a modifier stack on `base` using a lookup closure for external Boolean targets (in local space of this object).
pub fn evaluate_modifiers<F>(
    base: &BMesh,
    modifiers: &[Modifier],
    mut resolve_boolean_target: F,
) -> BMesh
where
    F: FnMut(&str) -> Option<BMesh>,
{
    let mut mesh = base.clone();
    mesh.rebuild_caches();

    for m in modifiers {
        if !m.is_enabled() {
            continue;
        }
        match m {
            Modifier::Mirror {
                axis_x,
                axis_y,
                axis_z,
                merge_threshold,
                bisect,
                ..
            } => {
                if *axis_x {
                    mesh = apply_mirror(&mesh, Axis::X, *merge_threshold, *bisect);
                }
                if *axis_y {
                    mesh = apply_mirror(&mesh, Axis::Y, *merge_threshold, *bisect);
                }
                if *axis_z {
                    mesh = apply_mirror(&mesh, Axis::Z, *merge_threshold, *bisect);
                }
            }
            Modifier::SubdivisionSurface { levels, smooth, .. } => {
                let lv = (*levels).min(4);
                for _ in 0..lv {
                    mesh = apply_catmull_clark(&mesh, *smooth);
                }
            }
            Modifier::Solidify {
                thickness,
                offset,
                fill_rim,
                ..
            } => {
                mesh = apply_solidify(&mesh, *thickness, *offset, *fill_rim);
            }
            Modifier::Array {
                count,
                relative_offset,
                constant_offset,
                radial_angle_deg,
                radial_axis,
                ..
            } => {
                mesh = apply_array(
                    &mesh,
                    *count,
                    Vec3::from_array(*relative_offset),
                    Vec3::from_array(*constant_offset),
                    *radial_angle_deg,
                    *radial_axis,
                );
            }
            Modifier::Bevel {
                width,
                segments,
                angle_limit_deg,
                ..
            } => {
                mesh = apply_bevel_mod(&mesh, *width, *segments, *angle_limit_deg);
            }
            Modifier::Boolean {
                operation,
                target_object,
                ..
            } => {
                if let Some(target_bm) = resolve_boolean_target(target_object) {
                    mesh = apply_boolean(&mesh, &target_bm, *operation);
                }
            }
            Modifier::Armature { .. } => {}
            Modifier::Multires {
                levels,
                sculpt_level,
                smooth,
                displacements,
                ..
            } => {
                mesh = evaluate_multires(&mesh, *levels, *sculpt_level, *smooth, displacements);
            }
        }
    }

    mesh.recompute_normals();
    mesh
}

fn apply_mirror(src: &BMesh, axis: Axis, merge_thresh: f32, bisect: bool) -> BMesh {
    let mut out = BMesh::new();
    let mut orig_map: HashMap<VertId, VertId> = HashMap::new();
    let mut mirror_map: HashMap<VertId, VertId> = HashMap::new();

    for vid in src.vert_ids() {
        let mut p = src.vert(vid).unwrap().pos;
        if bisect && p.get(axis) < 0.0 {
            p.set(axis, 0.0);
        }
        let ov = out.add_vert(p);
        orig_map.insert(vid, ov);

        if p.get(axis).abs() <= merge_thresh {
            let mut mp = p;
            mp.set(axis, 0.0);
            out.vert_mut(ov).unwrap().pos = mp;
            mirror_map.insert(vid, ov);
        } else {
            let mut mp = p;
            mp.set(axis, -p.get(axis));
            let mv = out.add_vert(mp);
            mirror_map.insert(vid, mv);
        }
    }

    for fid in src.face_ids() {
        let f = src.face(fid).unwrap();
        let fv = src.face_verts(fid);
        let fuv = src.face_uvs(fid);

        let orig_v: Vec<VertId> = fv.iter().map(|v| orig_map[v]).collect();
        let _ = out.add_face_with_uvs(&orig_v, &fuv, f.material_index, f.smooth);

        // Mirrored face has reversed winding so normal points outward!
        let mut mir_v: Vec<VertId> = fv.iter().map(|v| mirror_map[v]).collect();
        mir_v.reverse();
        let mut mir_uv = fuv.clone();
        mir_uv.reverse();
        // Skip degenerate if all verts collapsed to plane
        let distinct: HashSet<VertId> = mir_v.iter().copied().collect();
        if distinct.len() >= 3 {
            let _ = out.add_face_with_uvs(&mir_v, &mir_uv, f.material_index, f.smooth);
        }
    }
    out.recompute_normals();
    out
}

fn apply_catmull_clark(src: &BMesh, smooth_faces: bool) -> BMesh {
    let mut out = BMesh::new();

    // 1. Face points
    let mut face_pts: HashMap<FaceId, Vec3> = HashMap::new();
    let mut face_verts_out: HashMap<FaceId, VertId> = HashMap::new();
    let mut face_uvs_center: HashMap<FaceId, Vec2> = HashMap::new();
    for fid in src.face_ids() {
        let fv = src.face_verts(fid);
        let fuv = src.face_uvs(fid);
        let pts: Vec<Vec3> = fv.iter().map(|&v| src.vert(v).unwrap().pos).collect();
        let fp = polygon_centroid(&pts);
        face_pts.insert(fid, fp);
        face_verts_out.insert(fid, out.add_vert(fp));
        let cuv = fuv.iter().fold(Vec2::ZERO, |a, b| a + *b) * (1.0 / fv.len().max(1) as f32);
        face_uvs_center.insert(fid, cuv);
    }

    // 2. Edge points
    let mut edge_pts: HashMap<EdgeId, Vec3> = HashMap::new();
    let mut edge_verts_out: HashMap<EdgeId, VertId> = HashMap::new();
    for eid in src.edge_ids() {
        let e = src.edge(eid).unwrap();
        let p1 = src.vert(e.v1).unwrap().pos;
        let p2 = src.vert(e.v2).unwrap().pos;
        let adj = src.edge_faces(eid);
        let ep = if adj.len() == 2 && e.crease < 0.99 {
            let fp1 = face_pts[&adj[0]];
            let fp2 = face_pts[&adj[1]];
            let smooth_ep = (p1 + p2 + fp1 + fp2) * 0.25;
            let sharp_ep = (p1 + p2) * 0.5;
            smooth_ep.lerp(sharp_ep, e.crease.clamp(0.0, 1.0))
        } else {
            (p1 + p2) * 0.5
        };
        edge_pts.insert(eid, ep);
        edge_verts_out.insert(eid, out.add_vert(ep));
    }

    // 3. Updated original vertices
    let mut vert_out: HashMap<VertId, VertId> = HashMap::new();
    for vid in src.vert_ids() {
        let v = src.vert(vid).unwrap();
        let p = v.pos;
        let boundary_nbrs: Vec<VertId> = v
            .edges
            .iter()
            .filter_map(|&eid| {
                if src.edge_faces(eid).len() <= 1 {
                    src.edge(eid).and_then(|e| e.other_vert(vid))
                } else {
                    None
                }
            })
            .collect();

        let new_p = if !boundary_nbrs.is_empty() {
            if boundary_nbrs.len() == 2 {
                let p_a = src.vert(boundary_nbrs[0]).unwrap().pos;
                let p_b = src.vert(boundary_nbrs[1]).unwrap().pos;
                (p_a + p * 6.0 + p_b) / 8.0
            } else {
                p
            }
        } else {
            let inc_faces = src.vert_faces(vid);
            let n = inc_faces.len();
            if n < 3 {
                p
            } else {
                let f_avg = inc_faces
                    .iter()
                    .map(|fid| face_pts[fid])
                    .fold(Vec3::ZERO, |a, b| a + b)
                    / (n as f32);
                let mut r_sum = Vec3::ZERO;
                let mut r_cnt = 0usize;
                for &eid in &v.edges {
                    if let Some(e) = src.edge(eid) {
                        r_sum += (src.vert(e.v1).unwrap().pos + src.vert(e.v2).unwrap().pos) * 0.5;
                        r_cnt += 1;
                    }
                }
                let r_avg = if r_cnt > 0 { r_sum / (r_cnt as f32) } else { p };
                (f_avg + r_avg * 2.0 + p * ((n as f32) - 3.0)) / (n as f32)
            }
        };
        vert_out.insert(vid, out.add_vert(new_p));
    }

    // 4. Create `k` quads per original face
    for fid in src.face_ids() {
        let f = src.face(fid).unwrap();
        let fv = src.face_verts(fid);
        let fe = src.face_edges(fid);
        let fuv = src.face_uvs(fid);
        let k = fv.len();
        let f_center = face_verts_out[&fid];
        let f_cuv = face_uvs_center[&fid];

        for i in 0..k {
            let v_curr = vert_out[&fv[i]];
            let e_next = edge_verts_out[&fe[i]];
            let e_prev = edge_verts_out[&fe[(i + k - 1) % k]];
            let uv_curr = fuv[i];
            let uv_next = (fuv[i] + fuv[(i + 1) % k]) * 0.5;
            let uv_prev = (fuv[(i + k - 1) % k] + fuv[i]) * 0.5;
            let _ = out.add_face_with_uvs(
                &[v_curr, e_next, f_center, e_prev],
                &[uv_curr, uv_next, f_cuv, uv_prev],
                f.material_index,
                smooth_faces || f.smooth,
            );
        }
    }

    out.recompute_normals();
    out
}

fn apply_solidify(src: &BMesh, thickness: f32, offset: f32, fill_rim: bool) -> BMesh {
    let mut out = BMesh::new();
    let mut outer_map = HashMap::new();
    let mut inner_map = HashMap::new();

    let d_outer = thickness * (offset + 1.0) * 0.5;
    let d_inner = thickness * (offset - 1.0) * 0.5;

    for vid in src.vert_ids() {
        let v = src.vert(vid).unwrap();
        let p_out = v.pos + v.normal * d_outer;
        let p_in = v.pos + v.normal * d_inner;
        outer_map.insert(vid, out.add_vert(p_out));
        inner_map.insert(vid, out.add_vert(p_in));
    }

    for fid in src.face_ids() {
        let f = src.face(fid).unwrap();
        let fv = src.face_verts(fid);
        let fuv = src.face_uvs(fid);
        let ov: Vec<VertId> = fv.iter().map(|v| outer_map[v]).collect();
        let _ = out.add_face_with_uvs(&ov, &fuv, f.material_index, f.smooth);

        let mut iv: Vec<VertId> = fv.iter().map(|v| inner_map[v]).collect();
        iv.reverse();
        let mut iuv = fuv.clone();
        iuv.reverse();
        let _ = out.add_face_with_uvs(&iv, &iuv, f.material_index, f.smooth);
    }

    if fill_rim {
        for eid in src.edge_ids() {
            let adj = src.edge_faces(eid);
            if adj.len() == 1 {
                let fid = adj[0];
                let fv = src.face_verts(fid);
                let fe = src.face_edges(eid_face_fix(fid));
                let _ = fe;
                let e = src.edge(eid).unwrap();
                // Find directed edge (va -> vb) in `fid`
                let n = fv.len();
                for i in 0..n {
                    let a = fv[i];
                    let b = fv[(i + 1) % n];
                    if (a == e.v1 && b == e.v2) || (a == e.v2 && b == e.v1) {
                        let mat = src.face(fid).unwrap().material_index;
                        let _ = out.add_face_with_uvs(
                            &[outer_map[&b], outer_map[&a], inner_map[&a], inner_map[&b]],
                            &[Vec2::ZERO; 4],
                            mat,
                            false,
                        );
                        break;
                    }
                }
            }
        }
    }

    out.recompute_normals();
    out
}

fn eid_face_fix(fid: FaceId) -> FaceId {
    fid
}

fn apply_array(
    src: &BMesh,
    count: usize,
    rel_offset: Vec3,
    const_offset: Vec3,
    radial_angle_deg: f32,
    radial_axis: Option<Axis>,
) -> BMesh {
    let n = count.clamp(1, 64);
    let mut out = BMesh::new();
    let size = src.aabb().size();
    let step_offset = rel_offset.comp_mul(size) + const_offset;

    for i in 0..n {
        let mut xf = Mat4::translation(step_offset * (i as f32));
        if let Some(ax) = radial_axis {
            let ang = (radial_angle_deg * (i as f32)).to_radians();
            let rot = match ax {
                Axis::X => Mat4::rotation_x(ang),
                Axis::Y => Mat4::rotation_y(ang),
                Axis::Z => Mat4::rotation_z(ang),
            };
            xf = rot * xf;
        }

        let mut vmap = HashMap::new();
        for vid in src.vert_ids() {
            let p = xf.transform_point(src.vert(vid).unwrap().pos);
            vmap.insert(vid, out.add_vert(p));
        }
        for fid in src.face_ids() {
            let f = src.face(fid).unwrap();
            let fv: Vec<VertId> = src.face_verts(fid).into_iter().map(|v| vmap[&v]).collect();
            let fuv = src.face_uvs(fid);
            let _ = out.add_face_with_uvs(&fv, &fuv, f.material_index, f.smooth);
        }
    }
    out.recompute_normals();
    out
}

fn apply_bevel_mod(src: &BMesh, width: f32, segments: usize, angle_limit_deg: f32) -> BMesh {
    let mut bm = src.clone();
    bm.rebuild_caches();
    clear_selection(&mut bm);
    let cos_thresh = angle_limit_deg.to_radians().cos();
    let mut selected_any = false;
    for eid in bm.edge_ids() {
        let adj = bm.edge_faces(eid);
        if adj.len() == 2 {
            let n1 = bm.face(adj[0]).unwrap().normal;
            let n2 = bm.face(adj[1]).unwrap().normal;
            if n1.dot(n2) < cos_thresh {
                if let Some(e) = bm.edge_mut(eid) {
                    e.select = true;
                    selected_any = true;
                }
            }
        }
    }
    if selected_any {
        let _ = edit_ops::bevel(&mut bm, width, segments, 0.5);
    }
    clear_selection(&mut bm);
    bm
}

// ============================================================================
// BSP-Tree CSG Boolean Engine (Union / Difference / Intersection)
// ============================================================================

#[derive(Clone)]
struct CsgPoly {
    verts: Vec<Vec3>,
    normal: Vec3,
    mat: usize,
    smooth: bool,
}

impl CsgPoly {
    fn from_pts(verts: Vec<Vec3>, mat: usize, smooth: bool) -> Self {
        let normal = polygon_normal_newell(&verts);
        Self {
            verts,
            normal,
            mat,
            smooth,
        }
    }

    fn flip(&mut self) {
        self.verts.reverse();
        self.normal = -self.normal;
    }
}

struct BspNode {
    plane_pt: Vec3,
    plane_n: Vec3,
    coplanar: Vec<CsgPoly>,
    front: Option<Box<BspNode>>,
    back: Option<Box<BspNode>>,
}

const CSG_EPS: f32 = 1e-4;

impl BspNode {
    fn build(mut polys: Vec<CsgPoly>) -> Option<Box<Self>> {
        if polys.is_empty() {
            return None;
        }
        let pivot = polys.remove(0);
        let plane_pt = pivot.verts[0];
        let plane_n = pivot.normal;
        let mut coplanar = vec![pivot];
        let mut front = Vec::new();
        let mut back = Vec::new();

        for poly in polys {
            let mut coplanar_back = Vec::new();
            split_poly_by_plane(
                poly,
                plane_pt,
                plane_n,
                &mut coplanar,
                &mut coplanar_back,
                &mut front,
                &mut back,
            );
            coplanar.extend(coplanar_back);
        }

        Some(Box::new(Self {
            plane_pt,
            plane_n,
            coplanar,
            front: Self::build(front),
            back: Self::build(back),
        }))
    }

    fn invert(&mut self) {
        for p in &mut self.coplanar {
            p.flip();
        }
        self.plane_n = -self.plane_n;
        std::mem::swap(&mut self.front, &mut self.back);
        if let Some(f) = &mut self.front {
            f.invert();
        }
        if let Some(b) = &mut self.back {
            b.invert();
        }
    }

    fn clip_polygons(&self, polys: Vec<CsgPoly>) -> Vec<CsgPoly> {
        let mut front = Vec::new();
        let mut back = Vec::new();
        for poly in polys {
            let mut cf = Vec::new();
            let mut cb = Vec::new();
            split_poly_by_plane(
                poly,
                self.plane_pt,
                self.plane_n,
                &mut cf,
                &mut cb,
                &mut front,
                &mut back,
            );
            front.extend(cf);
            back.extend(cb);
        }
        let mut out_front = match &self.front {
            Some(f) => f.clip_polygons(front),
            None => front,
        };
        let out_back = match &self.back {
            Some(b) => b.clip_polygons(back),
            None => Vec::new(),
        };
        out_front.extend(out_back);
        out_front
    }

    fn clip_to(&mut self, other: &BspNode) {
        self.coplanar = other.clip_polygons(std::mem::take(&mut self.coplanar));
        if let Some(f) = &mut self.front {
            f.clip_to(other);
        }
        if let Some(b) = &mut self.back {
            b.clip_to(other);
        }
    }

    fn all_polygons(&self) -> Vec<CsgPoly> {
        let mut out = self.coplanar.clone();
        if let Some(f) = &self.front {
            out.extend(f.all_polygons());
        }
        if let Some(b) = &self.back {
            out.extend(b.all_polygons());
        }
        out
    }
}

fn split_poly_by_plane(
    poly: CsgPoly,
    plane_pt: Vec3,
    plane_n: Vec3,
    coplanar_front: &mut Vec<CsgPoly>,
    coplanar_back: &mut Vec<CsgPoly>,
    front: &mut Vec<CsgPoly>,
    back: &mut Vec<CsgPoly>,
) {
    let mut types = Vec::with_capacity(poly.verts.len());
    let mut has_front = false;
    let mut has_back = false;

    for &v in &poly.verts {
        let d = (v - plane_pt).dot(plane_n);
        if d > CSG_EPS {
            types.push(1i8);
            has_front = true;
        } else if d < -CSG_EPS {
            types.push(-1i8);
            has_back = true;
        } else {
            types.push(0i8);
        }
    }

    if !has_front && !has_back {
        if poly.normal.dot(plane_n) >= 0.0 {
            coplanar_front.push(poly);
        } else {
            coplanar_back.push(poly);
        }
    } else if !has_back {
        front.push(poly);
    } else if !has_front {
        back.push(poly);
    } else {
        let mut f_pts = Vec::new();
        let mut b_pts = Vec::new();
        let n = poly.verts.len();
        for i in 0..n {
            let j = (i + 1) % n;
            let ti = types[i];
            let tj = types[j];
            let vi = poly.verts[i];
            let vj = poly.verts[j];
            if ti >= 0 {
                f_pts.push(vi);
            }
            if ti <= 0 {
                b_pts.push(vi);
            }
            if (ti == 1 && tj == -1) || (ti == -1 && tj == 1) {
                let denom = (vj - vi).dot(plane_n);
                let t = if denom.abs() > 1e-12 {
                    ((plane_pt - vi).dot(plane_n) / denom).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                let v_mid = vi.lerp(vj, t);
                f_pts.push(v_mid);
                b_pts.push(v_mid);
            }
        }
        if f_pts.len() >= 3 {
            front.push(CsgPoly::from_pts(f_pts, poly.mat, poly.smooth));
        }
        if b_pts.len() >= 3 {
            back.push(CsgPoly::from_pts(b_pts, poly.mat, poly.smooth));
        }
    }
}

fn bmesh_to_csg(bm: &BMesh) -> Vec<CsgPoly> {
    let mut polys = Vec::new();
    for fid in bm.face_ids() {
        let f = bm.face(fid).unwrap();
        let pts: Vec<Vec3> = bm
            .face_verts(fid)
            .into_iter()
            .map(|v| bm.vert(v).unwrap().pos)
            .collect();
        if pts.len() >= 3 {
            for tri in ear_clip_triangulate(&pts, f.normal) {
                let tpts = vec![pts[tri[0]], pts[tri[1]], pts[tri[2]]];
                polys.push(CsgPoly::from_pts(tpts, f.material_index, f.smooth));
            }
        }
    }
    polys
}

fn csg_to_bmesh(polys: Vec<CsgPoly>) -> BMesh {
    let mut out = BMesh::new();
    let mut vert_cache: HashMap<(i64, i64, i64), VertId> = HashMap::new();
    let quant = |p: Vec3| -> (i64, i64, i64) {
        (
            (p.x * 10000.0).round() as i64,
            (p.y * 10000.0).round() as i64,
            (p.z * 10000.0).round() as i64,
        )
    };
    for poly in polys {
        if poly.verts.len() < 3 {
            continue;
        }
        let mut vids = Vec::with_capacity(poly.verts.len());
        for p in poly.verts {
            let q = quant(p);
            let vid = *vert_cache.entry(q).or_insert_with(|| out.add_vert(p));
            if vids.last().copied() != Some(vid) {
                vids.push(vid);
            }
        }
        if vids.len() >= 3 && vids.first() != vids.last() {
            let uvs = vec![Vec2::ZERO; vids.len()];
            let _ = out.add_face_with_uvs(&vids, &uvs, poly.mat, poly.smooth);
        }
    }
    out.recompute_normals();
    out
}

pub fn apply_boolean(a: &BMesh, b: &BMesh, op: BooleanOp) -> BMesh {
    let polys_a = bmesh_to_csg(a);
    let polys_b = bmesh_to_csg(b);
    let Some(mut node_a) = BspNode::build(polys_a) else {
        return match op {
            BooleanOp::Union => b.clone(),
            _ => a.clone(),
        };
    };
    let Some(mut node_b) = BspNode::build(polys_b) else {
        return a.clone();
    };

    match op {
        BooleanOp::Union => {
            node_a.clip_to(&node_b);
            node_b.clip_to(&node_a);
            node_b.invert();
            node_b.clip_to(&node_a);
            node_b.invert();
            let mut all = node_a.all_polygons();
            all.extend(node_b.all_polygons());
            csg_to_bmesh(all)
        }
        BooleanOp::Difference => {
            node_a.invert();
            node_a.clip_to(&node_b);
            node_b.clip_to(&node_a);
            node_b.invert();
            node_b.clip_to(&node_a);
            node_b.invert();
            let mut combined = node_a.all_polygons();
            combined.extend(node_b.all_polygons());
            if let Some(mut res) = BspNode::build(combined) {
                res.invert();
                csg_to_bmesh(res.all_polygons())
            } else {
                BMesh::new()
            }
        }
        BooleanOp::Intersection => {
            node_a.invert();
            node_b.clip_to(&node_a);
            node_b.invert();
            node_a.clip_to(&node_b);
            node_b.clip_to(&node_a);
            let mut all = node_a.all_polygons();
            all.extend(node_b.all_polygons());
            if let Some(mut res) = BspNode::build(all) {
                res.invert();
                csg_to_bmesh(res.all_polygons())
            } else {
                BMesh::new()
            }
        }
    }
}


// ============================================================================
// Multiresolution Subdivision & Tangent-Space Detail Helpers
// ============================================================================

/// Computes a deterministic local orthonormal tangent frame `(T, B, N)` for every
/// vertex of `bm` (in `bm.vert_ids()` order).
pub fn compute_vertex_frames(bm: &BMesh) -> Vec<(Vec3, Vec3, Vec3)> {
    let vids = bm.vert_ids();
    let mut frames = Vec::with_capacity(vids.len());
    for vid in vids {
        let Some(v) = bm.vert(vid) else {
            frames.push((Vec3::X, Vec3::Y, Vec3::Z));
            continue;
        };
        let n = v.normal.normalized_or(Vec3::Z);
        let mut tangent = Vec3::ZERO;
        for &eid in &v.edges {
            if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                if let Some(nb) = bm.vert(ov) {
                    let diff = nb.pos - v.pos;
                    let proj = diff - n * diff.dot(n);
                    if proj.length_sq() > 1e-10 {
                        tangent = proj.normalized();
                        break;
                    }
                }
            }
        }
        if tangent.length_sq() < 1e-8 {
            let fallback = if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
            tangent = fallback.cross(n).normalized_or(Vec3::X);
        }
        let bitangent = n.cross(tangent).normalized_or(Vec3::Y);
        frames.push((tangent, bitangent, n));
    }
    frames
}

/// Evaluates a `Multires` modifier up to `sculpt_level.min(levels).min(4)`, applying
/// stored per-level tangent-space displacements at each level `1..=target_level`.
pub fn evaluate_multires(
    base: &BMesh,
    levels: u8,
    sculpt_level: u8,
    smooth: bool,
    displacements: &HashMap<u8, Vec<[f32; 3]>>,
) -> BMesh {
    let target_level = sculpt_level.min(levels).min(4);
    let mut mesh = base.clone();
    mesh.rebuild_caches();
    mesh.recompute_normals();
    for lv in 1..=target_level {
        mesh = apply_catmull_clark(&mesh, smooth);
        mesh.recompute_normals();
        if let Some(deltas) = displacements.get(&lv) {
            let vids = mesh.vert_ids();
            if deltas.len() == vids.len() {
                let frames = compute_vertex_frames(&mesh);
                for ((vid, &d), &(t, b, n)) in vids.into_iter().zip(deltas.iter()).zip(frames.iter()) {
                    if let Some(v) = mesh.vert_mut(vid) {
                        v.pos += t * d[0] + b * d[1] + n * d[2];
                    }
                }
                mesh.recompute_normals();
            }
        }
    }
    mesh
}

/// Evaluates `Multires` up to `target_level` (`1..=4`) returning:
/// - `sculpted_mesh`: mesh with `target_level`'s existing displacement applied (ready to sculpt)
/// - `ref_positions`: vertex positions at `target_level` BEFORE `target_level`'s displacement
/// - `ref_frames`: local `(T, B, N)` frames at `target_level` BEFORE `target_level`'s displacement
pub fn evaluate_multires_sculpt_target(
    base: &BMesh,
    levels: u8,
    sculpt_level: u8,
    smooth: bool,
    displacements: &HashMap<u8, Vec<[f32; 3]>>,
) -> (BMesh, Vec<Vec3>, Vec<(Vec3, Vec3, Vec3)>) {
    let target_level = sculpt_level.min(levels).min(4);
    let mut mesh = base.clone();
    mesh.rebuild_caches();
    mesh.recompute_normals();
    if target_level == 0 {
        let ref_positions: Vec<Vec3> = mesh
            .vert_ids()
            .into_iter()
            .map(|vid| mesh.vert(vid).unwrap().pos)
            .collect();
        let ref_frames = compute_vertex_frames(&mesh);
        return (mesh, ref_positions, ref_frames);
    }

    // Evaluate all levels strictly below target_level with their displacements
    for lv in 1..target_level {
        mesh = apply_catmull_clark(&mesh, smooth);
        mesh.recompute_normals();
        if let Some(deltas) = displacements.get(&lv) {
            let vids = mesh.vert_ids();
            if deltas.len() == vids.len() {
                let frames = compute_vertex_frames(&mesh);
                for ((vid, &d), &(t, b, n)) in vids.into_iter().zip(deltas.iter()).zip(frames.iter()) {
                    if let Some(v) = mesh.vert_mut(vid) {
                        v.pos += t * d[0] + b * d[1] + n * d[2];
                    }
                }
                mesh.recompute_normals();
            }
        }
    }

    // Subdivide to target_level and capture the un-displaced reference surface
    mesh = apply_catmull_clark(&mesh, smooth);
    mesh.recompute_normals();
    let vids = mesh.vert_ids();
    let ref_positions: Vec<Vec3> = vids
        .iter()
        .map(|&vid| mesh.vert(vid).unwrap().pos)
        .collect();
    let ref_frames = compute_vertex_frames(&mesh);

    // Apply existing displacement at target_level
    if let Some(deltas) = displacements.get(&target_level) {
        if deltas.len() == vids.len() {
            for ((vid, &d), &(t, b, n)) in vids.into_iter().zip(deltas.iter()).zip(ref_frames.iter()) {
                if let Some(v) = mesh.vert_mut(vid) {
                    v.pos += t * d[0] + b * d[1] + n * d[2];
                }
            }
            mesh.recompute_normals();
        }
    }
    (mesh, ref_positions, ref_frames)
}

/// Projects sculpted vertex positions back into the level's local `(T, B, N)` tangent frames.
pub fn encode_multires_displacements(
    sculpted: &BMesh,
    ref_positions: &[Vec3],
    ref_frames: &[(Vec3, Vec3, Vec3)],
) -> Vec<[f32; 3]> {
    let vids = sculpted.vert_ids();
    let mut out = Vec::with_capacity(vids.len());
    for ((vid, &ref_p), &(t, b, n)) in vids
        .into_iter()
        .zip(ref_positions.iter())
        .zip(ref_frames.iter())
    {
        let p = sculpted.vert(vid).map(|v| v.pos).unwrap_or(ref_p);
        let d = p - ref_p;
        out.push([d.dot(t), d.dot(b), d.dot(n)]);
    }
    out
}

/// Conforms the level-0 base cage to the current sculpted Multires surface (`apply_base`)
/// and rebases the `target_level` displacements so the high-resolution surface is preserved.
pub fn multires_apply_base(
    base: &mut BMesh,
    levels: u8,
    sculpt_level: u8,
    smooth: bool,
    displacements: &mut HashMap<u8, Vec<[f32; 3]>>,
) {
    let target_level = sculpt_level.min(levels).min(4);
    if target_level == 0 {
        return;
    }
    // 1. Evaluate current sculpted surface at target_level
    let sculpted = evaluate_multires(base, levels, target_level, smooth, displacements);
    let sculpted_vids = sculpted.vert_ids();

    // 2. Evaluate un-displaced limit surface and trace base vertex indices across Catmull-Clark steps
    let base_vids = base.vert_ids();
    let mut tracked_idx: Vec<usize> = (0..base_vids.len()).collect();
    let mut limit_mesh = base.clone();
    limit_mesh.rebuild_caches();
    for _ in 1..=target_level {
        let nf = limit_mesh.face_ids().len();
        let ne = limit_mesh.edge_ids().len();
        let offset = nf + ne;
        for idx in &mut tracked_idx {
            *idx += offset;
        }
        limit_mesh = apply_catmull_clark(&limit_mesh, smooth);
    }
    let limit_vids = limit_mesh.vert_ids();

    // 3. Shift base cage vertices by the sculpted delta at their corresponding high-res vertex
    for (i, &bvid) in base_vids.iter().enumerate() {
        let hi = tracked_idx[i];
        if hi < sculpted_vids.len() && hi < limit_vids.len() {
            let sp = sculpted.vert(sculpted_vids[hi]).unwrap().pos;
            let lp = limit_mesh.vert(limit_vids[hi]).unwrap().pos;
            let delta = sp - lp;
            if let Some(bv) = base.vert_mut(bvid) {
                bv.pos += delta;
            }
        }
    }
    base.recompute_normals();

    // 4. Clear intermediate displacements <= target_level and re-encode target_level against updated base
    for lv in 1..=target_level {
        displacements.remove(&lv);
    }
    let (_, new_ref_pos, new_ref_frames) =
        evaluate_multires_sculpt_target(base, levels, target_level, smooth, displacements);
    if new_ref_pos.len() == sculpted_vids.len() {
        let rebased = encode_multires_displacements(&sculpted, &new_ref_pos, &new_ref_frames);
        displacements.insert(target_level, rebased);
    }
}
