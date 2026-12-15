use super::*;
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
pub(crate) struct EvalCache {
    index: Mutex<HashMap<String, usize>>,
    entries: Mutex<HashMap<String, Arc<Entry>>>,
}
struct Entry {
    inputs: Inputs,
    modifiers: Vec<Modifier>,
    mesh: BMesh,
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
        self.cache.entries.get_mut().unwrap().remove(name);
        self.cache.index.get_mut().unwrap().clear();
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
                let base = self.entry(source)?;
                if obj.modifiers.is_empty() && base.mesh.shape_keys.is_empty() {
                    return Some(base);
                }
                inputs.meshes.push(base.mesh.clone());
                inputs.geometry(obj);
            }
            ObjectData::Mesh { .. } | ObjectData::Curve { .. } | ObjectData::Text { .. } => {
                inputs.geometry(obj)
            }
            _ => return None,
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
        let mesh = self.evaluate_uncached(name)?;
        let entry = Arc::new(Entry {
            inputs,
            modifiers: obj.modifiers.clone(),
            mesh,
            render: OnceLock::new(),
        });
        let mut cache = self.cache.entries.lock().unwrap();
        if cache.len() >= self.data.objects.len() && !cache.contains_key(name) {
            cache.retain(|key, _| self.find_object(key).is_some());
        }
        cache.insert(name.to_owned(), entry.clone());
        Some(entry)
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
