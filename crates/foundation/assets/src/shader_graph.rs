use crate::material::{
    fbm_noise_2d, sample_procedural_rgba, srgb_to_linear, voronoi_f1_2d, Material,
    ProceduralTexture, SampledSurface, TextureChannel, TextureSlot,
};
use math::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

pub const MAX_GRAPH_NODES: usize = 256;
pub const MAX_GRAPH_LINKS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocketType {
    Scalar,
    Color,
    Vector,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NodeValue {
    Scalar(f32),
    Color([f32; 3]),
    Vector([f32; 3]),
}

impl NodeValue {
    pub fn as_scalar(self) -> f32 {
        match self {
            Self::Scalar(v) => v,
            Self::Color(c) => 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2],
            Self::Vector(v) => (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(),
        }
    }

    pub fn as_rgb(self) -> [f32; 3] {
        match self {
            Self::Scalar(v) => [v, v, v],
            Self::Color(c) | Self::Vector(c) => c,
        }
    }

    pub fn as_vec3(self) -> Vec3 {
        let [x, y, z] = self.as_rgb();
        Vec3::new(x, y, z)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MathOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Power,
    Min,
    Max,
    Abs,
    Smoothstep,
    GreaterThan,
    LessThan,
    Invert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VectorMathOp {
    Add,
    Subtract,
    Multiply,
    Dot,
    Cross,
    Normalize,
    Length,
    Scale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RampInterpolation {
    #[default]
    Linear,
    Constant,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorRampStop {
    pub position: f32,
    pub color: [f32; 3],
    #[serde(default = "default_one")]
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MixMode {
    #[default]
    Color,
    Scalar,
}

fn default_one() -> f32 {
    1.0
}
fn default_half() -> f32 {
    0.5
}
fn default_scale3() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}
fn default_noise_scale() -> f32 {
    6.0
}
fn default_noise_octaves() -> u8 {
    4
}
fn default_noise_roughness() -> f32 {
    0.55
}
fn default_ior() -> f32 {
    1.45
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShaderNodeKind {
    Geometry,
    Value {
        #[serde(default)]
        value: f32,
    },
    ColorValue {
        #[serde(default = "default_scale3")]
        color: [f32; 3],
    },
    VectorValue {
        #[serde(default)]
        vector: [f32; 3],
    },
    SlotInput {
        slot: TextureSlot,
    },
    Mapping {
        #[serde(default = "default_scale3")]
        scale: [f32; 3],
        #[serde(default)]
        offset: [f32; 3],
        #[serde(default)]
        rotation_deg: [f32; 3],
    },
    ImageTexture {
        image: ProceduralTexture,
        #[serde(default)]
        channel: TextureChannel,
        #[serde(default)]
        srgb: bool,
    },
    Noise {
        #[serde(default = "default_noise_scale")]
        scale: f32,
        #[serde(default = "default_noise_octaves")]
        octaves: u8,
        #[serde(default = "default_noise_roughness")]
        roughness: f32,
        #[serde(default)]
        seed: u32,
    },
    Voronoi {
        #[serde(default = "default_noise_scale")]
        scale: f32,
        #[serde(default = "default_one")]
        randomness: f32,
        #[serde(default)]
        seed: u32,
    },
    Math {
        op: MathOp,
        #[serde(default)]
        a: f32,
        #[serde(default)]
        b: f32,
        #[serde(default)]
        clamp: bool,
    },
    VectorMath {
        op: VectorMathOp,
        #[serde(default)]
        a: [f32; 3],
        #[serde(default)]
        b: [f32; 3],
        #[serde(default = "default_one")]
        scale: f32,
    },
    Fresnel {
        #[serde(default = "default_ior")]
        ior: f32,
    },
    ColorRamp {
        #[serde(default)]
        interpolation: RampInterpolation,
        stops: Vec<ColorRampStop>,
    },
    Mix {
        #[serde(default)]
        mode: MixMode,
        #[serde(default = "default_half")]
        factor: f32,
        #[serde(default)]
        a_scalar: f32,
        #[serde(default = "default_one")]
        b_scalar: f32,
        #[serde(default)]
        a_color: [f32; 3],
        #[serde(default = "default_scale3")]
        b_color: [f32; 3],
    },
    SurfaceOutput,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShaderNode {
    pub id: String,
    #[serde(flatten)]
    pub kind: ShaderNodeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShaderLink {
    pub from_node: String,
    pub from_socket: String,
    pub to_node: String,
    pub to_socket: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaterialGraph {
    pub nodes: Vec<ShaderNode>,
    #[serde(default)]
    pub links: Vec<ShaderLink>,
}

impl ShaderNodeKind {
    pub fn output_socket_type(&self, socket: &str) -> Option<SocketType> {
        match (self, socket) {
            (Self::Geometry, "uv" | "position" | "normal" | "view") => Some(SocketType::Vector),
            (Self::Geometry, "curvature") => Some(SocketType::Scalar),
            (Self::Value { .. }, "value") => Some(SocketType::Scalar),
            (Self::ColorValue { .. }, "color") => Some(SocketType::Color),
            (Self::VectorValue { .. }, "vector") => Some(SocketType::Vector),
            (Self::SlotInput { .. }, "color") => Some(SocketType::Color),
            (Self::SlotInput { .. }, "alpha" | "value") => Some(SocketType::Scalar),
            (Self::Mapping { .. }, "vector") => Some(SocketType::Vector),
            (Self::ImageTexture { .. }, "color") => Some(SocketType::Color),
            (Self::ImageTexture { .. }, "alpha" | "value") => Some(SocketType::Scalar),
            (Self::Noise { .. }, "fac" | "value") => Some(SocketType::Scalar),
            (Self::Voronoi { .. }, "distance" | "fac" | "value") => Some(SocketType::Scalar),
            (Self::Math { .. }, "value") => Some(SocketType::Scalar),
            (Self::VectorMath { .. }, "vector") => Some(SocketType::Vector),
            (Self::VectorMath { .. }, "value") => Some(SocketType::Scalar),
            (Self::Fresnel { .. }, "fac" | "value") => Some(SocketType::Scalar),
            (Self::ColorRamp { .. }, "color") => Some(SocketType::Color),
            (Self::ColorRamp { .. }, "alpha") => Some(SocketType::Scalar),
            (
                Self::Mix {
                    mode: MixMode::Color,
                    ..
                },
                "result" | "color",
            ) => Some(SocketType::Color),
            (
                Self::Mix {
                    mode: MixMode::Scalar,
                    ..
                },
                "result" | "value",
            ) => Some(SocketType::Scalar),
            _ => None,
        }
    }

    pub fn input_socket_type(&self, socket: &str) -> Option<SocketType> {
        match (self, socket) {
            (Self::SlotInput { .. }, "uv") => Some(SocketType::Vector),
            (Self::Mapping { .. }, "vector") => Some(SocketType::Vector),
            (Self::ImageTexture { .. }, "uv") => Some(SocketType::Vector),
            (Self::Noise { .. }, "vector") => Some(SocketType::Vector),
            (Self::Voronoi { .. }, "vector") => Some(SocketType::Vector),
            (Self::Math { .. }, "a" | "b") => Some(SocketType::Scalar),
            (Self::VectorMath { .. }, "a" | "b") => Some(SocketType::Vector),
            (Self::VectorMath { .. }, "scale") => Some(SocketType::Scalar),
            (Self::Fresnel { .. }, "ior") => Some(SocketType::Scalar),
            (Self::Fresnel { .. }, "normal") => Some(SocketType::Vector),
            (Self::ColorRamp { .. }, "fac") => Some(SocketType::Scalar),
            (
                Self::Mix {
                    mode: MixMode::Color,
                    ..
                },
                "fac" | "factor",
            ) => Some(SocketType::Scalar),
            (
                Self::Mix {
                    mode: MixMode::Color,
                    ..
                },
                "a" | "b",
            ) => Some(SocketType::Color),
            (
                Self::Mix {
                    mode: MixMode::Scalar,
                    ..
                },
                "fac" | "factor" | "a" | "b",
            ) => Some(SocketType::Scalar),
            (Self::SurfaceOutput, "base_color" | "emissive") => Some(SocketType::Color),
            (Self::SurfaceOutput, "alpha" | "roughness" | "metallic" | "ao") => {
                Some(SocketType::Scalar)
            }
            (Self::SurfaceOutput, "normal") => Some(SocketType::Vector),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct GraphEvalInput {
    pub uv: [f32; 2],
    pub object_position: Vec3,
    pub normal: Vec3,
    pub view: Vec3,
    pub curvature: f32,
}

#[derive(Debug, Default)]
pub struct GraphScratch {
    values: Vec<NodeValue>,
}

impl GraphScratch {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone)]
struct CompiledNode {
    kind: ShaderNodeKind,
    /// Map from input socket name -> register index holding the upstream value.
    inputs: Vec<(String, usize)>,
    /// Output sockets produced by this node -> register index.
    outputs: Vec<(String, usize)>,
}

#[derive(Debug, Clone)]
pub struct CompiledGraph {
    nodes: Vec<CompiledNode>,
    register_count: usize,
    output_base_color: Option<usize>,
    output_alpha: Option<usize>,
    output_roughness: Option<usize>,
    output_metallic: Option<usize>,
    output_emissive: Option<usize>,
    output_ao: Option<usize>,
    output_normal: Option<usize>,
    pub uses_view: bool,
    pub uses_position: bool,
    pub uses_normal: bool,
    pub uses_curvature: bool,
    pub emissive_connected: bool,
}

impl CompiledGraph {
    pub fn is_uv_only(&self) -> bool {
        !self.uses_view && !self.uses_position && !self.uses_normal && !self.uses_curvature
    }
}

impl MaterialGraph {
    pub fn validate_and_compile(&self) -> Result<CompiledGraph, String> {
        if self.nodes.len() > MAX_GRAPH_NODES {
            return Err(format!(
                "Material graph exceeds maximum of {MAX_GRAPH_NODES} nodes (got {})",
                self.nodes.len()
            ));
        }
        if self.links.len() > MAX_GRAPH_LINKS {
            return Err(format!(
                "Material graph exceeds maximum of {MAX_GRAPH_LINKS} links (got {})",
                self.links.len()
            ));
        }

        let mut id_to_idx: HashMap<&str, usize> = HashMap::with_capacity(self.nodes.len());
        let mut output_node_idx: Option<usize> = None;

        for (i, node) in self.nodes.iter().enumerate() {
            if node.id.trim().is_empty() {
                return Err(format!("Node at index {i} has an empty id"));
            }
            if id_to_idx.insert(node.id.as_str(), i).is_some() {
                return Err(format!("Duplicate node id '{}'", node.id));
            }
            validate_node_params(node)?;
            if matches!(node.kind, ShaderNodeKind::SurfaceOutput) {
                if output_node_idx.is_some() {
                    return Err(format!(
                        "Duplicate SurfaceOutput node '{}': graph must have exactly one SurfaceOutput",
                        node.id
                    ));
                }
                output_node_idx = Some(i);
            }
        }

        let output_idx = output_node_idx
            .ok_or_else(|| "Material graph is missing a SurfaceOutput node".to_string())?;

        // Validate all links and check types + duplicate input bindings.
        let mut incoming: Vec<Vec<(String, usize, String)>> = vec![Vec::new(); self.nodes.len()];
        let mut seen_inputs: HashSet<(usize, &str)> = HashSet::new();

        for link in &self.links {
            let Some(&from_idx) = id_to_idx.get(link.from_node.as_str()) else {
                return Err(format!(
                    "Link references unknown source node '{}' (socket '{}')",
                    link.from_node, link.from_socket
                ));
            };
            let Some(&to_idx) = id_to_idx.get(link.to_node.as_str()) else {
                return Err(format!(
                    "Link references unknown target node '{}' (socket '{}')",
                    link.to_node, link.to_socket
                ));
            };
            let from_node = &self.nodes[from_idx];
            let to_node = &self.nodes[to_idx];
            let Some(from_ty) = from_node.kind.output_socket_type(&link.from_socket) else {
                return Err(format!(
                    "Node '{}' has no output socket '{}'",
                    from_node.id, link.from_socket
                ));
            };
            let Some(to_ty) = to_node.kind.input_socket_type(&link.to_socket) else {
                return Err(format!(
                    "Node '{}' has no input socket '{}'",
                    to_node.id, link.to_socket
                ));
            };
            if from_ty != to_ty {
                return Err(format!(
                    "Type mismatch linking '{}.{}' ({:?}) to '{}.{}' ({:?})",
                    from_node.id, link.from_socket, from_ty, to_node.id, link.to_socket, to_ty
                ));
            }
            if !seen_inputs.insert((to_idx, link.to_socket.as_str())) {
                return Err(format!(
                    "Input socket '{}.{}' has multiple incoming links",
                    to_node.id, link.to_socket
                ));
            }
            incoming[to_idx].push((link.to_socket.clone(), from_idx, link.from_socket.clone()));
        }

        // Cycle check across the entire graph using Kahn's algorithm.
        let mut indegree = vec![0usize; self.nodes.len()];
        let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        for (to_idx, edges) in incoming.iter().enumerate() {
            for &(_, from_idx, _) in edges {
                outgoing[from_idx].push(to_idx);
                indegree[to_idx] += 1;
            }
        }
        let mut queue: VecDeque<usize> = indegree
            .iter()
            .enumerate()
            .filter_map(|(i, &d)| (d == 0).then_some(i))
            .collect();
        let mut topo_all = Vec::with_capacity(self.nodes.len());
        while let Some(u) = queue.pop_front() {
            topo_all.push(u);
            for &v in &outgoing[u] {
                indegree[v] -= 1;
                if indegree[v] == 0 {
                    queue.push_back(v);
                }
            }
        }
        if topo_all.len() != self.nodes.len() {
            let cyclic = self
                .nodes
                .iter()
                .enumerate()
                .find(|(i, _)| indegree[*i] > 0)
                .map(|(_, n)| n.id.as_str())
                .unwrap_or("unknown");
            return Err(format!(
                "Material graph contains a cycle involving node '{cyclic}'"
            ));
        }

        // Find nodes reachable backwards from SurfaceOutput.
        let mut reachable = vec![false; self.nodes.len()];
        let mut stack = vec![output_idx];
        reachable[output_idx] = true;
        while let Some(curr) = stack.pop() {
            for &(_, from_idx, _) in &incoming[curr] {
                if !reachable[from_idx] {
                    reachable[from_idx] = true;
                    stack.push(from_idx);
                }
            }
        }

        // Determine which output sockets of each reachable node are actually used.
        let mut used_outputs: HashMap<(usize, String), usize> = HashMap::new();
        let mut next_reg = 0usize;
        let mut alloc_reg = |node_idx: usize, socket: &str| -> usize {
            *used_outputs
                .entry((node_idx, socket.to_string()))
                .or_insert_with(|| {
                    let r = next_reg;
                    next_reg += 1;
                    r
                })
        };

        let mut uses_view = false;
        let mut uses_position = false;
        let mut uses_normal = false;
        let mut uses_curvature = false;

        for &idx in &topo_all {
            if !reachable[idx] {
                continue;
            }
            if matches!(self.nodes[idx].kind, ShaderNodeKind::Fresnel { .. }) {
                uses_view = true;
                uses_normal = true;
            }
            for (_, from_idx, from_socket) in &incoming[idx] {
                alloc_reg(*from_idx, from_socket);
                if matches!(self.nodes[*from_idx].kind, ShaderNodeKind::Geometry) {
                    match from_socket.as_str() {
                        "view" => uses_view = true,
                        "position" => uses_position = true,
                        "normal" => uses_normal = true,
                        "curvature" => uses_curvature = true,
                        _ => {}
                    }
                }
            }
        }

        let mut compiled_nodes = Vec::new();
        for &idx in &topo_all {
            if !reachable[idx] || idx == output_idx {
                continue;
            }
            let node = &self.nodes[idx];
            let inputs: Vec<(String, usize)> = incoming[idx]
                .iter()
                .map(|(to_sock, from_idx, from_sock)| {
                    (
                        to_sock.clone(),
                        used_outputs[&(*from_idx, from_sock.clone())],
                    )
                })
                .collect();
            let mut outputs: Vec<(String, usize)> = used_outputs
                .iter()
                .filter(|((n, _), _)| *n == idx)
                .map(|((_, s), &r)| (s.clone(), r))
                .collect();
            outputs.sort_by(|a, b| a.0.cmp(&b.0));
            compiled_nodes.push(CompiledNode {
                kind: node.kind.clone(),
                inputs,
                outputs,
            });
        }

        let out_reg = |socket: &str| -> Option<usize> {
            incoming[output_idx]
                .iter()
                .find(|(to_s, _, _)| to_s == socket)
                .map(|(_, from_idx, from_sock)| used_outputs[&(*from_idx, from_sock.clone())])
        };

        let output_emissive = out_reg("emissive");
        Ok(CompiledGraph {
            nodes: compiled_nodes,
            register_count: next_reg,
            output_base_color: out_reg("base_color"),
            output_alpha: out_reg("alpha"),
            output_roughness: out_reg("roughness"),
            output_metallic: out_reg("metallic"),
            output_emissive,
            output_ao: out_reg("ao"),
            output_normal: out_reg("normal"),
            uses_view,
            uses_position,
            uses_normal,
            uses_curvature,
            emissive_connected: output_emissive.is_some(),
        })
    }
}

fn validate_node_params(node: &ShaderNode) -> Result<(), String> {
    match &node.kind {
        ShaderNodeKind::Value { value } => {
            if !value.is_finite() {
                return Err(format!("Node '{}' value must be finite", node.id));
            }
        }
        ShaderNodeKind::ColorValue { color } => {
            if !color.iter().all(|v| v.is_finite()) {
                return Err(format!("Node '{}' color must be finite", node.id));
            }
        }
        ShaderNodeKind::VectorValue { vector } => {
            if !vector.iter().all(|v| v.is_finite()) {
                return Err(format!("Node '{}' vector must be finite", node.id));
            }
        }
        ShaderNodeKind::Mapping {
            scale,
            offset,
            rotation_deg,
        } => {
            if !scale
                .iter()
                .chain(offset)
                .chain(rotation_deg)
                .all(|v| v.is_finite())
            {
                return Err(format!(
                    "Node '{}' mapping parameters must be finite",
                    node.id
                ));
            }
        }
        ShaderNodeKind::Noise {
            scale, roughness, ..
        } => {
            if !scale.is_finite() || !roughness.is_finite() {
                return Err(format!(
                    "Node '{}' noise parameters must be finite",
                    node.id
                ));
            }
        }
        ShaderNodeKind::Voronoi {
            scale, randomness, ..
        } => {
            if !scale.is_finite() || !randomness.is_finite() {
                return Err(format!(
                    "Node '{}' voronoi parameters must be finite",
                    node.id
                ));
            }
        }
        ShaderNodeKind::Math { a, b, .. } => {
            if !a.is_finite() || !b.is_finite() {
                return Err(format!("Node '{}' math operands must be finite", node.id));
            }
        }
        ShaderNodeKind::VectorMath { a, b, scale, .. } => {
            if !a.iter().chain(b).all(|v| v.is_finite()) || !scale.is_finite() {
                return Err(format!(
                    "Node '{}' vector_math operands must be finite",
                    node.id
                ));
            }
        }
        ShaderNodeKind::Fresnel { ior } => {
            if !ior.is_finite() || *ior <= 0.0 {
                return Err(format!(
                    "Node '{}' Fresnel ior must be finite and > 0",
                    node.id
                ));
            }
        }
        ShaderNodeKind::ColorRamp { stops, .. } => {
            if stops.is_empty() {
                return Err(format!(
                    "Node '{}' ColorRamp must have at least one stop",
                    node.id
                ));
            }
            for (si, stop) in stops.iter().enumerate() {
                if !stop.position.is_finite()
                    || !(0.0..=1.0).contains(&stop.position)
                    || !stop.color.iter().all(|v| v.is_finite())
                    || !stop.alpha.is_finite()
                {
                    return Err(format!(
                        "Node '{}' ColorRamp stop {si} has invalid position or color",
                        node.id
                    ));
                }
            }
        }
        ShaderNodeKind::Mix {
            factor,
            a_scalar,
            b_scalar,
            a_color,
            b_color,
            ..
        } => {
            if !factor.is_finite()
                || !a_scalar.is_finite()
                || !b_scalar.is_finite()
                || !a_color.iter().chain(b_color).all(|v| v.is_finite())
            {
                return Err(format!("Node '{}' mix parameters must be finite", node.id));
            }
        }
        ShaderNodeKind::Geometry
        | ShaderNodeKind::SlotInput { .. }
        | ShaderNodeKind::ImageTexture { .. }
        | ShaderNodeKind::SurfaceOutput => {}
    }
    Ok(())
}

impl CompiledGraph {
    pub fn evaluate(
        &self,
        material: &Material,
        base_surface: SampledSurface,
        input: &GraphEvalInput,
        scratch: &mut GraphScratch,
    ) -> SampledSurface {
        if scratch.values.len() < self.register_count {
            scratch
                .values
                .resize(self.register_count, NodeValue::Scalar(0.0));
        }

        let get_in =
            |inputs: &[(String, usize)], name: &str, vals: &[NodeValue]| -> Option<NodeValue> {
                inputs
                    .iter()
                    .find(|(s, _)| s == name)
                    .map(|(_, reg)| vals[*reg])
            };

        for node in &self.nodes {
            match &node.kind {
                ShaderNodeKind::Geometry => {
                    for (sock, reg) in &node.outputs {
                        scratch.values[*reg] = match sock.as_str() {
                            "uv" => NodeValue::Vector([input.uv[0], input.uv[1], 0.0]),
                            "position" => NodeValue::Vector(input.object_position.to_array()),
                            "normal" => NodeValue::Vector(input.normal.to_array()),
                            "view" => NodeValue::Vector(input.view.to_array()),
                            "curvature" => NodeValue::Scalar(input.curvature),
                            _ => NodeValue::Scalar(0.0),
                        };
                    }
                }
                ShaderNodeKind::Value { value } => {
                    for (_, reg) in &node.outputs {
                        scratch.values[*reg] = NodeValue::Scalar(*value);
                    }
                }
                ShaderNodeKind::ColorValue { color } => {
                    for (_, reg) in &node.outputs {
                        scratch.values[*reg] = NodeValue::Color(*color);
                    }
                }
                ShaderNodeKind::VectorValue { vector } => {
                    for (_, reg) in &node.outputs {
                        scratch.values[*reg] = NodeValue::Vector(*vector);
                    }
                }
                ShaderNodeKind::SlotInput { slot } => {
                    let uv = get_in(&node.inputs, "uv", &scratch.values)
                        .map(|v| {
                            let a = v.as_rgb();
                            (a[0], a[1])
                        })
                        .unwrap_or((input.uv[0], input.uv[1]));
                    let (rgb, alpha, scalar) = match slot {
                        TextureSlot::Color => {
                            let c = material.sample_rgba(uv.0, uv.1);
                            ([c[0], c[1], c[2]], c[3], TextureChannel::Luma.extract(c))
                        }
                        TextureSlot::Roughness => {
                            let v = material.sample_roughness(uv.0, uv.1);
                            ([v, v, v], 1.0, v)
                        }
                        TextureSlot::Metallic => {
                            let v = material.sample_metallic(uv.0, uv.1);
                            ([v, v, v], 1.0, v)
                        }
                        TextureSlot::Emissive => {
                            let e = material.sample_emissive(uv.0, uv.1);
                            (e, 1.0, 0.2126 * e[0] + 0.7152 * e[1] + 0.0722 * e[2])
                        }
                        TextureSlot::Ao => {
                            let v = material.sample_ao(uv.0, uv.1);
                            ([v, v, v], 1.0, v)
                        }
                        TextureSlot::Normal | TextureSlot::Bump => {
                            let n = material
                                .sample_normal_tangent(uv.0, uv.1)
                                .unwrap_or(Vec3::Z);
                            (n.to_array(), 1.0, n.z)
                        }
                    };
                    for (sock, reg) in &node.outputs {
                        scratch.values[*reg] = match sock.as_str() {
                            "color" => NodeValue::Color(rgb),
                            "alpha" => NodeValue::Scalar(alpha),
                            _ => NodeValue::Scalar(scalar),
                        };
                    }
                }
                ShaderNodeKind::Mapping {
                    scale,
                    offset,
                    rotation_deg,
                } => {
                    let v = get_in(&node.inputs, "vector", &scratch.values)
                        .map(NodeValue::as_vec3)
                        .unwrap_or(Vec3::new(input.uv[0], input.uv[1], 0.0));
                    let mut p = Vec3::new(v.x * scale[0], v.y * scale[1], v.z * scale[2]);
                    if rotation_deg[2].abs() > 1e-6 {
                        let (s, c) = rotation_deg[2].to_radians().sin_cos();
                        p = Vec3::new(p.x * c - p.y * s, p.x * s + p.y * c, p.z);
                    }
                    if rotation_deg[0].abs() > 1e-6 {
                        let (s, c) = rotation_deg[0].to_radians().sin_cos();
                        p = Vec3::new(p.x, p.y * c - p.z * s, p.y * s + p.z * c);
                    }
                    if rotation_deg[1].abs() > 1e-6 {
                        let (s, c) = rotation_deg[1].to_radians().sin_cos();
                        p = Vec3::new(p.x * c + p.z * s, p.y, -p.x * s + p.z * c);
                    }
                    p += Vec3::from_array(*offset);
                    for (_, reg) in &node.outputs {
                        scratch.values[*reg] = NodeValue::Vector(p.to_array());
                    }
                }
                ShaderNodeKind::ImageTexture {
                    image,
                    channel,
                    srgb,
                } => {
                    let uv = get_in(&node.inputs, "uv", &scratch.values)
                        .map(|v| {
                            let a = v.as_rgb();
                            (a[0], a[1])
                        })
                        .unwrap_or((input.uv[0], input.uv[1]));
                    let mut rgba = sample_procedural_rgba(image, [1.0, 1.0, 1.0], 1.0, uv.0, uv.1);
                    if *srgb {
                        rgba[0] = srgb_to_linear(rgba[0]);
                        rgba[1] = srgb_to_linear(rgba[1]);
                        rgba[2] = srgb_to_linear(rgba[2]);
                    }
                    for (sock, reg) in &node.outputs {
                        scratch.values[*reg] = match sock.as_str() {
                            "color" => NodeValue::Color([rgba[0], rgba[1], rgba[2]]),
                            "alpha" => NodeValue::Scalar(rgba[3]),
                            _ => NodeValue::Scalar(channel.extract(rgba)),
                        };
                    }
                }
                ShaderNodeKind::Noise {
                    scale,
                    octaves,
                    roughness,
                    seed,
                } => {
                    let v = get_in(&node.inputs, "vector", &scratch.values)
                        .map(NodeValue::as_rgb)
                        .unwrap_or([input.uv[0], input.uv[1], 0.0]);
                    let val = if v[2].abs() > 1e-6 {
                        fbm_noise_3d(v[0], v[1], v[2], *scale, *octaves, *roughness, *seed)
                    } else {
                        fbm_noise_2d(v[0], v[1], *scale, *octaves, *roughness, *seed)
                    };
                    for (_, reg) in &node.outputs {
                        scratch.values[*reg] = NodeValue::Scalar(val);
                    }
                }
                ShaderNodeKind::Voronoi {
                    scale,
                    randomness,
                    seed,
                } => {
                    let v = get_in(&node.inputs, "vector", &scratch.values)
                        .map(NodeValue::as_rgb)
                        .unwrap_or([input.uv[0], input.uv[1], 0.0]);
                    let val = voronoi_f1_2d(
                        v[0] + v[2] * 0.37,
                        v[1] - v[2] * 0.61,
                        *scale,
                        *randomness,
                        *seed,
                    );
                    for (_, reg) in &node.outputs {
                        scratch.values[*reg] = NodeValue::Scalar(val);
                    }
                }
                ShaderNodeKind::Math { op, a, b, clamp } => {
                    let va = get_in(&node.inputs, "a", &scratch.values)
                        .map(NodeValue::as_scalar)
                        .unwrap_or(*a);
                    let vb = get_in(&node.inputs, "b", &scratch.values)
                        .map(NodeValue::as_scalar)
                        .unwrap_or(*b);
                    let mut out = match op {
                        MathOp::Add => va + vb,
                        MathOp::Subtract => va - vb,
                        MathOp::Multiply => va * vb,
                        MathOp::Divide => {
                            if vb.abs() > 1e-8 {
                                va / vb
                            } else {
                                0.0
                            }
                        }
                        MathOp::Power => va.max(0.0).powf(vb),
                        MathOp::Min => va.min(vb),
                        MathOp::Max => va.max(vb),
                        MathOp::Abs => va.abs(),
                        MathOp::Smoothstep => {
                            let t = if (vb - va).abs() > 1e-8 {
                                ((va - 0.0) / (vb - va)).clamp(0.0, 1.0)
                            } else {
                                va.clamp(0.0, 1.0)
                            };
                            t * t * (3.0 - 2.0 * t)
                        }
                        MathOp::GreaterThan => {
                            if va > vb {
                                1.0
                            } else {
                                0.0
                            }
                        }
                        MathOp::LessThan => {
                            if va < vb {
                                1.0
                            } else {
                                0.0
                            }
                        }
                        MathOp::Invert => 1.0 - va,
                    };
                    if !out.is_finite() {
                        out = 0.0;
                    }
                    if *clamp {
                        out = out.clamp(0.0, 1.0);
                    }
                    for (_, reg) in &node.outputs {
                        scratch.values[*reg] = NodeValue::Scalar(out);
                    }
                }
                ShaderNodeKind::VectorMath { op, a, b, scale } => {
                    let va = get_in(&node.inputs, "a", &scratch.values)
                        .map(NodeValue::as_vec3)
                        .unwrap_or_else(|| Vec3::from_array(*a));
                    let vb = get_in(&node.inputs, "b", &scratch.values)
                        .map(NodeValue::as_vec3)
                        .unwrap_or_else(|| Vec3::from_array(*b));
                    let vs = get_in(&node.inputs, "scale", &scratch.values)
                        .map(NodeValue::as_scalar)
                        .unwrap_or(*scale);
                    let (vec_out, val_out) = match op {
                        VectorMathOp::Add => (va + vb, 0.0),
                        VectorMathOp::Subtract => (va - vb, 0.0),
                        VectorMathOp::Multiply => (va.comp_mul(vb), 0.0),
                        VectorMathOp::Dot => (Vec3::ZERO, va.dot(vb)),
                        VectorMathOp::Cross => (va.cross(vb), 0.0),
                        VectorMathOp::Normalize => (va.normalized_or(Vec3::Z), va.length()),
                        VectorMathOp::Length => (va, va.length()),
                        VectorMathOp::Scale => (va * vs, vs),
                    };
                    for (sock, reg) in &node.outputs {
                        scratch.values[*reg] = match sock.as_str() {
                            "value" => NodeValue::Scalar(val_out),
                            _ => NodeValue::Vector(vec_out.to_array()),
                        };
                    }
                }
                ShaderNodeKind::Fresnel { ior } => {
                    let eff_ior = get_in(&node.inputs, "ior", &scratch.values)
                        .map(NodeValue::as_scalar)
                        .unwrap_or(*ior)
                        .max(1.0001);
                    let n = get_in(&node.inputs, "normal", &scratch.values)
                        .map(NodeValue::as_vec3)
                        .unwrap_or(input.normal)
                        .normalized_or(Vec3::Z);
                    let v = input.view.normalized_or(Vec3::Z);
                    let ndotv = n.dot(v).abs().clamp(0.0, 1.0);
                    let r0 = ((1.0 - eff_ior) / (1.0 + eff_ior)).powi(2);
                    let f = (r0 + (1.0 - r0) * (1.0 - ndotv).powi(5)).clamp(0.0, 1.0);
                    for (_, reg) in &node.outputs {
                        scratch.values[*reg] = NodeValue::Scalar(f);
                    }
                }
                ShaderNodeKind::ColorRamp {
                    interpolation,
                    stops,
                } => {
                    let fac = get_in(&node.inputs, "fac", &scratch.values)
                        .map(NodeValue::as_scalar)
                        .unwrap_or(0.5)
                        .clamp(0.0, 1.0);
                    let (rgb, alpha) = eval_color_ramp(stops, *interpolation, fac);
                    for (sock, reg) in &node.outputs {
                        scratch.values[*reg] = match sock.as_str() {
                            "alpha" => NodeValue::Scalar(alpha),
                            _ => NodeValue::Color(rgb),
                        };
                    }
                }
                ShaderNodeKind::Mix {
                    mode,
                    factor,
                    a_scalar,
                    b_scalar,
                    a_color,
                    b_color,
                } => {
                    let t = get_in(&node.inputs, "fac", &scratch.values)
                        .or_else(|| get_in(&node.inputs, "factor", &scratch.values))
                        .map(NodeValue::as_scalar)
                        .unwrap_or(*factor)
                        .clamp(0.0, 1.0);
                    let val = match mode {
                        MixMode::Scalar => {
                            let va = get_in(&node.inputs, "a", &scratch.values)
                                .map(NodeValue::as_scalar)
                                .unwrap_or(*a_scalar);
                            let vb = get_in(&node.inputs, "b", &scratch.values)
                                .map(NodeValue::as_scalar)
                                .unwrap_or(*b_scalar);
                            NodeValue::Scalar(va + (vb - va) * t)
                        }
                        MixMode::Color => {
                            let va = get_in(&node.inputs, "a", &scratch.values)
                                .map(NodeValue::as_rgb)
                                .unwrap_or(*a_color);
                            let vb = get_in(&node.inputs, "b", &scratch.values)
                                .map(NodeValue::as_rgb)
                                .unwrap_or(*b_color);
                            NodeValue::Color([
                                va[0] + (vb[0] - va[0]) * t,
                                va[1] + (vb[1] - va[1]) * t,
                                va[2] + (vb[2] - va[2]) * t,
                            ])
                        }
                    };
                    for (_, reg) in &node.outputs {
                        scratch.values[*reg] = val;
                    }
                }
                ShaderNodeKind::SurfaceOutput => {}
            }
        }

        let mut out = base_surface;
        if let Some(reg) = self.output_base_color {
            let c = scratch.values[reg].as_rgb();
            out.base_color[0] = c[0].clamp(0.0, 1.0);
            out.base_color[1] = c[1].clamp(0.0, 1.0);
            out.base_color[2] = c[2].clamp(0.0, 1.0);
        }
        if let Some(reg) = self.output_alpha {
            out.base_color[3] = scratch.values[reg].as_scalar().clamp(0.0, 1.0);
        }
        if let Some(reg) = self.output_roughness {
            out.roughness = scratch.values[reg].as_scalar().clamp(0.0, 1.0);
        }
        if let Some(reg) = self.output_metallic {
            out.metallic = scratch.values[reg].as_scalar().clamp(0.0, 1.0);
        }
        if let Some(reg) = self.output_emissive {
            let e = scratch.values[reg].as_rgb();
            out.emissive = [e[0].max(0.0), e[1].max(0.0), e[2].max(0.0)];
        }
        if let Some(reg) = self.output_ao {
            out.ao = scratch.values[reg].as_scalar().clamp(0.0, 1.0);
        }
        if let Some(reg) = self.output_normal {
            let n = scratch.values[reg].as_vec3().normalized_or(Vec3::Z);
            out.normal_tangent = Some(n);
        }
        out
    }
}

pub fn eval_color_ramp(
    stops: &[ColorRampStop],
    interpolation: RampInterpolation,
    fac: f32,
) -> ([f32; 3], f32) {
    if stops.is_empty() {
        return ([0.0, 0.0, 0.0], 1.0);
    }
    let mut sorted: Vec<ColorRampStop> = stops.to_vec();
    sorted.sort_by(|a, b| a.position.total_cmp(&b.position));
    if fac <= sorted[0].position {
        return (sorted[0].color, sorted[0].alpha);
    }
    let last = sorted[sorted.len() - 1];
    if fac >= last.position {
        return (last.color, last.alpha);
    }
    for pair in sorted.windows(2) {
        let lo = pair[0];
        let hi = pair[1];
        if fac >= lo.position && fac <= hi.position {
            if interpolation == RampInterpolation::Constant {
                return (lo.color, lo.alpha);
            }
            let span = hi.position - lo.position;
            let t = if span > 1e-8 {
                ((fac - lo.position) / span).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return (
                [
                    lo.color[0] + (hi.color[0] - lo.color[0]) * t,
                    lo.color[1] + (hi.color[1] - lo.color[1]) * t,
                    lo.color[2] + (hi.color[2] - lo.color[2]) * t,
                ],
                lo.alpha + (hi.alpha - lo.alpha) * t,
            );
        }
    }
    (last.color, last.alpha)
}

#[inline]
fn hash3u(ix: i32, iy: i32, iz: i32, seed: u32) -> u32 {
    let mut h = (ix as u32).wrapping_mul(374_761_393)
        ^ (iy as u32).wrapping_mul(668_265_263)
        ^ (iz as u32).wrapping_mul(2_147_483_647)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

#[inline]
fn hash3f(ix: i32, iy: i32, iz: i32, seed: u32) -> f32 {
    (hash3u(ix, iy, iz, seed) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

pub fn value_noise_3d(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let fz = z - iz as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let uz = fz * fz * (3.0 - 2.0 * fz);

    let c000 = hash3f(ix, iy, iz, seed);
    let c100 = hash3f(ix + 1, iy, iz, seed);
    let c010 = hash3f(ix, iy + 1, iz, seed);
    let c110 = hash3f(ix + 1, iy + 1, iz, seed);
    let c001 = hash3f(ix, iy, iz + 1, seed);
    let c101 = hash3f(ix + 1, iy, iz + 1, seed);
    let c011 = hash3f(ix, iy + 1, iz + 1, seed);
    let c111 = hash3f(ix + 1, iy + 1, iz + 1, seed);

    let x00 = c000 + (c100 - c000) * ux;
    let x10 = c010 + (c110 - c010) * ux;
    let x01 = c001 + (c101 - c001) * ux;
    let x11 = c011 + (c111 - c011) * ux;

    let y0 = x00 + (x10 - x00) * uy;
    let y1 = x01 + (x11 - x01) * uy;
    y0 + (y1 - y0) * uz
}

pub fn fbm_noise_3d(
    x: f32,
    y: f32,
    z: f32,
    scale: f32,
    octaves: u8,
    roughness: f32,
    seed: u32,
) -> f32 {
    let oct = octaves.clamp(1, 8);
    let rough = roughness.clamp(0.1, 0.95);
    let mut amp = 1.0f32;
    let mut freq = scale.max(0.01);
    let mut sum = 0.0f32;
    let mut norm = 0.0f32;
    for i in 0..oct {
        sum += amp
            * value_noise_3d(
                x * freq,
                y * freq,
                z * freq,
                seed.wrapping_add(i as u32 * 97),
            );
        norm += amp;
        amp *= rough;
        freq *= 2.03;
    }
    (sum / norm.max(1e-6)).clamp(0.0, 1.0)
}
