use super::*;
use crate::geometry_graph::{
    CompiledGeometryGraph, EvaluatedGeometry, GeneratedInstance, GeometryGraph,
};
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
pub(crate) struct EvalCache {
    index: Mutex<HashMap<String, usize>>,
    entries: Mutex<HashMap<String, Arc<Entry>>>,
    compiled_graphs: Mutex<HashMap<(String, u64), Arc<CompiledGeometryGraph>>>,
}
struct Entry {
    inputs: Inputs,
    modifiers: Vec<Modifier>,
    mesh: BMesh,
    instances: Vec<GeneratedInstance>,
    materials: Vec<String>,
    warnings: Vec<String>,
    error: Option<String>,
    render: OnceLock<Arc<RenderMesh>>,
}

// Retaining the input handles makes Arc identity a reliable generation token even
// across direct public field mutations, undo, and allocator address reuse.
#[derive(Default)]
struct Inputs {
    meshes: Vec<BMesh>,
    parameters: Vec<u8>,
}
impl Inputs {
    fn add(&mut self, value: impl Serialize) {
        serde_json::to_writer(&mut self.parameters, &value).expect("scene parameters");
        self.parameters.push(0);
    }
    fn geometry(&mut self, obj: &SceneObject) {
        match &obj.data {
            ObjectData::Mesh { mesh } => self.meshes.push(mesh.clone()),
            data => self.add(data),
        }
    }
    fn matches(&self, other: &Self) -> bool {
        self.parameters == other.parameters
            && self.meshes.len() == other.meshes.len()
            && self
                .meshes
                .iter()
                .zip(&other.meshes)
                .all(|(a, b)| a.shares_storage(b))
    }
}
impl Scene {
    pub(super) fn evict(&mut self, name: &str) {
        self.evict_with_dependents(&[name.to_string()]);
    }

    /// Invalidates only `roots` and any objects that transitively depend on them
    /// (via `geometry_graph`, `Instance { source }`, or modifier targets), preserving
    /// unrelated cached `Arc<RenderMesh>` instances.
    pub(crate) fn evict_with_dependents(&mut self, roots: &[String]) {
        let mut to_evict: HashSet<String> = roots.iter().cloned().collect();
        let mut changed = true;
        while changed {
            changed = false;
            for obj in &self.data.objects {
                if to_evict.contains(&obj.name) {
                    continue;
                }
                let mut depends = false;
                if let ObjectData::Instance { source } = &obj.data {
                    if to_evict.contains(source) {
                        depends = true;
                    }
                }
                if !depends {
                    for m in &obj.modifiers {
                        let target = match m {
                            Modifier::Boolean { target_object, .. } => Some(target_object),
                            Modifier::Armature { armature, .. } => Some(armature),
                            _ => None,
                        };
                        if target.is_some_and(|t| to_evict.contains(t)) {
                            depends = true;
                            break;
                        }
                    }
                }
                if !depends {
                    if let Some(ref binding) = obj.geometry_graph {
                        if let Some(def) = self.data.geometry_graphs.get(&binding.graph) {
                            if let Ok(compiled) = self.cached_compiled_graph(&binding.graph, def) {
                                if compiled
                                    .referenced_objects
                                    .iter()
                                    .any(|r| to_evict.contains(r))
                                {
                                    depends = true;
                                }
                            }
                        }
                    }
                }
                if depends {
                    to_evict.insert(obj.name.clone());
                    changed = true;
                }
            }
        }
        let entries = self.cache.entries.get_mut().unwrap();
        for name in &to_evict {
            entries.remove(name);
        }
        self.cache.index.get_mut().unwrap().clear();
    }

    pub(crate) fn cached_compiled_graph(
        &self,
        graph_name: &str,
        def: &GeometryGraph,
    ) -> Result<Arc<CompiledGeometryGraph>, String> {
        let key = (graph_name.to_string(), def.revision);
        if let Some(hit) = self.cache.compiled_graphs.lock().unwrap().get(&key) {
            return Ok(hit.clone());
        }
        let compiled = Arc::new(def.validate_and_compile(graph_name)?);
        let mut map = self.cache.compiled_graphs.lock().unwrap();
        map.retain(|(name, rev), _| {
            self.data
                .geometry_graphs
                .get(name)
                .is_some_and(|g| g.revision == *rev)
        });
        map.insert(key, compiled.clone());
        Ok(compiled)
    }

    pub(crate) fn object_index(&self, name: &str) -> Option<usize> {
        let mut index = self.cache.index.lock().unwrap();
        let objects = &self.data.objects;
        if let Some(&i) = index.get(name) {
            if objects.get(i).is_some_and(|o| o.name == name) {
                return Some(i);
            }
        }
        // SceneData is public. Repair the index after external reorder or rename.
        if index.len() <= objects.len() {
            for (i, obj) in objects.iter().enumerate().skip(index.len()) {
                index.insert(obj.name.clone(), i);
            }
            if let Some(&i) = index.get(name) {
                if objects.get(i).is_some_and(|o| o.name == name) {
                    return Some(i);
                }
            }
        }
        let i = objects.iter().position(|o| o.name == name)?;
        index.insert(name.to_owned(), i);
        Some(i)
    }

    fn entry(&self, name: &str) -> Option<Arc<Entry>> {
        let mut visited = HashSet::new();
        self.entry_with_stack(name, &mut visited)
    }

    fn entry_with_stack(&self, name: &str, visited: &mut HashSet<String>) -> Option<Arc<Entry>> {
        if !visited.insert(name.to_string()) {
            return None;
        }
        let res = self.entry_inner(name, visited);
        visited.remove(name);
        res
    }

    fn entry_inner(&self, name: &str, visited: &mut HashSet<String>) -> Option<Arc<Entry>> {
        let obj = self.find_object(name)?;
        let mut inputs = Inputs::default();
        match &obj.data {
            ObjectData::Instance { source } => {
                if !matches!(
                    self.find_object(source)?.data,
                    ObjectData::Mesh { .. } | ObjectData::Curve { .. } | ObjectData::Text { .. }
                ) {
                    return None;
                }
                let base = self.entry_with_stack(source, visited)?;
                if obj.modifiers.is_empty() && base.mesh.shape_keys.is_empty() {
                    return Some(base);
                }
                inputs.meshes.push(base.mesh.clone());
                inputs.add(&base.instances);
                inputs.add(&base.error);
                inputs.geometry(obj);
            }
            ObjectData::Mesh { .. } | ObjectData::Curve { .. } | ObjectData::Text { .. } => {
                inputs.geometry(obj)
            }
            _ => return None,
        }

        // Track procedural geometry graph binding, cached compiled revision, subgraphs,
        // and TRANSITIVE evaluated outputs of referenced objects!
        if let Some(ref binding) = obj.geometry_graph {
            inputs.add(binding);
            inputs.add(&obj.materials);
            if binding.enabled {
                if let Some(def) = self.data.geometry_graphs.get(&binding.graph) {
                    inputs.add(def.revision);
                    if let Ok(compiled) = self.cached_compiled_graph(&binding.graph, def) {
                        let mut seen_graphs = HashSet::new();
                        let mut uses_world_space = compiled.uses_world_space;
                        let mut ref_objs: Vec<String> =
                            compiled.referenced_objects.iter().cloned().collect();
                        let mut gq: Vec<String> =
                            compiled.referenced_graphs.iter().cloned().collect();
                        while let Some(sub_name) = gq.pop() {
                            if !seen_graphs.insert(sub_name.clone()) {
                                continue;
                            }
                            if let Some(sub_def) = self.data.geometry_graphs.get(&sub_name) {
                                inputs.add(&sub_name);
                                inputs.add(sub_def.revision);
                                if let Ok(sc) = self.cached_compiled_graph(&sub_name, sub_def) {
                                    uses_world_space |= sc.uses_world_space;
                                    ref_objs.extend(sc.referenced_objects.iter().cloned());
                                    gq.extend(sc.referenced_graphs.iter().cloned());
                                }
                            }
                        }
                        if uses_world_space {
                            inputs.add(self.object_world_matrix(name).cols);
                        }
                        ref_objs.sort();
                        ref_objs.dedup();
                        for ref_obj in &ref_objs {
                            if let Some(other) = self.find_object(ref_obj) {
                                inputs.add(self.object_world_matrix(ref_obj).cols);
                                inputs.add(&other.materials);
                                // Capture evaluated output of dependency so transitive chains
                                // (A -> B -> C) automatically invalidate C when A changes!
                                if let Some(dep_entry) = self.entry_with_stack(ref_obj, visited) {
                                    inputs.meshes.push(dep_entry.mesh.clone());
                                    inputs.add(&dep_entry.instances);
                                    inputs.add(&dep_entry.materials);
                                    inputs.add(&dep_entry.error);
                                } else {
                                    inputs.geometry(other);
                                }
                            } else {
                                inputs.add(("missing", ref_obj));
                            }
                        }
                    } else {
                        inputs.add("compile_error");
                    }
                } else {
                    inputs.add("missing_graph");
                }
            }
        }

        for modifier in &obj.modifiers {
            let target = match modifier {
                Modifier::Boolean { target_object, .. } => target_object,
                Modifier::Armature { armature, .. } => armature,
                _ => continue,
            };
            inputs.add(self.object_world_matrix(name).cols);
            if let Some(other) = self.find_object(target) {
                inputs.geometry(other);
                inputs.add(&other.modifiers);
                inputs.add(self.object_world_matrix(target).cols);
            }
        }
        if let Some(hit) = self.cache.entries.lock().unwrap().get(name) {
            if hit.inputs.matches(&inputs) && hit.modifiers == obj.modifiers {
                return Some(hit.clone());
            }
        }
        let eval = self.evaluate_uncached(name)?;
        let entry = Arc::new(Entry {
            inputs,
            modifiers: obj.modifiers.clone(),
            mesh: eval.mesh,
            instances: eval.instances,
            materials: eval.materials,
            warnings: eval.warnings,
            error: eval.error,
            render: OnceLock::new(),
        });
        let mut cache = self.cache.entries.lock().unwrap();
        if cache.len() >= self.data.objects.len() && !cache.contains_key(name) {
            cache.retain(|key, _| self.find_object(key).is_some());
        }
        cache.insert(name.to_owned(), entry.clone());
        Some(entry)
    }

    pub fn evaluated_geometry(&self, name: &str) -> Option<EvaluatedGeometry> {
        let e = self.entry(name)?;
        Some(EvaluatedGeometry {
            mesh: e.mesh.clone(),
            instances: e.instances.clone(),
            materials: e.materials.clone(),
            warnings: e.warnings.clone(),
            error: e.error.clone(),
        })
    }

    pub fn evaluated_geometry_checked(&self, name: &str) -> Result<EvaluatedGeometry, String> {
        let eval = self
            .evaluated_geometry(name)
            .ok_or_else(|| format!("Object '{name}' has no evaluated geometry"))?;
        if let Some(err) = eval.error {
            return Err(err);
        }
        Ok(eval)
    }

    pub fn geometry_graph_error(&self, name: &str) -> Option<String> {
        self.entry(name).and_then(|e| e.error.clone())
    }

    /// Returns `Err` if any visible object with a bound geometry graph failed evaluation.
    pub fn check_procedural_errors(&self) -> Result<(), String> {
        for obj in &self.data.objects {
            if !self.is_object_visible(&obj.name) {
                continue;
            }
            if obj.geometry_graph.as_ref().is_some_and(|b| b.enabled)
                || matches!(obj.data, ObjectData::Instance { .. })
            {
                if let Some(err) = self.geometry_graph_error(&obj.name) {
                    return Err(err);
                }
                for inst in self.generated_instances(&obj.name) {
                    if let Some(err) = self.geometry_graph_error(&inst.source) {
                        return Err(err);
                    }
                }
            }
        }
        Ok(())
    }

    /// Returns the effective material slot table for `name`, preferring any
    /// realized procedural material table over the object's base `materials`.
    pub fn evaluated_materials(&self, name: &str) -> Vec<String> {
        if let Some(e) = self.entry(name) {
            if !e.materials.is_empty() {
                return e.materials.clone();
            }
        }
        self.find_object(name)
            .map(|o| o.materials.clone())
            .unwrap_or_default()
    }

    /// Number of compiled geometry graphs currently retained in the cache.
    pub fn compiled_graph_cache_len(&self) -> usize {
        self.cache.compiled_graphs.lock().unwrap().len()
    }

    pub fn generated_instances(&self, name: &str) -> Vec<GeneratedInstance> {
        self.entry(name)
            .map(|e| e.instances.clone())
            .unwrap_or_default()
    }

    pub fn evaluated_mesh(&self, name: &str) -> Option<BMesh> {
        Some(self.entry(name)?.mesh.clone())
    }

    pub fn render_mesh(&self, name: &str) -> Option<Arc<RenderMesh>> {
        let entry = self.entry(name)?;
        Some(
            entry
                .render
                .get_or_init(|| Arc::new(entry.mesh.to_render_mesh()))
                .clone(),
        )
    }
}
