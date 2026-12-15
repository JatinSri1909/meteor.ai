use crate::math::{
    ear_clip_triangulate, polygon_centroid, polygon_normal_newell, Aabb, Mat4, Vec2, Vec3,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct VertId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EdgeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FaceId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LoopId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectMode {
    Vertex,
    Edge,
    Face,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BMVert {
    pub pos: Vec3,
    pub normal: Vec3,
    pub select: bool,
    #[serde(default)]
    pub mask: f32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub weights: BTreeMap<String, f32>,
    pub edges: Vec<EdgeId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BMEdge {
    pub v1: VertId,
    pub v2: VertId,
    pub select: bool,
    pub crease: f32,
    pub sharp: bool,
    pub seam: bool,
    pub loops: Vec<LoopId>,
}

impl BMEdge {
    pub fn other_vert(&self, v: VertId) -> Option<VertId> {
        if self.v1 == v {
            Some(self.v2)
        } else if self.v2 == v {
            Some(self.v1)
        } else {
            None
        }
    }

    pub fn contains_vert(&self, v: VertId) -> bool {
        self.v1 == v || self.v2 == v
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BMLoop {
    pub vert: VertId,
    pub edge: EdgeId,
    pub face: FaceId,
    pub uv: Vec2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BMFace {
    pub loops: Vec<LoopId>,
    pub normal: Vec3,
    pub material_index: usize,
    pub smooth: bool,
    pub select: bool,
    pub face_group: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshStats {
    pub vertices: usize,
    pub edges: usize,
    pub faces: usize,
    pub triangles: usize,
    pub quads: usize,
    pub ngons: usize,
    pub boundary_edges: usize,
    pub non_manifold_edges: usize,
    pub wire_edges: usize,
    pub selected_verts: usize,
    pub selected_edges: usize,
    pub selected_faces: usize,
    pub aabb: Aabb,
}

/// Evaluated triangle soup + wireframe edges ready for viewport, renderer, and export.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    #[serde(default)]
    pub masks: Vec<f32>,
    #[serde(default)]
    pub curvatures: Vec<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_vert_ids: Vec<u32>,
    pub indices: Vec<u32>,
    pub material_indices: Vec<usize>, // per-triangle material index
    pub face_selected: Vec<bool>,     // per-triangle face selection flag
    pub wire_edges: Vec<[u32; 2]>,    // pairs of indices into `wire_positions`
    pub wire_positions: Vec<[f32; 3]>,
    pub wire_selected: Vec<bool>,     // per wire_edge selection flag
    pub vert_positions: Vec<[f32; 3]>,
    pub vert_selected: Vec<bool>,
    #[serde(default)]
    pub vert_masks: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BMesh {
    pub verts: Vec<Option<BMVert>>,
    pub edges: Vec<Option<BMEdge>>,
    pub faces: Vec<Option<BMFace>>,
    pub loops: Vec<Option<BMLoop>>,
    pub select_mode: SelectMode,
    pub active_face: Option<FaceId>,
    pub active_edge: Option<EdgeId>,
    pub active_vert: Option<VertId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape_keys: Vec<crate::rigging::ShapeKey>,
    #[serde(skip)]
    edge_map: HashMap<(u32, u32), EdgeId>,
    #[serde(skip)]
    free_verts: Vec<u32>,
    #[serde(skip)]
    free_edges: Vec<u32>,
    #[serde(skip)]
    free_faces: Vec<u32>,
    #[serde(skip)]
    free_loops: Vec<u32>,
}

impl Default for BMesh {
    fn default() -> Self {
        Self::new()
    }
}

impl BMesh {
    pub fn new() -> Self {
        Self {
            verts: Vec::new(),
            edges: Vec::new(),
            faces: Vec::new(),
            loops: Vec::new(),
            select_mode: SelectMode::Face,
            active_face: None,
            active_edge: None,
            active_vert: None,
            shape_keys: Vec::new(),
            edge_map: HashMap::new(),
            free_verts: Vec::new(),
            free_edges: Vec::new(),
            free_faces: Vec::new(),
            free_loops: Vec::new(),
        }
    }

    /// Rebuilds transient lookup indices after deserialization.
    pub fn rebuild_caches(&mut self) {
        self.edge_map.clear();
        self.free_verts.clear();
        self.free_edges.clear();
        self.free_faces.clear();
        self.free_loops.clear();

        for (i, v) in self.verts.iter().enumerate() {
            if v.is_none() {
                self.free_verts.push(i as u32);
            }
        }
        for (i, e) in self.edges.iter().enumerate() {
            if let Some(edge) = e {
                let key = Self::edge_key(edge.v1, edge.v2);
                self.edge_map.insert(key, EdgeId(i as u32));
            } else {
                self.free_edges.push(i as u32);
            }
        }
        for (i, f) in self.faces.iter().enumerate() {
            if f.is_none() {
                self.free_faces.push(i as u32);
            }
        }
        for (i, l) in self.loops.iter().enumerate() {
            if l.is_none() {
                self.free_loops.push(i as u32);
            }
        }
    }

    #[inline]
    fn edge_key(a: VertId, b: VertId) -> (u32, u32) {
        if a.0 <= b.0 {
            (a.0, b.0)
        } else {
            (b.0, a.0)
        }
    }

    pub fn vert(&self, id: VertId) -> Option<&BMVert> {
        self.verts.get(id.0 as usize).and_then(|v| v.as_ref())
    }

    pub fn vert_mut(&mut self, id: VertId) -> Option<&mut BMVert> {
        self.verts.get_mut(id.0 as usize).and_then(|v| v.as_mut())
    }

    pub fn edge(&self, id: EdgeId) -> Option<&BMEdge> {
        self.edges.get(id.0 as usize).and_then(|e| e.as_ref())
    }

    pub fn edge_mut(&mut self, id: EdgeId) -> Option<&mut BMEdge> {
        self.edges.get_mut(id.0 as usize).and_then(|e| e.as_mut())
    }

    pub fn face(&self, id: FaceId) -> Option<&BMFace> {
        self.faces.get(id.0 as usize).and_then(|f| f.as_ref())
    }

    pub fn face_mut(&mut self, id: FaceId) -> Option<&mut BMFace> {
        self.faces.get_mut(id.0 as usize).and_then(|f| f.as_mut())
    }

    pub fn loop_data(&self, id: LoopId) -> Option<&BMLoop> {
        self.loops.get(id.0 as usize).and_then(|l| l.as_ref())
    }

    pub fn loop_mut(&mut self, id: LoopId) -> Option<&mut BMLoop> {
        self.loops.get_mut(id.0 as usize).and_then(|l| l.as_mut())
    }

    pub fn vert_ids(&self) -> Vec<VertId> {
        self.verts
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.as_ref().map(|_| VertId(i as u32)))
            .collect()
    }

    pub fn edge_ids(&self) -> Vec<EdgeId> {
        self.edges
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.as_ref().map(|_| EdgeId(i as u32)))
            .collect()
    }

    pub fn face_ids(&self) -> Vec<FaceId> {
        self.faces
            .iter()
            .enumerate()
            .filter_map(|(i, f)| f.as_ref().map(|_| FaceId(i as u32)))
            .collect()
    }

    pub fn find_edge(&self, a: VertId, b: VertId) -> Option<EdgeId> {
        self.edge_map.get(&Self::edge_key(a, b)).copied()
    }

    pub fn add_vert(&mut self, pos: Vec3) -> VertId {
        let v = BMVert {
            pos,
            normal: Vec3::Z,
            select: false,
            mask: 0.0,
            weights: BTreeMap::new(),
            edges: Vec::new(),
        };
        if let Some(idx) = self.free_verts.pop() {
            self.verts[idx as usize] = Some(v);
            VertId(idx)
        } else {
            let idx = self.verts.len() as u32;
            self.verts.push(Some(v));
            VertId(idx)
        }
    }

    pub fn ensure_edge(&mut self, v1: VertId, v2: VertId) -> Result<EdgeId, String> {
        if v1 == v2 {
            return Err("Cannot create edge between identical vertices".into());
        }
        if self.vert(v1).is_none() || self.vert(v2).is_none() {
            return Err("Vertex does not exist".into());
        }
        let key = Self::edge_key(v1, v2);
        if let Some(&eid) = self.edge_map.get(&key) {
            return Ok(eid);
        }
        let edge = BMEdge {
            v1,
            v2,
            select: false,
            crease: 0.0,
            sharp: false,
            seam: false,
            loops: Vec::new(),
        };
        let eid = if let Some(idx) = self.free_edges.pop() {
            self.edges[idx as usize] = Some(edge);
            EdgeId(idx)
        } else {
            let idx = self.edges.len() as u32;
            self.edges.push(Some(edge));
            EdgeId(idx)
        };
        self.edge_map.insert(key, eid);
        self.vert_mut(v1).unwrap().edges.push(eid);
        self.vert_mut(v2).unwrap().edges.push(eid);
        Ok(eid)
    }

    fn alloc_loop(&mut self, l: BMLoop) -> LoopId {
        if let Some(idx) = self.free_loops.pop() {
            self.loops[idx as usize] = Some(l);
            LoopId(idx)
        } else {
            let idx = self.loops.len() as u32;
            self.loops.push(Some(l));
            LoopId(idx)
        }
    }

    pub fn add_face(&mut self, verts: &[VertId]) -> Result<FaceId, String> {
        let uvs = vec![Vec2::ZERO; verts.len()];
        self.add_face_with_uvs(verts, &uvs, 0, false)
    }

    pub fn add_face_with_uvs(
        &mut self,
        verts: &[VertId],
        uvs: &[Vec2],
        material_index: usize,
        smooth: bool,
    ) -> Result<FaceId, String> {
        if verts.len() < 3 {
            return Err("Face requires at least 3 vertices".into());
        }
        if uvs.len() != verts.len() {
            return Err("UV count must match vertex count".into());
        }
        let mut seen = HashSet::with_capacity(verts.len());
        for &v in verts {
            if self.vert(v).is_none() {
                return Err(format!("Vertex {:?} does not exist", v));
            }
            if !seen.insert(v) {
                return Err("Face cannot contain duplicate vertices".into());
            }
        }

        let fid = if let Some(idx) = self.free_faces.pop() {
            self.faces[idx as usize] = Some(BMFace {
                loops: Vec::new(),
                normal: Vec3::Z,
                material_index,
                smooth,
                select: false,
                face_group: None,
            });
            FaceId(idx)
        } else {
            let idx = self.faces.len() as u32;
            self.faces.push(Some(BMFace {
                loops: Vec::new(),
                normal: Vec3::Z,
                material_index,
                smooth,
                select: false,
                face_group: None,
            }));
            FaceId(idx)
        };

        let n = verts.len();
        let mut face_loops = Vec::with_capacity(n);
        for i in 0..n {
            let va = verts[i];
            let vb = verts[(i + 1) % n];
            let eid = self.ensure_edge(va, vb)?;
            let lid = self.alloc_loop(BMLoop {
                vert: va,
                edge: eid,
                face: fid,
                uv: uvs[i],
            });
            self.edge_mut(eid).unwrap().loops.push(lid);
            face_loops.push(lid);
        }

        let pts: Vec<Vec3> = verts.iter().map(|&v| self.vert(v).unwrap().pos).collect();
        let normal = polygon_normal_newell(&pts);
        let face = self.face_mut(fid).unwrap();
        face.loops = face_loops;
        face.normal = normal;
        Ok(fid)
    }

    pub fn face_verts(&self, fid: FaceId) -> Vec<VertId> {
        let Some(face) = self.face(fid) else {
            return Vec::new();
        };
        face.loops
            .iter()
            .filter_map(|&lid| self.loop_data(lid).map(|l| l.vert))
            .collect()
    }

    pub fn face_edges(&self, fid: FaceId) -> Vec<EdgeId> {
        let Some(face) = self.face(fid) else {
            return Vec::new();
        };
        face.loops
            .iter()
            .filter_map(|&lid| self.loop_data(lid).map(|l| l.edge))
            .collect()
    }

    pub fn face_uvs(&self, fid: FaceId) -> Vec<Vec2> {
        let Some(face) = self.face(fid) else {
            return Vec::new();
        };
        face.loops
            .iter()
            .filter_map(|&lid| self.loop_data(lid).map(|l| l.uv))
            .collect()
    }

    pub fn face_centroid(&self, fid: FaceId) -> Vec3 {
        let pts: Vec<Vec3> = self
            .face_verts(fid)
            .into_iter()
            .filter_map(|v| self.vert(v).map(|bmv| bmv.pos))
            .collect();
        polygon_centroid(&pts)
    }

    pub fn edge_faces(&self, eid: EdgeId) -> Vec<FaceId> {
        let Some(edge) = self.edge(eid) else {
            return Vec::new();
        };
        edge.loops
            .iter()
            .filter_map(|&lid| self.loop_data(lid).map(|l| l.face))
            .collect()
    }

    pub fn vert_faces(&self, vid: VertId) -> Vec<FaceId> {
        let Some(v) = self.vert(vid) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for &eid in &v.edges {
            for fid in self.edge_faces(eid) {
                if seen.insert(fid) {
                    out.push(fid);
                }
            }
        }
        out
    }

    pub fn remove_face(&mut self, fid: FaceId, cleanup_orphans: bool) {
        let Some(face) = self.faces.get_mut(fid.0 as usize).and_then(|f| f.take()) else {
            return;
        };
        self.free_faces.push(fid.0);
        if self.active_face == Some(fid) {
            self.active_face = None;
        }

        let mut candidate_edges = Vec::new();
        let mut candidate_verts = Vec::new();

        for lid in face.loops {
            if let Some(lp) = self.loops.get_mut(lid.0 as usize).and_then(|l| l.take()) {
                self.free_loops.push(lid.0);
                candidate_edges.push(lp.edge);
                candidate_verts.push(lp.vert);
                if let Some(edge) = self.edge_mut(lp.edge) {
                    edge.loops.retain(|&x| x != lid);
                }
            }
        }

        if cleanup_orphans {
            for eid in candidate_edges {
                if let Some(edge) = self.edge(eid) {
                    if edge.loops.is_empty() {
                        self.remove_edge(eid, false);
                    }
                }
            }
            for vid in candidate_verts {
                if let Some(v) = self.vert(vid) {
                    if v.edges.is_empty() {
                        self.remove_vert(vid);
                    }
                }
            }
        }
    }

    pub fn remove_edge(&mut self, eid: EdgeId, cleanup_orphan_verts: bool) {
        let Some(edge) = self.edge(eid).cloned() else {
            return;
        };
        let adj_faces = self.edge_faces(eid);
        for fid in adj_faces {
            self.remove_face(fid, false);
        }

        if let Some(e) = self.edges.get_mut(eid.0 as usize).and_then(|x| x.take()) {
            self.edge_map.remove(&Self::edge_key(e.v1, e.v2));
            self.free_edges.push(eid.0);
        }
        if self.active_edge == Some(eid) {
            self.active_edge = None;
        }
        if let Some(v) = self.vert_mut(edge.v1) {
            v.edges.retain(|&x| x != eid);
        }
        if let Some(v) = self.vert_mut(edge.v2) {
            v.edges.retain(|&x| x != eid);
        }
        if cleanup_orphan_verts {
            for vid in [edge.v1, edge.v2] {
                if let Some(v) = self.vert(vid) {
                    if v.edges.is_empty() {
                        self.remove_vert(vid);
                    }
                }
            }
        }
    }

    pub fn remove_vert(&mut self, vid: VertId) {
        let Some(v) = self.vert(vid).cloned() else {
            return;
        };
        for eid in v.edges {
            self.remove_edge(eid, false);
        }
        if self.verts.get_mut(vid.0 as usize).and_then(|x| x.take()).is_some() {
            self.free_verts.push(vid.0);
        }
        if self.active_vert == Some(vid) {
            self.active_vert = None;
        }
    }

    /// Splits an edge at factor `t` in [0, 1] from v1 to v2, creating a new vertex
    /// and updating all incident face loops in-place. Returns `(new_vert, edge_v1_mid, edge_mid_v2)`.
    pub fn split_edge(&mut self, eid: EdgeId, t: f32) -> Result<(VertId, EdgeId, EdgeId), String> {
        let edge = self.edge(eid).cloned().ok_or("Edge does not exist")?;
        let p1 = self.vert(edge.v1).ok_or("Missing v1")?.pos;
        let p2 = self.vert(edge.v2).ok_or("Missing v2")?.pos;
        let mid_pos = p1.lerp(p2, t);
        let mid_v = self.add_vert(mid_pos);

        // Create two sub-edges
        let e_a = self.ensure_edge(edge.v1, mid_v)?;
        let e_b = self.ensure_edge(mid_v, edge.v2)?;
        if let Some(ea) = self.edge_mut(e_a) {
            ea.select = edge.select;
            ea.crease = edge.crease;
            ea.sharp = edge.sharp;
            ea.seam = edge.seam;
        }
        if let Some(eb) = self.edge_mut(e_b) {
            eb.select = edge.select;
            eb.crease = edge.crease;
            eb.sharp = edge.sharp;
            eb.seam = edge.seam;
        }

        // Update every face loop referencing `eid`
        for lid in edge.loops.clone() {
            let Some(lp) = self.loop_data(lid).cloned() else {
                continue;
            };
            let fid = lp.face;
            let Some(face) = self.face(fid).cloned() else {
                continue;
            };
            let pos_in_face = face.loops.iter().position(|&x| x == lid).unwrap();
            let next_lid = face.loops[(pos_in_face + 1) % face.loops.len()];
            let next_uv = self.loop_data(next_lid).map(|x| x.uv).unwrap_or(lp.uv);

            let forward = lp.vert == edge.v1;
            let (first_edge, second_edge) = if forward { (e_a, e_b) } else { (e_b, e_a) };

            // Update existing loop's edge to first_edge
            self.loop_mut(lid).unwrap().edge = first_edge;
            self.edge_mut(first_edge).unwrap().loops.push(lid);

            // Insert new loop for mid_v right after lid
            let mid_uv = lp.uv.lerp(next_uv, if forward { t } else { 1.0 - t });
            let new_lid = self.alloc_loop(BMLoop {
                vert: mid_v,
                edge: second_edge,
                face: fid,
                uv: mid_uv,
            });
            self.edge_mut(second_edge).unwrap().loops.push(new_lid);
            self.face_mut(fid)
                .unwrap()
                .loops
                .insert(pos_in_face + 1, new_lid);
        }

        // Remove the old edge itself (loops were already reassigned!)
        if let Some(old_e) = self.edges.get_mut(eid.0 as usize).and_then(|x| x.take()) {
            self.edge_map.remove(&Self::edge_key(old_e.v1, old_e.v2));
            self.free_edges.push(eid.0);
        }
        if let Some(v) = self.vert_mut(edge.v1) {
            v.edges.retain(|&x| x != eid);
        }
        if let Some(v) = self.vert_mut(edge.v2) {
            v.edges.retain(|&x| x != eid);
        }
        if self.active_edge == Some(eid) {
            self.active_edge = Some(e_a);
        }

        Ok((mid_v, e_a, e_b))
    }

    /// Splits a face along chord (va, vb) where both va and vb are non-adjacent vertices on `fid`.
    pub fn split_face(
        &mut self,
        fid: FaceId,
        va: VertId,
        vb: VertId,
    ) -> Result<(FaceId, FaceId, EdgeId), String> {
        let face = self.face(fid).cloned().ok_or("Face does not exist")?;
        let verts = self.face_verts(fid);
        let uvs = self.face_uvs(fid);
        let n = verts.len();
        let ia = verts
            .iter()
            .position(|&v| v == va)
            .ok_or("va not on face")?;
        let ib = verts
            .iter()
            .position(|&v| v == vb)
            .ok_or("vb not on face")?;
        if ia == ib || (ia + 1) % n == ib || (ib + 1) % n == ia {
            return Err("Vertices are identical or already adjacent on face".into());
        }

        let mut poly1_v = Vec::new();
        let mut poly1_uv = Vec::new();
        let mut i = ia;
        loop {
            poly1_v.push(verts[i]);
            poly1_uv.push(uvs[i]);
            if i == ib {
                break;
            }
            i = (i + 1) % n;
        }

        let mut poly2_v = Vec::new();
        let mut poly2_uv = Vec::new();
        let mut j = ib;
        loop {
            poly2_v.push(verts[j]);
            poly2_uv.push(uvs[j]);
            if j == ia {
                break;
            }
            j = (j + 1) % n;
        }

        let mat = face.material_index;
        let smooth = face.smooth;
        let was_sel = face.select;
        let group = face.face_group.clone();

        self.remove_face(fid, false);

        let f1 = self.add_face_with_uvs(&poly1_v, &poly1_uv, mat, smooth)?;
        let f2 = self.add_face_with_uvs(&poly2_v, &poly2_uv, mat, smooth)?;
        if let Some(bmf1) = self.face_mut(f1) {
            bmf1.select = was_sel;
            bmf1.face_group.clone_from(&group);
        }
        if let Some(bmf2) = self.face_mut(f2) {
            bmf2.select = was_sel;
            bmf2.face_group = group;
        }
        let chord = self.find_edge(va, vb).ok_or("Chord edge missing")?;
        Ok((f1, f2, chord))
    }

    pub fn recompute_normals(&mut self) {
        let mut vert_accum: HashMap<VertId, Vec3> = HashMap::new();
        let face_ids = self.face_ids();
        for fid in face_ids {
            let verts = self.face_verts(fid);
            if verts.len() < 3 {
                continue;
            }
            let pts: Vec<Vec3> = verts
                .iter()
                .filter_map(|&v| self.vert(v).map(|bmv| bmv.pos))
                .collect();
            let normal = polygon_normal_newell(&pts);
            // Area-weighted contribution (cross product magnitude ~ 2*area)
            let mut area_vec = Vec3::ZERO;
            for i in 1..(pts.len() - 1) {
                area_vec += (pts[i] - pts[0]).cross(pts[i + 1] - pts[0]);
            }
            if area_vec.length_sq() < 1e-16 {
                area_vec = normal;
            }
            if let Some(f) = self.face_mut(fid) {
                f.normal = normal;
            }
            for &vid in &verts {
                *vert_accum.entry(vid).or_insert(Vec3::ZERO) += area_vec;
            }
        }
        for vid in self.vert_ids() {
            let n = vert_accum
                .get(&vid)
                .copied()
                .unwrap_or(Vec3::Z)
                .normalized_or(Vec3::Z);
            if let Some(v) = self.vert_mut(vid) {
                v.normal = n;
            }
        }
    }

    pub fn flip_face(&mut self, fid: FaceId) {
        let Some(face) = self.face(fid).cloned() else {
            return;
        };
        let n = face.loops.len();
        if n < 3 {
            return;
        }
        let old_verts = self.face_verts(fid);
        let old_uvs = self.face_uvs(fid);
        let mat = face.material_index;
        let smooth = face.smooth;
        let sel = face.select;
        let grp = face.face_group;

        let rev_verts: Vec<VertId> = old_verts.into_iter().rev().collect();
        let rev_uvs: Vec<Vec2> = old_uvs.into_iter().rev().collect();

        self.remove_face(fid, false);
        if let Ok(nf) = self.add_face_with_uvs(&rev_verts, &rev_uvs, mat, smooth) {
            if let Some(f) = self.face_mut(nf) {
                f.select = sel;
                f.face_group = grp;
            }
        }
    }

    /// Makes connected components consistently wound and oriented outward (or inward).
    pub fn recalculate_normals(&mut self, inside: bool) {
        let all_faces = self.face_ids();
        let mut visited: HashSet<FaceId> = HashSet::new();

        for start in all_faces {
            if !visited.insert(start) {
                continue;
            }
            let mut component = Vec::new();
            let mut queue = VecDeque::new();
            queue.push_back(start);

            while let Some(fid) = queue.pop_front() {
                component.push(fid);
                let edges = self.face_edges(fid);
                let verts = self.face_verts(fid);
                for (idx, &eid) in edges.iter().enumerate() {
                    let va = verts[idx];
                    let vb = verts[(idx + 1) % verts.len()];
                    for adj in self.edge_faces(eid) {
                        if adj == fid || visited.contains(&adj) {
                            continue;
                        }
                        // Check if adj traverses edge in same direction (va -> vb) => needs flip!
                        let adj_verts = self.face_verts(adj);
                        let mut same_dir = false;
                        for j in 0..adj_verts.len() {
                            if adj_verts[j] == va && adj_verts[(j + 1) % adj_verts.len()] == vb {
                                same_dir = true;
                                break;
                            }
                        }
                        if same_dir {
                            self.flip_face(adj);
                        }
                        // Re-fetch active id in case flip recreated face at same/different slot?
                        // Note: remove_face pushes to free_faces, add_face pops from free_faces -> same id!
                        visited.insert(adj);
                        queue.push_back(adj);
                    }
                }
            }

            // Compute signed volume of component to check outward vs inward
            let mut signed_vol6 = 0.0f32;
            for &fid in &component {
                let pts: Vec<Vec3> = self
                    .face_verts(fid)
                    .into_iter()
                    .filter_map(|v| self.vert(v).map(|bmv| bmv.pos))
                    .collect();
                if pts.len() >= 3 {
                    let normal = polygon_normal_newell(&pts);
                    for tri in ear_clip_triangulate(&pts, normal) {
                        let a = pts[tri[0]];
                        let b = pts[tri[1]];
                        let c = pts[tri[2]];
                        signed_vol6 += a.dot(b.cross(c));
                    }
                }
            }

            let should_flip = if inside {
                signed_vol6 > 0.0
            } else {
                signed_vol6 < 0.0
            };
            if should_flip {
                for fid in component {
                    self.flip_face(fid);
                }
            }
        }
        self.recompute_normals();
    }

    pub fn transform_all(&mut self, mat: &Mat4) {
        for v in self.verts.iter_mut().flatten() {
            v.pos = mat.transform_point(v.pos);
        }
        self.recompute_normals();
    }

    pub fn aabb(&self) -> Aabb {
        let mut box_ = Aabb::empty();
        for v in self.verts.iter().flatten() {
            box_.expand_point(v.pos);
        }
        box_
    }

    pub fn stats(&self) -> MeshStats {
        let mut vertices = 0;
        let mut selected_verts = 0;
        let mut box_ = Aabb::empty();
        for v in self.verts.iter().flatten() {
            vertices += 1;
            if v.select {
                selected_verts += 1;
            }
            box_.expand_point(v.pos);
        }

        let mut edges = 0;
        let mut selected_edges = 0;
        let mut boundary_edges = 0;
        let mut non_manifold_edges = 0;
        let mut wire_edges = 0;
        for e in self.edges.iter().flatten() {
            edges += 1;
            if e.select {
                selected_edges += 1;
            }
            match e.loops.len() {
                0 => wire_edges += 1,
                1 => boundary_edges += 1,
                2 => {}
                _ => non_manifold_edges += 1,
            }
        }

        let mut faces = 0;
        let mut selected_faces = 0;
        let mut triangles = 0;
        let mut quads = 0;
        let mut ngons = 0;
        for f in self.faces.iter().flatten() {
            faces += 1;
            if f.select {
                selected_faces += 1;
            }
            match f.loops.len() {
                3 => triangles += 1,
                4 => quads += 1,
                _ => ngons += 1,
            }
        }

        MeshStats {
            vertices,
            edges,
            faces,
            triangles,
            quads,
            ngons,
            boundary_edges,
            non_manifold_edges,
            wire_edges,
            selected_verts,
            selected_edges,
            selected_faces,
            aabb: box_,
        }
    }

    pub fn to_render_mesh(&self) -> RenderMesh {
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let mut masks = Vec::new();
        let mut curvatures = Vec::new();
        let mut source_vert_ids = Vec::new();
        let mut indices = Vec::new();
        let mut material_indices = Vec::new();
        let mut face_selected = Vec::new();

        // Precompute per-BMVert discrete signed curvature (positive = cavity, negative = ridge)
        let mut vert_curvature = vec![0.0f32; self.verts.len()];
        for (i, v_opt) in self.verts.iter().enumerate() {
            let Some(v) = v_opt else { continue };
            let vid = VertId(i as u32);
            let mut sum_pos = Vec3::ZERO;
            let mut sum_len = 0.0f32;
            let mut cnt = 0usize;
            for &eid in &v.edges {
                if let Some(ov) = self.edge(eid).and_then(|e| e.other_vert(vid)) {
                    if let Some(nb) = self.vert(ov) {
                        sum_pos += nb.pos;
                        sum_len += nb.pos.distance(v.pos);
                        cnt += 1;
                    }
                }
            }
            if cnt > 0 {
                let avg_len = sum_len / (cnt as f32);
                if avg_len > 1e-6 {
                    let laplacian = (sum_pos / (cnt as f32)) - v.pos;
                    vert_curvature[i] = ((laplacian.dot(v.normal) / avg_len) * 2.5).clamp(-1.0, 1.0);
                }
            }
        }

        for fid in self.face_ids() {
            let Some(face) = self.face(fid) else {
                continue;
            };
            let f_verts = self.face_verts(fid);
            if f_verts.len() < 3 {
                continue;
            }
            let f_uvs = self.face_uvs(fid);
            let pts: Vec<Vec3> = f_verts
                .iter()
                .map(|&v| self.vert(v).unwrap().pos)
                .collect();
            let v_norms: Vec<Vec3> = f_verts
                .iter()
                .map(|&v| self.vert(v).unwrap().normal)
                .collect();
            let f_norm = polygon_normal_newell(&pts);
            let tris = ear_clip_triangulate(&pts, f_norm);

            let base_idx = positions.len() as u32;
            for i in 0..pts.len() {
                let vid = f_verts[i];
                let bmv = self.vert(vid).unwrap();
                positions.push(pts[i].to_array());
                let n = if face.smooth { v_norms[i] } else { f_norm };
                normals.push(n.to_array());
                uvs.push([f_uvs[i].x, f_uvs[i].y]);
                masks.push(bmv.mask.clamp(0.0, 1.0));
                curvatures.push(vert_curvature[vid.0 as usize]);
                source_vert_ids.push(vid.0);
            }
            for tri in tris {
                indices.push(base_idx + tri[0] as u32);
                indices.push(base_idx + tri[1] as u32);
                indices.push(base_idx + tri[2] as u32);
                material_indices.push(face.material_index);
                face_selected.push(face.select);
            }
        }

        let mut wire_positions = Vec::new();
        let mut vert_to_wire: HashMap<VertId, u32> = HashMap::new();
        let mut vert_positions = Vec::new();
        let mut vert_selected = Vec::new();
        let mut vert_masks = Vec::new();

        for (i, v_opt) in self.verts.iter().enumerate() {
            if let Some(v) = v_opt {
                let vid = VertId(i as u32);
                let wi = wire_positions.len() as u32;
                wire_positions.push(v.pos.to_array());
                vert_to_wire.insert(vid, wi);
                vert_positions.push(v.pos.to_array());
                vert_selected.push(v.select);
                vert_masks.push(v.mask.clamp(0.0, 1.0));
            }
        }

        let mut wire_edges = Vec::new();
        let mut wire_selected = Vec::new();
        for e in self.edges.iter().flatten() {
            if let (Some(&i1), Some(&i2)) = (vert_to_wire.get(&e.v1), vert_to_wire.get(&e.v2)) {
                wire_edges.push([i1, i2]);
                wire_selected.push(e.select);
            }
        }

        RenderMesh {
            positions,
            normals,
            uvs,
            masks,
            curvatures,
            source_vert_ids,
            indices,
            material_indices,
            face_selected,
            wire_edges,
            wire_positions,
            wire_selected,
            vert_positions,
            vert_selected,
            vert_masks,
        }
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errs = Vec::new();
        for (i, e_opt) in self.edges.iter().enumerate() {
            let Some(e) = e_opt else { continue };
            let eid = EdgeId(i as u32);
            if e.v1 == e.v2 {
                errs.push(format!("Edge {:?} has identical endpoints", eid));
            }
            if self.vert(e.v1).is_none() || self.vert(e.v2).is_none() {
                errs.push(format!("Edge {:?} references missing vertex", eid));
            }
            if self.edge_map.get(&Self::edge_key(e.v1, e.v2)) != Some(&eid) {
                errs.push(format!("Edge {:?} missing or mismatched in edge_map", eid));
            }
            for &lid in &e.loops {
                match self.loop_data(lid) {
                    None => errs.push(format!("Edge {:?} references missing loop {:?}", eid, lid)),
                    Some(l) if l.edge != eid => {
                        errs.push(format!("Edge {:?} loop {:?} backlink mismatch", eid, lid))
                    }
                    _ => {}
                }
            }
        }
        for (i, f_opt) in self.faces.iter().enumerate() {
            let Some(f) = f_opt else { continue };
            let fid = FaceId(i as u32);
            if f.loops.len() < 3 {
                errs.push(format!("Face {:?} has <3 loops", fid));
            }
            for &lid in &f.loops {
                match self.loop_data(lid) {
                    None => errs.push(format!("Face {:?} references missing loop {:?}", fid, lid)),
                    Some(l) if l.face != fid => {
                        errs.push(format!("Face {:?} loop {:?} backlink mismatch", fid, lid))
                    }
                    _ => {}
                }
            }
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs)
        }
    }
}
