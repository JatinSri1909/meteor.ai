pub mod geometry_graph;
mod scene;
use animation::rigging::{
    apply_armature_skinning, apply_shape_keys, auto_weight_mesh, Armature, Bone, BoneConstraint,
    EvaluatedBone, ShapeKey,
};
use animation::{AnimationData, AnimationTarget, InterpolationMode};
use assets::material::{Material, ProceduralTexture};
pub use geometry_graph::{
    EvaluatedGeometry, GeneratedInstance, GeometryGraph, GeometryGraphBinding, GraphParameter,
    ParamType, ParamValue,
};
use math::{Aabb, Mat4, Vec3};
use mesh::bmesh::{BMesh, MeshStats, RenderMesh, VertId};
use mesh::curves::{build_curve_mesh, CurveObject, CurveSweepSpec};
use mesh::modifiers::{evaluate_modifiers, Modifier};
use mesh::primitives::{create_primitive, PrimitiveKind, PrimitiveSpec};
use mesh::text::TextObject;
use scene::eval_cache::EvalCache;
pub use scene::geometry_ops::GeometryInspection;
pub use scene::ObjectTransformUpdate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionMode {
    Object,
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightKind {
    Sun,
    Point,
    Area,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum ObjectData {
    Mesh {
        mesh: BMesh,
    },
    Curve {
        curve: CurveObject,
    },
    Text {
        text: TextObject,
    },
    Light {
        light_kind: LightKind,
        color: [f32; 3],
        energy: f32,
        #[serde(default = "default_light_size")]
        size: f32,
        #[serde(default)]
        size_y: Option<f32>,
    },
    Instance {
        source: String,
    },
    Camera {
        fov_deg: f32,
        #[serde(default)]
        ortho_height: Option<f32>,
        #[serde(default = "default_cam_near")]
        near: f32,
        #[serde(default = "default_cam_far")]
        far: f32,
        #[serde(default)]
        target: Option<[f32; 3]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        optics: Option<assets::hdr::CameraOptics>,
    },
    Armature {
        armature: Armature,
    },
    Empty,
}

fn default_light_size() -> f32 {
    1.0
}
fn default_cam_near() -> f32 {
    0.05
}
fn default_cam_far() -> f32 {
    200.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneObject {
    pub name: String,
    pub data: ObjectData,
    pub parent: Option<String>,
    pub location: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
    pub visible: bool,
    pub modifiers: Vec<Modifier>,
    pub materials: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry_graph: Option<GeometryGraphBinding>,
}

impl SceneObject {
    pub fn local_matrix(&self) -> Mat4 {
        Mat4::compose_trs(
            Vec3::from_array(self.location),
            Vec3::from_array(self.rotation_deg),
            Vec3::from_array(self.scale),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneData {
    #[serde(default)]
    pub render: assets::hdr::Studio,
    #[serde(default)]
    pub collections: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub collection_parents: HashMap<String, String>,
    pub objects: Vec<SceneObject>,
    pub materials: HashMap<String, Material>,
    pub mode: InteractionMode,
    pub active_object: Option<String>,
    #[serde(default)]
    pub active_camera: Option<String>,
    pub selected_objects: Vec<String>,
    pub cursor_location: [f32; 3],
    #[serde(default)]
    pub animation: AnimationData,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub geometry_graphs: BTreeMap<String, GeometryGraph>,
}

impl Default for SceneData {
    fn default() -> Self {
        let mut materials = HashMap::new();
        materials.insert("DefaultMat".to_string(), Material::default());
        Self {
            objects: Vec::new(),
            render: Default::default(),
            collections: HashMap::new(),
            collection_parents: HashMap::new(),
            materials,
            mode: InteractionMode::Object,
            active_object: None,
            active_camera: None,
            selected_objects: Vec::new(),
            cursor_location: [0.0, 0.0, 0.0],
            animation: AnimationData::default(),
            geometry_graphs: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectSummary {
    pub name: String,
    pub kind: String,
    pub parent: Option<String>,
    pub location: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
    pub visible: bool,
    pub modifiers: Vec<String>,
    pub materials: Vec<String>,
    pub base_stats: Option<MeshStats>,
    pub evaluated_aabb_world: Option<Aabb>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneSummary {
    pub mode: InteractionMode,
    pub active_object: Option<String>,
    #[serde(default)]
    pub active_camera: Option<String>,
    pub selected_objects: Vec<String>,
    pub cursor_location: [f32; 3],
    pub object_count: usize,
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub checkpoints: Vec<String>,
    pub objects: Vec<ObjectSummary>,
}

/// Viewport sync payload sent to WebSocket Three.js clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewportObjectPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_primitive: Option<PrimitiveKind>,
    #[serde(default)]
    pub instance_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub name: String,
    pub kind: String,
    pub visible: bool,
    pub is_active: bool,
    #[serde(default)]
    pub is_selected: bool,
    pub is_edit_target: bool,
    pub world_matrix: [[f32; 4]; 4],
    pub render_mesh: Option<Arc<RenderMesh>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh_rev: Option<String>,
    pub materials: Vec<Material>,
    pub modifiers: Vec<Modifier>,
    pub location: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<ViewportLightPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<ViewportCameraPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armature: Option<Vec<EvaluatedBone>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape_keys: Vec<ViewportShapeKeyPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry_graph: Option<GeometryGraphBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generated_instances: Vec<GeneratedInstance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry_graph_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewportShapeKeyPayload {
    pub name: String,
    pub value: f32,
    pub min: f32,
    pub max: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewportLightPayload {
    pub light_kind: LightKind,
    pub color: [f32; 3],
    pub energy: f32,
    pub size: f32,
    pub size_y: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewportCameraPayload {
    pub fov_deg: f32,
    pub ortho_height: Option<f32>,
    pub near: f32,
    pub far: f32,
    pub target: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optics: Option<assets::hdr::CameraOptics>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewportScenePayload {
    pub mode: InteractionMode,
    pub active_object: Option<String>,
    #[serde(default)]
    pub selected_objects: Vec<String>,
    #[serde(default)]
    pub active_camera: Option<String>,
    pub cursor_location: [f32; 3],
    pub objects: Vec<ViewportObjectPayload>,
    pub materials: HashMap<String, Material>,
    #[serde(default)]
    pub render: assets::hdr::Studio,
    #[serde(default)]
    pub animation: AnimationData,
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub history_labels: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub geometry_graphs: BTreeMap<String, GeometryGraph>,
}

#[derive(Debug, Clone)]
struct HistorySnapshot {
    label: String,
    data: SceneData,
}

pub struct Scene {
    cache: EvalCache,
    pub data: SceneData,
    undo_stack: Vec<HistorySnapshot>,
    redo_stack: Vec<HistorySnapshot>,
    checkpoints: HashMap<String, SceneData>,
    max_undo: usize,
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    pub fn new() -> Self {
        Self {
            data: SceneData::default(),
            cache: Default::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            checkpoints: HashMap::new(),
            max_undo: 100,
        }
    }
}
pub mod placement;
