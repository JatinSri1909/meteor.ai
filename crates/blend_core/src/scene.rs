use crate::bmesh::{BMesh, MeshStats, RenderMesh, VertId};
use crate::curves::{build_curve_mesh, CurveObject, CurveSweepSpec};
use crate::material::{Material, ProceduralTexture};
use crate::math::{Aabb, Mat4, Vec3};
use crate::modifiers::{evaluate_modifiers, Modifier};
use crate::primitives::{create_primitive, PrimitiveSpec};
use crate::animation::{AnimationData, AnimationTarget, InterpolationMode};
use crate::rigging::{apply_armature_skinning, apply_shape_keys, auto_weight_mesh, Armature, Bone, BoneConstraint, EvaluatedBone, ShapeKey};
use crate::text::TextObject;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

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
    Instance { source: String },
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
    pub render: crate::studio::Studio,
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
    #[serde(default)]
    pub instance_source: Option<String>,
    pub name: String,
    pub kind: String,
    pub visible: bool,
    pub is_active: bool,
    pub is_edit_target: bool,
    pub world_matrix: [[f32; 4]; 4],
    pub render_mesh: Option<RenderMesh>,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewportScenePayload {
    pub mode: InteractionMode,
    pub active_object: Option<String>,
    #[serde(default)]
    pub active_camera: Option<String>,
    pub cursor_location: [f32; 3],
    pub objects: Vec<ViewportObjectPayload>,
    pub materials: HashMap<String, Material>,
    #[serde(default)]
    pub render: crate::studio::Studio,
    #[serde(default)]
    pub animation: AnimationData,
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub history_labels: Vec<String>,
}

#[derive(Debug, Clone)]
struct HistorySnapshot {
    label: String,
    data: SceneData,
}

pub struct Scene {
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
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            checkpoints: HashMap::new(),
            max_undo: 100,
        }
    }

    pub fn disable_history(&mut self) {
        self.max_undo = 0;
    }

    pub fn push_undo(&mut self, label: impl Into<String>) {
        if self.max_undo == 0 { return; }
        if self.undo_stack.len() >= self.max_undo {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(HistorySnapshot {
            label: label.into(),
            data: self.data.clone(),
        });
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> Result<String, String> {
        let snap = self.undo_stack.pop().ok_or("Nothing to undo")?;
        self.redo_stack.push(HistorySnapshot {
            label: snap.label.clone(),
            data: self.data.clone(),
        });
        self.data = snap.data;
        self.rebuild_all_caches();
        Ok(snap.label)
    }

    pub fn redo(&mut self) -> Result<String, String> {
        let snap = self.redo_stack.pop().ok_or("Nothing to redo")?;
        self.undo_stack.push(HistorySnapshot {
            label: snap.label.clone(),
            data: self.data.clone(),
        });
        self.data = snap.data;
        self.rebuild_all_caches();
        Ok(snap.label)
    }

    pub fn save_checkpoint(&mut self, name: &str) {
        self.checkpoints.insert(name.to_string(), self.data.clone());
    }

    pub fn restore_checkpoint(&mut self, name: &str) -> Result<(), String> {
        let snap = self
            .checkpoints
            .get(name)
            .cloned()
            .ok_or_else(|| format!("Checkpoint '{}' not found", name))?;
        self.push_undo(format!("restore:{}", name));
        self.data = snap;
        self.rebuild_all_caches();
        Ok(())
    }

    pub fn rebuild_all_caches(&mut self) {
        for obj in &mut self.data.objects {
            if let ObjectData::Mesh { mesh } = &mut obj.data {
                mesh.rebuild_caches();
            }
        }
    }

    pub fn unique_name(&self, base: &str) -> String {
        if self.find_object(base).is_none() {
            return base.to_string();
        }
        for i in 1..10000 {
            let candidate = format!("{}.{:03}", base, i);
            if self.find_object(&candidate).is_none() {
                return candidate;
            }
        }
        format!("{}_{}", base, self.data.objects.len())
    }

    pub fn find_object(&self, name: &str) -> Option<&SceneObject> {
        self.data.objects.iter().find(|o| o.name == name)
    }

    pub fn find_object_mut(&mut self, name: &str) -> Option<&mut SceneObject> {
        self.data.objects.iter_mut().find(|o| o.name == name)
    }

    pub fn add_primitive(
        &mut self,
        name: Option<&str>,
        spec: &PrimitiveSpec,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        scale: [f32; 3],
    ) -> String {
        let default_base = match spec {
            PrimitiveSpec::Cube { .. } => "Cube",
            PrimitiveSpec::Plane { .. } => "Plane",
            PrimitiveSpec::Grid { .. } => "Grid",
            PrimitiveSpec::Circle { .. } => "Circle",
            PrimitiveSpec::Cylinder { .. } => "Cylinder",
            PrimitiveSpec::Cone { .. } => "Cone",
            PrimitiveSpec::UvSphere { .. } => "Sphere",
            PrimitiveSpec::Icosphere { .. } => "Icosphere",
            PrimitiveSpec::Torus { .. } => "Torus",
        };
        let obj_name = self.unique_name(name.unwrap_or(default_base));
        self.push_undo(format!("add_primitive:{}", obj_name));
        let mesh = create_primitive(spec);
        let obj = SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Mesh { mesh },
            parent: None,
            location,
            rotation_deg,
            scale,
            visible: true,
            modifiers: Vec::new(),
            materials: vec!["DefaultMat".to_string()],
        };
        self.data.objects.push(obj);
        self.data.active_object = Some(obj_name.clone());
        self.data.selected_objects = vec![obj_name.clone()];
        obj_name
    }

    pub fn add_curve_mesh(
        &mut self,
        name: Option<&str>,
        spec: &CurveSweepSpec,
        location: [f32; 3],
    ) -> Result<String, String> {
        let mesh = build_curve_mesh(spec)?;
        let obj_name = self.unique_name(name.unwrap_or("CurveMesh"));
        self.push_undo(format!("add_curve_mesh:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Mesh { mesh },
            parent: None,
            location,
            rotation_deg: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            visible: true,
            modifiers: Vec::new(),
            materials: vec!["DefaultMat".to_string()],
        });
        self.data.active_object = Some(obj_name.clone());
        self.data.selected_objects = vec![obj_name.clone()];
        Ok(obj_name)
    }

    pub fn add_curve(
        &mut self,
        name: Option<&str>,
        curve: CurveObject,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        scale: [f32; 3],
    ) -> Result<String, String> {
        let _ = curve.to_bmesh()?;
        let obj_name = self.unique_name(name.unwrap_or("Curve"));
        self.push_undo(format!("add_curve:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Curve { curve },
            parent: None,
            location,
            rotation_deg,
            scale,
            visible: true,
            modifiers: Vec::new(),
            materials: vec!["DefaultMat".to_string()],
        });
        self.data.active_object = Some(obj_name.clone());
        self.data.selected_objects = vec![obj_name.clone()];
        Ok(obj_name)
    }

    pub fn convert_curve_to_mesh(&mut self, name: &str) -> Result<MeshStats, String> {
        let eval = {
            let obj = self
                .find_object(name)
                .ok_or_else(|| format!("Object '{}' not found", name))?;
            let ObjectData::Curve { curve } = &obj.data else {
                return Err(format!("Object '{}' is not a curve", name));
            };
            curve.to_bmesh()?
        };
        self.push_undo(format!("convert_curve_to_mesh:{}", name));
        let stats = eval.stats();
        let obj_mut = self.find_object_mut(name).unwrap();
        obj_mut.data = ObjectData::Mesh { mesh: eval };
        Ok(stats)
    }

    pub fn add_text_object(
        &mut self,
        name: Option<&str>,
        text: TextObject,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        scale: [f32; 3],
    ) -> Result<String, String> {
        let _ = text.to_bmesh()?;
        let obj_name = self.unique_name(name.unwrap_or("Text"));
        self.push_undo(format!("add_text_object:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Text { text },
            parent: None,
            location,
            rotation_deg,
            scale,
            visible: true,
            modifiers: Vec::new(),
            materials: vec!["DefaultMat".to_string()],
        });
        self.data.active_object = Some(obj_name.clone());
        self.data.selected_objects = vec![obj_name.clone()];
        Ok(obj_name)
    }

    pub fn convert_text_to_mesh(&mut self, name: &str) -> Result<MeshStats, String> {
        let eval = {
            let obj = self
                .find_object(name)
                .ok_or_else(|| format!("Object '{}' not found", name))?;
            let ObjectData::Text { text } = &obj.data else {
                return Err(format!("Object '{}' is not an editable text object", name));
            };
            text.to_bmesh()?
        };
        self.push_undo(format!("convert_text_to_mesh:{}", name));
        let stats = eval.stats();
        let obj_mut = self.find_object_mut(name).unwrap();
        obj_mut.data = ObjectData::Mesh { mesh: eval };
        Ok(stats)
    }

    pub fn set_collection_parent(
        &mut self,
        child: &str,
        parent: Option<&str>,
    ) -> Result<(), String> {
        if !self.data.collections.contains_key(child) {
            return Err(format!("Collection '{}' not found", child));
        }
        if let Some(p) = parent {
            if p == child {
                return Err(format!("Collection '{}' cannot be its own parent", child));
            }
            if !self.data.collections.contains_key(p) {
                return Err(format!("Parent collection '{}' not found", p));
            }
            // Cycle detection: walk ancestors of `p`
            let mut curr = Some(p);
            let mut guard = 0usize;
            while let Some(anc) = curr {
                if anc == child {
                    return Err(format!(
                        "Setting parent '{}' on '{}' would create a collection cycle",
                        p, child
                    ));
                }
                guard += 1;
                if guard > self.data.collections.len() + 1 {
                    break;
                }
                curr = self.data.collection_parents.get(anc).map(|s| s.as_str());
            }
        }
        self.push_undo(format!("set_collection_parent:{}", child));
        if let Some(p) = parent {
            self.data
                .collection_parents
                .insert(child.to_string(), p.to_string());
        } else {
            self.data.collection_parents.remove(child);
        }
        Ok(())
    }

    pub fn collection_descendants(&self, root: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut queue = vec![root.to_string()];
        visited.insert(root.to_string());
        while let Some(curr) = queue.pop() {
            let mut children: Vec<String> = self
                .data
                .collection_parents
                .iter()
                .filter_map(|(ch, par)| if par == &curr { Some(ch.clone()) } else { None })
                .collect();
            children.sort();
            for ch in children {
                if visited.insert(ch.clone()) {
                    out.push(ch.clone());
                    queue.push(ch);
                }
            }
        }
        out
    }

    pub fn collection_members_recursive(&self, root: &str) -> Vec<String> {
        let mut cols = vec![root.to_string()];
        cols.extend(self.collection_descendants(root));
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        for c in cols {
            if let Some(objs) = self.data.collections.get(&c) {
                for name in objs {
                    if seen.insert(name.clone()) {
                        members.push(name.clone());
                    }
                }
            }
        }
        members
    }

    pub fn add_empty(&mut self, name: Option<&str>, location: [f32; 3]) -> String {
        let obj_name = self.unique_name(name.unwrap_or("Empty"));
        self.push_undo(format!("add_empty:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Empty,
            parent: None,
            location,
            rotation_deg: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            visible: true,
            modifiers: Vec::new(),
            materials: Vec::new(),
        });
        self.data.active_object = Some(obj_name.clone());
        obj_name
    }

    pub fn add_light(
        &mut self,
        name: Option<&str>,
        kind: LightKind,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        color: [f32; 3],
        energy: f32,
    ) -> String {
        self.add_light_with_size(name, kind, location, rotation_deg, color, energy, 1.0, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_light_with_size(
        &mut self,
        name: Option<&str>,
        kind: LightKind,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        color: [f32; 3],
        energy: f32,
        size: f32,
        size_y: Option<f32>,
    ) -> String {
        let obj_name = self.unique_name(name.unwrap_or("Light"));
        self.push_undo(format!("add_light:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Light {
                light_kind: kind,
                color,
                energy,
                size: size.max(0.01),
                size_y: size_y.map(|s| s.max(0.01)),
            },
            parent: None,
            location,
            rotation_deg,
            scale: [1.0, 1.0, 1.0],
            visible: true,
            modifiers: Vec::new(),
            materials: Vec::new(),
        });
        obj_name
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_camera(
        &mut self,
        name: Option<&str>,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        target: Option<[f32; 3]>,
        fov_deg: f32,
        ortho_height: Option<f32>,
        near: f32,
        far: f32,
        make_active: bool,
    ) -> Result<String, String> {
        if !(1.0..179.0).contains(&fov_deg) {
            return Err("Camera fov_deg must be in (1, 179)".into());
        }
        if let Some(h) = ortho_height {
            if !h.is_finite() || h <= 0.0 {
                return Err("Camera ortho_height must be > 0".into());
            }
        }
        if !near.is_finite() || !far.is_finite() || near <= 0.0 || far <= near {
            return Err("Camera near/far clipping planes must satisfy 0 < near < far".into());
        }
        if let Some(t) = target {
            let dist = Vec3::from_array(location).distance(Vec3::from_array(t));
            if !dist.is_finite() || dist < 1e-5 {
                return Err("Camera target must differ from camera location".into());
            }
        }
        let obj_name = self.unique_name(name.unwrap_or("Camera"));
        self.push_undo(format!("add_camera:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Camera {
                fov_deg,
                ortho_height,
                near,
                far,
                target,
            },
            parent: None,
            location,
            rotation_deg,
            scale: [1.0, 1.0, 1.0],
            visible: true,
            modifiers: Vec::new(),
            materials: Vec::new(),
        });
        if make_active || self.data.active_camera.is_none() {
            self.data.active_camera = Some(obj_name.clone());
        }
        Ok(obj_name)
    }

    pub fn set_active_camera(&mut self, name: Option<&str>) -> Result<Option<String>, String> {
        if let Some(cam_name) = name {
            match self.find_object(cam_name) {
                None => return Err(format!("Camera '{}' not found", cam_name)),
                Some(o) if !matches!(o.data, ObjectData::Camera { .. }) => {
                    return Err(format!("Object '{}' is not a camera", cam_name));
                }
                _ => {}
            }
        }
        self.push_undo("set_active_camera");
        self.data.active_camera = name.map(|s| s.to_string());
        Ok(self.data.active_camera.clone())
    }

    pub fn set_mode(&mut self, mode: InteractionMode, target: Option<&str>) -> Result<(), String> {
        if mode == InteractionMode::Edit {
            let name = target
                .map(|s| s.to_string())
                .or_else(|| self.data.active_object.clone())
                .ok_or("No active object to enter Edit mode")?;
            let obj = self
                .find_object(&name)
                .ok_or_else(|| format!("Object '{}' not found", name))?;
            if !matches!(obj.data, ObjectData::Mesh { .. }) {
                return Err(format!("Object '{}' is not a mesh", name));
            }
            self.data.active_object = Some(name);
        }
        self.data.mode = mode;
        Ok(())
    }

    pub fn object_world_matrix(&self, name: &str) -> Mat4 {
        let mut chain = Vec::new();
        let mut curr = Some(name);
        let mut guard = 0;
        while let Some(cname) = curr {
            if guard > 32 {
                break;
            }
            guard += 1;
            if let Some(obj) = self.find_object(cname) {
                chain.push(obj.local_matrix());
                curr = obj.parent.as_deref();
            } else {
                break;
            }
        }
        let mut m = Mat4::IDENTITY;
        for local in chain.into_iter().rev() {
            m = m * local;
        }
        m
    }

    pub fn evaluated_mesh(&self, name: &str) -> Option<BMesh> {
        let obj = self.find_object(name)?;
        let base_mesh: BMesh = match &obj.data {
            ObjectData::Mesh { mesh } => {
                let mut m = mesh.clone();
                m.rebuild_caches();
                m
            }
            ObjectData::Curve { curve } => curve.to_bmesh().ok()?,
            ObjectData::Text { text } => text.to_bmesh().ok()?,
            ObjectData::Instance { source } => {
                if !matches!(
                    self.find_object(source)?.data,
                    ObjectData::Mesh { .. } | ObjectData::Curve { .. } | ObjectData::Text { .. }
                ) {
                    return None;
                }
                self.evaluated_mesh(source)?
            },
            _ => return None,
        };
        let mut mesh = base_mesh;
        apply_shape_keys(&mut mesh);
        if obj.modifiers.is_empty() {
            return Some(mesh);
        }
        let my_world = self.object_world_matrix(name);
        let my_world_inv = my_world.inverse().unwrap_or(Mat4::IDENTITY);
        for m in &obj.modifiers {
            if !m.is_enabled() {
                continue;
            }
            if let Modifier::Armature { armature: arm_name, .. } = m {
                if let Some(arm_obj) = self.find_object(arm_name) {
                    if let ObjectData::Armature { armature } = &arm_obj.data {
                        let arm_world = self.object_world_matrix(arm_name);
                        apply_armature_skinning(&mut mesh, &my_world, armature, &arm_world);
                    }
                }
            } else {
                mesh = evaluate_modifiers(&mesh, std::slice::from_ref(m), |target_name| {
                    let target_obj = self.find_object(target_name)?;
                    let t_base: BMesh = match &target_obj.data {
                        ObjectData::Mesh { mesh: t_mesh } => t_mesh.clone(),
                        ObjectData::Curve { curve } => curve.to_bmesh().ok()?,
                        ObjectData::Text { text } => text.to_bmesh().ok()?,
                        _ => return None,
                    };
                    let mut eval_t = evaluate_modifiers(&t_base, &target_obj.modifiers, |_| None);
                    let rel_xf = my_world_inv * self.object_world_matrix(target_name);
                    eval_t.transform_all(&rel_xf);
                    Some(eval_t)
                });
            }
        }
        Some(mesh)
    }

    pub fn active_mesh_mut(&mut self) -> Result<(String, &mut BMesh, Mat4), String> {
        let name = self
            .data
            .active_object
            .clone()
            .ok_or("No active object selected")?;
        let world_mat = self.object_world_matrix(&name);
        let obj = self
            .find_object_mut(&name)
            .ok_or_else(|| format!("Active object '{}' not found", name))?;
        match &mut obj.data {
            ObjectData::Mesh { mesh } => Ok((name, mesh, world_mat)),
            _ => Err(format!("Active object '{}' is not a mesh", name)),
        }
    }

    fn has_instances(&self, name: &str) -> bool {
        self.data.objects.iter().any(|obj| matches!(&obj.data, ObjectData::Instance {source} if source == name))
    }

    pub fn delete_object(&mut self, name: &str) -> Result<(), String> {
        let idx = self
            .data
            .objects
            .iter()
            .position(|o| o.name == name)
            .ok_or_else(|| format!("Object '{}' not found", name))?;
        if self.has_instances(name) { return Err("Remove linked instances first".into()); }
        self.push_undo(format!("delete_object:{}", name));
        for members in self.data.collections.values_mut() { members.retain(|m| m != name); }
        self.data.objects.remove(idx);
        for o in &mut self.data.objects {
            if o.parent.as_deref() == Some(name) {
                o.parent = None;
            }
        }
        self.data.selected_objects.retain(|s| s != name);
        if self.data.active_camera.as_deref() == Some(name) {
            self.data.active_camera = None;
        }
        if self.data.active_object.as_deref() == Some(name) {
            self.data.active_object = self.data.objects.first().map(|o| o.name.clone());
            if self.data.active_object.is_none() {
                self.data.mode = InteractionMode::Object;
            }
        }
        Ok(())
    }

    pub fn duplicate_object(
        &mut self,
        name: &str,
        new_name: Option<&str>,
        offset: [f32; 3],
    ) -> Result<String, String> {
        let src = self
            .find_object(name)
            .cloned()
            .ok_or_else(|| format!("Object '{}' not found", name))?;
        let final_name = self.unique_name(new_name.unwrap_or(&format!("{}_copy", name)));
        self.push_undo(format!("duplicate:{}", final_name));
        let mut dup = src;
        dup.name.clone_from(&final_name);
        dup.location[0] += offset[0];
        dup.location[1] += offset[1];
        dup.location[2] += offset[2];
        if let ObjectData::Mesh { mesh } = &mut dup.data {
            mesh.rebuild_caches();
        }
        self.data.objects.push(dup);
        self.data.active_object = Some(final_name.clone());
        Ok(final_name)
    }

    pub fn apply_transforms(&mut self, name: &str) -> Result<(), String> {
        let obj = self
            .find_object(name)
            .ok_or_else(|| format!("Object '{}' not found", name))?;
        if !matches!(obj.data,ObjectData::Mesh{..}) { return Err("Apply transforms requires an editable mesh".into()); }
        let m = obj.local_matrix();
        self.push_undo(format!("apply_transforms:{}", name));
        let obj_mut = self.find_object_mut(name).unwrap();
        if let ObjectData::Mesh { mesh } = &mut obj_mut.data {
            mesh.transform_all(&m);
        }
        obj_mut.location = [0.0, 0.0, 0.0];
        obj_mut.rotation_deg = [0.0, 0.0, 0.0];
        obj_mut.scale = [1.0, 1.0, 1.0];
        Ok(())
    }

    pub fn origin_to_geometry(&mut self, name: &str) -> Result<[f32; 3], String> {
        let obj = self
            .find_object(name)
            .ok_or_else(|| format!("Object '{}' not found", name))?;
        let ObjectData::Mesh { mesh } = &obj.data else {
            return Err("Object is not a mesh".into());
        };
        let center_local = mesh.aabb().center();
        self.push_undo(format!("origin_to_geometry:{}", name));
        let obj_mut = self.find_object_mut(name).unwrap();
        let world_delta = obj_mut.local_matrix().transform_vector(center_local);
        if let ObjectData::Mesh { mesh } = &mut obj_mut.data {
            mesh.transform_all(&Mat4::translation(-center_local));
        }
        obj_mut.location[0] += world_delta.x;
        obj_mut.location[1] += world_delta.y;
        obj_mut.location[2] += world_delta.z;
        Ok(obj_mut.location)
    }

    pub fn apply_modifier(&mut self, name: &str, index: usize) -> Result<String, String> {
        let eval = {
            let obj = self
                .find_object(name)
                .ok_or_else(|| format!("Object '{}' not found", name))?;
            if index >= obj.modifiers.len() {
                return Err("Modifier index out of bounds".into());
            }
            let single = vec![obj.modifiers[index].clone()];
            let ObjectData::Mesh { mesh } = &obj.data else {
                return Err("Object is not a mesh".into());
            };
            let my_world_inv = self
                .object_world_matrix(name)
                .inverse()
                .unwrap_or(Mat4::IDENTITY);
            evaluate_modifiers(mesh, &single, |target_name| {
                let target_obj = self.find_object(target_name)?;
                let ObjectData::Mesh { mesh: t_mesh } = &target_obj.data else {
                    return None;
                };
                let mut eval_t = evaluate_modifiers(t_mesh, &target_obj.modifiers, |_| None);
                let rel_xf = my_world_inv * self.object_world_matrix(target_name);
                eval_t.transform_all(&rel_xf);
                Some(eval_t)
            })
        };
        self.push_undo(format!("apply_modifier:{}", name));
        let obj_mut = self.find_object_mut(name).unwrap();
        let mod_name = obj_mut.modifiers.remove(index).name().to_string();
        obj_mut.data = ObjectData::Mesh { mesh: eval };
        Ok(mod_name)
    }

    /// Joins `sources` into `target` (preserving world positions!).
    pub fn join_objects(&mut self, sources: &[String], target: &str) -> Result<(), String> {
        if !matches!(self.find_object(target).map(|o| &o.data), Some(ObjectData::Mesh {..})) {
            return Err(format!("Join requires a mesh target '{target}'"));
        }
        if sources.iter().any(|name| name != target && self.has_instances(name)) {
            return Err("Remove linked instances before joining source geometry".into());
        }
        let target_world_inv = self
            .object_world_matrix(target)
            .inverse()
            .unwrap_or(Mat4::IDENTITY);
        self.push_undo(format!("join_into:{}", target));

        let mut merged_meshes = Vec::new();
        for src_name in sources {
            if src_name == target {
                continue;
            }
            if let Some(mut eval) = self.evaluated_mesh(src_name) {
                let xf = target_world_inv * self.object_world_matrix(src_name);
                eval.transform_all(&xf);
                merged_meshes.push((src_name.clone(), eval));
            }
        }

        if let Some(t_obj) = self.find_object_mut(target) {
            if let ObjectData::Mesh { mesh } = &mut t_obj.data {
                for (_, src_m) in &merged_meshes {
                    let mut vmap: HashMap<VertId, VertId> = HashMap::new();
                    for vid in src_m.vert_ids() {
                        let v = src_m.vert(vid).unwrap();
                        vmap.insert(vid, mesh.add_vert(v.pos));
                    }
                    for fid in src_m.face_ids() {
                        let f = src_m.face(fid).unwrap();
                        let fv: Vec<VertId> =
                            src_m.face_verts(fid).into_iter().map(|v| vmap[&v]).collect();
                        let fuv = src_m.face_uvs(fid);
                        let _ = mesh.add_face_with_uvs(&fv, &fuv, f.material_index, f.smooth);
                    }
                }
                mesh.recompute_normals();
            }
        }

        let to_remove: HashSet<&str> = merged_meshes.iter().map(|x| x.0.as_str()).collect();
        self.data
            .objects
            .retain(|o| !to_remove.contains(o.name.as_str()));
        for members in self.data.collections.values_mut() { members.retain(|m| !to_remove.contains(m.as_str())); }
        self.data.selected_objects = vec![target.to_string()];
        self.data.active_object = Some(target.to_string());
        Ok(())
    }

    pub fn separate_selected(&mut self, new_name: Option<&str>) -> Result<String, String> {
        let active_name = self
            .data
            .active_object
            .clone()
            .ok_or("No active object")?;
        let base_obj = self
            .find_object(&active_name)
            .cloned()
            .ok_or("Active object missing")?;
        let ObjectData::Mesh { mesh: orig_bm } = &base_obj.data else {
            return Err("Active object is not a mesh".into());
        };
        let sel_faces: Vec<_> = orig_bm
            .face_ids()
            .into_iter()
            .filter(|&fid| orig_bm.face(fid).map(|f| f.select).unwrap_or(false))
            .collect();
        if sel_faces.is_empty() {
            return Err("No faces selected to separate".into());
        }

        let created_name = self.unique_name(new_name.unwrap_or(&format!("{}_part", active_name)));
        self.push_undo(format!("separate:{}", created_name));

        let mut new_bm = BMesh::new();
        let mut vmap = HashMap::new();
        for &fid in &sel_faces {
            let f = orig_bm.face(fid).unwrap();
            let fv = orig_bm.face_verts(fid);
            let fuv = orig_bm.face_uvs(fid);
            let new_fv: Vec<VertId> = fv
                .iter()
                .map(|&v| {
                    *vmap
                        .entry(v)
                        .or_insert_with(|| new_bm.add_vert(orig_bm.vert(v).unwrap().pos))
                })
                .collect();
            let _ = new_bm.add_face_with_uvs(&new_fv, &fuv, f.material_index, f.smooth);
        }
        new_bm.recompute_normals();

        if let Some(ObjectData::Mesh { mesh }) = self.find_object_mut(&active_name).map(|o| &mut o.data) {
            for fid in sel_faces {
                mesh.remove_face(fid, true);
            }
            mesh.recompute_normals();
        }

        self.data.objects.push(SceneObject {
            name: created_name.clone(),
            data: ObjectData::Mesh { mesh: new_bm },
            parent: base_obj.parent,
            location: base_obj.location,
            rotation_deg: base_obj.rotation_deg,
            scale: base_obj.scale,
            visible: true,
            modifiers: Vec::new(),
            materials: base_obj.materials,
        });
        Ok(created_name)
    }

    pub fn set_material(
        &mut self,
        name: &str,
        base_color: Option<[f32; 4]>,
        metallic: Option<f32>,
        roughness: Option<f32>,
        emissive: Option<[f32; 3]>,
    ) {
        self.set_material_with_texture(name, base_color, metallic, roughness, emissive, None);
    }

    pub fn set_material_with_texture(
        &mut self,
        name: &str,
        base_color: Option<[f32; 4]>,
        metallic: Option<f32>,
        roughness: Option<f32>,
        emissive: Option<[f32; 3]>,
        texture: Option<Option<ProceduralTexture>>,
    ) {
        self.push_undo(format!("set_material:{}", name));
        let mat = self
            .data
            .materials
            .entry(name.to_string())
            .or_insert_with(|| Material {
                name: name.to_string(),
                ..Default::default()
            });
        if let Some(c) = base_color {
            mat.base_color = c;
        }
        if let Some(m) = metallic {
            mat.metallic = m.clamp(0.0, 1.0);
        }
        if let Some(r) = roughness {
            mat.roughness = r.clamp(0.0, 1.0);
        }
        if let Some(e) = emissive {
            mat.emissive = e;
        }
        if let Some(t) = texture {
            mat.texture = t;
        }
    }

    pub fn assign_material_slot(&mut self, obj_name: &str, mat_name: &str) -> Result<usize, String> {
        if !self.data.materials.contains_key(mat_name) {
            return Err(format!("Material '{}' does not exist", mat_name));
        }
        let obj = self
            .find_object_mut(obj_name)
            .ok_or_else(|| format!("Object '{}' not found", obj_name))?;
        if let Some(idx) = obj.materials.iter().position(|m| m == mat_name) {
            Ok(idx)
        } else {
            obj.materials.push(mat_name.to_string());
            Ok(obj.materials.len() - 1)
        }
    }

    pub fn summary(&self) -> SceneSummary {
        let mut objects = Vec::with_capacity(self.data.objects.len());
        for obj in &self.data.objects {
            let (kind, base_stats, eval_aabb) = match &obj.data {
                ObjectData::Mesh { mesh } => {
                    let wm = self.object_world_matrix(&obj.name);
                    let eval = self.evaluated_mesh(&obj.name);
                    let world_aabb = eval.map(|em| {
                        let mut b = Aabb::empty();
                        for v in em.verts.iter().flatten() {
                            b.expand_point(wm.transform_point(v.pos));
                        }
                        b
                    });
                    ("mesh".to_string(), Some(mesh.stats()), world_aabb)
                }
                ObjectData::Curve { .. } | ObjectData::Text { .. } | ObjectData::Instance { .. } => {
                    let wm = self.object_world_matrix(&obj.name);
                    let eval = self.evaluated_mesh(&obj.name);
                    let base_stats = eval.as_ref().map(|em| em.stats());
                    let world_aabb = eval.map(|em| {
                        let mut b = Aabb::empty();
                        for v in em.verts.iter().flatten() {
                            b.expand_point(wm.transform_point(v.pos));
                        }
                        b
                    });
                    let kind_str = match obj.data {
                        ObjectData::Instance { .. } => "instance",
                        ObjectData::Text { .. } => "text",
                        _ => "curve",
                    };
                    (kind_str.to_string(), base_stats, world_aabb)
                }
                ObjectData::Light { .. } => ("light".to_string(), None, None),
                ObjectData::Camera { .. } => ("camera".to_string(), None, None),
                ObjectData::Armature { .. } => ("armature".to_string(), None, None),
                ObjectData::Empty => ("empty".to_string(), None, None),
            };
            objects.push(ObjectSummary {
                name: obj.name.clone(),
                kind,
                parent: obj.parent.clone(),
                location: obj.location,
                rotation_deg: obj.rotation_deg,
                scale: obj.scale,
                visible: obj.visible,
                modifiers: obj.modifiers.iter().map(|m| m.name().to_string()).collect(),
                materials: obj.materials.clone(),
                base_stats,
                evaluated_aabb_world: eval_aabb,
            });
        }
        SceneSummary {
            mode: self.data.mode,
            active_object: self.data.active_object.clone(),
            active_camera: self.data.active_camera.clone(),
            selected_objects: self.data.selected_objects.clone(),
            cursor_location: self.data.cursor_location,
            object_count: self.data.objects.len(),
            undo_depth: self.undo_stack.len(),
            redo_depth: self.redo_stack.len(),
            checkpoints: self.checkpoints.keys().cloned().collect(),
            objects,
        }
    }

    pub fn to_viewport_payload(&self) -> ViewportScenePayload {
        let mut objs = Vec::with_capacity(self.data.objects.len());
        for obj in &self.data.objects {
            let is_active = self.data.active_object.as_deref() == Some(obj.name.as_str());
            let is_edit_target = self.data.mode == InteractionMode::Edit && is_active;
            let world_matrix = self.object_world_matrix(&obj.name).cols;
            let instance_source = match &obj.data {
                ObjectData::Instance {source} if obj.modifiers.is_empty() => Some(source.clone()),
                _ => None,
            };
            let (kind, render_mesh) = match &obj.data {
                ObjectData::Instance {..} if instance_source.is_some() => ("instance".into(), None),
                ObjectData::Mesh { .. } => {
                    let rm = self.evaluated_mesh(&obj.name).map(|m| m.to_render_mesh());
                    ("mesh".to_string(), rm)
                }
                ObjectData::Curve { .. } | ObjectData::Text { .. } | ObjectData::Instance { .. } => {
                    let rm = self.evaluated_mesh(&obj.name).map(|m| m.to_render_mesh());
                    let kind_str = match obj.data {
                        ObjectData::Instance { .. } => "instance",
                        ObjectData::Text { .. } => "text",
                        _ => "curve",
                    };
                    (kind_str.to_string(), rm)
                }
                ObjectData::Light { .. } => ("light".to_string(), None),
                ObjectData::Camera { .. } => ("camera".to_string(), None),
                ObjectData::Armature { .. } => ("armature".to_string(), None),
                ObjectData::Empty => ("empty".to_string(), None),
            };
            let mats = obj
                .materials
                .iter()
                .map(|mn| {
                    let mut material = self.data.materials.get(mn).cloned().unwrap_or_default();
                    // Embedded images are serialized once in the scene material table.
                    if matches!(material.texture, Some(ProceduralTexture::Image { .. })) {
                        material.texture = None;
                    }
                    material
                })
                .collect();
            let light = match &obj.data {
                ObjectData::Light {
                    light_kind,
                    color,
                    energy,
                    size,
                    size_y,
                } => Some(ViewportLightPayload {
                    light_kind: *light_kind,
                    color: *color,
                    energy: *energy,
                    size: *size,
                    size_y: *size_y,
                }),
                _ => None,
            };
            let camera = match &obj.data {
                ObjectData::Camera {
                    fov_deg,
                    ortho_height,
                    near,
                    far,
                    target,
                } => Some(ViewportCameraPayload {
                    fov_deg: *fov_deg,
                    ortho_height: *ortho_height,
                    near: *near,
                    far: *far,
                    target: *target,
                }),
                _ => None,
            };
            objs.push(ViewportObjectPayload {
                instance_source,
                name: obj.name.clone(),
                kind,
                visible: obj.visible,
                is_active,
                is_edit_target,
                world_matrix,
                render_mesh,
                materials: mats,
                modifiers: obj.modifiers.clone(),
                location: obj.location,
                rotation_deg: obj.rotation_deg,
                scale: obj.scale,
                light,
                camera,
                armature: match &obj.data {
                    ObjectData::Armature { armature } => Some(armature.evaluated_bones()),
                    _ => None,
                },
                shape_keys: match &obj.data {
                    ObjectData::Mesh { mesh } => mesh
                        .shape_keys
                        .iter()
                        .map(|sk| ViewportShapeKeyPayload {
                            name: sk.name.clone(),
                            value: sk.value,
                            min: sk.min,
                            max: sk.max,
                        })
                        .collect(),
                    _ => Vec::new(),
                },
            });
        }
        let mut render_payload = self.data.render.clone();
        if let Some(env) = &mut render_payload.hdr_environment {
            // Downsample large HDR equirectangular maps for lightweight WebSocket preview while preserving colors
            if let Some(img) = &env.equirectangular {
                if img.width > 128 || img.height > 64 {
                    let tw = 128u32;
                    let th = 64u32;
                    let mut rgb = Vec::with_capacity((tw * th * 3) as usize);
                    for ty in 0..th {
                        let v = (ty as f32 + 0.5) / th as f32;
                        let sy = ((v * (img.height as f32 - 1.0)).round() as u32).min(img.height - 1);
                        for tx in 0..tw {
                            let u = (tx as f32 + 0.5) / tw as f32;
                            let sx = ((u * (img.width as f32 - 1.0)).round() as u32).min(img.width - 1);
                            let idx = ((sy * img.width + sx) * 3) as usize;
                            rgb.push(img.rgb[idx]);
                            rgb.push(img.rgb[idx + 1]);
                            rgb.push(img.rgb[idx + 2]);
                        }
                    }
                    env.equirectangular = Some(crate::studio::HdrImage {
                        width: tw,
                        height: th,
                        rgb: rgb.into(),
                    });
                }
            }
        }
        ViewportScenePayload {
            mode: self.data.mode,
            active_object: self.data.active_object.clone(),
            active_camera: self.data.active_camera.clone(),
            cursor_location: self.data.cursor_location,
            objects: objs,
            materials: self.data.materials.clone(),
            render: render_payload,
            animation: self.data.animation.clone(),
            undo_depth: self.undo_stack.len(),
            redo_depth: self.redo_stack.len(),
            history_labels: self.undo_stack.iter().map(|h| h.label.clone()).collect(),
        }
    }

    // ========================================================================
    // Rigging, Skinning, Shape Keys & Timeline Animation
    // ========================================================================

    pub fn add_armature(
        &mut self,
        name: Option<&str>,
        bones: Vec<Bone>,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        scale: [f32; 3],
    ) -> Result<String, String> {
        let mut arm = Armature::default();
        if bones.is_empty() {
            arm.add_bone(Bone::new("Root", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], None))?;
        } else {
            for b in bones {
                arm.add_bone(b)?;
            }
        }
        let final_name = self.unique_name(name.unwrap_or("Armature"));
        self.push_undo(format!("add_armature:{}", final_name));
        self.data.objects.push(SceneObject {
            name: final_name.clone(),
            data: ObjectData::Armature { armature: arm },
            parent: None,
            location,
            rotation_deg,
            scale,
            visible: true,
            modifiers: Vec::new(),
            materials: Vec::new(),
        });
        self.data.active_object = Some(final_name.clone());
        Ok(final_name)
    }

    pub fn add_bone_to_armature(&mut self, armature_name: &str, bone: Bone) -> Result<(), String> {
        // Validate before pushing undo
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            let mut test = armature.clone();
            test.add_bone(bone.clone())?;
        }
        self.push_undo(format!("add_bone:{}:{}", armature_name, bone.name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            armature.add_bone(bone)?;
        }
        Ok(())
    }

    pub fn remove_bone_from_armature(
        &mut self,
        armature_name: &str,
        bone_name: &str,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            if armature.find_bone(bone_name).is_none() {
                return Err(format!("Bone '{}' not found", bone_name));
            }
        }
        self.push_undo(format!("remove_bone:{}:{}", armature_name, bone_name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            armature.remove_bone(bone_name)?;
        }
        Ok(())
    }

    pub fn reparent_bone_in_armature(
        &mut self,
        armature_name: &str,
        bone_name: &str,
        new_parent: Option<String>,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            let mut test = armature.clone();
            test.reparent_bone(bone_name, new_parent.clone())?;
        }
        self.push_undo(format!("reparent_bone:{}:{}", armature_name, bone_name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            armature.reparent_bone(bone_name, new_parent)?;
        }
        Ok(())
    }

    pub fn pose_bone(
        &mut self,
        armature_name: &str,
        bone_name: &str,
        location: Option<[f32; 3]>,
        rotation_deg: Option<[f32; 3]>,
        scale: Option<[f32; 3]>,
        reset: bool,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            if armature.find_bone(bone_name).is_none() {
                return Err(format!("Bone '{}' not found in '{}'", bone_name, armature_name));
            }
        }
        self.push_undo(format!("pose_bone:{}:{}", armature_name, bone_name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            if let Some(b) = armature.find_bone_mut(bone_name) {
                if reset {
                    b.pose_location = [0.0, 0.0, 0.0];
                    b.pose_rotation_deg = [0.0, 0.0, 0.0];
                    b.pose_scale = [1.0, 1.0, 1.0];
                }
                if let Some(l) = location {
                    b.pose_location = l;
                }
                if let Some(r) = rotation_deg {
                    b.pose_rotation_deg = r;
                }
                if let Some(s) = scale {
                    b.pose_scale = s;
                }
            }
        }
        Ok(())
    }

    pub fn set_bone_constraint(
        &mut self,
        armature_name: &str,
        bone_name: &str,
        constraint: BoneConstraint,
        replace_same_kind: bool,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            if armature.find_bone(bone_name).is_none() {
                return Err(format!("Bone '{}' not found in '{}'", bone_name, armature_name));
            }
        }
        self.push_undo(format!("set_bone_constraint:{}:{}", armature_name, bone_name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            if let Some(b) = armature.find_bone_mut(bone_name) {
                if replace_same_kind {
                    let disc = std::mem::discriminant(&constraint);
                    b.constraints.retain(|c| std::mem::discriminant(c) != disc);
                }
                b.constraints.push(constraint);
            }
        }
        Ok(())
    }

    pub fn clear_bone_constraints(
        &mut self,
        armature_name: &str,
        bone_name: &str,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            if armature.find_bone(bone_name).is_none() {
                return Err(format!("Bone '{}' not found in '{}'", bone_name, armature_name));
            }
        }
        self.push_undo(format!("clear_bone_constraints:{}:{}", armature_name, bone_name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            if let Some(b) = armature.find_bone_mut(bone_name) {
                b.constraints.clear();
            }
        }
        Ok(())
    }

    pub fn skin_mesh_auto_weights(
        &mut self,
        mesh_name: &str,
        armature_name: &str,
        max_influences: usize,
        falloff_power: f32,
        add_modifier: bool,
    ) -> Result<usize, String> {
        let arm_clone = match self.find_object(armature_name) {
            Some(o) => match &o.data {
                ObjectData::Armature { armature } => armature.clone(),
                _ => return Err(format!("Object '{}' is not an armature", armature_name)),
            },
            None => return Err(format!("Armature '{}' not found", armature_name)),
        };
        match self.find_object(mesh_name) {
            Some(o) if matches!(o.data, ObjectData::Mesh { .. }) => {}
            Some(_) => return Err(format!("Object '{}' is not a mesh", mesh_name)),
            None => return Err(format!("Mesh '{}' not found", mesh_name)),
        }
        let mesh_world = self.object_world_matrix(mesh_name);
        let arm_world = self.object_world_matrix(armature_name);
        self.push_undo(format!("skin_mesh:{}:{}", mesh_name, armature_name));
        let obj = self.find_object_mut(mesh_name).unwrap();
        let weighted = if let ObjectData::Mesh { mesh } = &mut obj.data {
            auto_weight_mesh(
                mesh,
                &mesh_world,
                &arm_clone,
                &arm_world,
                max_influences,
                falloff_power,
            )
        } else {
            0
        };
        if add_modifier {
            let has_mod = obj.modifiers.iter().any(|m| {
                matches!(m, Modifier::Armature { armature, .. } if armature == armature_name)
            });
            if !has_mod {
                obj.modifiers.push(Modifier::Armature {
                    armature: armature_name.to_string(),
                    enabled: true,
                });
            }
        }
        Ok(weighted)
    }

    pub fn set_vertex_weights(
        &mut self,
        mesh_name: &str,
        bone_name: &str,
        vert_indices: &[u32],
        weight: f32,
        normalize: bool,
    ) -> Result<usize, String> {
        match self.find_object(mesh_name) {
            Some(o) if matches!(o.data, ObjectData::Mesh { .. }) => {}
            Some(_) => return Err(format!("Object '{}' is not a mesh", mesh_name)),
            None => return Err(format!("Mesh '{}' not found", mesh_name)),
        }
        self.push_undo(format!("set_vertex_weights:{}:{}", mesh_name, bone_name));
        let mut updated = 0usize;
        if let Some(ObjectData::Mesh { mesh }) =
            self.find_object_mut(mesh_name).map(|o| &mut o.data)
        {
            let w = weight.clamp(0.0, 1.0);
            for &vi in vert_indices {
                if let Some(Some(v)) = mesh.verts.get_mut(vi as usize) {
                    if w <= 1e-6 {
                        v.weights.remove(bone_name);
                    } else {
                        v.weights.insert(bone_name.to_string(), w);
                    }
                    if normalize {
                        let sum: f32 = v.weights.values().sum();
                        if sum > 1e-6 {
                            for val in v.weights.values_mut() {
                                *val /= sum;
                            }
                        }
                    }
                    updated += 1;
                }
            }
        }
        Ok(updated)
    }

    pub fn add_shape_key(
        &mut self,
        mesh_name: &str,
        key_name: &str,
        deltas: std::collections::BTreeMap<u32, [f32; 3]>,
        value: f32,
    ) -> Result<(), String> {
        if key_name.trim().is_empty() {
            return Err("Shape key name cannot be empty".into());
        }
        match self.find_object(mesh_name) {
            Some(o) if matches!(o.data, ObjectData::Mesh { .. }) => {}
            Some(_) => return Err(format!("Object '{}' is not a mesh", mesh_name)),
            None => return Err(format!("Mesh '{}' not found", mesh_name)),
        }
        self.push_undo(format!("add_shape_key:{}:{}", mesh_name, key_name));
        if let Some(ObjectData::Mesh { mesh }) =
            self.find_object_mut(mesh_name).map(|o| &mut o.data)
        {
            if let Some(existing) = mesh.shape_keys.iter_mut().find(|sk| sk.name == key_name) {
                existing.deltas = deltas;
                existing.value = value.clamp(existing.min, existing.max);
            } else {
                let mut sk = ShapeKey::new(key_name);
                sk.deltas = deltas;
                sk.value = value.clamp(sk.min, sk.max);
                mesh.shape_keys.push(sk);
            }
        }
        Ok(())
    }

    pub fn set_shape_key_value(
        &mut self,
        mesh_name: &str,
        key_name: &str,
        value: f32,
    ) -> Result<f32, String> {
        let obj = self
            .find_object(mesh_name)
            .ok_or_else(|| format!("Mesh '{}' not found", mesh_name))?;
        let ObjectData::Mesh { mesh } = &obj.data else {
            return Err(format!("Object '{}' is not a mesh", mesh_name));
        };
        if !mesh.shape_keys.iter().any(|sk| sk.name == key_name) {
            return Err(format!("Shape key '{}' not found on '{}'", key_name, mesh_name));
        }
        self.push_undo(format!("set_shape_key:{}:{}", mesh_name, key_name));
        let mut clamped = value;
        if let Some(ObjectData::Mesh { mesh }) =
            self.find_object_mut(mesh_name).map(|o| &mut o.data)
        {
            if let Some(sk) = mesh.shape_keys.iter_mut().find(|sk| sk.name == key_name) {
                clamped = value.clamp(sk.min, sk.max);
                sk.value = clamped;
            }
        }
        Ok(clamped)
    }

    pub fn remove_shape_key(&mut self, mesh_name: &str, key_name: &str) -> Result<(), String> {
        let obj = self
            .find_object(mesh_name)
            .ok_or_else(|| format!("Mesh '{}' not found", mesh_name))?;
        let ObjectData::Mesh { mesh } = &obj.data else {
            return Err(format!("Object '{}' is not a mesh", mesh_name));
        };
        if !mesh.shape_keys.iter().any(|sk| sk.name == key_name) {
            return Err(format!("Shape key '{}' not found on '{}'", key_name, mesh_name));
        }
        self.push_undo(format!("remove_shape_key:{}:{}", mesh_name, key_name));
        if let Some(ObjectData::Mesh { mesh }) =
            self.find_object_mut(mesh_name).map(|o| &mut o.data)
        {
            mesh.shape_keys.retain(|sk| sk.name != key_name);
        }
        Ok(())
    }

    pub fn insert_keyframe(
        &mut self,
        target: AnimationTarget,
        frame: f32,
        value: Vec<f32>,
        interpolation: InterpolationMode,
    ) -> Result<(), String> {
        if !frame.is_finite() {
            return Err("Keyframe frame must be a finite number".into());
        }
        if value.is_empty() || value.iter().any(|v| !v.is_finite()) {
            return Err("Keyframe value must be non-empty and finite".into());
        }
        let expected_len = match &target {
            AnimationTarget::ObjectLocation { .. }
            | AnimationTarget::ObjectRotation { .. }
            | AnimationTarget::ObjectScale { .. }
            | AnimationTarget::BoneLocation { .. }
            | AnimationTarget::BoneRotation { .. }
            | AnimationTarget::BoneScale { .. } => 3,
            AnimationTarget::ShapeKeyValue { .. } => 1,
        };
        if value.len() != expected_len {
            return Err(format!(
                "Keyframe target {:?} requires {} value(s), got {}",
                target,
                expected_len,
                value.len()
            ));
        }
        self.push_undo(format!("insert_keyframe:{:.2}", frame));
        self.data
            .animation
            .insert_keyframe(target, frame, value, interpolation);
        Ok(())
    }

    pub fn delete_keyframe(&mut self, target: &AnimationTarget, frame: f32) -> bool {
        let exists = self.data.animation.tracks.iter().any(|t| {
            &t.target == target
                && t.keyframes.iter().any(|k| (k.frame - frame).abs() < 1e-3)
        });
        if !exists {
            return false;
        }
        self.push_undo(format!("delete_keyframe:{:.2}", frame));
        self.data.animation.delete_keyframe(target, frame)
    }

    /// Moves the timeline to `frame` and evaluates all animation tracks onto objects, bones, and shape keys.
    pub fn set_frame(&mut self, frame: f32) {
        self.data.animation.current_frame = frame;
        let tracks = self.data.animation.tracks.clone();
        for track in &tracks {
            let Some(val) = track.evaluate(frame) else {
                continue;
            };
            match &track.target {
                AnimationTarget::ObjectLocation { object } if val.len() >= 3 => {
                    if let Some(obj) = self.find_object_mut(object) {
                        obj.location = [val[0], val[1], val[2]];
                    }
                }
                AnimationTarget::ObjectRotation { object } if val.len() >= 3 => {
                    if let Some(obj) = self.find_object_mut(object) {
                        obj.rotation_deg = [val[0], val[1], val[2]];
                    }
                }
                AnimationTarget::ObjectScale { object } if val.len() >= 3 => {
                    if let Some(obj) = self.find_object_mut(object) {
                        obj.scale = [val[0], val[1], val[2]];
                    }
                }
                AnimationTarget::BoneLocation { armature, bone } if val.len() >= 3 => {
                    if let Some(ObjectData::Armature { armature: arm }) =
                        self.find_object_mut(armature).map(|o| &mut o.data)
                    {
                        if let Some(b) = arm.find_bone_mut(bone) {
                            b.pose_location = [val[0], val[1], val[2]];
                        }
                    }
                }
                AnimationTarget::BoneRotation { armature, bone } if val.len() >= 3 => {
                    if let Some(ObjectData::Armature { armature: arm }) =
                        self.find_object_mut(armature).map(|o| &mut o.data)
                    {
                        if let Some(b) = arm.find_bone_mut(bone) {
                            b.pose_rotation_deg = [val[0], val[1], val[2]];
                        }
                    }
                }
                AnimationTarget::BoneScale { armature, bone } if val.len() >= 3 => {
                    if let Some(ObjectData::Armature { armature: arm }) =
                        self.find_object_mut(armature).map(|o| &mut o.data)
                    {
                        if let Some(b) = arm.find_bone_mut(bone) {
                            b.pose_scale = [val[0], val[1], val[2]];
                        }
                    }
                }
                AnimationTarget::ShapeKeyValue { object, shape_key } if !val.is_empty() => {
                    if let Some(ObjectData::Mesh { mesh }) =
                        self.find_object_mut(object).map(|o| &mut o.data)
                    {
                        if let Some(sk) = mesh.shape_keys.iter_mut().find(|s| &s.name == shape_key)
                        {
                            sk.value = val[0].clamp(sk.min, sk.max);
                        }
                    }
                }
                _ => {}
            }
        }
    }

}
