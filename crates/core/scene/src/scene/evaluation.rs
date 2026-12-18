use super::*;
use crate::geometry_graph::{evaluate_geometry_graph, EvalContext, EvaluatedGeometry};
use std::collections::HashSet;

impl Scene {
    pub(crate) fn evaluate_object_with_stack(
        &self,
        name: &str,
        stack: &HashSet<String>,
    ) -> Option<EvaluatedGeometry> {
        let obj = self.find_object(name)?;
        let mut eval = match &obj.data {
            ObjectData::Mesh { mesh } => {
                let mut m = mesh.clone();
                apply_shape_keys(&mut m);
                EvaluatedGeometry {
                    mesh: m,
                    instances: Vec::new(),
                    materials: Vec::new(),
                    warnings: Vec::new(),
                    error: None,
                }
            }
            ObjectData::Curve { curve } => {
                let mut m = curve.to_bmesh().ok()?;
                apply_shape_keys(&mut m);
                EvaluatedGeometry {
                    mesh: m,
                    instances: Vec::new(),
                    materials: Vec::new(),
                    warnings: Vec::new(),
                    error: None,
                }
            }
            ObjectData::Text { text } => {
                let mut m = text.to_bmesh().ok()?;
                apply_shape_keys(&mut m);
                EvaluatedGeometry {
                    mesh: m,
                    instances: Vec::new(),
                    materials: Vec::new(),
                    warnings: Vec::new(),
                    error: None,
                }
            }
            ObjectData::Instance { source } => {
                if stack.contains(source) {
                    return Some(EvaluatedGeometry {
                        mesh: BMesh::new(),
                        instances: Vec::new(),
                        materials: Vec::new(),
                        warnings: vec![format!("Instance cycle detected involving '{source}'")],
                        error: Some(format!("Instance cycle detected involving '{source}'")),
                    });
                }
                if !matches!(
                    self.find_object(source)?.data,
                    ObjectData::Mesh { .. } | ObjectData::Curve { .. } | ObjectData::Text { .. }
                ) {
                    return None;
                }
                let mut child_stack = stack.clone();
                child_stack.insert(source.clone());
                // Retrieve source evaluated geometry, then continue through THIS instance's own modifier stack.
                let mut src_eval = self.evaluate_object_with_stack(source, &child_stack)?;
                if src_eval.error.is_some() {
                    return Some(src_eval);
                }
                apply_shape_keys(&mut src_eval.mesh);
                src_eval
            }
            _ => return None,
        };

        // Step 2: Evaluate optional procedural geometry graph in host-local space.
        if let Some(ref binding) = obj.geometry_graph {
            if binding.enabled {
                let graph_res = match self.data.geometry_graphs.get(&binding.graph) {
                    None => Err(format!(
                        "Object '{name}': bound geometry graph '{}' not found",
                        binding.graph
                    )),
                    Some(def) => match self.cached_compiled_graph(&binding.graph, def) {
                        Err(err) => Err(err),
                        Ok(compiled) => {
                            let mut ctx = EvalContext::new(self, name, stack.clone());
                            evaluate_geometry_graph(
                                &mut ctx,
                                &binding.graph,
                                def,
                                &compiled,
                                &eval.mesh,
                                &binding.parameters,
                            )
                        }
                    },
                };
                match graph_res {
                    Ok(res) => eval = res,
                    Err(err) => {
                        // Never silently substitute the un-evaluated base placeholder mesh on error.
                        return Some(EvaluatedGeometry {
                            mesh: BMesh::new(),
                            instances: Vec::new(),
                            materials: Vec::new(),
                            warnings: vec![err.clone()],
                            error: Some(err),
                        });
                    }
                }
            }
        }

        // Step 3: Run existing enabled modifiers in order on the graph's (or instance's) mesh output.
        if obj.modifiers.is_empty() {
            return Some(eval);
        }
        let my_world = self.object_world_matrix(name);
        let my_world_inv = my_world.inverse().unwrap_or(Mat4::IDENTITY);
        let mesh_only_instances = eval.mesh.faces.is_empty() && !eval.instances.is_empty();
        for m in &obj.modifiers {
            if !m.is_enabled() {
                continue;
            }
            if mesh_only_instances {
                eval.warnings.push(
                    "Mesh modifier received only unrealized instances; insert RealizeInstances to deform copies".into(),
                );
                continue;
            }
            if let Modifier::Armature {
                armature: arm_name, ..
            } = m
            {
                if let Some(arm_obj) = self.find_object(arm_name) {
                    if let ObjectData::Armature { armature } = &arm_obj.data {
                        let arm_world = self.object_world_matrix(arm_name);
                        apply_armature_skinning(&mut eval.mesh, &my_world, armature, &arm_world);
                    }
                }
            } else {
                eval.mesh =
                    evaluate_modifiers(&eval.mesh, std::slice::from_ref(m), |target_name| {
                        let target_obj = self.find_object(target_name)?;
                        let t_base: BMesh = match &target_obj.data {
                            ObjectData::Mesh { mesh: t_mesh } => t_mesh.clone(),
                            ObjectData::Curve { curve } => curve.to_bmesh().ok()?,
                            ObjectData::Text { text } => text.to_bmesh().ok()?,
                            _ => return None,
                        };
                        let mut eval_t =
                            evaluate_modifiers(&t_base, &target_obj.modifiers, |_| None);
                        let rel_xf = my_world_inv * self.object_world_matrix(target_name);
                        eval_t.transform_all(&rel_xf);
                        Some(eval_t)
                    });
            }
        }
        Some(eval)
    }

    pub(super) fn evaluate_uncached(&self, name: &str) -> Option<EvaluatedGeometry> {
        let mut stack = HashSet::new();
        stack.insert(name.to_string());
        self.evaluate_object_with_stack(name, &stack)
    }
}
