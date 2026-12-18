//! Scene-level authoring, validation, inspection, and baking operations for procedural geometry graphs.

use super::*;
use crate::geometry_graph::{
    evaluate_geometry_graph, EvalContext, EvaluatedGeometry, GeometryGraph, GeometryGraphBinding,
    ParamValue,
};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeometryInspection {
    pub object: Option<String>,
    pub graph: String,
    pub version: u32,
    pub revision: u64,
    pub parameters: Vec<crate::geometry_graph::GraphParameter>,
    pub referenced_objects: Vec<String>,
    pub referenced_graphs: Vec<String>,
    pub uses_world_space: bool,
    pub vert_count: usize,
    pub face_count: usize,
    pub instance_count: usize,
    pub estimated_realized_verts: usize,
    pub estimated_realized_faces: usize,
    pub world_aabb: Option<[[f32; 3]; 2]>,
    pub vertex_attributes: Vec<String>,
    pub face_attributes: Vec<String>,
    pub warnings: Vec<String>,
}

impl Scene {
    /// Atomically validates and creates or replaces a named GeometryGraph definition.
    /// Also validates all existing objects bound to this graph so a broken edit never commits.
    /// Computes the world-space AABB of an object including both its evaluated mesh and generated instances.
    pub fn object_world_aabb(&self, name: &str) -> Option<Aabb> {
        let eval = self.evaluated_geometry(name)?;
        let world = self.object_world_matrix(name);
        let mut aabb = Aabb::empty();
        for vid in eval.mesh.vert_ids() {
            if let Some(v) = eval.mesh.vert(vid) {
                aabb.expand_point(world.transform_point(v.pos));
            }
        }
        let mut proto_bounds: HashMap<&str, Option<Aabb>> = HashMap::new();
        for inst in &eval.instances {
            let local_b = *proto_bounds.entry(inst.source.as_str()).or_insert_with(|| {
                let m = self.evaluated_mesh(&inst.source)?;
                let mut b = Aabb::empty();
                for vid in m.vert_ids() {
                    if let Some(v) = m.vert(vid) {
                        b.expand_point(v.pos);
                    }
                }
                b.is_valid().then_some(b)
            });
            if let Some(lb) = local_b {
                let m = world * inst.matrix();
                for x in [lb.min.x, lb.max.x] {
                    for y in [lb.min.y, lb.max.y] {
                        for z in [lb.min.z, lb.max.z] {
                            aabb.expand_point(m.transform_point(Vec3::new(x, y, z)));
                        }
                    }
                }
            }
        }
        aabb.is_valid().then_some(aabb)
    }

    pub fn set_geometry_graph(
        &mut self,
        name: &str,
        mut graph: GeometryGraph,
    ) -> Result<u64, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Graph name cannot be empty".into());
        }
        let next_rev = self
            .data
            .geometry_graphs
            .get(name)
            .map_or(1, |g| g.revision.saturating_add(1));
        graph.revision = next_rev;
        let compiled = graph.validate_and_compile(name)?;

        // Check subgraph cycles and missing subgraph references on a candidate clone
        let mut candidate = Scene::new();
        candidate.data = self.data.clone();
        candidate.disable_history();
        candidate
            .data
            .geometry_graphs
            .insert(name.to_string(), graph.clone());

        // Validate subgraph references exist and have no cycles
        check_graph_cycles(&candidate, name, &mut Vec::new())?;

        // Collect this graph and any graphs that transitively reference it via GroupReference
        let mut affected_graphs: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        affected_graphs.insert(name.to_string());
        let mut expanded = true;
        while expanded {
            expanded = false;
            for (g_name, g_def) in &candidate.data.geometry_graphs {
                if affected_graphs.contains(g_name) {
                    continue;
                }
                let refs_affected = g_def.nodes.iter().any(|n| {
                    matches!(
                        &n.kind,
                        crate::geometry_graph::GeoNodeKind::GroupReference { graph, .. }
                            if affected_graphs.contains(graph)
                    )
                });
                if refs_affected {
                    affected_graphs.insert(g_name.clone());
                    expanded = true;
                }
            }
        }

        // Validate only objects bound to the changed graph or graphs transitively referencing it
        let bound_hosts: Vec<String> = candidate
            .data
            .objects
            .iter()
            .filter_map(|o| {
                o.geometry_graph
                    .as_ref()
                    .filter(|b| b.enabled && affected_graphs.contains(&b.graph))
                    .map(|_| o.name.clone())
            })
            .collect();
        for host in &bound_hosts {
            candidate.validate_object_graph(host)?;
        }
        let _ = compiled;

        self.push_undo(format!("set_geometry_graph:{name}"));
        self.data.geometry_graphs.insert(name.to_string(), graph);
        self.evict_with_dependents(&bound_hosts);
        Ok(next_rev)
    }

    /// Duplicates an existing GeometryGraph under a new independent name.
    pub fn duplicate_geometry_graph(
        &mut self,
        source: &str,
        new_name: &str,
    ) -> Result<u64, String> {
        let new_name = new_name.trim();
        if new_name.is_empty() {
            return Err("New graph name cannot be empty".into());
        }
        if self.data.geometry_graphs.contains_key(new_name) {
            return Err(format!("Geometry graph '{new_name}' already exists"));
        }
        let mut copy = self
            .data
            .geometry_graphs
            .get(source)
            .ok_or_else(|| format!("Geometry graph '{source}' not found"))?
            .clone();
        copy.revision = 1;
        self.push_undo(format!("duplicate_geometry_graph:{new_name}"));
        self.data.geometry_graphs.insert(new_name.to_string(), copy);
        Ok(1)
    }

    /// Attaches, replaces, or detaches a GeometryGraph binding on a mesh host object.
    pub fn bind_geometry_graph(
        &mut self,
        object: &str,
        graph: Option<&str>,
        parameters: Option<BTreeMap<String, ParamValue>>,
        enabled: Option<bool>,
    ) -> Result<Option<GeometryGraphBinding>, String> {
        let obj = self
            .find_object(object)
            .ok_or_else(|| format!("Object '{object}' not found"))?;
        if !matches!(obj.data, ObjectData::Mesh { .. }) {
            return Err(format!(
                "Object '{object}' must be a Mesh to bind a geometry graph"
            ));
        }

        let next_binding = match graph {
            None => None,
            Some(gname) => {
                let def = self
                    .data
                    .geometry_graphs
                    .get(gname)
                    .ok_or_else(|| format!("Geometry graph '{gname}' not found"))?;
                let mut overrides = parameters.unwrap_or_default();
                validate_parameter_overrides(gname, def, &mut overrides)?;
                Some(GeometryGraphBinding {
                    graph: gname.to_string(),
                    enabled: enabled.unwrap_or(true),
                    parameters: overrides,
                })
            }
        };

        // Validate on a disposable snapshot before committing
        if next_binding.is_some() {
            let mut candidate = Scene::new();
            candidate.data = self.data.clone();
            candidate.disable_history();
            candidate.find_object_mut(object).unwrap().geometry_graph = next_binding.clone();
            candidate.validate_object_graph(object)?;
        }

        self.push_undo(format!("bind_geometry_graph:{object}"));
        self.find_object_mut(object).unwrap().geometry_graph = next_binding.clone();
        self.evict_with_dependents(&[object.to_string()]);
        Ok(next_binding)
    }

    /// Updates one or more exposed parameter overrides on a bound host in one undo step.
    pub fn set_geometry_parameters(
        &mut self,
        object: &str,
        updates: BTreeMap<String, ParamValue>,
    ) -> Result<GeometryGraphBinding, String> {
        let obj = self
            .find_object(object)
            .ok_or_else(|| format!("Object '{object}' not found"))?;
        let mut binding = obj
            .geometry_graph
            .clone()
            .ok_or_else(|| format!("Object '{object}' has no bound geometry graph"))?;
        let def = self
            .data
            .geometry_graphs
            .get(&binding.graph)
            .ok_or_else(|| format!("Bound geometry graph '{}' not found", binding.graph))?;

        let mut merged = binding.parameters.clone();
        for (k, v) in updates {
            merged.insert(k, v);
        }
        validate_parameter_overrides(&binding.graph, def, &mut merged)?;
        binding.parameters = merged;

        // Validate evaluation on disposable snapshot before committing
        let mut candidate = Scene::new();
        candidate.data = self.data.clone();
        candidate.disable_history();
        candidate.find_object_mut(object).unwrap().geometry_graph = Some(binding.clone());
        candidate.validate_object_graph(object)?;

        self.push_undo(format!("set_geometry_parameters:{object}"));
        self.find_object_mut(object).unwrap().geometry_graph = Some(binding.clone());
        self.evict_with_dependents(&[object.to_string()]);
        Ok(binding)
    }

    /// Read-only inspection of a geometry graph or bound host object without mutating scene state.
    pub fn inspect_geometry_graph(
        &self,
        object: Option<&str>,
        graph_name: Option<&str>,
    ) -> Result<GeometryInspection, String> {
        let (resolved_graph_name, overrides, host_name) = if let Some(obj_name) = object {
            let obj = self
                .find_object(obj_name)
                .ok_or_else(|| format!("Object '{obj_name}' not found"))?;
            let binding = obj
                .geometry_graph
                .as_ref()
                .ok_or_else(|| format!("Object '{obj_name}' has no bound geometry graph"))?;
            (
                binding.graph.clone(),
                binding.parameters.clone(),
                Some(obj_name),
            )
        } else if let Some(gname) = graph_name {
            (gname.to_string(), BTreeMap::new(), None)
        } else {
            return Err("Provide either 'object' or 'graph' to inspect".into());
        };

        let def = self
            .data
            .geometry_graphs
            .get(&resolved_graph_name)
            .ok_or_else(|| format!("Geometry graph '{resolved_graph_name}' not found"))?;
        let compiled = def.validate_and_compile(&resolved_graph_name)?;

        let eval = if let Some(h) = host_name {
            self.evaluated_geometry_checked(h)?
        } else {
            let mut ctx = EvalContext::new(self, "", HashSet::new());
            evaluate_geometry_graph(
                &mut ctx,
                &resolved_graph_name,
                def,
                &compiled,
                &BMesh::new(),
                &overrides,
            )?
        };

        let (est_v, est_f) = self.estimate_realized_counts(&eval);
        let world_aabb = host_name.and_then(|h| {
            self.object_world_aabb(h)
                .map(|b| [b.min.to_array(), b.max.to_array()])
        });
        let vertex_attributes: Vec<String> = eval.mesh.attributes.vertex.keys().cloned().collect();
        let face_attributes: Vec<String> = eval.mesh.attributes.face.keys().cloned().collect();

        Ok(GeometryInspection {
            object: host_name.map(str::to_string),
            graph: resolved_graph_name,
            version: def.version,
            revision: def.revision,
            parameters: def.parameters.clone(),
            referenced_objects: compiled.referenced_objects.into_iter().collect(),
            referenced_graphs: compiled.referenced_graphs.into_iter().collect(),
            uses_world_space: compiled.uses_world_space,
            vert_count: eval.mesh.vert_ids().len(),
            face_count: eval.mesh.face_ids().len(),
            instance_count: eval.instances.len(),
            estimated_realized_verts: est_v,
            estimated_realized_faces: est_f,
            world_aabb,
            vertex_attributes,
            face_attributes,
            warnings: eval.warnings,
        })
    }

    /// Bakes a bound host's procedural output into either a new editable Mesh object ("mesh")
    /// or a collection of linked Instance objects ("instances") in one undo step,
    /// preserving the original procedural host by default.
    pub fn bake_geometry_graph(
        &mut self,
        object: &str,
        mode: &str,
        new_name: Option<&str>,
    ) -> Result<Vec<String>, String> {
        let host = self
            .find_object(object)
            .ok_or_else(|| format!("Object '{object}' not found"))?
            .clone();
        let eval = self.evaluated_geometry_checked(object)?;

        match mode {
            "mesh" => {
                let base_mats = if !eval.materials.is_empty() {
                    eval.materials.clone()
                } else {
                    host.materials.clone()
                };
                let (combined, combined_materials) =
                    crate::geometry_graph::realize_instances_into_mesh(
                        &eval.mesh,
                        &base_mats,
                        &eval.instances,
                        |source| {
                            let src_eval = self.evaluated_geometry_checked(source)?;
                            let src_mats = if !src_eval.materials.is_empty() {
                                src_eval.materials
                            } else {
                                self.find_object(source)
                                    .map(|o| o.materials.clone())
                                    .unwrap_or_default()
                            };
                            Ok((src_eval.mesh, src_mats))
                        },
                    )?;
                let baked_name = self.unique_name(new_name.unwrap_or(&format!("{object}_Baked")));
                self.push_undo(format!("bake_geometry_graph:{object}"));
                self.data.objects.push(SceneObject {
                    name: baked_name.clone(),
                    data: ObjectData::Mesh { mesh: combined },
                    parent: host.parent.clone(),
                    location: host.location,
                    rotation_deg: host.rotation_deg,
                    scale: host.scale,
                    visible: true,
                    modifiers: Vec::new(),
                    materials: combined_materials,
                    geometry_graph: None,
                });
                self.data.active_object = Some(baked_name.clone());
                self.data.selected_objects = vec![baked_name.clone()];
                self.evict_with_dependents(&[baked_name.clone()]);
                Ok(vec![baked_name])
            }
            "instances" => {
                if eval.instances.is_empty() {
                    return Err(format!(
                        "Object '{object}' has no generated instances to materialize"
                    ));
                }
                let col_name = new_name
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{object}_Instances"));
                if self.data.collections.contains_key(&col_name) {
                    return Err(format!(
                        "Collection '{col_name}' already exists; choose a different new_name"
                    ));
                }
                let host_world = self.object_world_matrix(object);
                // Prepare ALL objects before mutating or pushing undo so failures are atomic.
                let mut prepared = Vec::with_capacity(eval.instances.len());
                let mut created = Vec::with_capacity(eval.instances.len());
                let mut reserved_names: HashSet<String> =
                    self.data.objects.iter().map(|o| o.name.clone()).collect();
                for (i, inst) in eval.instances.iter().enumerate() {
                    let mut proto = crate::placement::instance(self, &inst.source)?;
                    let world_m = host_world * inst.matrix();
                    let (t, r, s) = decompose_trs(&world_m);
                    let base = format!("{col_name}_{:04}", i + 1);
                    let mut candidate = base.clone();
                    let mut suffix = 1usize;
                    while !reserved_names.insert(candidate.clone()) {
                        candidate = format!("{base}.{suffix:03}");
                        suffix += 1;
                    }
                    proto.name = candidate.clone();
                    proto.location = t.to_array();
                    proto.rotation_deg = r.to_array();
                    proto.scale = s.to_array();
                    proto.visible = true;
                    created.push(candidate);
                    prepared.push(proto);
                }
                self.push_undo(format!("bake_geometry_instances:{object}"));
                self.data.objects.extend(prepared);
                self.data.collections.insert(col_name, created.clone());
                self.evict_with_dependents(&created);
                Ok(created)
            }
            other => Err(format!(
                "Unsupported bake mode '{other}' (expected 'mesh' or 'instances')"
            )),
        }
    }

    pub(crate) fn validate_object_graph(&self, name: &str) -> Result<(), String> {
        check_object_dependency_cycles(self, name, &mut Vec::new())?;
        let obj = self
            .find_object(name)
            .ok_or_else(|| format!("Object '{name}' not found"))?;
        let Some(ref binding) = obj.geometry_graph else {
            return Ok(());
        };
        if !binding.enabled {
            return Ok(());
        }
        let def = self
            .data
            .geometry_graphs
            .get(&binding.graph)
            .ok_or_else(|| format!("Geometry graph '{}' not found", binding.graph))?;
        let compiled = def.validate_and_compile(&binding.graph)?;
        let base_mesh = match &obj.data {
            ObjectData::Mesh { mesh } => {
                let mut m = mesh.clone();
                apply_shape_keys(&mut m);
                m
            }
            _ => return Err(format!("Object '{name}' is not a mesh host")),
        };
        let mut stack = HashSet::new();
        stack.insert(name.to_string());
        let mut ctx = EvalContext::new(self, name, stack);
        let _ = evaluate_geometry_graph(
            &mut ctx,
            &binding.graph,
            def,
            &compiled,
            &base_mesh,
            &binding.parameters,
        )?;
        Ok(())
    }

    pub(crate) fn estimate_realized_counts(&self, eval: &EvaluatedGeometry) -> (usize, usize) {
        let mut v = eval.mesh.vert_ids().len();
        let mut f = eval.mesh.face_ids().len();
        let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
        for inst in &eval.instances {
            let (iv, ifc) = *counts.entry(inst.source.as_str()).or_insert_with(|| {
                self.evaluated_mesh(&inst.source)
                    .map(|m| (m.vert_ids().len(), m.face_ids().len()))
                    .unwrap_or((0, 0))
            });
            v = v.saturating_add(iv);
            f = f.saturating_add(ifc);
        }
        (v, f)
    }
}

fn check_graph_cycles(scene: &Scene, name: &str, stack: &mut Vec<String>) -> Result<(), String> {
    if stack.iter().any(|g| g == name) {
        return Err(format!(
            "Subgraph cycle detected: {} -> {name}",
            stack.join(" -> ")
        ));
    }
    let def = scene
        .data
        .geometry_graphs
        .get(name)
        .ok_or_else(|| format!("Referenced subgraph '{name}' not found"))?;
    let compiled = def.validate_and_compile(name)?;
    stack.push(name.to_string());
    for sub in &compiled.referenced_graphs {
        check_graph_cycles(scene, sub, stack)?;
    }
    stack.pop();
    Ok(())
}

fn validate_parameter_overrides(
    graph_name: &str,
    def: &GeometryGraph,
    overrides: &mut BTreeMap<String, ParamValue>,
) -> Result<(), String> {
    for (k, v) in overrides.iter() {
        let param = def
            .parameters
            .iter()
            .find(|p| p.id == *k)
            .ok_or_else(|| format!("Graph '{graph_name}' has no exposed parameter '{k}'"))?;
        if !v.is_finite() {
            return Err(format!("Parameter '{k}' value must be finite"));
        }
        // Allow Int <-> Float coercion for ergonomic JSON inputs
        let compatible = match (param.default.param_type(), v.param_type()) {
            (a, b) if a == b => true,
            (crate::geometry_graph::ParamType::Float, crate::geometry_graph::ParamType::Int)
            | (crate::geometry_graph::ParamType::Int, crate::geometry_graph::ParamType::Float) => {
                true
            }
            _ => false,
        };
        if !compatible {
            return Err(format!(
                "Parameter '{k}' expects {:?}, got {:?}",
                param.default.param_type(),
                v.param_type()
            ));
        }
    }
    Ok(())
}

fn decompose_trs(m: &Mat4) -> (Vec3, Vec3, Vec3) {
    let t = Vec3::new(m.cols[3][0], m.cols[3][1], m.cols[3][2]);
    let cx = Vec3::new(m.cols[0][0], m.cols[0][1], m.cols[0][2]);
    let cy = Vec3::new(m.cols[1][0], m.cols[1][1], m.cols[1][2]);
    let cz = Vec3::new(m.cols[2][0], m.cols[2][1], m.cols[2][2]);
    let sx = cx.length().max(1e-6);
    let sy = cy.length().max(1e-6);
    let sz = cz.length().max(1e-6);
    let rx = cx / sx;
    let ry = cy / sy;
    let rz = cz / sz;
    // XYZ Euler extraction matching Mat4::compose_trs (Rz * Ry * Rx)
    let pitch = (-rx.z).clamp(-1.0, 1.0).asin();
    let (roll, yaw) = if pitch.cos().abs() > 1e-5 {
        (ry.z.atan2(rz.z), rx.y.atan2(rx.x))
    } else {
        (0.0, (-ry.x).atan2(ry.y))
    };
    (
        t,
        Vec3::new(roll.to_degrees(), pitch.to_degrees(), yaw.to_degrees()),
        Vec3::new(sx, sy, sz),
    )
}

fn check_object_dependency_cycles(
    scene: &Scene,
    name: &str,
    stack: &mut Vec<String>,
) -> Result<(), String> {
    if stack.iter().any(|o| o == name) {
        return Err(format!(
            "Object dependency cycle detected: {} -> {name}",
            stack.join(" -> ")
        ));
    }
    let Some(obj) = scene.find_object(name) else {
        return Ok(());
    };
    stack.push(name.to_string());
    if let ObjectData::Instance { source } = &obj.data {
        check_object_dependency_cycles(scene, source, stack)?;
    }
    if let Some(ref binding) = obj.geometry_graph {
        if binding.enabled {
            if let Some(def) = scene.data.geometry_graphs.get(&binding.graph) {
                if let Ok(compiled) = def.validate_and_compile(&binding.graph) {
                    for dep in &compiled.referenced_objects {
                        check_object_dependency_cycles(scene, dep, stack)?;
                    }
                    // Also follow referenced objects inside subgraphs
                    let mut seen_graphs = std::collections::HashSet::new();
                    let mut gq: Vec<String> = compiled.referenced_graphs.into_iter().collect();
                    while let Some(gn) = gq.pop() {
                        if !seen_graphs.insert(gn.clone()) {
                            continue;
                        }
                        if let Some(sub) = scene.data.geometry_graphs.get(&gn) {
                            if let Ok(sc) = sub.validate_and_compile(&gn) {
                                for dep in &sc.referenced_objects {
                                    check_object_dependency_cycles(scene, dep, stack)?;
                                }
                                gq.extend(sc.referenced_graphs);
                            }
                        }
                    }
                }
            }
        }
    }
    for m in &obj.modifiers {
        match m {
            Modifier::Boolean { target_object, .. } => {
                check_object_dependency_cycles(scene, target_object, stack)?;
            }
            Modifier::Armature { armature, .. } => {
                check_object_dependency_cycles(scene, armature, stack)?;
            }
            _ => {}
        }
    }
    stack.pop();
    Ok(())
}
