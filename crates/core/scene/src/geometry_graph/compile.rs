//! Validation and topological compilation for GeometryGraph definitions.

use super::types::*;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

#[derive(Debug, Clone)]
pub struct CompiledGeometryGraph {
    pub order: Vec<usize>,
    pub output_node: usize,
    pub referenced_objects: BTreeSet<String>,
    pub referenced_graphs: BTreeSet<String>,
    pub uses_world_space: bool,
    pub inputs_by_node: Vec<Vec<(String, usize, String)>>,
}

pub fn node_output_socket_type(
    node: &GeoNode,
    socket: &str,
    params: &[GraphParameter],
) -> Option<GeoSocketType> {
    match &node.kind {
        GeoNodeKind::GroupInput => {
            if socket == "geometry" {
                return Some(GeoSocketType::Geometry);
            }
            params
                .iter()
                .find(|p| p.id == socket)
                .map(|p| match p.default.param_type() {
                    ParamType::Float => GeoSocketType::Float,
                    ParamType::Int => GeoSocketType::Int,
                    ParamType::Vector => GeoSocketType::Vector,
                    ParamType::Bool => GeoSocketType::Bool,
                    ParamType::String => GeoSocketType::Float,
                })
        }
        GeoNodeKind::BaseMesh
        | GeoNodeKind::ObjectInput { .. }
        | GeoNodeKind::Box { .. }
        | GeoNodeKind::Grid { .. }
        | GeoNodeKind::Transform { .. }
        | GeoNodeKind::Repeat { .. }
        | GeoNodeKind::JoinGeometry
        | GeoNodeKind::GroupReference { .. }
        | GeoNodeKind::StoreAttribute { .. }
        | GeoNodeKind::SetPosition { .. }
        | GeoNodeKind::CurveToMesh { .. }
        | GeoNodeKind::InstanceOnPoints { .. }
        | GeoNodeKind::RealizeInstances => {
            (socket == "geometry").then_some(GeoSocketType::Geometry)
        }
        GeoNodeKind::Math { .. } => (socket == "value").then_some(GeoSocketType::Float),
        GeoNodeKind::VectorMath { op, .. } => match (op, socket) {
            (
                VecMathOp::Dot
                | VecMathOp::Length
                | VecMathOp::SeparateX
                | VecMathOp::SeparateY
                | VecMathOp::SeparateZ,
                "value",
            ) => Some(GeoSocketType::Float),
            (_, "vector") => Some(GeoSocketType::Vector),
            _ => None,
        },
        GeoNodeKind::Position | GeoNodeKind::Normal => {
            (socket == "vector" || socket == "value").then_some(GeoSocketType::Field)
        }
        GeoNodeKind::Curvature { .. }
        | GeoNodeKind::Noise { .. }
        | GeoNodeKind::Slope
        | GeoNodeKind::Proximity { .. }
        | GeoNodeKind::NamedAttribute { .. }
        | GeoNodeKind::ConvertDomain { .. }
        | GeoNodeKind::Compare { .. }
        | GeoNodeKind::MapRange { .. }
        | GeoNodeKind::Selection { .. }
        | GeoNodeKind::RandomValue { .. } => {
            (socket == "value" || socket == "field" || socket == "selection")
                .then_some(GeoSocketType::Field)
        }
        GeoNodeKind::CurveInput { .. } | GeoNodeKind::ResampleCurve { .. } => {
            (socket == "curve").then_some(GeoSocketType::Curve)
        }
        GeoNodeKind::Profile { .. } => (socket == "profile").then_some(GeoSocketType::Profile),
        GeoNodeKind::DistributePointsOnFaces { .. } | GeoNodeKind::AlignToNormal { .. } => {
            (socket == "points").then_some(GeoSocketType::Points)
        }
        GeoNodeKind::GroupOutput => None,
    }
}

pub fn node_input_socket_info(node: &GeoNode, socket: &str) -> Option<(GeoSocketType, bool)> {
    // Returns (expected_type, allows_multi_link)
    let single = |ty| Some((ty, false));
    match &node.kind {
        GeoNodeKind::GroupInput
        | GeoNodeKind::BaseMesh
        | GeoNodeKind::ObjectInput { .. }
        | GeoNodeKind::Position
        | GeoNodeKind::Normal
        | GeoNodeKind::Curvature { .. }
        | GeoNodeKind::Slope
        | GeoNodeKind::Proximity { .. }
        | GeoNodeKind::NamedAttribute { .. }
        | GeoNodeKind::Selection { .. }
        | GeoNodeKind::CurveInput { .. } => None,
        GeoNodeKind::Box { .. } => match socket {
            "size" | "center" => single(GeoSocketType::Vector),
            _ => None,
        },
        GeoNodeKind::Grid { .. } => match socket {
            "size_x" | "size_y" => single(GeoSocketType::Float),
            "subdivisions_x" | "subdivisions_y" => single(GeoSocketType::Int),
            _ => None,
        },
        GeoNodeKind::Math { .. } => match socket {
            "a" | "b" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::VectorMath { .. } => match socket {
            "a" | "b" | "x" | "y" | "z" | "scale" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::Transform { .. } => match socket {
            "geometry" => single(GeoSocketType::Geometry),
            "translation" | "rotation_deg" | "scale" => single(GeoSocketType::Vector),
            _ => None,
        },
        GeoNodeKind::Repeat { .. } => match socket {
            "geometry" => single(GeoSocketType::Geometry),
            "count" => single(GeoSocketType::Int),
            "translation_step" | "rotation_step_deg" | "scale_step" => {
                single(GeoSocketType::Vector)
            }
            _ => None,
        },
        GeoNodeKind::JoinGeometry => match socket {
            "geometry" => Some((GeoSocketType::Geometry, true)),
            "a" | "b" | "c" | "d" => single(GeoSocketType::Geometry),
            _ => None,
        },
        GeoNodeKind::GroupReference { .. } => {
            if socket == "geometry" {
                single(GeoSocketType::Geometry)
            } else {
                single(GeoSocketType::Field)
            }
        }
        GeoNodeKind::GroupOutput => match socket {
            "geometry" => single(GeoSocketType::Geometry),
            _ => None,
        },
        GeoNodeKind::Noise { .. } => match socket {
            "position" | "scale" | "seed" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::StoreAttribute { .. } => match socket {
            "geometry" => single(GeoSocketType::Geometry),
            "value" | "field" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::ConvertDomain { .. } => match socket {
            "value" | "field" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::Compare { .. } => match socket {
            "a" | "b" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::MapRange { .. } => match socket {
            "value" | "from_min" | "from_max" | "to_min" | "to_max" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::SetPosition { .. } => match socket {
            "geometry" => single(GeoSocketType::Geometry),
            "selection" | "position" | "offset" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::ResampleCurve { .. } => match socket {
            "curve" => single(GeoSocketType::Curve),
            "resolution" => single(GeoSocketType::Int),
            _ => None,
        },
        GeoNodeKind::Profile { .. } => match socket {
            "width" | "height" => single(GeoSocketType::Float),
            _ => None,
        },
        GeoNodeKind::CurveToMesh { .. } => match socket {
            "curve" => single(GeoSocketType::Curve),
            "profile" => single(GeoSocketType::Profile),
            "resolution" => single(GeoSocketType::Int),
            "radius" | "twist_deg" => single(GeoSocketType::Float),
            "cap_ends" => single(GeoSocketType::Bool),
            _ => None,
        },
        GeoNodeKind::DistributePointsOnFaces { .. } => match socket {
            "geometry" => single(GeoSocketType::Geometry),
            "density" | "selection" => single(GeoSocketType::Field),
            "count" | "seed" => single(GeoSocketType::Int),
            _ => None,
        },
        GeoNodeKind::AlignToNormal { .. } => match socket {
            "points" => single(GeoSocketType::Points),
            "factor" => single(GeoSocketType::Float),
            _ => None,
        },
        GeoNodeKind::RandomValue { .. } => match socket {
            "min" | "max" | "seed" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::InstanceOnPoints { .. } => match socket {
            "points" => single(GeoSocketType::Points),
            "scale" | "scale_min" | "scale_max" | "offset" => single(GeoSocketType::Field),
            _ => None,
        },
        GeoNodeKind::RealizeInstances => match socket {
            "geometry" => single(GeoSocketType::Geometry),
            _ => None,
        },
    }
}

fn sockets_compatible(from: GeoSocketType, to: GeoSocketType) -> bool {
    if from == to {
        return true;
    }
    match to {
        GeoSocketType::Field => matches!(
            from,
            GeoSocketType::Float
                | GeoSocketType::Int
                | GeoSocketType::Vector
                | GeoSocketType::Bool
                | GeoSocketType::Field
        ),
        GeoSocketType::Float => matches!(
            from,
            GeoSocketType::Int | GeoSocketType::Bool | GeoSocketType::Field
        ),
        GeoSocketType::Int => matches!(from, GeoSocketType::Float | GeoSocketType::Bool),
        GeoSocketType::Vector => matches!(from, GeoSocketType::Float | GeoSocketType::Field),
        GeoSocketType::Bool => matches!(
            from,
            GeoSocketType::Int | GeoSocketType::Float | GeoSocketType::Field
        ),
        _ => false,
    }
}

impl GeometryGraph {
    pub fn validate_and_compile(&self, graph_name: &str) -> Result<CompiledGeometryGraph, String> {
        if self.version != GEOMETRY_GRAPH_VERSION {
            return Err(format!(
                "Graph '{graph_name}': unsupported version {} (expected {GEOMETRY_GRAPH_VERSION})",
                self.version
            ));
        }
        if self.nodes.is_empty() || self.nodes.len() > MAX_GRAPH_NODES {
            return Err(format!(
                "Graph '{graph_name}': node count {} must be in 1..={MAX_GRAPH_NODES}",
                self.nodes.len()
            ));
        }

        let mut param_ids = HashSet::new();
        for p in &self.parameters {
            if p.id.trim().is_empty() || p.id == "geometry" {
                return Err(format!(
                    "Graph '{graph_name}': invalid parameter id '{}'",
                    p.id
                ));
            }
            if !param_ids.insert(p.id.as_str()) {
                return Err(format!(
                    "Graph '{graph_name}': duplicate parameter id '{}'",
                    p.id
                ));
            }
            if !p.default.is_finite() {
                return Err(format!(
                    "Graph '{graph_name}' parameter '{}': default must be finite",
                    p.id
                ));
            }
            if let (Some(lo), Some(hi)) = (p.min, p.max) {
                if !lo.is_finite() || !hi.is_finite() || lo > hi {
                    return Err(format!(
                        "Graph '{graph_name}' parameter '{}': invalid bounds [{lo}, {hi}]",
                        p.id
                    ));
                }
            }
        }

        let mut node_index: HashMap<&str, usize> = HashMap::with_capacity(self.nodes.len());
        let mut output_nodes = Vec::new();
        let mut referenced_objects = BTreeSet::new();
        let mut referenced_graphs = BTreeSet::new();
        let mut uses_world_space = false;

        for (i, n) in self.nodes.iter().enumerate() {
            if n.id.trim().is_empty() {
                return Err(format!(
                    "Graph '{graph_name}': node at index {i} has empty id"
                ));
            }
            if n.version != GEOMETRY_GRAPH_VERSION {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': unsupported version {}",
                    n.id, n.version
                ));
            }
            if node_index.insert(n.id.as_str(), i).is_some() {
                return Err(format!(
                    "Graph '{graph_name}': duplicate node id '{}'",
                    n.id
                ));
            }
            validate_node_literals(graph_name, n)?;
            match &n.kind {
                GeoNodeKind::GroupOutput => output_nodes.push(i),
                GeoNodeKind::ObjectInput { object } => {
                    referenced_objects.insert(object.clone());
                    uses_world_space = true;
                }
                GeoNodeKind::CurveInput { object } => {
                    referenced_objects.insert(object.clone());
                    uses_world_space = true;
                }
                GeoNodeKind::Proximity { target } => {
                    referenced_objects.insert(target.clone());
                    uses_world_space = true;
                }
                GeoNodeKind::InstanceOnPoints { source, .. } => {
                    referenced_objects.insert(source.clone());
                }
                GeoNodeKind::Slope => {
                    uses_world_space = true;
                }
                GeoNodeKind::Noise { world_space, .. } if *world_space => {
                    uses_world_space = true;
                }
                GeoNodeKind::DistributePointsOnFaces { .. } => {
                    uses_world_space = true;
                }
                GeoNodeKind::GroupReference { graph, .. } => {
                    referenced_graphs.insert(graph.clone());
                }
                _ => {}
            }
        }

        if output_nodes.len() != 1 {
            return Err(format!(
                "Graph '{graph_name}': must contain exactly one GroupOutput node (found {})",
                output_nodes.len()
            ));
        }
        let output_node = output_nodes[0];

        let mut inputs_by_node: Vec<Vec<(String, usize, String)>> =
            vec![Vec::new(); self.nodes.len()];
        let mut seen_single_inputs: HashSet<(usize, String)> = HashSet::new();
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        let mut indegree = vec![0usize; self.nodes.len()];

        for link in &self.links {
            let Some(&from_idx) = node_index.get(link.from_node.as_str()) else {
                return Err(format!(
                    "Graph '{graph_name}': link references unknown source node '{}'",
                    link.from_node
                ));
            };
            let Some(&to_idx) = node_index.get(link.to_node.as_str()) else {
                return Err(format!(
                    "Graph '{graph_name}': link references unknown target node '{}'",
                    link.to_node
                ));
            };
            if from_idx == to_idx {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': self-loop link is not allowed",
                    link.from_node
                ));
            }
            let Some(from_ty) =
                node_output_socket_type(&self.nodes[from_idx], &link.from_socket, &self.parameters)
            else {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': unknown output socket '{}'",
                    link.from_node, link.from_socket
                ));
            };
            let Some((to_ty, multi)) = node_input_socket_info(&self.nodes[to_idx], &link.to_socket)
            else {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': unknown input socket '{}'",
                    link.to_node, link.to_socket
                ));
            };
            if !sockets_compatible(from_ty, to_ty) {
                return Err(format!(
                    "Graph '{graph_name}' link '{}.{}' ({from_ty:?}) -> '{}.{}' ({to_ty:?}): incompatible socket types",
                    link.from_node, link.from_socket, link.to_node, link.to_socket
                ));
            }
            if !multi && !seen_single_inputs.insert((to_idx, link.to_socket.clone())) {
                return Err(format!(
                    "Graph '{graph_name}' node '{}' socket '{}': duplicate input link",
                    link.to_node, link.to_socket
                ));
            }
            inputs_by_node[to_idx].push((
                link.to_socket.clone(),
                from_idx,
                link.from_socket.clone(),
            ));
            adj[from_idx].push(to_idx);
            indegree[to_idx] += 1;
        }

        // Kahn's topological sort for cycle detection
        let mut queue: VecDeque<usize> = (0..self.nodes.len())
            .filter(|&i| indegree[i] == 0)
            .collect();
        let mut topo = Vec::with_capacity(self.nodes.len());
        while let Some(u) = queue.pop_front() {
            topo.push(u);
            for &v in &adj[u] {
                indegree[v] -= 1;
                if indegree[v] == 0 {
                    queue.push_back(v);
                }
            }
        }
        if topo.len() != self.nodes.len() {
            let cycle_nodes: Vec<&str> = self
                .nodes
                .iter()
                .enumerate()
                .filter(|&(i, _)| indegree[i] > 0)
                .map(|(_, n)| n.id.as_str())
                .collect();
            return Err(format!(
                "Graph '{graph_name}': cycle detected involving nodes [{}]",
                cycle_nodes.join(", ")
            ));
        }

        // Prune to nodes reachable backward from GroupOutput so dead branches don't evaluate
        let mut reachable = vec![false; self.nodes.len()];
        let mut stack = vec![output_node];
        reachable[output_node] = true;
        while let Some(u) = stack.pop() {
            for &(_, src, _) in &inputs_by_node[u] {
                if !reachable[src] {
                    reachable[src] = true;
                    stack.push(src);
                }
            }
        }
        let order: Vec<usize> = topo.into_iter().filter(|&i| reachable[i]).collect();

        Ok(CompiledGeometryGraph {
            order,
            output_node,
            referenced_objects,
            referenced_graphs,
            uses_world_space,
            inputs_by_node,
        })
    }
}

fn validate_node_literals(graph_name: &str, n: &GeoNode) -> Result<(), String> {
    let check_f32 = |val: f32, field: &str| {
        if !val.is_finite() {
            Err(format!(
                "Graph '{graph_name}' node '{}' field '{field}' must be finite",
                n.id
            ))
        } else {
            Ok(())
        }
    };
    let check_v3 = |v: [f32; 3], field: &str| {
        if !v.iter().all(|c| c.is_finite()) {
            Err(format!(
                "Graph '{graph_name}' node '{}' field '{field}' must be finite",
                n.id
            ))
        } else {
            Ok(())
        }
    };
    match &n.kind {
        GeoNodeKind::Box { size, center } => {
            check_v3(*size, "size")?;
            check_v3(*center, "center")?;
        }
        GeoNodeKind::Grid {
            size_x,
            size_y,
            subdivisions_x,
            subdivisions_y,
        } => {
            check_f32(*size_x, "size_x")?;
            check_f32(*size_y, "size_y")?;
            if !(1..=512).contains(subdivisions_x) || !(1..=512).contains(subdivisions_y) {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': grid subdivisions must be in 1..=512",
                    n.id
                ));
            }
        }
        GeoNodeKind::Math { a, b, .. } => {
            check_f32(*a, "a")?;
            check_f32(*b, "b")?;
        }
        GeoNodeKind::VectorMath { a, b, scale, .. } => {
            check_v3(*a, "a")?;
            check_v3(*b, "b")?;
            check_f32(*scale, "scale")?;
        }
        GeoNodeKind::Transform {
            translation,
            rotation_deg,
            scale,
        } => {
            check_v3(*translation, "translation")?;
            check_v3(*rotation_deg, "rotation_deg")?;
            check_v3(*scale, "scale")?;
        }
        GeoNodeKind::Repeat {
            count,
            translation_step,
            rotation_step_deg,
            scale_step,
        } => {
            if *count < 0 || (*count as usize) > MAX_REPEAT_COUNT {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': repeat count {} must be in 0..={MAX_REPEAT_COUNT}",
                    n.id, count
                ));
            }
            check_v3(*translation_step, "translation_step")?;
            check_v3(*rotation_step_deg, "rotation_step_deg")?;
            check_v3(*scale_step, "scale_step")?;
        }
        GeoNodeKind::Noise { scale, octaves, .. } => {
            check_f32(*scale, "scale")?;
            if !(1..=8).contains(octaves) {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': noise octaves must be in 1..=8",
                    n.id
                ));
            }
        }
        GeoNodeKind::NamedAttribute { name, fallback, .. } => {
            if name.trim().is_empty() {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': attribute name cannot be empty",
                    n.id
                ));
            }
            if let Some(fb) = fallback {
                if !fb.is_finite() {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': fallback must be finite",
                        n.id
                    ));
                }
            }
        }
        GeoNodeKind::StoreAttribute { name, .. } => {
            if name.trim().is_empty() || mesh::bmesh::is_reserved_attribute(name) {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': invalid or reserved attribute name '{name}'",
                    n.id
                ));
            }
        }
        GeoNodeKind::SetPosition { offset } => check_v3(*offset, "offset")?,
        GeoNodeKind::Profile {
            width,
            height,
            points,
            ..
        } => {
            check_f32(*width, "width")?;
            check_f32(*height, "height")?;
            if let Some(pts) = points {
                if pts.len() < 2 || pts.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': custom profile requires >= 2 finite 2D points",
                        n.id
                    ));
                }
            }
        }
        GeoNodeKind::CurveToMesh {
            resolution,
            radius,
            twist_deg,
            ..
        } => {
            if !(1..=256).contains(resolution) {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': curve resolution must be in 1..=256",
                    n.id
                ));
            }
            check_f32(*radius, "radius")?;
            check_f32(*twist_deg, "twist_deg")?;
        }
        GeoNodeKind::DistributePointsOnFaces {
            count,
            min_normal_z,
            ..
        } => {
            if *count < 0 || (*count as usize) > MAX_GENERATED_INSTANCES {
                return Err(format!(
                    "Graph '{graph_name}' node '{}': count must be in 0..={MAX_GENERATED_INSTANCES}",
                    n.id
                ));
            }
            check_f32(*min_normal_z, "min_normal_z")?;
        }
        GeoNodeKind::InstanceOnPoints {
            scale,
            scale_min,
            scale_max,
            offset,
            ..
        } => {
            check_v3(*scale, "scale")?;
            check_f32(*scale_min, "scale_min")?;
            check_f32(*scale_max, "scale_max")?;
            check_f32(*offset, "offset")?;
        }
        _ => {}
    }
    Ok(())
}
