mod binary;
mod edit_ops;
mod modifiers;
pub(crate) mod output;
mod primitives_curves;
mod references;
pub(crate) mod render_jobs;
mod scene_ops;
mod schema;
mod sculpt;
#[cfg(test)]
use crate::base64::encode_base64;
#[cfg(test)]
use meteor::scene::SceneData;
pub use schema::mcp_tool_definitions;
mod production;
mod rigging;
#[cfg(test)]
mod tests;
use meteor::bmesh::SelectMode;
use meteor::curves::{BevelProfile, BezierPoint, CurveObject, CurveSweepSpec};
use meteor::edit_ops::{
    self as edit, assign_face_group, assign_material_to_selected, bisect_mesh, box_project_uvs,
    diagnose_uv_overlaps, edge_slide, grid_fill, knife_cut_with_options, mark_seam,
    set_edge_crease, set_shade_smooth, unwrap_uvs_with_options, vert_slide, DeleteTarget,
    KnifeCutOptions, MergeMode, PivotMode, ProportionalEdit, UvUnwrapMethod,
};
use meteor::export::{export_glb_bytes, export_obj_string_checked, import_obj_into_scene};
use meteor::material::{AlphaMode, ProceduralTexture};
use meteor::math::{Axis, Mat4, Vec3};
use meteor::modifiers::{
    encode_multires_displacements, evaluate_modifiers, evaluate_multires_sculpt_target,
    multires_apply_base, Modifier,
};
use meteor::primitives::PrimitiveSpec;
use meteor::renderer::{pick_viewport_surface, RenderOptions};
use meteor::scene::{InteractionMode, LightKind, ObjectData, Scene};
use meteor::sculpt::{
    apply_mask_operation, apply_sculpt_stroke, shrinkwrap_to_mesh, symmetrize_x,
    voxel_remesh_with_options, MaskOperation, SculptStrokeParams,
};
use meteor::selection::{
    apply_selection_query, set_select_mode, summarize_selection, SelectAction, SelectionQuery,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolLogEntry {
    pub seq: usize,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_primitive: Option<String>,
    pub ok: bool,
    pub message: String,
}

pub struct ToolOutput {
    pub text: String,
    pub data: Value,
    pub image_png: Option<Vec<u8>>,
    pub mutated: bool,
}

impl ToolOutput {
    pub fn ok(msg: impl Into<String>, data: Value, mutated: bool) -> Self {
        Self {
            text: msg.into(),
            data,
            image_png: None,
            mutated,
        }
    }

    pub fn with_image(msg: impl Into<String>, data: Value, png: Vec<u8>) -> Self {
        Self {
            text: msg.into(),
            data,
            image_png: Some(png),
            mutated: false,
        }
    }
}

pub struct EngineState {
    pub scene: Mutex<Scene>,
    pub projects: Mutex<crate::projects::Library>,
    pub revision: std::sync::atomic::AtomicU64,
    pub model_revision: std::sync::atomic::AtomicU64,
    pub log: Mutex<Vec<ToolLogEntry>>,
    ws_clients: Mutex<Vec<(Sender<String>, bool)>>,
    meshes: Mutex<binary::MeshStore>,
    references: std::sync::Arc<Mutex<references::Session>>,
    pub render_jobs: render_jobs::RenderJobManager,
}

impl Default for EngineState {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineState {
    pub fn new() -> Self {
        Self {
            scene: Mutex::new(Scene::new()),
            projects: Default::default(),
            revision: Default::default(),
            model_revision: Default::default(),
            log: Mutex::new(Vec::new()),
            meshes: Default::default(),
            references: Default::default(),
            render_jobs: render_jobs::RenderJobManager::new(),
            ws_clients: Mutex::new(Vec::new()),
        }
    }

    pub fn mark_project_changed(&self) {
        self.revision
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn mark_changed(&self) {
        self.revision
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.model_revision
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn import_upload(&self, format: &str, bytes: &[u8]) -> Result<ToolOutput, String> {
        let output = {
            let mut scene = self.scene.lock().unwrap();
            let result = output::import_bytes(&mut scene, format, bytes)?;
            self.mark_changed();
            result
        };
        self.broadcast_scene();
        Ok(output)
    }

    pub fn preview_geometry(&self, name: &str, args: Value) -> Result<Vec<u8>, String> {
        if !matches!(name, "transform_selection" | "sculpt_stroke") {
            return Err("Unsupported geometry preview".into());
        }
        let mut preview = Scene::new();
        preview.data = self.scene.lock().unwrap().data.clone();
        preview.disable_history();
        let target = resolve_object_name(&preview, &args)?;
        if name == "transform_selection" && preview.data.active_object.as_deref() != Some(&target) {
            return Err("Edit target changed".into());
        }
        dispatch_tool(&mut preview, name, args)?;
        let mesh = preview
            .render_mesh(&target)
            .ok_or("Preview mesh not available")?;
        Ok(binary::encode(&mesh))
    }

    pub fn register_ws(&self, tx: Sender<String>, binary: bool) -> String {
        let mut clients = self.ws_clients.lock().unwrap();
        clients.push((tx, binary));
        self.snapshot(binary)
    }

    pub fn render_artifact(
        &self,
        render_id: &str,
        artifact: &str,
    ) -> Option<(&'static str, Vec<u8>)> {
        self.render_jobs.read_artifact(render_id, artifact)
    }

    pub fn mesh_bytes(&self, path: &str) -> Option<std::sync::Arc<[u8]>> {
        let chunk = self.meshes.lock().unwrap().lookup(path)?;
        Some(chunk.bytes())
    }

    pub fn viewport_snapshot_json(&self) -> String {
        self.snapshot(false)
    }

    fn snapshot(&self, binary: bool) -> String {
        #[derive(Serialize)]
        struct Update<'a> {
            r#type: &'static str,
            scene: meteor::scene::ViewportScenePayload,
            tool_log: Vec<&'a ToolLogEntry>,
        }
        let scene = self.scene.lock().unwrap();
        let mut payload = scene.to_viewport_payload();
        if binary {
            self.meshes.lock().unwrap().publish(&mut payload);
        }
        drop(scene);
        let log = self.log.lock().unwrap();
        serde_json::to_string(&Update {
            r#type: "scene_update",
            scene: payload,
            tool_log: log.iter().rev().take(40).collect(),
        })
        .unwrap()
    }

    pub fn broadcast_scene(&self) {
        let mut clients = self.ws_clients.lock().unwrap();
        let mut messages = [None, None];
        clients.retain(|(tx, binary)| {
            let msg = messages[*binary as usize].get_or_insert_with(|| self.snapshot(*binary));
            tx.send(msg.clone()).is_ok()
        });
    }

    pub fn execute_tool(&self, name: &str, args: Value) -> Result<ToolOutput, String> {
        self.execute_tool_with_sync_sequences(name, args, false)
    }

    pub fn execute_tool_with_sync_sequences(
        &self,
        name: &str,
        args: Value,
        sync_sequences: bool,
    ) -> Result<ToolOutput, String> {
        let op_str = args["operation"].as_str().unwrap_or("");
        let viewport_only = (name == "animation_ops" && op_str == "set_frame")
            || (name == "object_ops"
                && matches!(op_str, "select_active" | "select" | "set_cursor"))
            || matches!(name, "set_mode" | "select_elements");
        let project_settings_only = matches!(
            name,
            "set_render_settings"
                | "set_environment"
                | "set_camera"
                | "set_camera_optics"
                | "set_active_camera"
        );
        let operation = if name == "object_ops" {
            args["operation"].as_str().map(str::to_owned)
        } else {
            None
        };
        let source_primitive = if name == "add_primitive" {
            args["type"].as_str().map(str::to_owned)
        } else {
            None
        };
        let result = if references::TOOLS.contains(&name)
            && !(name == "compare_reference"
                && (args.get("camera").is_some() || args.get("path").is_some()))
        {
            references::execute(self, name, args)
        } else if name == "render_viewport" {
            let mut snapshot = Scene::new();
            snapshot.data = self.scene.lock().unwrap().data.clone();
            render_jobs::render_viewport_with_passes(&self.render_jobs, &snapshot, &args)
        } else if name == "render_sequence" {
            let mut snapshot = Scene::new();
            snapshot.data = self.scene.lock().unwrap().data.clone();
            snapshot.disable_history();
            let sync = sync_sequences
                || args
                    .get("synchronous")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
            self.render_jobs.start_sequence(snapshot, &args, sync)
        } else if name == "get_render_job" {
            let job_id = args
                .get("job_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing 'job_id'".to_string());
            job_id
                .and_then(|id| self.render_jobs.get_job(id))
                .map(|data| {
                    let status = data["status"].as_str().unwrap_or("unknown").to_string();
                    let done = data["completed_frames"].as_u64().unwrap_or(0);
                    let total = data["total_frames"].as_u64().unwrap_or(0);
                    ToolOutput::ok(format!("Job {status} ({done}/{total} frames)"), data, false)
                })
        } else if name == "cancel_render_job" {
            let job_id = args
                .get("job_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing 'job_id'".to_string());
            job_id
                .and_then(|id| self.render_jobs.cancel_job(id))
                .map(|data| ToolOutput::ok("Cancellation requested", data, false))
        } else if name == "get_media_capabilities" {
            let caps = render_jobs::media_capabilities_json();
            Ok(ToolOutput::ok(
                if caps.mp4 {
                    "Media capabilities: frames, sheet, gif, mp4"
                } else {
                    "Media capabilities: frames, sheet, gif (mp4 unavailable: ffmpeg not found)"
                },
                json!(caps),
                false,
            ))
        } else if name == "compare_reference" {
            let mut snapshot = Scene::new();
            snapshot.data = self.scene.lock().unwrap().data.clone();
            dispatch_tool(&mut snapshot, name, args)
        } else {
            let mut scene = self.scene.lock().unwrap();
            let outcome = dispatch_tool(&mut scene, name, args);
            if outcome.as_ref().is_ok_and(|out| out.mutated) && !viewport_only {
                if project_settings_only {
                    self.mark_project_changed();
                } else {
                    self.mark_changed();
                }
            }
            outcome
        };

        let mut log = self.log.lock().unwrap();
        let seq = log.len() + 1;
        match &result {
            Ok(out) => {
                log.push(ToolLogEntry {
                    seq,
                    tool: name.to_string(),
                    operation,
                    source_primitive,
                    ok: true,
                    message: out.text.clone(),
                });
            }
            Err(err) => {
                log.push(ToolLogEntry {
                    seq,
                    tool: name.to_string(),
                    operation,
                    source_primitive,
                    ok: false,
                    message: err.clone(),
                });
            }
        }
        drop(log);

        if let Ok(out) = &result {
            if out.mutated {
                self.broadcast_scene();
            }
        }
        result
    }
}

pub(crate) fn dispatch_tool(
    scene: &mut Scene,
    name: &str,
    args: Value,
) -> Result<ToolOutput, String> {
    match name {
        "execute_batch" => production::batch(scene, &args),
        "set_shader" => dispatch_tool(scene, "set_material", args),
        "get_scene_info" | "add_empty" | "object_transform" | "object_ops" | "undo" | "redo"
        | "checkpoint" => scene_ops::dispatch(scene, name, args),
        "set_mode"
        | "select_elements"
        | "get_selection_info"
        | "extrude_region"
        | "inset_faces"
        | "bevel"
        | "loop_cut"
        | "subdivide"
        | "bridge_edge_loops"
        | "transform_selection"
        | "mesh_ops"
        | "bisect_mesh"
        | "knife_cut" => edit_ops::dispatch(scene, name, args),
        "add_primitive"
        | "add_curve_mesh"
        | "add_curve"
        | "edit_curve"
        | "convert_curve_to_mesh" => primitives_curves::dispatch(scene, name, args),
        "add_light" | "add_camera" | "set_active_camera" | "set_material" | "pick_surface"
        | "render_viewport" | "export_model" | "import_file" => output::dispatch(scene, name, args),
        "sculpt_stroke" | "voxel_remesh" | "sculpt_mask" | "shrinkwrap" => {
            sculpt::dispatch(scene, name, args)
        }
        "add_modifier" | "modifier_ops" => modifiers::dispatch(scene, name, args),
        "add_armature" | "edit_armature" | "pose_bone" | "skin_mesh" | "shape_key_ops"
        | "animation_ops" => rigging::dispatch(scene, name, args),
        _ => production::dispatch(scene, name, args),
    }
}

fn resolve_object_name(scene: &Scene, args: &Value) -> Result<String, String> {
    if let Some(n) = args.get("object").and_then(|v| v.as_str()) {
        Ok(n.to_string())
    } else if let Some(a) = &scene.data.active_object {
        Ok(a.clone())
    } else {
        Err("No 'object' specified and no active object selected".into())
    }
}

fn ensure_edit_mode(scene: &mut Scene, args: &Value) -> Result<(), String> {
    if let Some(target) = args.get("object").and_then(|v| v.as_str()) {
        if scene.data.active_object.as_deref() != Some(target)
            || scene.data.mode != InteractionMode::Edit
        {
            scene.set_mode(InteractionMode::Edit, Some(target))?;
        }
    } else if scene.data.mode != InteractionMode::Edit {
        scene.set_mode(InteractionMode::Edit, None)?;
    }
    Ok(())
}

fn parse_field<T: for<'de> Deserialize<'de>>(args: &Value, key: &str) -> Result<T, String> {
    let val = args
        .get(key)
        .ok_or_else(|| format!("Missing field '{}'", key))?;
    serde_json::from_value(val.clone()).map_err(|e| format!("Invalid '{}': {}", key, e))
}

fn parse_field_or<T: for<'de> Deserialize<'de>>(
    args: &Value,
    key: &str,
    default: T,
) -> Result<T, String> {
    match args.get(key) {
        None => Ok(default),
        Some(v) => {
            serde_json::from_value(v.clone()).map_err(|e| format!("Invalid '{}': {}", key, e))
        }
    }
}

fn parse_vec3_opt(args: &Value, key: &str, default: [f32; 3]) -> Result<[f32; 3], String> {
    match args.get(key) {
        None => Ok(default),
        Some(v) => {
            serde_json::from_value(v.clone()).map_err(|e| format!("Invalid '{}': {}", key, e))
        }
    }
}
