//! Versioned procedural geometry graph definitions, typed parameters, sockets,
//! bindings, and evaluated geometry outputs (mesh + compact generated instances).

use math::Mat4;
use mesh::bmesh::{AttributeDomain, AttributeValue, BMesh};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const GEOMETRY_GRAPH_VERSION: u32 = 1;
pub const MAX_GRAPH_NODES: usize = 512;
pub const MAX_GROUP_DEPTH: usize = 16;
pub const MAX_REPEAT_COUNT: usize = 1024;
pub const MAX_GENERATED_INSTANCES: usize = 50_000;
pub const MAX_REALIZED_VERTS: usize = 500_000;
pub const MAX_REALIZED_FACES: usize = 500_000;

fn default_version() -> u32 {
    GEOMETRY_GRAPH_VERSION
}

fn default_true() -> bool {
    true
}

fn default_one() -> f32 {
    1.0
}

fn default_ones3() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}

fn default_grid_subdivs() -> i32 {
    4
}

fn default_repeat_count() -> i32 {
    1
}

fn default_curve_res() -> i32 {
    16
}

fn default_noise_octaves() -> i32 {
    3
}

fn default_scatter_count() -> i32 {
    64
}

fn default_min_normal_z() -> f32 {
    -1.0
}

fn default_epsilon() -> f32 {
    1e-5
}

fn default_profile_shape() -> String {
    "circle".into()
}

fn default_align_axis() -> String {
    "z".into()
}

fn default_selection_mode() -> String {
    "all".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    Float,
    Int,
    Vector,
    Bool,
    String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParamValue {
    Bool(bool),
    Int(i32),
    Float(f32),
    Vector([f32; 3]),
    String(String),
}

impl ParamValue {
    pub fn param_type(&self) -> ParamType {
        match self {
            Self::Float(_) => ParamType::Float,
            Self::Int(_) => ParamType::Int,
            Self::Vector(_) => ParamType::Vector,
            Self::Bool(_) => ParamType::Bool,
            Self::String(_) => ParamType::String,
        }
    }

    pub fn is_finite(&self) -> bool {
        match self {
            Self::Float(v) => v.is_finite(),
            Self::Vector(v) => v.iter().all(|c| c.is_finite()),
            Self::Int(_) | Self::Bool(_) | Self::String(_) => true,
        }
    }

    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Float(v) => Some(*v),
            Self::Int(v) => Some(*v as f32),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Int(v) => Some(*v),
            Self::Float(v) => Some(v.round() as i32),
            Self::Bool(b) => Some(i32::from(*b)),
            _ => None,
        }
    }

    pub fn as_vec3(&self) -> Option<[f32; 3]> {
        match self {
            Self::Vector(v) => Some(*v),
            Self::Float(v) => Some([*v, *v, *v]),
            Self::Int(v) => {
                let f = *v as f32;
                Some([f, f, f])
            }
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Int(v) => Some(*v != 0),
            Self::Float(v) => Some(*v != 0.0),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphParameter {
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub default: ParamValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeoSocketType {
    Float,
    Int,
    Vector,
    Bool,
    Geometry,
    Curve,
    Profile,
    Points,
    Field,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MathOp {
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
    Abs,
    Sin,
    Cos,
    Pow,
    Clamp,
    Floor,
    Ceil,
    Round,
    Mod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VecMathOp {
    Add,
    Sub,
    Mul,
    Scale,
    Dot,
    Cross,
    Length,
    Normalize,
    Combine,
    SeparateX,
    SeparateY,
    SeparateZ,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    Lt,
    Lte,
    Gt,
    Gte,
    Eq,
    Neq,
    And,
    Or,
    Not,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GeoNodeKind {
    // Milestone 1: Core & Reusable Graphs
    GroupInput,
    BaseMesh,
    ObjectInput {
        object: String,
    },
    Box {
        #[serde(default = "default_ones3")]
        size: [f32; 3],
        #[serde(default)]
        center: [f32; 3],
    },
    Grid {
        #[serde(default = "default_one")]
        size_x: f32,
        #[serde(default = "default_one")]
        size_y: f32,
        #[serde(default = "default_grid_subdivs")]
        subdivisions_x: i32,
        #[serde(default = "default_grid_subdivs")]
        subdivisions_y: i32,
    },
    Math {
        op: MathOp,
        #[serde(default)]
        a: f32,
        #[serde(default)]
        b: f32,
    },
    VectorMath {
        op: VecMathOp,
        #[serde(default)]
        a: [f32; 3],
        #[serde(default)]
        b: [f32; 3],
        #[serde(default = "default_one")]
        scale: f32,
    },
    Transform {
        #[serde(default)]
        translation: [f32; 3],
        #[serde(default)]
        rotation_deg: [f32; 3],
        #[serde(default = "default_ones3")]
        scale: [f32; 3],
    },
    Repeat {
        #[serde(default = "default_repeat_count")]
        count: i32,
        #[serde(default)]
        translation_step: [f32; 3],
        #[serde(default)]
        rotation_step_deg: [f32; 3],
        #[serde(default = "default_ones3")]
        scale_step: [f32; 3],
    },
    JoinGeometry,
    GroupReference {
        graph: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        overrides: BTreeMap<String, ParamValue>,
    },
    GroupOutput,

    // Milestone 2: Named Attributes & Fields
    Position,
    Normal,
    Curvature {
        #[serde(default)]
        absolute: bool,
    },
    Noise {
        #[serde(default = "default_one")]
        scale: f32,
        #[serde(default = "default_noise_octaves")]
        octaves: i32,
        #[serde(default)]
        seed: i32,
        #[serde(default)]
        world_space: bool,
    },
    Slope,
    Proximity {
        target: String,
    },
    NamedAttribute {
        name: String,
        domain: AttributeDomain,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fallback: Option<AttributeValue>,
    },
    StoreAttribute {
        name: String,
        domain: AttributeDomain,
    },
    ConvertDomain {
        from: AttributeDomain,
        to: AttributeDomain,
    },
    Compare {
        op: CompareOp,
        #[serde(default)]
        a: f32,
        #[serde(default)]
        b: f32,
        #[serde(default = "default_epsilon")]
        epsilon: f32,
    },
    MapRange {
        #[serde(default)]
        from_min: f32,
        #[serde(default = "default_one")]
        from_max: f32,
        #[serde(default)]
        to_min: f32,
        #[serde(default = "default_one")]
        to_max: f32,
        #[serde(default = "default_true")]
        clamp: bool,
    },
    Selection {
        #[serde(default = "default_selection_mode")]
        mode: String,
    },
    SetPosition {
        #[serde(default)]
        offset: [f32; 3],
    },

    // Milestone 3: Curve-to-Mesh Sweeps & Trims
    CurveInput {
        object: String,
    },
    ResampleCurve {
        #[serde(default = "default_curve_res")]
        resolution: i32,
    },
    Profile {
        #[serde(default = "default_profile_shape")]
        shape: String,
        #[serde(default = "default_one")]
        width: f32,
        #[serde(default = "default_one")]
        height: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        points: Option<Vec<[f32; 2]>>,
    },
    CurveToMesh {
        #[serde(default = "default_curve_res")]
        resolution: i32,
        #[serde(default = "default_one")]
        radius: f32,
        #[serde(default)]
        twist_deg: f32,
        #[serde(default = "default_true")]
        cap_ends: bool,
        #[serde(default = "default_true")]
        smooth: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cap_material_index: Option<usize>,
    },

    // Milestone 4: Field-Driven Scattering & Instances
    DistributePointsOnFaces {
        #[serde(default = "default_scatter_count")]
        count: i32,
        #[serde(default)]
        seed: i32,
        #[serde(default = "default_min_normal_z")]
        min_normal_z: f32,
        #[serde(default = "default_true")]
        allow_partial: bool,
    },
    AlignToNormal {
        #[serde(default = "default_align_axis")]
        axis: String,
        #[serde(default = "default_one")]
        factor: f32,
    },
    RandomValue {
        #[serde(default)]
        min: f32,
        #[serde(default = "default_one")]
        max: f32,
        #[serde(default)]
        seed: i32,
    },
    InstanceOnPoints {
        source: String,
        #[serde(default = "default_ones3")]
        scale: [f32; 3],
        #[serde(default = "default_one")]
        scale_min: f32,
        #[serde(default = "default_one")]
        scale_max: f32,
        #[serde(default)]
        offset: f32,
        #[serde(default = "default_true")]
        random_yaw: bool,
        #[serde(default)]
        seed: i32,
    },
    RealizeInstances,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoNode {
    pub id: String,
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(flatten)]
    pub kind: GeoNodeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeoLink {
    pub from_node: String,
    pub from_socket: String,
    pub to_node: String,
    pub to_socket: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeometryGraph {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<GraphParameter>,
    pub nodes: Vec<GeoNode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<GeoLink>,
}

impl Default for GeometryGraph {
    fn default() -> Self {
        Self {
            version: GEOMETRY_GRAPH_VERSION,
            revision: 1,
            parameters: Vec::new(),
            nodes: vec![
                GeoNode {
                    id: "in".into(),
                    version: GEOMETRY_GRAPH_VERSION,
                    kind: GeoNodeKind::GroupInput,
                },
                GeoNode {
                    id: "out".into(),
                    version: GEOMETRY_GRAPH_VERSION,
                    kind: GeoNodeKind::GroupOutput,
                },
            ],
            links: vec![GeoLink {
                from_node: "in".into(),
                from_socket: "geometry".into(),
                to_node: "out".into(),
                to_socket: "geometry".into(),
            }],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeometryGraphBinding {
    pub graph: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, ParamValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeneratedInstance {
    pub key: u64,
    pub source: String,
    pub transform: [[f32; 4]; 4],
}

impl GeneratedInstance {
    pub fn matrix(&self) -> Mat4 {
        Mat4 {
            cols: self.transform,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EvaluatedGeometry {
    pub mesh: BMesh,
    pub instances: Vec<GeneratedInstance>,
    pub materials: Vec<String>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

impl Default for EvaluatedGeometry {
    fn default() -> Self {
        Self {
            mesh: BMesh::new(),
            instances: Vec::new(),
            materials: Vec::new(),
            warnings: Vec::new(),
            error: None,
        }
    }
}
