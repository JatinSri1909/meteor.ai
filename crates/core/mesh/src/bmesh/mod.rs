use math::{ear_clip_triangulate, polygon_centroid, polygon_normal_newell, Aabb, Mat4, Vec2, Vec3};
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

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BMLoop {
    pub vert: VertId,
    pub edge: EdgeId,
    pub face: FaceId,
    pub uv: Vec2,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_uv: bool,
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
    #[serde(skip)]
    pub closed: bool,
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
    pub face_selected: Vec<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub face_has_uv: Vec<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triangle_source_faces: Vec<u32>, // per-triangle face selection flag
    pub wire_edges: Vec<[u32; 2]>, // pairs of indices into `wire_positions`
    pub wire_positions: Vec<[f32; 3]>,
    pub wire_selected: Vec<bool>, // per wire_edge selection flag
    pub vert_positions: Vec<[f32; 3]>,
    pub vert_selected: Vec<bool>,
    #[serde(default)]
    pub vert_masks: Vec<f32>,
}

impl<'de> Deserialize<'de> for BMesh {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut mesh = Self(std::sync::Arc::new(MeshData::deserialize(deserializer)?));
        mesh.rebuild_caches();
        Ok(mesh)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(transparent)]
pub struct BMesh(std::sync::Arc<MeshData>);
impl std::ops::Deref for BMesh {
    type Target = MeshData;
    fn deref(&self) -> &MeshData {
        &self.0
    }
}
impl std::ops::DerefMut for BMesh {
    fn deref_mut(&mut self) -> &mut MeshData {
        std::sync::Arc::make_mut(&mut self.0)
    }
}
impl BMesh {
    pub fn shares_storage(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshData {
    pub verts: Vec<Option<BMVert>>,
    pub edges: Vec<Option<BMEdge>>,
    pub faces: Vec<Option<BMFace>>,
    pub loops: Vec<Option<BMLoop>>,
    pub select_mode: SelectMode,
    pub active_face: Option<FaceId>,
    pub active_edge: Option<EdgeId>,
    pub active_vert: Option<VertId>,
    /// The primitive used to create this mesh, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_primitive: Option<crate::primitives::PrimitiveKind>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape_keys: Vec<crate::shape_keys::ShapeKey>,
    #[serde(default, skip_serializing_if = "AttributeStore::is_empty")]
    pub attributes: AttributeStore,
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
        Self(std::sync::Arc::new(MeshData {
            verts: Vec::new(),
            edges: Vec::new(),
            faces: Vec::new(),
            loops: Vec::new(),
            select_mode: SelectMode::Face,
            active_face: None,
            active_edge: None,
            active_vert: None,
            source_primitive: None,
            shape_keys: Vec::new(),
            attributes: AttributeStore::default(),
            edge_map: HashMap::new(),
            free_verts: Vec::new(),
            free_edges: Vec::new(),
            free_faces: Vec::new(),
            free_loops: Vec::new(),
        }))
    }

    /// Rebuilds transient lookup indices after deserialization.
    pub fn rebuild_caches(&mut self) {
        let data = &mut **self;
        data.edge_map.clear();
        data.free_verts.clear();
        data.free_edges.clear();
        data.free_faces.clear();
        data.free_loops.clear();

        for (i, v) in data.verts.iter().enumerate() {
            if v.is_none() {
                data.free_verts.push(i as u32);
            }
        }
        for (i, e) in data.edges.iter().enumerate() {
            if let Some(edge) = e {
                let key = Self::edge_key(edge.v1, edge.v2);
                data.edge_map.insert(key, EdgeId(i as u32));
            } else {
                data.free_edges.push(i as u32);
            }
        }
        for (i, f) in data.faces.iter().enumerate() {
            if f.is_none() {
                data.free_faces.push(i as u32);
            }
        }
        for (i, l) in data.loops.iter().enumerate() {
            if l.is_none() {
                data.free_loops.push(i as u32);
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

mod topology;

pub mod attributes;
mod normals;
pub use attributes::{
    is_reserved_attribute, AttributeData, AttributeDomain, AttributeLayer, AttributeStore,
    AttributeType, AttributeValue,
};

mod render_mesh;
