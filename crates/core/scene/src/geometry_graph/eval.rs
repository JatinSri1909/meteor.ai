//! Procedural geometry graph evaluator: executes compiled DAGs on a scene context
//! with cycle detection, checked resource budgets, lazy field evaluation, curve sweeps,
//! and field-driven instancing.

use super::compile::CompiledGeometryGraph;
use super::types::*;
use crate::{ObjectData, Scene};
use math::{bvh::TriangleBvh, Mat4, Vec2, Vec3};
use mesh::bmesh::{AttributeData, AttributeDomain, AttributeValue, BMesh};
use mesh::curves::{BevelProfile, CurveObject};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

fn splat3(v: f32) -> Vec3 {
    Vec3::new(v, v, v)
}

#[derive(Debug, Clone)]
pub struct PointSample {
    pub ordinal: u64,
    pub position: Vec3,
    pub normal: Vec3,
    pub rotation: Mat4,
    pub scale: Vec3,
    pub world_pos: Vec3,
    pub world_normal: Vec3,
    pub curvature: f32,
    pub face_id: u32,
    pub bary: [f32; 3],
    pub vert_ids: [u32; 3],
}

#[derive(Debug, Clone)]
enum FieldExpr {
    ConstFloat(f32),
    ConstVec(Vec3),
    ConstBool(bool),
    Position,
    Normal,
    Curvature {
        absolute: bool,
    },
    Slope,
    Noise {
        scale: Box<FieldExpr>,
        octaves: i32,
        seed: i32,
        world_space: bool,
        position: Option<Box<FieldExpr>>,
    },
    Proximity {
        target: String,
    },
    NamedAttribute {
        name: String,
        domain: AttributeDomain,
        fallback: Option<AttributeValue>,
    },
    ConvertDomain {
        from: AttributeDomain,
        to: AttributeDomain,
        inner: Box<FieldExpr>,
    },
    Math {
        op: MathOp,
        a: Box<FieldExpr>,
        b: Box<FieldExpr>,
    },
    VecMath {
        op: VecMathOp,
        a: Box<FieldExpr>,
        b: Box<FieldExpr>,
        scale: Box<FieldExpr>,
        x: Option<Box<FieldExpr>>,
        y: Option<Box<FieldExpr>>,
        z: Option<Box<FieldExpr>>,
    },
    Compare {
        op: CompareOp,
        a: Box<FieldExpr>,
        b: Box<FieldExpr>,
        epsilon: f32,
    },
    MapRange {
        value: Box<FieldExpr>,
        from_min: Box<FieldExpr>,
        from_max: Box<FieldExpr>,
        to_min: Box<FieldExpr>,
        to_max: Box<FieldExpr>,
        clamp: bool,
    },
    RandomValue {
        min: Box<FieldExpr>,
        max: Box<FieldExpr>,
        seed: i32,
        node_hash: u64,
    },
    Selection {
        mode: String,
    },
}

#[derive(Debug, Clone)]
enum NodeVal {
    Geometry(EvaluatedGeometry),
    Float(f32),
    Int(i32),
    Vector(Vec3),
    Bool(bool),
    Field(FieldExpr),
    Curve(CurveObject),
    Profile {
        profile: BevelProfile,
        width: f32,
        height: f32,
    },
    Points {
        samples: Vec<PointSample>,
        source_mesh: BMesh,
        warnings: Vec<String>,
    },
}

impl NodeVal {
    fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Float(v) => Some(*v),
            Self::Int(v) => Some(*v as f32),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Self::Field(FieldExpr::ConstFloat(v)) => Some(*v),
            Self::Field(FieldExpr::ConstBool(b)) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Int(v) => Some(*v),
            Self::Float(v) => Some(v.round() as i32),
            Self::Bool(b) => Some(i32::from(*b)),
            Self::Field(FieldExpr::ConstFloat(v)) => Some(v.round() as i32),
            _ => None,
        }
    }

    fn as_vec3(&self) -> Option<Vec3> {
        match self {
            Self::Vector(v) => Some(*v),
            Self::Float(v) => Some(splat3(*v)),
            Self::Int(v) => Some(splat3(*v as f32)),
            Self::Field(FieldExpr::ConstVec(v)) => Some(*v),
            Self::Field(FieldExpr::ConstFloat(v)) => Some(splat3(*v)),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Int(v) => Some(*v != 0),
            Self::Float(v) => Some(*v != 0.0),
            Self::Field(FieldExpr::ConstBool(b)) => Some(*b),
            Self::Field(FieldExpr::ConstFloat(v)) => Some(*v != 0.0),
            _ => None,
        }
    }

    fn to_field(&self) -> Option<FieldExpr> {
        match self {
            Self::Field(f) => Some(f.clone()),
            Self::Float(v) => Some(FieldExpr::ConstFloat(*v)),
            Self::Int(v) => Some(FieldExpr::ConstFloat(*v as f32)),
            Self::Vector(v) => Some(FieldExpr::ConstVec(*v)),
            Self::Bool(b) => Some(FieldExpr::ConstBool(*b)),
            _ => None,
        }
    }
}

pub struct EvalContext<'a> {
    pub scene: &'a Scene,
    pub host_name: &'a str,
    pub host_world: Mat4,
    pub host_world_inv: Mat4,
    pub object_stack: HashSet<String>,
    pub graph_stack: Vec<String>,
    proximity_cache: HashMap<String, Option<Arc<(Vec<[Vec3; 3]>, TriangleBvh)>>>,
}

impl<'a> EvalContext<'a> {
    pub fn new(scene: &'a Scene, host_name: &'a str, object_stack: HashSet<String>) -> Self {
        let host_world = scene.object_world_matrix(host_name);
        let host_world_inv = host_world.inverse().unwrap_or(Mat4::IDENTITY);
        Self {
            scene,
            host_name,
            host_world,
            host_world_inv,
            object_stack,
            graph_stack: Vec::new(),
            proximity_cache: HashMap::new(),
        }
    }

    fn proximity_distance(&mut self, target: &str, world_pt: Vec3) -> Result<f32, String> {
        if self.object_stack.contains(target) {
            return Err(format!(
                "Dependency cycle: proximity target '{target}' depends on '{}'",
                self.host_name
            ));
        }
        let cached = self
            .proximity_cache
            .entry(target.to_string())
            .or_insert_with(|| {
                let rm = self.scene.render_mesh(target)?;
                let world = self.scene.object_world_matrix(target);
                let mut tris: Vec<[Vec3; 3]> = rm
                    .indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|t| {
                        [0, 1, 2].map(|i| {
                            world.transform_point(Vec3::from_array(rm.positions[t[i] as usize]))
                        })
                    })
                    .collect();
                if tris.is_empty() {
                    return None;
                }
                let bvh = TriangleBvh::build(&mut tris);
                Some(Arc::new((tris, bvh)))
            })
            .clone();
        let Some(data) = cached else {
            return Err(format!(
                "Proximity target '{target}' not found or has no geometry"
            ));
        };
        let (tris, _bvh) = &*data;
        let mut best_sq = f32::INFINITY;
        for tri in tris {
            let d2 = point_triangle_dist_sq(world_pt, tri[0], tri[1], tri[2]);
            if d2 < best_sq {
                best_sq = d2;
            }
        }
        Ok(best_sq.sqrt())
    }
}

pub fn evaluate_geometry_graph(
    ctx: &mut EvalContext<'_>,
    graph_name: &str,
    graph: &GeometryGraph,
    compiled: &CompiledGeometryGraph,
    base_mesh: &BMesh,
    overrides: &BTreeMap<String, ParamValue>,
) -> Result<EvaluatedGeometry, String> {
    if ctx.graph_stack.len() >= MAX_GROUP_DEPTH {
        return Err(format!(
            "Graph '{graph_name}': exceeded maximum subgraph nesting depth ({MAX_GROUP_DEPTH})"
        ));
    }
    if ctx.graph_stack.iter().any(|g| g == graph_name) {
        return Err(format!(
            "Graph cycle detected: '{}' -> '{graph_name}'",
            ctx.graph_stack.join(" -> ")
        ));
    }
    let input_geo = EvaluatedGeometry {
        mesh: base_mesh.clone(),
        ..Default::default()
    };
    evaluate_geometry_graph_with_input(ctx, graph_name, graph, compiled, &input_geo, overrides)
}

fn evaluate_geometry_graph_with_input(
    ctx: &mut EvalContext<'_>,
    graph_name: &str,
    graph: &GeometryGraph,
    compiled: &CompiledGeometryGraph,
    input_geo: &EvaluatedGeometry,
    overrides: &BTreeMap<String, ParamValue>,
) -> Result<EvaluatedGeometry, String> {
    if ctx.graph_stack.len() >= MAX_GROUP_DEPTH {
        return Err(format!(
            "Graph '{graph_name}': subgraph nesting exceeds limit ({})",
            MAX_GROUP_DEPTH
        ));
    }
    if ctx.graph_stack.iter().any(|g| g == graph_name) {
        return Err(format!(
            "Graph '{graph_name}': cyclic subgraph reference detected"
        ));
    }
    ctx.graph_stack.push(graph_name.to_string());
    let res = eval_graph_inner(ctx, graph_name, graph, compiled, input_geo, overrides);
    ctx.graph_stack.pop();
    res
}

fn eval_graph_inner(
    ctx: &mut EvalContext<'_>,
    graph_name: &str,
    graph: &GeometryGraph,
    compiled: &CompiledGeometryGraph,
    input_geo: &EvaluatedGeometry,
    overrides: &BTreeMap<String, ParamValue>,
) -> Result<EvaluatedGeometry, String> {
    // Resolve exposed parameter values with bounds clamping/validation.
    let mut resolved_params: HashMap<String, ParamValue> =
        HashMap::with_capacity(graph.parameters.len());
    for p in &graph.parameters {
        let mut val = overrides
            .get(&p.id)
            .cloned()
            .unwrap_or_else(|| p.default.clone());
        if !val.is_finite() {
            return Err(format!(
                "Graph '{graph_name}' parameter '{}': override must be finite",
                p.id
            ));
        }
        if let ParamValue::Float(ref mut f) = val {
            if let Some(lo) = p.min {
                *f = f.max(lo);
            }
            if let Some(hi) = p.max {
                *f = f.min(hi);
            }
        } else if let ParamValue::Int(ref mut i) = val {
            if let Some(lo) = p.min {
                *i = (*i).max(lo.ceil() as i32);
            }
            if let Some(hi) = p.max {
                *i = (*i).min(hi.floor() as i32);
            }
        }
        resolved_params.insert(p.id.clone(), val);
    }

    let mut outputs: Vec<HashMap<String, NodeVal>> = vec![HashMap::new(); graph.nodes.len()];

    for &node_idx in &compiled.order {
        let node = &graph.nodes[node_idx];
        let mut in_map: HashMap<&str, &NodeVal> = HashMap::new();
        let mut multi_geo: Vec<&EvaluatedGeometry> = Vec::new();
        for (to_sock, from_idx, from_sock) in &compiled.inputs_by_node[node_idx] {
            if let Some(val) = outputs[*from_idx].get(from_sock) {
                if to_sock == "geometry" && matches!(node.kind, GeoNodeKind::JoinGeometry) {
                    if let NodeVal::Geometry(g) = val {
                        multi_geo.push(g);
                    }
                } else {
                    in_map.insert(to_sock.as_str(), val);
                }
            }
        }

        let mut out = HashMap::new();
        match &node.kind {
            GeoNodeKind::GroupInput => {
                out.insert("geometry".into(), NodeVal::Geometry(input_geo.clone()));
                for (pid, pval) in &resolved_params {
                    let nv = match pval {
                        ParamValue::Float(f) => NodeVal::Float(*f),
                        ParamValue::Int(i) => NodeVal::Int(*i),
                        ParamValue::Vector(v) => NodeVal::Vector(Vec3::from_array(*v)),
                        ParamValue::Bool(b) => NodeVal::Bool(*b),
                        ParamValue::String(_) => NodeVal::Float(0.0),
                    };
                    out.insert(pid.clone(), nv);
                }
            }
            GeoNodeKind::BaseMesh => {
                out.insert(
                    "geometry".into(),
                    NodeVal::Geometry(EvaluatedGeometry {
                        mesh: input_geo.mesh.clone(),
                        instances: Vec::new(),
                        materials: input_geo.materials.clone(),
                        warnings: Vec::new(),
                        error: None,
                    }),
                );
            }
            GeoNodeKind::ObjectInput { object } => {
                if ctx.object_stack.contains(object) {
                    return Err(format!(
                        "Dependency cycle: '{}' reads evaluated output of '{object}'",
                        ctx.host_name
                    ));
                }
                let mut child_stack = ctx.object_stack.clone();
                child_stack.insert(object.clone());
                let mut eval = ctx
                    .scene
                    .evaluate_object_with_stack(object, &child_stack)
                    .ok_or_else(|| {
                        format!(
                            "Graph '{graph_name}' node '{}': referenced object '{object}' not found or has no geometry",
                            node.id
                        )
                    })?;
                if let Some(err) = &eval.error {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': object '{object}': {err}",
                        node.id
                    ));
                }
                let rel = ctx.host_world_inv * ctx.scene.object_world_matrix(object);
                eval.mesh.transform_all(&rel);
                for inst in &mut eval.instances {
                    inst.transform = (rel * inst.matrix()).cols;
                }
                out.insert("geometry".into(), NodeVal::Geometry(eval));
            }
            GeoNodeKind::Box { size, center } => {
                let sz = in_map
                    .get("size")
                    .and_then(|v| v.as_vec3())
                    .unwrap_or_else(|| Vec3::from_array(*size));
                let ctr = in_map
                    .get("center")
                    .and_then(|v| v.as_vec3())
                    .unwrap_or_else(|| Vec3::from_array(*center));
                if !sz.x.is_finite()
                    || !sz.y.is_finite()
                    || !sz.z.is_finite()
                    || sz.x <= 0.0
                    || sz.y <= 0.0
                    || sz.z <= 0.0
                {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': Box size must be positive and finite",
                        node.id
                    ));
                }
                let mesh = build_box_bmesh(sz, ctr);
                out.insert(
                    "geometry".into(),
                    NodeVal::Geometry(EvaluatedGeometry {
                        mesh,
                        instances: Vec::new(),
                        materials: Vec::new(),
                        warnings: Vec::new(),
                        error: None,
                    }),
                );
            }
            GeoNodeKind::Grid {
                size_x,
                size_y,
                subdivisions_x,
                subdivisions_y,
            } => {
                let sx = in_map
                    .get("size_x")
                    .and_then(|v| v.as_f32())
                    .unwrap_or(*size_x);
                let sy = in_map
                    .get("size_y")
                    .and_then(|v| v.as_f32())
                    .unwrap_or(*size_y);
                let nx = in_map
                    .get("subdivisions_x")
                    .and_then(|v| v.as_i32())
                    .unwrap_or(*subdivisions_x);
                let ny = in_map
                    .get("subdivisions_y")
                    .and_then(|v| v.as_i32())
                    .unwrap_or(*subdivisions_y);
                if !(1..=512).contains(&nx) || !(1..=512).contains(&ny) || sx <= 0.0 || sy <= 0.0 {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': invalid Grid dimensions",
                        node.id
                    ));
                }
                let mesh = build_grid_bmesh(sx, sy, nx as usize, ny as usize);
                out.insert(
                    "geometry".into(),
                    NodeVal::Geometry(EvaluatedGeometry {
                        mesh,
                        instances: Vec::new(),
                        materials: Vec::new(),
                        warnings: Vec::new(),
                        error: None,
                    }),
                );
            }
            GeoNodeKind::Math { op, a, b } => {
                let fa = in_map
                    .get("a")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*a));
                let fb = in_map
                    .get("b")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*b));
                if let (FieldExpr::ConstFloat(ca), FieldExpr::ConstFloat(cb)) = (&fa, &fb) {
                    out.insert("value".into(), NodeVal::Float(eval_math_op(*op, *ca, *cb)));
                } else {
                    out.insert(
                        "value".into(),
                        NodeVal::Field(FieldExpr::Math {
                            op: *op,
                            a: Box::new(fa),
                            b: Box::new(fb),
                        }),
                    );
                }
            }
            GeoNodeKind::VectorMath { op, a, b, scale } => {
                let fa = in_map
                    .get("a")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstVec(Vec3::from_array(*a)));
                let fb = in_map
                    .get("b")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstVec(Vec3::from_array(*b)));
                let fs = in_map
                    .get("scale")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*scale));
                let fx = in_map.get("x").and_then(|v| v.to_field()).map(Box::new);
                let fy = in_map.get("y").and_then(|v| v.to_field()).map(Box::new);
                let fz = in_map.get("z").and_then(|v| v.to_field()).map(Box::new);

                let is_const = matches!(fa, FieldExpr::ConstVec(_) | FieldExpr::ConstFloat(_))
                    && matches!(fb, FieldExpr::ConstVec(_) | FieldExpr::ConstFloat(_))
                    && matches!(fs, FieldExpr::ConstFloat(_))
                    && fx
                        .as_deref()
                        .is_none_or(|e| matches!(e, FieldExpr::ConstFloat(_)))
                    && fy
                        .as_deref()
                        .is_none_or(|e| matches!(e, FieldExpr::ConstFloat(_)))
                    && fz
                        .as_deref()
                        .is_none_or(|e| matches!(e, FieldExpr::ConstFloat(_)));
                if is_const {
                    let va = field_const_vec(&fa);
                    let vb = field_const_vec(&fb);
                    let sc = field_const_f32(&fs);
                    let vx = fx.as_deref().map(field_const_f32).unwrap_or(va.x);
                    let vy = fy.as_deref().map(field_const_f32).unwrap_or(va.y);
                    let vz = fz.as_deref().map(field_const_f32).unwrap_or(va.z);
                    match eval_vec_math_op(*op, va, vb, sc, vx, vy, vz) {
                        VecMathRes::Scalar(s) => {
                            out.insert("value".into(), NodeVal::Float(s));
                        }
                        VecMathRes::Vec(v) => {
                            out.insert("vector".into(), NodeVal::Vector(v));
                        }
                    }
                } else {
                    let expr = FieldExpr::VecMath {
                        op: *op,
                        a: Box::new(fa),
                        b: Box::new(fb),
                        scale: Box::new(fs),
                        x: fx,
                        y: fy,
                        z: fz,
                    };
                    let sock = match op {
                        VecMathOp::Dot
                        | VecMathOp::Length
                        | VecMathOp::SeparateX
                        | VecMathOp::SeparateY
                        | VecMathOp::SeparateZ => "value",
                        _ => "vector",
                    };
                    out.insert(sock.into(), NodeVal::Field(expr));
                }
            }
            GeoNodeKind::Transform {
                translation,
                rotation_deg,
                scale,
            } => {
                let mut geo = match in_map.get("geometry") {
                    Some(NodeVal::Geometry(g)) => g.clone(),
                    _ => EvaluatedGeometry::default(),
                };
                let t = in_map
                    .get("translation")
                    .and_then(|v| v.as_vec3())
                    .unwrap_or_else(|| Vec3::from_array(*translation));
                let r = in_map
                    .get("rotation_deg")
                    .and_then(|v| v.as_vec3())
                    .unwrap_or_else(|| Vec3::from_array(*rotation_deg));
                let s = in_map
                    .get("scale")
                    .and_then(|v| v.as_vec3())
                    .unwrap_or_else(|| Vec3::from_array(*scale));
                let mat = Mat4::compose_trs(t, r, s);
                geo.mesh.transform_all(&mat);
                for inst in &mut geo.instances {
                    inst.transform = (mat * inst.matrix()).cols;
                }
                out.insert("geometry".into(), NodeVal::Geometry(geo));
            }
            GeoNodeKind::Repeat {
                count,
                translation_step,
                rotation_step_deg,
                scale_step,
            } => {
                let src_geo = match in_map.get("geometry") {
                    Some(NodeVal::Geometry(g)) => g.clone(),
                    _ => EvaluatedGeometry::default(),
                };
                let n = in_map
                    .get("count")
                    .and_then(|v| v.as_i32())
                    .unwrap_or(*count);
                if n < 0 || (n as usize) > MAX_REPEAT_COUNT {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': repeat count {n} exceeds limit 0..={MAX_REPEAT_COUNT}",
                        node.id
                    ));
                }
                let n = n as usize;
                let total_v = src_geo.mesh.verts.len().saturating_mul(n);
                let total_f = src_geo.mesh.faces.len().saturating_mul(n);
                let total_i = src_geo.instances.len().saturating_mul(n);
                if total_v > MAX_REALIZED_VERTS
                    || total_f > MAX_REALIZED_FACES
                    || total_i > MAX_GENERATED_INSTANCES
                {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': repeat expansion ({total_v} verts, {total_f} faces, {total_i} instances) exceeds budget",
                        node.id
                    ));
                }
                let t_step = in_map
                    .get("translation_step")
                    .and_then(|v| v.as_vec3())
                    .unwrap_or_else(|| Vec3::from_array(*translation_step));
                let r_step = in_map
                    .get("rotation_step_deg")
                    .and_then(|v| v.as_vec3())
                    .unwrap_or_else(|| Vec3::from_array(*rotation_step_deg));
                let s_step = in_map
                    .get("scale_step")
                    .and_then(|v| v.as_vec3())
                    .unwrap_or_else(|| Vec3::from_array(*scale_step));

                let mut acc = EvaluatedGeometry {
                    mesh: BMesh::new(),
                    instances: Vec::with_capacity(total_i),
                    materials: src_geo.materials.clone(),
                    warnings: src_geo.warnings.clone(),
                    error: None,
                };
                let node_hash = fnv1a_str(&node.id);
                for i in 0..n {
                    let fi = i as f32;
                    let step_t = t_step * fi;
                    let step_r = r_step * fi;
                    let step_s = Vec3::new(
                        s_step.x.powi(i as i32),
                        s_step.y.powi(i as i32),
                        s_step.z.powi(i as i32),
                    );
                    let mat = Mat4::compose_trs(step_t, step_r, step_s);
                    if !src_geo.mesh.faces.is_empty() {
                        let mut copy = src_geo.mesh.clone();
                        copy.transform_all(&mat);
                        acc.mesh.append_bmesh_with_attributes(&copy, None)?;
                    }
                    for inst in &src_geo.instances {
                        acc.instances.push(GeneratedInstance {
                            key: mix_key(node_hash, inst.key ^ ((i as u64) << 32)),
                            source: inst.source.clone(),
                            transform: (mat * inst.matrix()).cols,
                        });
                    }
                }
                acc.mesh.recompute_normals();
                out.insert("geometry".into(), NodeVal::Geometry(acc));
            }
            GeoNodeKind::JoinGeometry => {
                let mut acc = EvaluatedGeometry::default();
                let mut all_inputs: Vec<&EvaluatedGeometry> = multi_geo;
                for sock in ["a", "b", "c", "d"] {
                    if let Some(NodeVal::Geometry(g)) = in_map.get(sock) {
                        all_inputs.push(g);
                    }
                }
                let any_explicit_mats = all_inputs.iter().any(|g| !g.materials.is_empty());
                let host_mats: Vec<String> = if any_explicit_mats {
                    ctx.scene
                        .find_object(ctx.host_name)
                        .map(|o| o.materials.clone())
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let node_hash = fnv1a_str(&node.id);
                for (branch_idx, g) in all_inputs.into_iter().enumerate() {
                    if acc.mesh.verts.len().saturating_add(g.mesh.verts.len()) > MAX_REALIZED_VERTS
                        || acc.mesh.faces.len().saturating_add(g.mesh.faces.len())
                            > MAX_REALIZED_FACES
                        || acc.instances.len().saturating_add(g.instances.len())
                            > MAX_GENERATED_INSTANCES
                    {
                        return Err(format!(
                            "Graph '{graph_name}' node '{}': JoinGeometry exceeds geometry budget",
                            node.id
                        ));
                    }
                    if !g.mesh.faces.is_empty() {
                        if any_explicit_mats {
                            let branch_mats: &[String] = if !g.materials.is_empty() {
                                &g.materials
                            } else {
                                &host_mats
                            };
                            let mut remap = Vec::with_capacity(branch_mats.len().max(1));
                            if branch_mats.is_empty() {
                                let slot = acc
                                    .materials
                                    .iter()
                                    .position(|m| m == "DefaultMat")
                                    .unwrap_or_else(|| {
                                        acc.materials.push("DefaultMat".into());
                                        acc.materials.len() - 1
                                    });
                                remap.push(slot);
                            } else {
                                for mname in branch_mats {
                                    let slot = acc
                                        .materials
                                        .iter()
                                        .position(|m| m == mname)
                                        .unwrap_or_else(|| {
                                            acc.materials.push(mname.clone());
                                            acc.materials.len() - 1
                                        });
                                    remap.push(slot);
                                }
                            }
                            acc.mesh
                                .append_bmesh_with_attributes(&g.mesh, Some(&remap))?;
                        } else {
                            acc.mesh.append_bmesh_with_attributes(&g.mesh, None)?;
                        }
                    }
                    for inst in &g.instances {
                        acc.instances.push(GeneratedInstance {
                            key: mix_key(node_hash, inst.key ^ ((branch_idx as u64) << 40)),
                            source: inst.source.clone(),
                            transform: inst.transform,
                        });
                    }
                    acc.warnings.extend(g.warnings.iter().cloned());
                }
                acc.mesh.recompute_normals();
                out.insert("geometry".into(), NodeVal::Geometry(acc));
            }
            GeoNodeKind::GroupReference {
                graph: sub_name,
                overrides: node_overrides,
            } => {
                let sub_graph = ctx
                    .scene
                    .data
                    .geometry_graphs
                    .get(sub_name)
                    .ok_or_else(|| {
                        format!(
                            "Graph '{graph_name}' node '{}': referenced subgraph '{sub_name}' not found",
                            node.id
                        )
                    })?
                    .clone();
                let sub_compiled = ctx.scene.cached_compiled_graph(sub_name, &sub_graph)?;
                let sub_input = match in_map.get("geometry") {
                    Some(NodeVal::Geometry(g)) => g.clone(),
                    _ => input_geo.clone(),
                };
                let mut merged = node_overrides.clone();
                for (sock, val) in &in_map {
                    if *sock == "geometry" {
                        continue;
                    }
                    let pv = match val {
                        NodeVal::Float(f) => Some(ParamValue::Float(*f)),
                        NodeVal::Int(i) => Some(ParamValue::Int(*i)),
                        NodeVal::Vector(v) => Some(ParamValue::Vector(v.to_array())),
                        NodeVal::Bool(b) => Some(ParamValue::Bool(*b)),
                        _ => None,
                    };
                    if let Some(p) = pv {
                        merged.insert((*sock).to_string(), p);
                    }
                }
                let sub_res = evaluate_geometry_graph_with_input(
                    ctx,
                    sub_name,
                    &sub_graph,
                    &sub_compiled,
                    &sub_input,
                    &merged,
                )?;
                out.insert("geometry".into(), NodeVal::Geometry(sub_res));
            }
            GeoNodeKind::GroupOutput => {
                let geo = match in_map.get("geometry") {
                    Some(NodeVal::Geometry(g)) => g.clone(),
                    _ => EvaluatedGeometry::default(),
                };
                out.insert("geometry".into(), NodeVal::Geometry(geo));
            }

            // Milestone 2: Fields & Attributes
            GeoNodeKind::Position => {
                out.insert("vector".into(), NodeVal::Field(FieldExpr::Position));
                out.insert("value".into(), NodeVal::Field(FieldExpr::Position));
            }
            GeoNodeKind::Normal => {
                out.insert("vector".into(), NodeVal::Field(FieldExpr::Normal));
                out.insert("value".into(), NodeVal::Field(FieldExpr::Normal));
            }
            GeoNodeKind::Curvature { absolute } => {
                let f = FieldExpr::Curvature {
                    absolute: *absolute,
                };
                out.insert("value".into(), NodeVal::Field(f.clone()));
                out.insert("field".into(), NodeVal::Field(f));
            }
            GeoNodeKind::Noise {
                scale,
                octaves,
                seed,
                world_space,
            } => {
                let f_scale = in_map
                    .get("scale")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*scale));
                let pos = in_map
                    .get("position")
                    .and_then(|v| v.to_field())
                    .map(Box::new);
                let s = in_map.get("seed").and_then(|v| v.as_i32()).unwrap_or(*seed);
                let f = FieldExpr::Noise {
                    scale: Box::new(f_scale),
                    octaves: *octaves,
                    seed: s,
                    world_space: *world_space,
                    position: pos,
                };
                out.insert("value".into(), NodeVal::Field(f.clone()));
                out.insert("field".into(), NodeVal::Field(f));
            }
            GeoNodeKind::Slope => {
                out.insert("value".into(), NodeVal::Field(FieldExpr::Slope));
                out.insert("field".into(), NodeVal::Field(FieldExpr::Slope));
            }
            GeoNodeKind::Proximity { target } => {
                let f = FieldExpr::Proximity {
                    target: target.clone(),
                };
                out.insert("value".into(), NodeVal::Field(f.clone()));
                out.insert("field".into(), NodeVal::Field(f));
            }
            GeoNodeKind::NamedAttribute {
                name,
                domain,
                fallback,
            } => {
                let f = FieldExpr::NamedAttribute {
                    name: name.clone(),
                    domain: *domain,
                    fallback: *fallback,
                };
                out.insert("value".into(), NodeVal::Field(f.clone()));
                out.insert("field".into(), NodeVal::Field(f));
            }
            GeoNodeKind::ConvertDomain { from, to } => {
                let inner = in_map
                    .get("value")
                    .or_else(|| in_map.get("field"))
                    .and_then(|v| v.to_field())
                    .ok_or_else(|| {
                        format!(
                            "Graph '{graph_name}' node '{}': ConvertDomain requires an input field",
                            node.id
                        )
                    })?;
                let f = FieldExpr::ConvertDomain {
                    from: *from,
                    to: *to,
                    inner: Box::new(inner),
                };
                out.insert("value".into(), NodeVal::Field(f.clone()));
                out.insert("field".into(), NodeVal::Field(f));
            }
            GeoNodeKind::StoreAttribute { name, domain } => {
                let mut geo = match in_map.get("geometry") {
                    Some(NodeVal::Geometry(g)) => g.clone(),
                    _ => EvaluatedGeometry::default(),
                };
                let expr = in_map
                    .get("value")
                    .or_else(|| in_map.get("field"))
                    .and_then(|v| v.to_field())
                    .ok_or_else(|| {
                        format!(
                            "Graph '{graph_name}' node '{}': StoreAttribute requires a value/field input",
                            node.id
                        )
                    })?;
                let data = eval_field_on_bmesh(ctx, &geo.mesh, *domain, &expr)?;
                geo.mesh.store_attribute_layer(name, *domain, data)?;
                out.insert("geometry".into(), NodeVal::Geometry(geo));
            }
            GeoNodeKind::Compare { op, a, b, epsilon } => {
                let fa = in_map
                    .get("a")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*a));
                let fb = in_map
                    .get("b")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*b));
                let f = FieldExpr::Compare {
                    op: *op,
                    a: Box::new(fa),
                    b: Box::new(fb),
                    epsilon: *epsilon,
                };
                out.insert("value".into(), NodeVal::Field(f.clone()));
                out.insert("selection".into(), NodeVal::Field(f.clone()));
                out.insert("field".into(), NodeVal::Field(f));
            }
            GeoNodeKind::MapRange {
                from_min,
                from_max,
                to_min,
                to_max,
                clamp,
            } => {
                let val = in_map
                    .get("value")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(0.0));
                let fmin = in_map
                    .get("from_min")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*from_min));
                let fmax = in_map
                    .get("from_max")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*from_max));
                let tmin = in_map
                    .get("to_min")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*to_min));
                let tmax = in_map
                    .get("to_max")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*to_max));
                let f = FieldExpr::MapRange {
                    value: Box::new(val),
                    from_min: Box::new(fmin),
                    from_max: Box::new(fmax),
                    to_min: Box::new(tmin),
                    to_max: Box::new(tmax),
                    clamp: *clamp,
                };
                out.insert("value".into(), NodeVal::Field(f.clone()));
                out.insert("field".into(), NodeVal::Field(f));
            }
            GeoNodeKind::Selection { mode } => {
                let f = FieldExpr::Selection { mode: mode.clone() };
                out.insert("selection".into(), NodeVal::Field(f.clone()));
                out.insert("value".into(), NodeVal::Field(f));
            }
            GeoNodeKind::SetPosition { offset } => {
                let mut geo = match in_map.get("geometry") {
                    Some(NodeVal::Geometry(g)) => g.clone(),
                    _ => EvaluatedGeometry::default(),
                };
                let sel_expr = in_map.get("selection").and_then(|v| v.to_field());
                let pos_expr = in_map.get("position").and_then(|v| v.to_field());
                let off_expr = in_map
                    .get("offset")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstVec(Vec3::from_array(*offset)));

                let sel_data = if let Some(se) = sel_expr {
                    Some(eval_field_bool_on_bmesh(
                        ctx,
                        &geo.mesh,
                        AttributeDomain::Vertex,
                        &se,
                    )?)
                } else {
                    None
                };
                let pos_data = if let Some(pe) = pos_expr {
                    Some(eval_field_vec_on_bmesh(
                        ctx,
                        &geo.mesh,
                        AttributeDomain::Vertex,
                        &pe,
                    )?)
                } else {
                    None
                };
                let off_data =
                    eval_field_vec_on_bmesh(ctx, &geo.mesh, AttributeDomain::Vertex, &off_expr)?;

                for vid in geo.mesh.vert_ids() {
                    let i = vid.0 as usize;
                    if let Some(ref sel) = sel_data {
                        if !sel.get(i).copied().unwrap_or(true) {
                            continue;
                        }
                    }
                    if let Some(v) = geo.mesh.vert_mut(vid) {
                        let base_p = pos_data
                            .as_ref()
                            .and_then(|pd| pd.get(i).copied())
                            .unwrap_or(v.pos);
                        let off_p = off_data.get(i).copied().unwrap_or(Vec3::ZERO);
                        let next_p = base_p + off_p;
                        if next_p.x.is_finite() && next_p.y.is_finite() && next_p.z.is_finite() {
                            v.pos = next_p;
                        }
                    }
                }
                geo.mesh.recompute_normals();
                out.insert("geometry".into(), NodeVal::Geometry(geo));
            }

            // Milestone 3: Curve-to-Mesh Sweeps & Trims
            GeoNodeKind::CurveInput { object } => {
                let target_obj = ctx.scene.find_object(object).ok_or_else(|| {
                    format!(
                        "Graph '{graph_name}' node '{}': curve object '{object}' not found",
                        node.id
                    )
                })?;
                let ObjectData::Curve { curve } = &target_obj.data else {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': object '{object}' is not a Curve",
                        node.id
                    ));
                };
                let mut local_curve = curve.clone();
                let rel = ctx.host_world_inv * ctx.scene.object_world_matrix(object);
                for pt in &mut local_curve.points {
                    pt.co = rel.transform_point(Vec3::from_array(pt.co)).to_array();
                    pt.handle_left = rel
                        .transform_point(Vec3::from_array(pt.handle_left))
                        .to_array();
                    pt.handle_right = rel
                        .transform_point(Vec3::from_array(pt.handle_right))
                        .to_array();
                }
                out.insert("curve".into(), NodeVal::Curve(local_curve));
            }
            GeoNodeKind::ResampleCurve { resolution } => {
                let mut curve = match in_map.get("curve") {
                    Some(NodeVal::Curve(c)) => c.clone(),
                    _ => {
                        return Err(format!(
                            "Graph '{graph_name}' node '{}': ResampleCurve requires a curve input",
                            node.id
                        ));
                    }
                };
                let res = in_map
                    .get("resolution")
                    .and_then(|v| v.as_i32())
                    .unwrap_or(*resolution)
                    .clamp(1, 256) as usize;
                curve.resolution = res;
                out.insert("curve".into(), NodeVal::Curve(curve));
            }
            GeoNodeKind::Profile {
                shape,
                width,
                height,
                points,
            } => {
                let w = in_map
                    .get("width")
                    .and_then(|v| v.as_f32())
                    .unwrap_or(*width)
                    .max(1e-4);
                let h = in_map
                    .get("height")
                    .and_then(|v| v.as_f32())
                    .unwrap_or(*height)
                    .max(1e-4);
                let profile = if let Some(pts) = points {
                    if pts.len() < 3 {
                        return Err(format!(
                            "Graph '{graph_name}' node '{}': custom profile requires at least 3 points",
                            node.id
                        ));
                    }
                    BevelProfile::Custom {
                        points: pts.clone(),
                    }
                } else {
                    match shape.to_ascii_lowercase().as_str() {
                        "square" | "rect" => BevelProfile::Square,
                        "ribbon" => BevelProfile::Ribbon,
                        _ => BevelProfile::Circle { segments: 12 },
                    }
                };
                out.insert(
                    "profile".into(),
                    NodeVal::Profile {
                        profile,
                        width: w,
                        height: h,
                    },
                );
            }
            GeoNodeKind::CurveToMesh {
                resolution,
                radius,
                twist_deg: _,
                cap_ends,
                smooth,
                cap_material_index,
            } => {
                let mut curve = match in_map.get("curve") {
                    Some(NodeVal::Curve(c)) => c.clone(),
                    _ => {
                        return Err(format!(
                            "Graph '{graph_name}' node '{}': CurveToMesh requires a curve input",
                            node.id
                        ));
                    }
                };
                if curve.points.len() < 2 {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': curve must have at least 2 points",
                        node.id
                    ));
                }
                let res = in_map
                    .get("resolution")
                    .and_then(|v| v.as_i32())
                    .unwrap_or(*resolution)
                    .clamp(1, 256) as usize;
                let rad = in_map
                    .get("radius")
                    .and_then(|v| v.as_f32())
                    .unwrap_or(*radius)
                    .max(1e-4);
                let caps = in_map
                    .get("cap_ends")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(*cap_ends);
                curve.resolution = res;
                curve.bevel_depth = rad;
                curve.cap_ends = caps;
                curve.smooth = *smooth;
                if let Some(NodeVal::Profile {
                    profile,
                    width,
                    height,
                }) = in_map.get("profile")
                {
                    curve.profile = profile.clone();
                    curve.bevel_depth = (rad * width).max(1e-4);
                    curve.aspect_y = (height / width.max(1e-4)).clamp(0.05, 4.0);
                }
                let mut mesh = curve
                    .to_bmesh()
                    .map_err(|e| format!("Graph '{graph_name}' node '{}': {e}", node.id))?;
                if let Some(cap_mat) = cap_material_index {
                    // Assign cap material to non-quad end-cap faces (which have > 4 or 3 verts when closed)
                    let fids = mesh.face_ids();
                    if caps && !curve.cyclic && fids.len() >= 2 {
                        let last = fids.len();
                        for &fid in &fids[last.saturating_sub(2)..] {
                            if let Some(f) = mesh.face_mut(fid) {
                                f.material_index = *cap_mat;
                            }
                        }
                    }
                }
                out.insert(
                    "geometry".into(),
                    NodeVal::Geometry(EvaluatedGeometry {
                        mesh,
                        instances: Vec::new(),
                        materials: Vec::new(),
                        warnings: Vec::new(),
                        error: None,
                    }),
                );
            }

            // Milestone 4: Field-Driven Scattering & Instancing
            GeoNodeKind::DistributePointsOnFaces {
                count,
                seed,
                min_normal_z,
                allow_partial,
            } => {
                let src_geo = match in_map.get("geometry") {
                    Some(NodeVal::Geometry(g)) => g.clone(),
                    _ => EvaluatedGeometry::default(),
                };
                let target_count = in_map
                    .get("count")
                    .and_then(|v| v.as_i32())
                    .unwrap_or(*count)
                    .max(0) as usize;
                let eff_seed = in_map.get("seed").and_then(|v| v.as_i32()).unwrap_or(*seed) as u64;
                let density_expr = in_map.get("density").and_then(|v| v.to_field());
                let sel_expr = in_map.get("selection").and_then(|v| v.to_field());

                let (samples, warnings) = distribute_points_on_faces(
                    ctx,
                    &node.id,
                    &src_geo.mesh,
                    target_count,
                    eff_seed,
                    *min_normal_z,
                    *allow_partial,
                    density_expr.as_ref(),
                    sel_expr.as_ref(),
                )?;
                out.insert(
                    "points".into(),
                    NodeVal::Points {
                        samples,
                        source_mesh: src_geo.mesh,
                        warnings,
                    },
                );
            }
            GeoNodeKind::AlignToNormal { axis, factor } => {
                let (mut samples, source_mesh, warnings) = match in_map.get("points") {
                    Some(NodeVal::Points {
                        samples,
                        source_mesh,
                        warnings,
                    }) => (samples.clone(), source_mesh.clone(), warnings.clone()),
                    _ => (Vec::new(), BMesh::new(), Vec::new()),
                };
                let fac = in_map
                    .get("factor")
                    .and_then(|v| v.as_f32())
                    .unwrap_or(*factor)
                    .clamp(0.0, 1.0);
                for s in &mut samples {
                    let target_n = Vec3::Z.lerp(s.normal, fac).normalized_or(Vec3::Z);
                    s.rotation = align_basis_matrix(target_n, axis);
                }
                out.insert(
                    "points".into(),
                    NodeVal::Points {
                        samples,
                        source_mesh,
                        warnings,
                    },
                );
            }
            GeoNodeKind::RandomValue { min, max, seed } => {
                let fmin = in_map
                    .get("min")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*min));
                let fmax = in_map
                    .get("max")
                    .and_then(|v| v.to_field())
                    .unwrap_or(FieldExpr::ConstFloat(*max));
                let s = in_map.get("seed").and_then(|v| v.as_i32()).unwrap_or(*seed);
                let f = FieldExpr::RandomValue {
                    min: Box::new(fmin),
                    max: Box::new(fmax),
                    seed: s,
                    node_hash: fnv1a_str(&node.id),
                };
                out.insert("value".into(), NodeVal::Field(f.clone()));
                out.insert("field".into(), NodeVal::Field(f));
            }
            GeoNodeKind::InstanceOnPoints {
                source,
                scale,
                scale_min,
                scale_max,
                offset,
                random_yaw,
                seed,
            } => {
                if ctx.object_stack.contains(source) {
                    return Err(format!(
                        "Dependency cycle: InstanceOnPoints source '{source}' depends on '{}'",
                        ctx.host_name
                    ));
                }
                let src_obj = ctx.scene.find_object(source).ok_or_else(|| {
                    format!(
                        "Graph '{graph_name}' node '{}': instance source '{source}' not found",
                        node.id
                    )
                })?;
                if !matches!(
                    src_obj.data,
                    ObjectData::Mesh { .. } | ObjectData::Curve { .. } | ObjectData::Text { .. }
                ) {
                    return Err(format!(
                        "Graph '{graph_name}' node '{}': instance source '{source}' must be a mesh, curve, or text object",
                        node.id
                    ));
                }
                let (samples, source_mesh, warnings) = match in_map.get("points") {
                    Some(NodeVal::Points {
                        samples,
                        source_mesh,
                        warnings,
                    }) => (samples.clone(), source_mesh.clone(), warnings.clone()),
                    _ => (Vec::new(), BMesh::new(), Vec::new()),
                };
                let scale_expr = in_map.get("scale").and_then(|v| v.to_field());
                let smin = in_map
                    .get("scale_min")
                    .and_then(|v| v.as_f32())
                    .unwrap_or(*scale_min)
                    .max(1e-4);
                let smax = in_map
                    .get("scale_max")
                    .and_then(|v| v.as_f32())
                    .unwrap_or(*scale_max)
                    .max(smin);
                let off = in_map
                    .get("offset")
                    .and_then(|v| v.as_f32())
                    .unwrap_or(*offset);
                let node_hash = fnv1a_str(&node.id);
                let base_scale = Vec3::from_array(*scale);
                let mut instances = Vec::with_capacity(samples.len());
                for pt in &samples {
                    // Independent RNG streams for yaw and scale keyed by (seed, node_hash, pt.ordinal)
                    // so changing scale_min/scale_max NEVER alters positions or yaw!
                    let yaw_u = hash_unit_f32((*seed as u64) ^ node_hash, pt.ordinal, 1);
                    let scale_u = hash_unit_f32((*seed as u64) ^ node_hash, pt.ordinal, 2);
                    let uniform_s = smin + (smax - smin) * scale_u;
                    let field_s = if let Some(ref expr) = scale_expr {
                        eval_field_vec_on_point(ctx, &source_mesh, pt, expr)?
                    } else {
                        base_scale
                    };
                    let final_s = field_s * uniform_s;
                    let yaw_rad = if *random_yaw {
                        yaw_u * std::f32::consts::TAU
                    } else {
                        0.0
                    };
                    let yaw_m = Mat4::rotation_z(yaw_rad);
                    let pos = pt.position + pt.normal * off;
                    let xf = Mat4::translation(pos) * pt.rotation * yaw_m * Mat4::scale(final_s);
                    instances.push(GeneratedInstance {
                        key: mix_key(node_hash, pt.ordinal),
                        source: source.clone(),
                        transform: xf.cols,
                    });
                }
                out.insert(
                    "geometry".into(),
                    NodeVal::Geometry(EvaluatedGeometry {
                        mesh: BMesh::new(),
                        instances,
                        materials: Vec::new(),
                        warnings,
                        error: None,
                    }),
                );
            }
            GeoNodeKind::RealizeInstances => {
                let src_geo = match in_map.get("geometry") {
                    Some(NodeVal::Geometry(g)) => g.clone(),
                    _ => EvaluatedGeometry::default(),
                };
                let base_mats = if !src_geo.materials.is_empty() {
                    src_geo.materials.clone()
                } else {
                    ctx.scene
                        .find_object(ctx.host_name)
                        .map(|o| o.materials.clone())
                        .unwrap_or_default()
                };
                let (mesh, materials) = realize_instances_into_mesh(
                    &src_geo.mesh,
                    &base_mats,
                    &src_geo.instances,
                    |source| {
                        if ctx.object_stack.contains(source) {
                            return Err(format!(
                                "Dependency cycle realizing instance '{source}'"
                            ));
                        }
                        let mut child_stack = ctx.object_stack.clone();
                        child_stack.insert(source.to_string());
                        let eval = ctx
                            .scene
                            .evaluate_object_with_stack(source, &child_stack)
                            .ok_or_else(|| {
                                format!(
                                    "Graph '{graph_name}' node '{}': cannot realize missing source '{source}'",
                                    node.id
                                )
                            })?;
                        if let Some(err) = eval.error {
                            return Err(err);
                        }
                        let src_mats = if !eval.materials.is_empty() {
                            eval.materials
                        } else {
                            ctx.scene
                                .find_object(source)
                                .map(|o| o.materials.clone())
                                .unwrap_or_default()
                        };
                        Ok((eval.mesh, src_mats))
                    },
                )
                .map_err(|e| format!("Graph '{graph_name}' node '{}': {e}", node.id))?;
                out.insert(
                    "geometry".into(),
                    NodeVal::Geometry(EvaluatedGeometry {
                        mesh,
                        instances: Vec::new(),
                        materials,
                        warnings: src_geo.warnings,
                        error: None,
                    }),
                );
            }
        }
        outputs[node_idx] = out;
    }

    match outputs[compiled.output_node].remove("geometry") {
        Some(NodeVal::Geometry(geo)) => Ok(geo),
        _ => Ok(EvaluatedGeometry::default()),
    }
}

/// Realizes `instances` into `base_mesh`, merging and remapping material slots
/// from `base_materials` and each instance source's material table.
pub fn realize_instances_into_mesh<F>(
    base_mesh: &BMesh,
    base_materials: &[String],
    instances: &[GeneratedInstance],
    mut resolve_source: F,
) -> Result<(BMesh, Vec<String>), String>
where
    F: FnMut(&str) -> Result<(BMesh, Vec<String>), String>,
{
    let mut combined = base_mesh.clone();
    let mut combined_materials: Vec<String> = if combined.faces.is_empty() {
        Vec::new()
    } else {
        base_materials.to_vec()
    };
    let mut source_cache: HashMap<String, (BMesh, Vec<String>)> = HashMap::new();
    for inst in instances {
        let (proto, src_mats) = if let Some(cached) = source_cache.get(&inst.source) {
            cached.clone()
        } else {
            let resolved = resolve_source(&inst.source)?;
            source_cache.insert(inst.source.clone(), resolved.clone());
            resolved
        };
        if combined.verts.len().saturating_add(proto.verts.len()) > MAX_REALIZED_VERTS
            || combined.faces.len().saturating_add(proto.faces.len()) > MAX_REALIZED_FACES
        {
            return Err(format!(
                "Realizing instances exceeds geometry budget ({MAX_REALIZED_VERTS} verts / {MAX_REALIZED_FACES} faces)"
            ));
        }
        let mut remap = Vec::with_capacity(src_mats.len().max(1));
        if src_mats.is_empty() {
            let slot = combined_materials
                .iter()
                .position(|m| m == "DefaultMat")
                .unwrap_or_else(|| {
                    combined_materials.push("DefaultMat".into());
                    combined_materials.len() - 1
                });
            remap.push(slot);
        } else {
            for mname in &src_mats {
                let slot = combined_materials
                    .iter()
                    .position(|m| m == mname)
                    .unwrap_or_else(|| {
                        combined_materials.push(mname.clone());
                        combined_materials.len() - 1
                    });
                remap.push(slot);
            }
        }
        let mut copy = proto;
        copy.transform_all(&inst.matrix());
        combined.append_bmesh_with_attributes(&copy, Some(&remap))?;
    }
    if combined_materials.is_empty() {
        combined_materials = base_materials.to_vec();
    }
    combined.recompute_normals();
    Ok((combined, combined_materials))
}

// ---------- Primitive Geometry Kernels ----------

fn build_box_bmesh(size: Vec3, center: Vec3) -> BMesh {
    let hx = size.x * 0.5;
    let hy = size.y * 0.5;
    let hz = size.z * 0.5;
    let mut bm = BMesh::new();
    let corners = [
        Vec3::new(-hx, -hy, -hz),
        Vec3::new(hx, -hy, -hz),
        Vec3::new(hx, hy, -hz),
        Vec3::new(-hx, hy, -hz),
        Vec3::new(-hx, -hy, hz),
        Vec3::new(hx, -hy, hz),
        Vec3::new(hx, hy, hz),
        Vec3::new(-hx, hy, hz),
    ];
    let v: Vec<_> = corners.iter().map(|&c| bm.add_vert(c + center)).collect();
    let uvs = [
        Vec2::new(0.0, 0.0),
        Vec2::new(1.0, 0.0),
        Vec2::new(1.0, 1.0),
        Vec2::new(0.0, 1.0),
    ];
    let faces = [
        [0, 3, 2, 1], // -Z
        [4, 5, 6, 7], // +Z
        [0, 1, 5, 4], // -Y
        [2, 3, 7, 6], // +Y
        [1, 2, 6, 5], // +X
        [3, 0, 4, 7], // -X
    ];
    for f in faces {
        let _ = bm.add_face_with_uvs(&[v[f[0]], v[f[1]], v[f[2]], v[f[3]]], &uvs, 0, false);
    }
    bm.recompute_normals();
    bm
}

fn build_grid_bmesh(size_x: f32, size_y: f32, nx: usize, ny: usize) -> BMesh {
    let mut bm = BMesh::new();
    let mut grid = Vec::with_capacity((nx + 1) * (ny + 1));
    for iy in 0..=ny {
        let fy = iy as f32 / ny as f32;
        let y = (fy - 0.5) * size_y;
        for ix in 0..=nx {
            let fx = ix as f32 / nx as f32;
            let x = (fx - 0.5) * size_x;
            grid.push((bm.add_vert(Vec3::new(x, y, 0.0)), Vec2::new(fx, fy)));
        }
    }
    let stride = nx + 1;
    for iy in 0..ny {
        for ix in 0..nx {
            let i00 = iy * stride + ix;
            let i10 = iy * stride + ix + 1;
            let i11 = (iy + 1) * stride + ix + 1;
            let i01 = (iy + 1) * stride + ix;
            let verts = [grid[i00].0, grid[i10].0, grid[i11].0, grid[i01].0];
            let uvs = [grid[i00].1, grid[i10].1, grid[i11].1, grid[i01].1];
            let _ = bm.add_face_with_uvs(&verts, &uvs, 0, true);
        }
    }
    bm.recompute_normals();
    bm
}

// ---------- Field Evaluation ----------

fn eval_field_on_bmesh(
    ctx: &mut EvalContext<'_>,
    mesh: &BMesh,
    domain: AttributeDomain,
    expr: &FieldExpr,
) -> Result<AttributeData, String> {
    match expr {
        FieldExpr::ConstVec(_)
        | FieldExpr::Position
        | FieldExpr::Normal
        | FieldExpr::VecMath { .. } => {
            let vecs = eval_field_vec_on_bmesh(ctx, mesh, domain, expr)?;
            Ok(AttributeData::Vector(
                vecs.into_iter().map(|v| v.to_array()).collect(),
            ))
        }
        FieldExpr::ConstBool(_) | FieldExpr::Compare { .. } | FieldExpr::Selection { .. } => {
            let bools = eval_field_bool_on_bmesh(ctx, mesh, domain, expr)?;
            Ok(AttributeData::Bool(bools))
        }
        _ => {
            let floats = eval_field_f32_on_bmesh(ctx, mesh, domain, expr)?;
            Ok(AttributeData::Float(floats))
        }
    }
}

fn eval_field_f32_on_bmesh(
    ctx: &mut EvalContext<'_>,
    mesh: &BMesh,
    domain: AttributeDomain,
    expr: &FieldExpr,
) -> Result<Vec<f32>, String> {
    if let FieldExpr::ConvertDomain { from, to, inner } = expr {
        if *to == domain && *from != *to {
            let src = eval_field_on_bmesh(ctx, mesh, *from, inner)?;
            let conv = match (*from, *to) {
                (AttributeDomain::Vertex, AttributeDomain::Face) => {
                    mesh.convert_vertex_attr_to_face(&src)
                }
                (AttributeDomain::Face, AttributeDomain::Vertex) => {
                    mesh.convert_face_attr_to_vertex(&src)
                }
                _ => src,
            };
            return Ok(attr_data_to_f32(&conv));
        }
    }
    let len = match domain {
        AttributeDomain::Vertex => mesh.verts.len(),
        AttributeDomain::Face => mesh.faces.len(),
    };
    let mut out = vec![0.0f32; len];
    match domain {
        AttributeDomain::Vertex => {
            let curv = if matches!(expr, FieldExpr::Curvature { .. }) {
                Some(mesh.to_render_mesh())
            } else {
                None
            };
            let _ = curv;
            for vid in mesh.vert_ids() {
                let i = vid.0 as usize;
                let v = mesh.vert(vid).unwrap();
                let pt = PointSample {
                    ordinal: i as u64,
                    position: v.pos,
                    normal: v.normal,
                    rotation: Mat4::IDENTITY,
                    scale: Vec3::ONE,
                    world_pos: ctx.host_world.transform_point(v.pos),
                    world_normal: world_normal_for(&ctx.host_world, v.normal),
                    curvature: vertex_discrete_curvature(mesh, vid),
                    face_id: 0,
                    bary: [1.0, 0.0, 0.0],
                    vert_ids: [vid.0, vid.0, vid.0],
                };
                out[i] = eval_field_f32_on_point(ctx, mesh, &pt, expr, domain)?;
            }
        }
        AttributeDomain::Face => {
            for fid in mesh.face_ids() {
                let i = fid.0 as usize;
                let f = mesh.face(fid).unwrap();
                let pos = mesh.face_centroid(fid);
                let pt = PointSample {
                    ordinal: i as u64,
                    position: pos,
                    normal: f.normal,
                    rotation: Mat4::IDENTITY,
                    scale: Vec3::ONE,
                    world_pos: ctx.host_world.transform_point(pos),
                    world_normal: world_normal_for(&ctx.host_world, f.normal),
                    curvature: 0.0,
                    face_id: fid.0,
                    bary: [1.0, 0.0, 0.0],
                    vert_ids: [0, 0, 0],
                };
                out[i] = eval_field_f32_on_point(ctx, mesh, &pt, expr, domain)?;
            }
        }
    }
    Ok(out)
}

fn eval_field_vec_on_bmesh(
    ctx: &mut EvalContext<'_>,
    mesh: &BMesh,
    domain: AttributeDomain,
    expr: &FieldExpr,
) -> Result<Vec<Vec3>, String> {
    let len = match domain {
        AttributeDomain::Vertex => mesh.verts.len(),
        AttributeDomain::Face => mesh.faces.len(),
    };
    let mut out = vec![Vec3::ZERO; len];
    match domain {
        AttributeDomain::Vertex => {
            for vid in mesh.vert_ids() {
                let i = vid.0 as usize;
                let v = mesh.vert(vid).unwrap();
                let pt = PointSample {
                    ordinal: i as u64,
                    position: v.pos,
                    normal: v.normal,
                    rotation: Mat4::IDENTITY,
                    scale: Vec3::ONE,
                    world_pos: ctx.host_world.transform_point(v.pos),
                    world_normal: world_normal_for(&ctx.host_world, v.normal),
                    curvature: vertex_discrete_curvature(mesh, vid),
                    face_id: 0,
                    bary: [1.0, 0.0, 0.0],
                    vert_ids: [vid.0, vid.0, vid.0],
                };
                out[i] = eval_field_vec_on_point(ctx, mesh, &pt, expr)?;
            }
        }
        AttributeDomain::Face => {
            for fid in mesh.face_ids() {
                let i = fid.0 as usize;
                let f = mesh.face(fid).unwrap();
                let pos = mesh.face_centroid(fid);
                let pt = PointSample {
                    ordinal: i as u64,
                    position: pos,
                    normal: f.normal,
                    rotation: Mat4::IDENTITY,
                    scale: Vec3::ONE,
                    world_pos: ctx.host_world.transform_point(pos),
                    world_normal: world_normal_for(&ctx.host_world, f.normal),
                    curvature: 0.0,
                    face_id: fid.0,
                    bary: [1.0, 0.0, 0.0],
                    vert_ids: [0, 0, 0],
                };
                out[i] = eval_field_vec_on_point(ctx, mesh, &pt, expr)?;
            }
        }
    }
    Ok(out)
}

fn eval_field_bool_on_bmesh(
    ctx: &mut EvalContext<'_>,
    mesh: &BMesh,
    domain: AttributeDomain,
    expr: &FieldExpr,
) -> Result<Vec<bool>, String> {
    let floats = eval_field_f32_on_bmesh(ctx, mesh, domain, expr)?;
    Ok(floats.into_iter().map(|v| v > 0.5).collect())
}

fn eval_field_f32_on_point(
    ctx: &mut EvalContext<'_>,
    mesh: &BMesh,
    pt: &PointSample,
    expr: &FieldExpr,
    current_domain: AttributeDomain,
) -> Result<f32, String> {
    match expr {
        FieldExpr::ConstFloat(v) => Ok(*v),
        FieldExpr::ConstBool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        FieldExpr::ConstVec(v) => Ok((v.x + v.y + v.z) / 3.0),
        FieldExpr::Position => Ok(pt.position.z),
        FieldExpr::Normal => Ok(pt.normal.z),
        FieldExpr::Curvature { absolute } => Ok(if *absolute {
            pt.curvature.abs()
        } else {
            pt.curvature
        }),
        FieldExpr::Slope => {
            let dot = pt.world_normal.dot(Vec3::Z).clamp(-1.0, 1.0);
            Ok(dot.acos().to_degrees())
        }
        FieldExpr::Noise {
            scale,
            octaves,
            seed,
            world_space,
            position,
        } => {
            let sc = eval_field_f32_on_point(ctx, mesh, pt, scale, current_domain)?.max(1e-5);
            let p = if let Some(pe) = position {
                eval_field_vec_on_point(ctx, mesh, pt, pe)?
            } else if *world_space {
                pt.world_pos
            } else {
                pt.position
            };
            Ok(fbm_noise_3d(p * sc, (*octaves).clamp(1, 8), *seed))
        }
        FieldExpr::Proximity { target } => ctx.proximity_distance(target, pt.world_pos),
        FieldExpr::NamedAttribute {
            name,
            domain,
            fallback,
        } => {
            if let Some(layer) = mesh.get_attribute(name, *domain) {
                let val = sample_attribute_on_point(layer, *domain, pt);
                Ok(match val {
                    AttributeValue::Float(f) => f,
                    AttributeValue::Int(i) => i as f32,
                    AttributeValue::Bool(b) => {
                        if b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    AttributeValue::Vector(v) => (v[0] + v[1] + v[2]) / 3.0,
                })
            } else if let Some(fb) = fallback {
                Ok(match fb {
                    AttributeValue::Float(f) => *f,
                    AttributeValue::Int(i) => *i as f32,
                    AttributeValue::Bool(b) => {
                        if *b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    AttributeValue::Vector(v) => (v[0] + v[1] + v[2]) / 3.0,
                })
            } else {
                Err(format!(
                    "Missing {:?} attribute '{name}' (provide a fallback or store the attribute first)",
                    domain
                ))
            }
        }
        FieldExpr::ConvertDomain { inner, .. } => {
            eval_field_f32_on_point(ctx, mesh, pt, inner, current_domain)
        }
        FieldExpr::Math { op, a, b } => {
            let va = eval_field_f32_on_point(ctx, mesh, pt, a, current_domain)?;
            let vb = eval_field_f32_on_point(ctx, mesh, pt, b, current_domain)?;
            Ok(eval_math_op(*op, va, vb))
        }
        FieldExpr::VecMath {
            op,
            a,
            b,
            scale,
            x,
            y,
            z,
        } => {
            let va = eval_field_vec_on_point(ctx, mesh, pt, a)?;
            let vb = eval_field_vec_on_point(ctx, mesh, pt, b)?;
            let sc = eval_field_f32_on_point(ctx, mesh, pt, scale, current_domain)?;
            let vx = match x {
                Some(e) => eval_field_f32_on_point(ctx, mesh, pt, e, current_domain)?,
                None => va.x,
            };
            let vy = match y {
                Some(e) => eval_field_f32_on_point(ctx, mesh, pt, e, current_domain)?,
                None => va.y,
            };
            let vz = match z {
                Some(e) => eval_field_f32_on_point(ctx, mesh, pt, e, current_domain)?,
                None => va.z,
            };
            match eval_vec_math_op(*op, va, vb, sc, vx, vy, vz) {
                VecMathRes::Scalar(s) => Ok(s),
                VecMathRes::Vec(v) => Ok(v.length()),
            }
        }
        FieldExpr::Compare { op, a, b, epsilon } => {
            let va = eval_field_f32_on_point(ctx, mesh, pt, a, current_domain)?;
            let vb = eval_field_f32_on_point(ctx, mesh, pt, b, current_domain)?;
            let hit = match op {
                CompareOp::Lt => va < vb,
                CompareOp::Lte => va <= vb,
                CompareOp::Gt => va > vb,
                CompareOp::Gte => va >= vb,
                CompareOp::Eq => (va - vb).abs() <= *epsilon,
                CompareOp::Neq => (va - vb).abs() > *epsilon,
                CompareOp::And => va > 0.5 && vb > 0.5,
                CompareOp::Or => va > 0.5 || vb > 0.5,
                CompareOp::Not => va <= 0.5,
            };
            Ok(if hit { 1.0 } else { 0.0 })
        }
        FieldExpr::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            clamp,
        } => {
            let v = eval_field_f32_on_point(ctx, mesh, pt, value, current_domain)?;
            let f0 = eval_field_f32_on_point(ctx, mesh, pt, from_min, current_domain)?;
            let f1 = eval_field_f32_on_point(ctx, mesh, pt, from_max, current_domain)?;
            let t0 = eval_field_f32_on_point(ctx, mesh, pt, to_min, current_domain)?;
            let t1 = eval_field_f32_on_point(ctx, mesh, pt, to_max, current_domain)?;
            let denom = f1 - f0;
            let mut t = if denom.abs() < 1e-8 {
                0.0
            } else {
                (v - f0) / denom
            };
            if *clamp {
                t = t.clamp(0.0, 1.0);
            }
            Ok(t0 + (t1 - t0) * t)
        }
        FieldExpr::RandomValue {
            min,
            max,
            seed,
            node_hash,
        } => {
            let lo = eval_field_f32_on_point(ctx, mesh, pt, min, current_domain)?;
            let hi = eval_field_f32_on_point(ctx, mesh, pt, max, current_domain)?;
            let u = hash_unit_f32((*seed as u64) ^ *node_hash, pt.ordinal, 7);
            Ok(lo + (hi - lo) * u)
        }
        FieldExpr::Selection { mode } => Ok(if mode == "none" { 0.0 } else { 1.0 }),
    }
}

fn eval_field_vec_on_point(
    ctx: &mut EvalContext<'_>,
    mesh: &BMesh,
    pt: &PointSample,
    expr: &FieldExpr,
) -> Result<Vec3, String> {
    match expr {
        FieldExpr::ConstVec(v) => Ok(*v),
        FieldExpr::ConstFloat(f) => Ok(splat3(*f)),
        FieldExpr::Position => Ok(pt.position),
        FieldExpr::Normal => Ok(pt.normal),
        FieldExpr::NamedAttribute {
            name,
            domain,
            fallback,
        } => {
            if let Some(layer) = mesh.get_attribute(name, *domain) {
                match sample_attribute_on_point(layer, *domain, pt) {
                    AttributeValue::Vector(v) => Ok(Vec3::from_array(v)),
                    AttributeValue::Float(f) => Ok(splat3(f)),
                    AttributeValue::Int(i) => Ok(splat3(i as f32)),
                    AttributeValue::Bool(b) => Ok(splat3(if b { 1.0 } else { 0.0 })),
                }
            } else if let Some(fb) = fallback {
                Ok(match fb {
                    AttributeValue::Vector(v) => Vec3::from_array(*v),
                    AttributeValue::Float(f) => splat3(*f),
                    AttributeValue::Int(i) => splat3(*i as f32),
                    AttributeValue::Bool(b) => splat3(if *b { 1.0 } else { 0.0 }),
                })
            } else {
                Err(format!("Missing {:?} attribute '{name}'", domain))
            }
        }
        FieldExpr::VecMath {
            op,
            a,
            b,
            scale,
            x,
            y,
            z,
        } => {
            let va = eval_field_vec_on_point(ctx, mesh, pt, a)?;
            let vb = eval_field_vec_on_point(ctx, mesh, pt, b)?;
            let sc = eval_field_f32_on_point(ctx, mesh, pt, scale, AttributeDomain::Vertex)?;
            let vx = match x {
                Some(e) => eval_field_f32_on_point(ctx, mesh, pt, e, AttributeDomain::Vertex)?,
                None => va.x,
            };
            let vy = match y {
                Some(e) => eval_field_f32_on_point(ctx, mesh, pt, e, AttributeDomain::Vertex)?,
                None => va.y,
            };
            let vz = match z {
                Some(e) => eval_field_f32_on_point(ctx, mesh, pt, e, AttributeDomain::Vertex)?,
                None => va.z,
            };
            match eval_vec_math_op(*op, va, vb, sc, vx, vy, vz) {
                VecMathRes::Vec(v) => Ok(v),
                VecMathRes::Scalar(s) => Ok(splat3(s)),
            }
        }
        other => {
            let s = eval_field_f32_on_point(ctx, mesh, pt, other, AttributeDomain::Vertex)?;
            Ok(splat3(s))
        }
    }
}

fn sample_attribute_on_point(
    layer: &AttributeData,
    domain: AttributeDomain,
    pt: &PointSample,
) -> AttributeValue {
    match domain {
        AttributeDomain::Face => layer.get(pt.face_id as usize),
        AttributeDomain::Vertex => {
            let [b0, b1, b2] = pt.bary;
            let [v0, v1, v2] = pt.vert_ids;
            match layer {
                AttributeData::Float(v) => {
                    let a = v.get(v0 as usize).copied().unwrap_or(0.0);
                    let b = v.get(v1 as usize).copied().unwrap_or(0.0);
                    let c = v.get(v2 as usize).copied().unwrap_or(0.0);
                    AttributeValue::Float(a * b0 + b * b1 + c * b2)
                }
                AttributeData::Vector(v) => {
                    let a = v.get(v0 as usize).copied().unwrap_or([0.0; 3]);
                    let b = v.get(v1 as usize).copied().unwrap_or([0.0; 3]);
                    let c = v.get(v2 as usize).copied().unwrap_or([0.0; 3]);
                    AttributeValue::Vector([
                        a[0] * b0 + b[0] * b1 + c[0] * b2,
                        a[1] * b0 + b[1] * b1 + c[1] * b2,
                        a[2] * b0 + b[2] * b1 + c[2] * b2,
                    ])
                }
                AttributeData::Int(_) | AttributeData::Bool(_) => layer.get(v0 as usize),
            }
        }
    }
}

// ---------- Point Distribution ----------

#[allow(clippy::too_many_arguments)]
fn distribute_points_on_faces(
    ctx: &mut EvalContext<'_>,
    node_id: &str,
    mesh: &BMesh,
    count: usize,
    seed: u64,
    min_normal_z: f32,
    allow_partial: bool,
    density_expr: Option<&FieldExpr>,
    selection_expr: Option<&FieldExpr>,
) -> Result<(Vec<PointSample>, Vec<String>), String> {
    if count == 0 {
        return Ok((Vec::new(), Vec::new()));
    }
    let rm = mesh.to_render_mesh();
    if rm.indices.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    struct TriCand {
        cdf: f32,
        local_pos: [Vec3; 3],
        local_n: Vec3,
        world_pos: [Vec3; 3],
        world_n: Vec3,
        curv: [f32; 3],
        face_id: u32,
        vert_ids: [u32; 3],
    }

    let mut tris = Vec::new();
    let mut total_area = 0.0f32;
    for (ti, idx) in rm.indices.as_chunks::<3>().0.iter().enumerate() {
        let lp = [0, 1, 2].map(|i| Vec3::from_array(rm.positions[idx[i] as usize]));
        let wp = lp.map(|p| ctx.host_world.transform_point(p));
        let w_cross = (wp[1] - wp[0]).cross(wp[2] - wp[0]);
        let area = w_cross.length() * 0.5;
        if area < 1e-9 {
            continue;
        }
        let world_n = w_cross.normalized_or(Vec3::Z);
        if world_n.z < min_normal_z {
            continue;
        }
        let local_n = (lp[1] - lp[0]).cross(lp[2] - lp[0]).normalized_or(Vec3::Z);
        let curv = [0, 1, 2].map(|i| rm.curvatures.get(idx[i] as usize).copied().unwrap_or(0.0));
        let face_id = rm.triangle_source_faces.get(ti).copied().unwrap_or(0);
        let vert_ids = [0, 1, 2].map(|i| {
            rm.source_vert_ids
                .get(idx[i] as usize)
                .copied()
                .unwrap_or(0)
        });
        total_area += area;
        tris.push(TriCand {
            cdf: total_area,
            local_pos: lp,
            local_n,
            world_pos: wp,
            world_n,
            curv,
            face_id,
            vert_ids,
        });
    }
    if tris.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    let node_hash = fnv1a_str(node_id);
    let max_attempts = (count.saturating_mul(24)).clamp(count, 250_000);
    let mut accepted = Vec::with_capacity(count.min(4096));
    let mut rejected = 0usize;

    for ordinal in 0..(max_attempts as u64) {
        if accepted.len() >= count {
            break;
        }
        let u_tri = hash_unit_f32(seed ^ node_hash, ordinal, 10);
        let u1 = hash_unit_f32(seed ^ node_hash, ordinal, 11);
        let u2 = hash_unit_f32(seed ^ node_hash, ordinal, 12);
        let u_acc = hash_unit_f32(seed ^ node_hash, ordinal, 13);

        let pick = u_tri * total_area;
        let tri = &tris[tris.partition_point(|t| t.cdf <= pick).min(tris.len() - 1)];
        let su1 = u1.sqrt();
        let b0 = 1.0 - su1;
        let b1 = su1 * (1.0 - u2);
        let b2 = su1 * u2;
        let local_pos = tri.local_pos[0] * b0 + tri.local_pos[1] * b1 + tri.local_pos[2] * b2;
        let world_pos = tri.world_pos[0] * b0 + tri.world_pos[1] * b1 + tri.world_pos[2] * b2;
        let curvature = tri.curv[0] * b0 + tri.curv[1] * b1 + tri.curv[2] * b2;

        let sample = PointSample {
            ordinal,
            position: local_pos,
            normal: tri.local_n,
            rotation: Mat4::IDENTITY,
            scale: Vec3::ONE,
            world_pos,
            world_normal: tri.world_n,
            curvature,
            face_id: tri.face_id,
            bary: [b0, b1, b2],
            vert_ids: tri.vert_ids,
        };

        // Hard exclusion first
        if let Some(sel) = selection_expr {
            let keep = eval_field_f32_on_point(ctx, mesh, &sample, sel, AttributeDomain::Vertex)?;
            if keep <= 0.5 {
                rejected += 1;
                continue;
            }
        }
        // Probabilistic density mask clamped to [0, 1]
        if let Some(dens) = density_expr {
            let prob = eval_field_f32_on_point(ctx, mesh, &sample, dens, AttributeDomain::Vertex)?
                .clamp(0.0, 1.0);
            if prob <= 0.0 || u_acc >= prob {
                rejected += 1;
                continue;
            }
        }
        accepted.push(sample);
    }

    let mut warnings = Vec::new();
    if accepted.len() < count {
        if !allow_partial {
            return Err(format!(
                "DistributePointsOnFaces '{node_id}': accepted {}/{count} points ({rejected} rejected); set allow_partial=true or relax masks",
                accepted.len()
            ));
        }
        warnings.push(format!(
            "DistributePointsOnFaces '{node_id}': accepted {}/{count} points ({rejected} rejected)",
            accepted.len()
        ));
    }
    Ok((accepted, warnings))
}

// ---------- Math, Noise, and Deterministic Hashing ----------

enum VecMathRes {
    Scalar(f32),
    Vec(Vec3),
}

fn eval_math_op(op: MathOp, a: f32, b: f32) -> f32 {
    let v = match op {
        MathOp::Add => a + b,
        MathOp::Sub => a - b,
        MathOp::Mul => a * b,
        MathOp::Div => {
            if b.abs() < 1e-8 {
                0.0
            } else {
                a / b
            }
        }
        MathOp::Min => a.min(b),
        MathOp::Max => a.max(b),
        MathOp::Abs => a.abs(),
        MathOp::Sin => a.sin(),
        MathOp::Cos => a.cos(),
        MathOp::Pow => a.powf(b),
        MathOp::Clamp => a.clamp(0.0, 1.0),
        MathOp::Floor => a.floor(),
        MathOp::Ceil => a.ceil(),
        MathOp::Round => a.round(),
        MathOp::Mod => {
            if b.abs() < 1e-8 {
                0.0
            } else {
                a.rem_euclid(b)
            }
        }
    };
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn eval_vec_math_op(
    op: VecMathOp,
    a: Vec3,
    b: Vec3,
    scale: f32,
    x: f32,
    y: f32,
    z: f32,
) -> VecMathRes {
    match op {
        VecMathOp::Add => VecMathRes::Vec(a + b),
        VecMathOp::Sub => VecMathRes::Vec(a - b),
        VecMathOp::Mul => VecMathRes::Vec(Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)),
        VecMathOp::Scale => VecMathRes::Vec(a * scale),
        VecMathOp::Dot => VecMathRes::Scalar(a.dot(b)),
        VecMathOp::Cross => VecMathRes::Vec(a.cross(b)),
        VecMathOp::Length => VecMathRes::Scalar(a.length()),
        VecMathOp::Normalize => VecMathRes::Vec(a.normalized_or(Vec3::Z)),
        VecMathOp::Combine => VecMathRes::Vec(Vec3::new(x, y, z)),
        VecMathOp::SeparateX => VecMathRes::Scalar(a.x),
        VecMathOp::SeparateY => VecMathRes::Scalar(a.y),
        VecMathOp::SeparateZ => VecMathRes::Scalar(a.z),
    }
}

fn field_const_f32(f: &FieldExpr) -> f32 {
    match f {
        FieldExpr::ConstFloat(v) => *v,
        FieldExpr::ConstBool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        FieldExpr::ConstVec(v) => v.x,
        _ => 0.0,
    }
}

fn field_const_vec(f: &FieldExpr) -> Vec3 {
    match f {
        FieldExpr::ConstVec(v) => *v,
        FieldExpr::ConstFloat(v) => splat3(*v),
        _ => Vec3::ZERO,
    }
}

fn attr_data_to_f32(data: &AttributeData) -> Vec<f32> {
    match data {
        AttributeData::Float(v) => v.clone(),
        AttributeData::Int(v) => v.iter().map(|&x| x as f32).collect(),
        AttributeData::Bool(v) => v.iter().map(|&b| if b { 1.0 } else { 0.0 }).collect(),
        AttributeData::Vector(v) => v.iter().map(|c| (c[0] + c[1] + c[2]) / 3.0).collect(),
    }
}

fn world_normal_for(world: &Mat4, local_n: Vec3) -> Vec3 {
    // Use inverse-transpose upper-left 3x3 to handle nonuniform scale & mirroring properly.
    let inv = world.inverse().unwrap_or(Mat4::IDENTITY);
    let c = inv.cols;
    let nx = c[0][0] * local_n.x + c[0][1] * local_n.y + c[0][2] * local_n.z;
    let ny = c[1][0] * local_n.x + c[1][1] * local_n.y + c[1][2] * local_n.z;
    let nz = c[2][0] * local_n.x + c[2][1] * local_n.y + c[2][2] * local_n.z;
    Vec3::new(nx, ny, nz).normalized_or(Vec3::Z)
}

fn align_basis_matrix(normal: Vec3, _axis: &str) -> Mat4 {
    let z = normal.normalized_or(Vec3::Z);
    let up_hint = if z.z.abs() < 0.99 { Vec3::Z } else { Vec3::X };
    let x = up_hint.cross(z).normalized_or(Vec3::X);
    let y = z.cross(x).normalized_or(Vec3::Y);
    Mat4 {
        cols: [
            [x.x, x.y, x.z, 0.0],
            [y.x, y.y, y.z, 0.0],
            [z.x, z.y, z.z, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    }
}

fn vertex_discrete_curvature(mesh: &BMesh, vid: mesh::bmesh::VertId) -> f32 {
    let Some(v) = mesh.vert(vid) else {
        return 0.0;
    };
    let mut sum = Vec3::ZERO;
    let mut cnt = 0.0f32;
    for &eid in &v.edges {
        if let Some(e) = mesh.edge(eid) {
            let other = if e.v1 == vid { e.v2 } else { e.v1 };
            if let Some(ov) = mesh.vert(other) {
                sum += ov.pos - v.pos;
                cnt += 1.0;
            }
        }
    }
    if cnt <= 0.0 {
        0.0
    } else {
        -(sum / cnt).dot(v.normal)
    }
}

fn fnv1a_str(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn mix_key(a: u64, b: u64) -> u64 {
    let mut x = a ^ b.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

pub fn hash_unit_f32(seed: u64, ordinal: u64, channel: u64) -> f32 {
    let h = mix_key(seed ^ channel.wrapping_mul(0x517c_c1b7_2722_0a95), ordinal);
    ((h >> 40) as f32) / 16_777_216.0
}

fn value_noise_3d(p: Vec3, seed: i32) -> f32 {
    let ix = p.x.floor() as i64;
    let iy = p.y.floor() as i64;
    let iz = p.z.floor() as i64;
    let fx = p.x - ix as f32;
    let fy = p.y - iy as f32;
    let fz = p.z - iz as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let corner = |dx: i64, dy: i64, dz: i64| -> f32 {
        let k = ((ix + dx) as u64).wrapping_mul(73856093)
            ^ ((iy + dy) as u64).wrapping_mul(19349663)
            ^ ((iz + dz) as u64).wrapping_mul(83492791)
            ^ (seed as u64).wrapping_mul(2654435761);
        hash_unit_f32(k, 0, 3)
    };
    let c000 = corner(0, 0, 0);
    let c100 = corner(1, 0, 0);
    let c010 = corner(0, 1, 0);
    let c110 = corner(1, 1, 0);
    let c001 = corner(0, 0, 1);
    let c101 = corner(1, 0, 1);
    let c011 = corner(0, 1, 1);
    let c111 = corner(1, 1, 1);
    let x00 = c000 + (c100 - c000) * ux;
    let x10 = c010 + (c110 - c010) * ux;
    let x01 = c001 + (c101 - c001) * ux;
    let x11 = c011 + (c111 - c011) * ux;
    let y0 = x00 + (x10 - x00) * uy;
    let y1 = x01 + (x11 - x01) * uy;
    y0 + (y1 - y0) * uz
}

fn fbm_noise_3d(p: Vec3, octaves: i32, seed: i32) -> f32 {
    let mut amp = 0.5f32;
    let mut freq = 1.0f32;
    let mut sum = 0.0f32;
    let mut norm = 0.0f32;
    for o in 0..octaves {
        sum += amp * value_noise_3d(p * freq, seed.wrapping_add(o * 101));
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    if norm > 0.0 {
        sum / norm
    } else {
        0.0
    }
}

fn point_triangle_dist_sq(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (p - a).length_sq();
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (p - b).length_sq();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (p - (a + ab * v)).length_sq();
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (p - c).length_sq();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (p - (a + ac * w)).length_sq();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (p - (b + (c - b) * w)).length_sq();
    }
    let denom = 1.0 / (va + vb + vc).max(1e-12);
    let v = vb * denom;
    let w = vc * denom;
    (p - (a + ab * v + ac * w)).length_sq()
}
