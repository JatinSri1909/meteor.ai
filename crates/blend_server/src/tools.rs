use crate::base64::encode_base64;
mod production;
mod rigging;
#[cfg(test)]
mod tests;
use blend_core::bmesh::SelectMode;
use blend_core::curves::{BevelProfile, BezierPoint, CurveObject, CurveSweepSpec};
use blend_core::edit_ops::{
    self, assign_face_group, assign_material_to_selected, bisect_mesh, box_project_uvs,
    diagnose_uv_overlaps, edge_slide, grid_fill, knife_cut_with_options, mark_seam,
    set_edge_crease, set_shade_smooth, unwrap_uvs_with_options, KnifeCutOptions, UvUnwrapMethod,
    vert_slide, DeleteTarget, MergeMode, PivotMode, ProportionalEdit,
};
use blend_core::export::{export_glb_bytes, export_obj_string, import_obj_into_scene};
use blend_core::material::{AlphaMode, ProceduralTexture};
use blend_core::math::{Axis, Mat4, Vec3};
use blend_core::modifiers::{
    encode_multires_displacements, evaluate_modifiers, evaluate_multires_sculpt_target,
    multires_apply_base, Modifier,
};
use blend_core::primitives::PrimitiveSpec;
use blend_core::renderer::{pick_viewport_surface, render_scene_png, RenderOptions};
use blend_core::scene::{InteractionMode, LightKind, ObjectData, Scene, SceneData};
use blend_core::sculpt::{apply_mask_operation, apply_sculpt_stroke, shrinkwrap_to_mesh, symmetrize_x, voxel_remesh_with_options, MaskOperation, SculptStrokeParams};
use blend_core::selection::{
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
    pub log: Mutex<Vec<ToolLogEntry>>,
    pub ws_clients: Mutex<Vec<Sender<String>>>,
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
            log: Mutex::new(Vec::new()),
            ws_clients: Mutex::new(Vec::new()),
        }
    }

    pub fn register_ws(&self, tx: Sender<String>) -> String {
        self.ws_clients.lock().unwrap().push(tx);
        self.viewport_snapshot_json()
    }

    pub fn viewport_snapshot_json(&self) -> String {
        let scene = self.scene.lock().unwrap();
        let payload = scene.to_viewport_payload();
        let log = self.log.lock().unwrap();
        let recent_log: Vec<&ToolLogEntry> = log.iter().rev().take(40).collect();
        serde_json::to_string(&json!({
            "type": "scene_update",
            "scene": payload,
            "tool_log": recent_log
        }))
        .unwrap_or_else(|_| "{}".to_string())
    }

    pub fn broadcast_scene(&self) {
        if self.ws_clients.lock().unwrap().is_empty() { return; }
        let msg = self.viewport_snapshot_json();
        let mut clients = self.ws_clients.lock().unwrap();
        clients.retain(|tx| tx.send(msg.clone()).is_ok());
    }

    pub fn execute_tool(&self, name: &str, args: Value) -> Result<ToolOutput, String> {
        let result = {
            let mut scene = self.scene.lock().unwrap();
            dispatch_tool(&mut scene, name, args)
        };

        let mut log = self.log.lock().unwrap();
        let seq = log.len() + 1;
        match &result {
            Ok(out) => {
                log.push(ToolLogEntry {
                    seq,
                    tool: name.to_string(),
                    ok: true,
                    message: out.text.clone(),
                });
            }
            Err(err) => {
                log.push(ToolLogEntry {
                    seq,
                    tool: name.to_string(),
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

fn dispatch_tool(scene: &mut Scene, name: &str, args: Value) -> Result<ToolOutput, String> {
    match name {
        "execute_batch" => production::batch(scene, &args),
        "set_shader" => dispatch_tool(scene, "set_material", args),
        "get_scene_info" => {
            let summary = scene.summary();
            let mut info = serde_json::to_value(&summary).unwrap();
            info["collections"] = json!(scene.data.collections);
            info["collection_parents"] = json!(scene.data.collection_parents);
            info["render"] = json!(scene.data.render);
            Ok(ToolOutput::ok(
                format!(
                    "Scene has {} objects; mode={:?}, active={:?}",
                    summary.object_count, summary.mode, summary.active_object
                ),
                info,
                false,
            ))
        }

        "set_mode" => {
            let mode: InteractionMode = parse_field(&args, "mode")?;
            let target = args.get("object").and_then(|v| v.as_str());
            scene.set_mode(mode, target)?;
            Ok(ToolOutput::ok(
                format!("Switched to {:?} mode (active={:?})", mode, scene.data.active_object),
                json!({ "mode": scene.data.mode, "active_object": scene.data.active_object }),
                true,
            ))
        }

        "add_primitive" => {
            let spec: PrimitiveSpec = serde_json::from_value(args.clone())
                .map_err(|e| format!("Invalid primitive spec: {}", e))?;
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [0.0, 0.0, 0.0])?;
            let rotation_deg = parse_vec3_opt(&args, "rotation_deg", [0.0, 0.0, 0.0])?;
            let scale = parse_vec3_opt(&args, "scale", [1.0, 1.0, 1.0])?;

            let created = scene.add_primitive(obj_name, &spec, location, rotation_deg, scale);
            let stats = scene
                .find_object(&created)
                .and_then(|o| match &o.data {
                    ObjectData::Mesh { mesh } => Some(mesh.stats()),
                    _ => None,
                });
            Ok(ToolOutput::ok(
                format!("Created mesh '{}'", created),
                json!({ "name": created, "stats": stats }),
                true,
            ))
        }

        "add_light" => {
            let light_kind: LightKind = parse_field_or(&args, "light_kind", LightKind::Sun)?;
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [3.0, -3.0, 5.0])?;
            let rotation_deg = parse_vec3_opt(&args, "rotation_deg", [45.0, 0.0, 35.0])?;
            let color = parse_vec3_opt(&args, "color", [1.0, 1.0, 1.0])?;
            let energy = args.get("energy").and_then(|v| v.as_f64()).unwrap_or(2.0) as f32;
            let size = args.get("size").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            let size_y = args.get("size_y").and_then(|v| v.as_f64()).map(|v| v as f32);
            let created = scene.add_light_with_size(
                obj_name,
                light_kind,
                location,
                rotation_deg,
                color,
                energy,
                size,
                size_y,
            );
            Ok(ToolOutput::ok(
                format!("Added light '{}'", created),
                json!({ "name": created, "size": size, "size_y": size_y }),
                true,
            ))
        }

        "add_camera" => {
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [4.0, -4.0, 3.0])?;
            let rotation_deg = parse_vec3_opt(&args, "rotation_deg", [0.0, 0.0, 0.0])?;
            let target = if args.get("target").is_some_and(|v| !v.is_null()) {
                Some(parse_vec3_opt(&args, "target", [0.0, 0.0, 0.0])?)
            } else {
                None
            };
            let fov_deg = args.get("fov_deg").and_then(|v| v.as_f64()).unwrap_or(45.0) as f32;
            let ortho_height = args
                .get("ortho_height")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32);
            let near = args.get("near").and_then(|v| v.as_f64()).unwrap_or(0.05) as f32;
            let far = args.get("far").and_then(|v| v.as_f64()).unwrap_or(200.0) as f32;
            let set_active = args
                .get("set_active")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let created = scene.add_camera(
                obj_name,
                location,
                rotation_deg,
                target,
                fov_deg,
                ortho_height,
                near,
                far,
                set_active,
            )?;
            Ok(ToolOutput::ok(
                format!("Added camera '{}'", created),
                json!({
                    "name": created,
                    "active_camera": scene.data.active_camera
                }),
                true,
            ))
        }

        "set_active_camera" => {
            let cam_opt = match args.get("camera") {
                Some(v) if v.is_null() => None,
                Some(v) => Some(v.as_str().ok_or("Expected string or null for 'camera'")?),
                None => return Err("Missing 'camera' parameter".into()),
            };
            scene.set_active_camera(cam_opt)?;
            Ok(ToolOutput::ok(
                match &scene.data.active_camera {
                    Some(c) => format!("Set active camera to '{}'", c),
                    None => "Cleared active camera".into(),
                },
                json!({ "active_camera": scene.data.active_camera }),
                true,
            ))
        }

        "add_empty" => {
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [0.0, 0.0, 0.0])?;
            let created = scene.add_empty(obj_name, location);
            Ok(ToolOutput::ok(
                format!("Added empty '{}'", created),
                json!({ "name": created }),
                true,
            ))
        }

        "object_transform" => {
            let target = resolve_object_name(scene, &args)?;
            let apply = args.get("apply_transforms").and_then(|v| v.as_bool()).unwrap_or(false);
            let origin_geo = args.get("origin_to_geometry").and_then(|v| v.as_bool()).unwrap_or(false);

            if origin_geo {
                let new_loc = scene.origin_to_geometry(&target)?;
                return Ok(ToolOutput::ok(
                    format!("Moved origin of '{}' to geometry center", target),
                    json!({ "name": target, "location": new_loc }),
                    true,
                ));
            }
            if apply {
                scene.apply_transforms(&target)?;
                return Ok(ToolOutput::ok(
                    format!("Applied transforms to '{}'", target),
                    json!({ "name": target }),
                    true,
                ));
            }

            if scene.find_object(&target).is_none() {
                return Err(format!("Object '{}' not found", target));
            }
            scene.push_undo(format!("object_transform:{}", target));
            let delta_mode = args.get("delta").and_then(|v| v.as_bool()).unwrap_or(false);
            let obj = scene.find_object_mut(&target).unwrap();

            if let Some(loc) = args.get("location") {
                let v: [f32; 3] = serde_json::from_value(loc.clone()).map_err(|e| e.to_string())?;
                if delta_mode {
                    for (dst, src) in obj.location.iter_mut().zip(v.iter()) { *dst += *src; }
                } else {
                    obj.location = v;
                }
            }
            if let Some(rot) = args.get("rotation_deg") {
                let v: [f32; 3] = serde_json::from_value(rot.clone()).map_err(|e| e.to_string())?;
                if delta_mode {
                    for (dst, src) in obj.rotation_deg.iter_mut().zip(v.iter()) { *dst += *src; }
                } else {
                    obj.rotation_deg = v;
                }
            }
            if let Some(sc) = args.get("scale") {
                let v: [f32; 3] = serde_json::from_value(sc.clone()).map_err(|e| e.to_string())?;
                if delta_mode {
                    for (dst, src) in obj.scale.iter_mut().zip(v.iter()) { *dst *= *src; }
                } else {
                    obj.scale = v;
                }
            }
            if let Some(vis) = args.get("visible").and_then(|v| v.as_bool()) {
                obj.visible = vis;
            }
            if let Some(parent_val) = args.get("parent") {
                obj.parent = parent_val.as_str().map(|s| s.to_string());
            }
            let summary = json!({
                "name": obj.name,
                "location": obj.location,
                "rotation_deg": obj.rotation_deg,
                "scale": obj.scale,
                "visible": obj.visible,
                "parent": obj.parent,
            });
            Ok(ToolOutput::ok(
                format!("Updated object '{}'", target),
                summary,
                true,
            ))
        }

        "object_ops" => {
            let op = args
                .get("operation")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'operation'")?;
            match op {
                "select_active" => {
                    let target = args.get("object").and_then(|v| v.as_str()).ok_or("Missing 'object'")?;
                    if scene.find_object(target).is_none() {
                        return Err(format!("Object '{}' not found", target));
                    }
                    scene.data.active_object = Some(target.to_string());
                    scene.data.selected_objects = vec![target.to_string()];
                    Ok(ToolOutput::ok(
                        format!("Selected active object '{}'", target),
                        json!({ "active_object": target }),
                        true,
                    ))
                }
                "duplicate" => {
                    let target = resolve_object_name(scene, &args)?;
                    let new_name = args.get("new_name").and_then(|v| v.as_str());
                    let offset = parse_vec3_opt(&args, "offset", [0.0, 0.0, 0.0])?;
                    let created = scene.duplicate_object(&target, new_name, offset)?;
                    Ok(ToolOutput::ok(
                        format!("Duplicated '{}' as '{}'", target, created),
                        json!({ "name": created }),
                        true,
                    ))
                }
                "delete" => {
                    let target = resolve_object_name(scene, &args)?;
                    scene.delete_object(&target)?;
                    Ok(ToolOutput::ok(
                        format!("Deleted object '{}'", target),
                        json!({ "deleted": target }),
                        true,
                    ))
                }
                "join" => {
                    let target = resolve_object_name(scene, &args)?;
                    let sources: Vec<String> = parse_field(&args, "sources")?;
                    scene.join_objects(&sources, &target)?;
                    Ok(ToolOutput::ok(
                        format!("Joined {:?} into '{}'", sources, target),
                        json!({ "target": target }),
                        true,
                    ))
                }
                "separate_selected" => {
                    let new_name = args.get("new_name").and_then(|v| v.as_str());
                    let created = scene.separate_selected(new_name)?;
                    Ok(ToolOutput::ok(
                        format!("Separated selection into '{}'", created),
                        json!({ "name": created }),
                        true,
                    ))
                }
                "set_cursor" => {
                    let loc: [f32; 3] = parse_field(&args, "location")?;
                    scene.data.cursor_location = loc;
                    Ok(ToolOutput::ok(
                        format!("Moved 3D cursor to {:?}", loc),
                        json!({ "cursor_location": loc }),
                        true,
                    ))
                }
                _ => Err(format!("Unknown object_ops operation '{}'", op)),
            }
        }

        "select_elements" => {
            ensure_edit_mode(scene, &args)?;
            if let Some(m_val) = args.get("select_mode") {
                let sm: SelectMode = serde_json::from_value(m_val.clone()).map_err(|e| e.to_string())?;
                let (_, bm, _) = scene.active_mesh_mut()?;
                set_select_mode(bm, sm);
            }
            let action: SelectAction = parse_field_or(&args, "action", SelectAction::Set)?;
            let query: SelectionQuery = serde_json::from_value(args.clone())
                .map_err(|e| format!("Invalid selection query: {}", e))?;
            let (obj_name, bm, world_mat) = scene.active_mesh_mut()?;
            let summary = apply_selection_query(bm, &query, action, &world_mat)?;
            Ok(ToolOutput::ok(
                format!(
                    "Selected on '{}': {} faces, {} edges, {} verts",
                    obj_name, summary.selected_faces, summary.selected_edges, summary.selected_verts
                ),
                serde_json::to_value(summary).unwrap(),
                true,
            ))
        }

        "get_selection_info" => {
            ensure_edit_mode(scene, &args)?;
            let (obj_name, bm, _) = scene.active_mesh_mut()?;
            let summary = summarize_selection(bm);
            Ok(ToolOutput::ok(
                format!("Selection on '{}'", obj_name),
                serde_json::to_value(summary).unwrap(),
                false,
            ))
        }

        "extrude_region" => {
            ensure_edit_mode(scene, &args)?;
            let along_normal = args.get("along_normal").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let offset = if let Some(ov) = args.get("offset") {
                Some(serde_json::from_value::<[f32; 3]>(ov.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let scale = args.get("scale").and_then(|v| v.as_f64()).map(|x| x as f32);
            let individual = args.get("individual").and_then(|v| v.as_bool()).unwrap_or(false);

            scene.push_undo("extrude_region");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit_ops::extrude_region_opts(bm, along_normal, offset, scale, individual)?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!(
                    "Extruded selection (along_normal={}, faces_now={})",
                    along_normal, stats.faces
                ),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "inset_faces" => {
            ensure_edit_mode(scene, &args)?;
            let thickness = args.get("thickness").and_then(|v| v.as_f64()).unwrap_or(0.1) as f32;
            let depth = args.get("depth").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let individual = args.get("individual").and_then(|v| v.as_bool()).unwrap_or(false);

            scene.push_undo("inset_faces");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit_ops::inset_faces(bm, thickness, depth, individual)?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!("Inset faces (thickness={}, depth={})", thickness, depth),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "bevel" => {
            ensure_edit_mode(scene, &args)?;
            let offset = args.get("offset").and_then(|v| v.as_f64()).unwrap_or(0.05) as f32;
            let segments = args.get("segments").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
            let profile = args.get("profile").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;

            scene.push_undo("bevel");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit_ops::bevel(bm, offset, segments, profile)?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!("Beveled selection (offset={}, segments={})", offset, segments),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "loop_cut" => {
            ensure_edit_mode(scene, &args)?;
            let seed_edge = args.get("seed_edge").and_then(|v| v.as_u64()).map(|x| x as u32);
            let near_point = if let Some(pt) = args.get("near_point") {
                Some(serde_json::from_value::<[f32; 3]>(pt.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let cuts = args.get("cuts").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
            let slide = args.get("slide").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;

            scene.push_undo("loop_cut");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit_ops::loop_cut(bm, seed_edge, near_point, cuts, slide)?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!("Inserted {} loop cut(s) (faces_now={})", cuts, stats.faces),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "subdivide" => {
            ensure_edit_mode(scene, &args)?;
            let cuts = args.get("cuts").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
            let smoothness = args.get("smoothness").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;

            scene.push_undo("subdivide");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit_ops::subdivide(bm, cuts, smoothness)?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!("Subdivided selection (cuts={}, faces_now={})", cuts, stats.faces),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "bridge_edge_loops" => {
            ensure_edit_mode(scene, &args)?;
            let segments = args.get("segments").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
            let twist = args.get("twist").and_then(|v| v.as_i64()).unwrap_or(0) as i32;

            scene.push_undo("bridge_edge_loops");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit_ops::bridge_edge_loops(bm, segments, twist)?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!("Bridged edge loops (segments={})", segments),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "transform_selection" => {
            ensure_edit_mode(scene, &args)?;
            let translate = parse_vec3_opt(&args, "translate", [0.0, 0.0, 0.0])?;
            let rotate_deg = parse_vec3_opt(&args, "rotate_deg", [0.0, 0.0, 0.0])?;
            let scale = parse_vec3_opt(&args, "scale", [1.0, 1.0, 1.0])?;
            let pivot: PivotMode = parse_field_or(&args, "pivot", PivotMode::Median)?;
            let proportional: Option<ProportionalEdit> = if let Some(pv) = args.get("proportional") {
                if pv.is_null() {
                    None
                } else {
                    Some(serde_json::from_value(pv.clone()).map_err(|e| e.to_string())?)
                }
            } else {
                None
            };

            let cursor_world = Vec3::from_array(scene.data.cursor_location);
            scene.push_undo("transform_selection");
            let (_, bm, world_mat) = scene.active_mesh_mut()?;
            let cursor_local = world_mat
                .inverse()
                .unwrap_or(blend_core::math::Mat4::IDENTITY)
                .transform_point(cursor_world);
            let summary = edit_ops::transform_selection(
                bm,
                translate,
                rotate_deg,
                scale,
                pivot,
                cursor_local,
                proportional,
            )?;
            Ok(ToolOutput::ok(
                "Transformed selected geometry".to_string(),
                serde_json::to_value(summary).unwrap(),
                true,
            ))
        }

        "mesh_ops" => {
            let op = args
                .get("operation")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'operation'")?;
            if op == "uv_overlap_check" {
                let target = resolve_object_name(scene, &args)?;
                let object = scene.find_object(&target)
                    .ok_or_else(|| format!("Object '{}' not found", target))?;
                let ObjectData::Mesh { mesh } = &object.data else {
                    return Err(format!("Object '{}' is not a mesh", target));
                };
                let only_selected = parse_field_or(&args, "only_selected", false)?;
                let diag = diagnose_uv_overlaps(mesh, only_selected);
                return Ok(ToolOutput::ok(
                    format!(
                        "UV check: {} tris, {} overlapping pairs, {} flipped, {} degenerate, {} out-of-bounds",
                        diag.total_tris, diag.overlapping_pairs, diag.flipped_tris,
                        diag.degenerate_tris, diag.out_of_bounds_tris
                    ),
                    json!({
                        "selection": summarize_selection(mesh),
                        "stats": mesh.stats(),
                        "uv_diagnostics": diag
                    }),
                    false,
                ));
            }
            ensure_edit_mode(scene, &args)?;
            let cursor_world = Vec3::from_array(scene.data.cursor_location);
            scene.push_undo(format!("mesh_ops:{}", op));
            let (_, bm, world_mat) = scene.active_mesh_mut()?;
            let cursor_local = world_mat
                .inverse()
                .unwrap_or(blend_core::math::Mat4::IDENTITY)
                .transform_point(cursor_world);

            let summary = match op {
                "make_face" => edit_ops::make_face(bm)?,
                "merge_vertices" => {
                    let mode: MergeMode = parse_field_or(&args, "merge_mode", MergeMode::Center)?;
                    edit_ops::merge_vertices(bm, mode, cursor_local)?
                }
                "delete" => {
                    let target: DeleteTarget = parse_field_or(&args, "target", DeleteTarget::Faces)?;
                    edit_ops::delete_selected(bm, target)?
                }
                "smooth_vertices" => {
                    let iters = args.get("iterations").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
                    let factor = args.get("factor").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
                    edit_ops::smooth_vertices(bm, iters, factor)
                }
                "to_sphere" => {
                    let factor = args.get("factor").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                    let radius = args.get("radius").and_then(|v| v.as_f64()).map(|x| x as f32);
                    edit_ops::to_sphere(bm, factor, radius)?
                }
                "flatten" => {
                    let axis: Axis = parse_field(&args, "axis")?;
                    edit_ops::flatten(bm, axis)?
                }
                "poke_faces" => {
                    let offset = args.get("offset").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    edit_ops::poke_faces(bm, offset)?
                }
                "triangulate" => edit_ops::triangulate_selected(bm),
                "recalculate_normals" => {
                    let inside = args.get("inside").and_then(|v| v.as_bool()).unwrap_or(false);
                    bm.recalculate_normals(inside);
                    summarize_selection(bm)
                }
                "flip_normals" => {
                    let fids: Vec<_> = bm
                        .face_ids()
                        .into_iter()
                        .filter(|&f| bm.face(f).map(|x| x.select).unwrap_or(false))
                        .collect();
                    for f in fids {
                        bm.flip_face(f);
                    }
                    bm.recompute_normals();
                    summarize_selection(bm)
                }
                "spin" => {
                    let steps = args.get("steps").and_then(|v| v.as_u64()).unwrap_or(16) as usize;
                    let angle_deg = args.get("angle_deg").and_then(|v| v.as_f64()).unwrap_or(360.0) as f32;
                    let axis: Axis = parse_field_or(&args, "axis", Axis::Z)?;
                    let center = parse_vec3_opt(&args, "center", [0.0, 0.0, 0.0])?;
                    edit_ops::spin(bm, steps, angle_deg, axis, center)?
                }
                "box_project_uvs" => {
                    let scale = args.get("scale").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                    box_project_uvs(bm, scale);
                    summarize_selection(bm)
                }
                "shade_smooth" => {
                    let smooth = args.get("smooth").and_then(|v| v.as_bool()).unwrap_or(true);
                    let only_sel = args.get("only_selected").and_then(|v| v.as_bool()).unwrap_or(false);
                    set_shade_smooth(bm, smooth, only_sel);
                    summarize_selection(bm)
                }
                "assign_face_group" => {
                    let group_name = args
                        .get("group_name")
                        .and_then(|v| v.as_str())
                        .ok_or("Missing 'group_name'")?;
                    assign_face_group(bm, group_name);
                    summarize_selection(bm)
                }
                "set_edge_crease" => {
                    let crease = args.get("crease").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                    set_edge_crease(bm, crease);
                    summarize_selection(bm)
                }
                "symmetrize_x" => {
                    let pos_to_neg = args
                        .get("positive_to_negative")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    symmetrize_x(bm, pos_to_neg);
                    summarize_selection(bm)
                }
                "edge_slide" => {
                    let factor = args.get("factor").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
                    let clamp = args.get("clamp").and_then(|v| v.as_bool()).unwrap_or(true);
                    edge_slide(bm, factor, clamp)?
                }
                "vert_slide" => {
                    let factor = args.get("factor").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
                    let clamp = args.get("clamp").and_then(|v| v.as_bool()).unwrap_or(true);
                    let direction = if let Some(dv) = args.get("direction") {
                        Some(serde_json::from_value::<[f32; 3]>(dv.clone()).map_err(|e| e.to_string())?)
                    } else {
                        None
                    };
                    vert_slide(bm, factor, clamp, direction)?
                }
                "grid_fill" => {
                    let span = args.get("span").and_then(|v| v.as_u64()).map(|x| x as usize);
                    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    grid_fill(bm, span, offset)?
                }
                "mark_seam" => {
                    let clear = args.get("clear").and_then(|v| v.as_bool()).unwrap_or(false);
                    mark_seam(bm, clear);
                    summarize_selection(bm)
                }
                "unwrap_uvs" => {
                    let margin = args.get("margin").and_then(|v| v.as_f64()).unwrap_or(0.02) as f32;
                    let only_sel = args.get("only_selected").and_then(|v| v.as_bool()).unwrap_or(false);
                    let method = match args.get("method").and_then(|v| v.as_str()).unwrap_or("lscm") {
                        "lscm" => UvUnwrapMethod::Lscm,
                        "abf" => UvUnwrapMethod::Abf,
                        other => return Err(format!("Unknown unwrap_uvs method '{}' (use 'lscm' or 'abf')", other)),
                    };
                    let islands = unwrap_uvs_with_options(bm, margin, method, only_sel)?;
                    let diag = diagnose_uv_overlaps(bm, only_sel);
                    let summary = summarize_selection(bm);
                    let stats = bm.stats();
                    return Ok(ToolOutput::ok(
                        format!(
                            "Unwrapped UVs ({:?}, {} islands, {} overlapping pairs)",
                            method, islands, diag.overlapping_pairs
                        ),
                        json!({
                            "selection": summary,
                            "stats": stats,
                            "method": method,
                            "islands": islands,
                            "uv_diagnostics": diag
                        }),
                        true,
                    ));
                }
                _ => return Err(format!("Unknown mesh_ops operation '{}'", op)),
            };

            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!("Executed mesh_ops '{}'", op),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "add_curve_mesh" => {
            let spec: CurveSweepSpec = serde_json::from_value(args.clone())
                .map_err(|e| format!("Invalid curve spec: {}", e))?;
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [0.0, 0.0, 0.0])?;
            let created = scene.add_curve_mesh(obj_name, &spec, location)?;
            let stats = scene.find_object(&created).and_then(|o| match &o.data {
                ObjectData::Mesh { mesh } => Some(mesh.stats()),
                _ => None,
            });
            Ok(ToolOutput::ok(
                format!("Created curve mesh '{}'", created),
                json!({ "name": created, "stats": stats }),
                true,
            ))
        }

        "bisect_mesh" => {
            ensure_edit_mode(scene, &args)?;
            let plane_co: [f32; 3] = parse_field(&args, "plane_co")?;
            let plane_no: [f32; 3] = parse_field(&args, "plane_no")?;
            let clear_inner = args.get("clear_inner").and_then(|v| v.as_bool()).unwrap_or(false);
            let clear_outer = args.get("clear_outer").and_then(|v| v.as_bool()).unwrap_or(false);
            let fill = args.get("fill").and_then(|v| v.as_bool()).unwrap_or(false);
            let only_selected = args.get("only_selected").and_then(|v| v.as_bool()).unwrap_or(false);
            scene.push_undo("bisect_mesh");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = bisect_mesh(bm, plane_co, plane_no, clear_inner, clear_outer, fill, only_selected)?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!("Bisected mesh ({} cut edges selected)", summary.selected_edges),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "knife_cut" => {
            ensure_edit_mode(scene, &args)?;
            let points: Vec<[f32; 3]> = parse_field(&args, "points")?;
            let world_space = args.get("world_space").and_then(|v| v.as_bool()).unwrap_or(true);
            let only_selected = args.get("only_selected").and_then(|v| v.as_bool()).unwrap_or(false);
            let view_dir: Option<[f32; 3]> = if args.get("view_dir").is_some() && !args["view_dir"].is_null() {
                Some(parse_field(&args, "view_dir")?)
            } else {
                None
            };
            let occlude_geometry = args
                .get("occlude_geometry")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            scene.push_undo("knife_cut");
            let (_, bm, world_mat) = scene.active_mesh_mut()?;
            let summary = knife_cut_with_options(
                bm,
                &points,
                &world_mat,
                KnifeCutOptions {
                    world_space,
                    only_selected,
                    view_dir,
                    occlude_geometry,
                },
            )?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!("Knife cut created {} edges", summary.selected_edges),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "add_curve" => {
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [0.0, 0.0, 0.0])?;
            let rotation_deg = parse_vec3_opt(&args, "rotation_deg", [0.0, 0.0, 0.0])?;
            let scale = parse_vec3_opt(&args, "scale", [1.0, 1.0, 1.0])?;
            let cyclic = args.get("cyclic").and_then(|v| v.as_bool()).unwrap_or(false);
            let bevel_depth = args.get("bevel_depth").and_then(|v| v.as_f64()).unwrap_or(0.05) as f32;
            let profile: BevelProfile = if let Some(pv) = args.get("profile") {
                serde_json::from_value(pv.clone()).map_err(|e| format!("Invalid profile: {}", e))?
            } else {
                BevelProfile::default()
            };

            let mut curve = if let Some(bpv) = args.get("bezier_points") {
                let bezier_points: Vec<BezierPoint> = serde_json::from_value(bpv.clone())
                    .map_err(|e| format!("Invalid bezier_points: {}", e))?;
                CurveObject {
                    points: bezier_points,
                    cyclic,
                    resolution: 12,
                    bevel_depth: bevel_depth.max(0.0005),
                    aspect_y: 1.0,
                    taper_start: 1.0,
                    taper_end: 1.0,
                    cap_ends: true,
                    smooth: true,
                    up_hint: None,
                    profile,
                }
            } else {
                let pts: Vec<[f32; 3]> = parse_field(&args, "points")?;
                CurveObject::from_control_points(&pts, cyclic, bevel_depth, profile)?
            };

            if let Some(res) = args.get("resolution").and_then(|v| v.as_u64()) {
                curve.resolution = res as usize;
            }
            if let Some(ay) = args.get("aspect_y").and_then(|v| v.as_f64()) {
                curve.aspect_y = ay as f32;
            }
            if let Some(ts) = args.get("taper_start").and_then(|v| v.as_f64()) {
                curve.taper_start = ts as f32;
            }
            if let Some(te) = args.get("taper_end").and_then(|v| v.as_f64()) {
                curve.taper_end = te as f32;
            }
            if let Some(cap) = args.get("cap_ends").and_then(|v| v.as_bool()) {
                curve.cap_ends = cap;
            }
            if let Some(sm) = args.get("smooth").and_then(|v| v.as_bool()) {
                curve.smooth = sm;
            }
            if let Some(uh) = args.get("up_hint") {
                curve.up_hint = Some(serde_json::from_value(uh.clone()).map_err(|e| e.to_string())?);
            }

            let created = scene.add_curve(obj_name, curve, location, rotation_deg, scale)?;
            let stats = scene.evaluated_mesh(&created).map(|m| m.stats());
            Ok(ToolOutput::ok(
                format!("Created live curve '{}'", created),
                json!({ "name": created, "stats": stats }),
                true,
            ))
        }

        "edit_curve" => {
            let target = resolve_object_name(scene, &args)?;
            match scene.find_object(&target) {
                None => return Err(format!("Object '{}' not found", target)),
                Some(o) if !matches!(o.data, ObjectData::Curve { .. }) => {
                    return Err(format!("Object '{}' is not a live curve", target));
                }
                _ => {}
            }
            let ObjectData::Curve { mut curve } = scene.find_object(&target).unwrap().data.clone() else {
                unreachable!();
            };

            if let Some(bpv) = args.get("bezier_points") {
                curve.points = serde_json::from_value(bpv.clone())
                    .map_err(|e| format!("Invalid bezier_points: {}", e))?;
            }
            if let Some(up) = args.get("update_point") {
                let idx = up.get("index").and_then(|v| v.as_u64()).ok_or("update_point requires 'index'")? as usize;
                let pt = curve.points.get_mut(idx).ok_or_else(|| format!("Control point index {} out of range", idx))?;
                if let Some(co) = up.get("co") {
                    pt.co = serde_json::from_value(co.clone()).map_err(|e| e.to_string())?;
                }
                if let Some(hl) = up.get("handle_left") {
                    pt.handle_left = serde_json::from_value(hl.clone()).map_err(|e| e.to_string())?;
                }
                if let Some(hr) = up.get("handle_right") {
                    pt.handle_right = serde_json::from_value(hr.clone()).map_err(|e| e.to_string())?;
                }
                if let Some(r) = up.get("radius").and_then(|v| v.as_f64()) {
                    pt.radius = r as f32;
                }
                if let Some(td) = up.get("tilt_deg").and_then(|v| v.as_f64()) {
                    pt.tilt_deg = td as f32;
                }
            }
            if let Some(c) = args.get("cyclic").and_then(|v| v.as_bool()) { curve.cyclic = c; }
            if let Some(res) = args.get("resolution").and_then(|v| v.as_u64()) { curve.resolution = res as usize; }
            if let Some(bd) = args.get("bevel_depth").and_then(|v| v.as_f64()) { curve.bevel_depth = (bd as f32).max(0.0005); }
            if let Some(ay) = args.get("aspect_y").and_then(|v| v.as_f64()) { curve.aspect_y = ay as f32; }
            if let Some(ts) = args.get("taper_start").and_then(|v| v.as_f64()) { curve.taper_start = ts as f32; }
            if let Some(te) = args.get("taper_end").and_then(|v| v.as_f64()) { curve.taper_end = te as f32; }
            if let Some(cap) = args.get("cap_ends").and_then(|v| v.as_bool()) { curve.cap_ends = cap; }
            if let Some(sm) = args.get("smooth").and_then(|v| v.as_bool()) { curve.smooth = sm; }
            if let Some(pv) = args.get("profile") {
                curve.profile = serde_json::from_value(pv.clone()).map_err(|e| e.to_string())?;
            }

            curve.to_bmesh()?;
            scene.push_undo(format!("edit_curve:{}", target));
            scene.find_object_mut(&target).unwrap().data = ObjectData::Curve { curve };
            let stats = scene.evaluated_mesh(&target).map(|m| m.stats());
            Ok(ToolOutput::ok(
                format!("Updated live curve '{}'", target),
                json!({ "name": target, "stats": stats }),
                true,
            ))
        }

        "convert_curve_to_mesh" => {
            let target = resolve_object_name(scene, &args)?;
            let stats = scene.convert_curve_to_mesh(&target)?;
            Ok(ToolOutput::ok(
                format!("Converted live curve '{}' to editable mesh", target),
                json!({ "name": target, "stats": stats }),
                true,
            ))
        }

        "sculpt_stroke" => {
            let target = resolve_object_name(scene, &args)?;
            let params: SculptStrokeParams = serde_json::from_value(args.clone())
                .map_err(|e| format!("Invalid sculpt_stroke params: {}", e))?;
            let world_mat = scene.object_world_matrix(&target);
            let multires_info = {
                let obj = scene
                    .find_object(&target)
                    .ok_or_else(|| format!("Object '{}' not found", target))?;
                if !matches!(obj.data, ObjectData::Mesh { .. }) {
                    return Err(format!("Object '{}' is not a mesh", target));
                }
                obj.modifiers.iter().enumerate().find_map(|(i, m)| match m {
                    Modifier::Multires {
                        levels,
                        sculpt_level,
                        smooth,
                        displacements,
                        masks,
                        enabled: true,
                    } if *sculpt_level > 0 && *levels > 0 => {
                        Some((i, *levels, *sculpt_level, *smooth, displacements.clone(), masks.clone()))
                    }
                    _ => None,
                })
            };

            if let Some((mod_idx, levels, sculpt_level, smooth, displacements, masks)) = multires_info {
                if params.dyntopo {
                    return Err(
                        "Cannot use dyntopo while sculpting an active Multires level (> 0); disable dyntopo, set sculpt_level to 0, or apply the Multires modifier"
                            .into(),
                    );
                }
                let target_level = sculpt_level.min(levels).min(4);
                let pre_mesh = {
                    let obj = scene.find_object(&target).unwrap();
                    let ObjectData::Mesh { mesh } = &obj.data else {
                        unreachable!();
                    };
                    if mod_idx == 0 {
                        mesh.clone()
                    } else {
                        evaluate_modifiers(mesh, &obj.modifiers[..mod_idx], |_| None)
                    }
                };
                let (mut sculpt_mesh, ref_positions, ref_frames) = evaluate_multires_sculpt_target(
                    &pre_mesh,
                    levels,
                    target_level,
                    smooth,
                    &displacements,
                );
                if let Some(level_masks) = masks.get(&target_level) {
                    let vids = sculpt_mesh.vert_ids();
                    if level_masks.len() == vids.len() {
                        for (vid, &m) in vids.into_iter().zip(level_masks.iter()) {
                            if let Some(v) = sculpt_mesh.vert_mut(vid) {
                                v.mask = m;
                            }
                        }
                    }
                }
                let affected = apply_sculpt_stroke(&mut sculpt_mesh, &params, &world_mat)?;
                let new_deltas = encode_multires_displacements(&sculpt_mesh, &ref_positions, &ref_frames);
                let new_masks: Vec<f32> = sculpt_mesh
                    .vert_ids()
                    .into_iter()
                    .map(|vid| sculpt_mesh.vert(vid).map(|v| v.mask).unwrap_or(0.0))
                    .collect();
                let stats = sculpt_mesh.stats();

                scene.push_undo(format!("sculpt_stroke_multires:{}:L{}", target, target_level));
                let obj = scene.find_object_mut(&target).unwrap();
                if let Some(Modifier::Multires { displacements, masks, .. }) = obj.modifiers.get_mut(mod_idx) {
                    displacements.insert(target_level, new_deltas);
                    masks.insert(target_level, new_masks);
                }
                return Ok(ToolOutput::ok(
                    format!(
                        "Applied {:?} sculpt stroke on '{}' Multires level {} ({} vert hits)",
                        params.brush, target, target_level, affected
                    ),
                    json!({
                        "object": target,
                        "multires_level": target_level,
                        "affected": affected,
                        "stats": stats
                    }),
                    true,
                ));
            }

            let mut mesh_copy = match &scene.find_object(&target).unwrap().data {
                ObjectData::Mesh { mesh } => mesh.clone(),
                _ => unreachable!(),
            };
            let affected = apply_sculpt_stroke(&mut mesh_copy, &params, &world_mat)?;
            let stats = mesh_copy.stats();
            scene.push_undo(format!("sculpt_stroke:{}", target));
            scene.find_object_mut(&target).unwrap().data = ObjectData::Mesh { mesh: mesh_copy };
            Ok(ToolOutput::ok(
                format!("Applied {:?} sculpt stroke on '{}' ({} vert hits)", params.brush, target, affected),
                json!({ "object": target, "affected": affected, "stats": stats }),
                true,
            ))
        }

        "voxel_remesh" => {
            let target = resolve_object_name(scene, &args)?;
            let voxel_size = args.get("voxel_size").and_then(|v| v.as_f64()).unwrap_or(0.06) as f32;
            let iterations = |field, default, max| match args.get(field) {
                None => Ok(default),
                Some(value) => value
                    .as_u64()
                    .filter(|&count| count <= max)
                    .map(|count| count as usize)
                    .ok_or_else(|| format!("'{field}' must be an integer from 0 through {max}")),
            };
            let smooth_iterations = iterations("smooth_iterations", 1, 10)?;
            let blend_iterations = iterations("blend_iterations", 0, 8)?;
            let max_resolution = match args.get("max_resolution") {
                None => 256usize,
                Some(value) => value
                    .as_u64()
                    .filter(|&r| (16..=256).contains(&r))
                    .map(|r| r as usize)
                    .ok_or_else(|| "'max_resolution' must be an integer from 16 through 256".to_string())?,
            };
            match scene.find_object(&target) {
                None => return Err(format!("Object '{}' not found", target)),
                Some(o) if !matches!(o.data, ObjectData::Mesh { .. }) => {
                    return Err(format!("Object '{}' is not a mesh", target));
                }
                _ => {}
            }
            let last_multires_idx = scene
                .find_object(&target)
                .and_then(|o| {
                    o.modifiers
                        .iter()
                        .rposition(|m| matches!(m, Modifier::Multires { enabled: true, .. }))
                });
            let baked_multires_mesh = if let Some(m_idx) = last_multires_idx {
                let obj = scene.find_object(&target).unwrap();
                let ObjectData::Mesh { mesh } = &obj.data else {
                    unreachable!();
                };
                // Evaluate Multires at its full `levels` so switching to a lower `sculpt_level`
                // never discards finer sculpted detail during voxel_remesh.
                let full_mods: Vec<Modifier> = obj.modifiers[..=m_idx]
                    .iter()
                    .map(|m| match m {
                        Modifier::Multires {
                            levels,
                            smooth,
                            displacements,
                            masks,
                            enabled,
                            ..
                        } => Modifier::Multires {
                            levels: *levels,
                            sculpt_level: *levels,
                            smooth: *smooth,
                            displacements: displacements.clone(),
                            masks: masks.clone(),
                            enabled: *enabled,
                        },
                        other => other.clone(),
                    })
                    .collect();
                Some(evaluate_modifiers(mesh, &full_mods, |other| {
                    scene.evaluated_mesh(other)
                }))
            } else {
                None
            };

            scene.push_undo(format!("voxel_remesh:{}", target));
            let obj = scene.find_object_mut(&target).unwrap();
            if let (Some(m_idx), Some(mut baked)) = (last_multires_idx, baked_multires_mesh) {
                let (verts, faces) = voxel_remesh_with_options(
                    &mut baked,
                    voxel_size,
                    smooth_iterations,
                    blend_iterations,
                    max_resolution,
                )?;
                obj.data = ObjectData::Mesh { mesh: baked };
                obj.modifiers.drain(0..=m_idx);
                let ObjectData::Mesh { mesh } = &obj.data else {
                    unreachable!();
                };
                let stats = mesh.stats();
                return Ok(ToolOutput::ok(
                    format!("Voxel remeshed '{}' -> {} verts, {} quad faces", target, verts, faces),
                    json!({
                        "object": target,
                        "voxel_size": voxel_size,
                        "blend_iterations": blend_iterations,
                        "max_resolution": max_resolution,
                        "stats": stats
                    }),
                    true,
                ));
            }
            let ObjectData::Mesh { mesh } = &mut obj.data else {
                unreachable!();
            };
            let (verts, faces) = voxel_remesh_with_options(
                mesh,
                voxel_size,
                smooth_iterations,
                blend_iterations,
                max_resolution,
            )?;
            let stats = mesh.stats();
            Ok(ToolOutput::ok(
                format!("Voxel remeshed '{}' -> {} verts, {} quad faces", target, verts, faces),
                json!({
                    "object": target,
                    "voxel_size": voxel_size,
                    "blend_iterations": blend_iterations,
                    "max_resolution": max_resolution,
                    "stats": stats
                }),
                true,
            ))
        }

        "sculpt_mask" => {
            let target = resolve_object_name(scene, &args)?;
            let op: MaskOperation = parse_field(&args, "operation")?;
            let value = args.get("value").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            let iterations = args.get("iterations").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
            match scene.find_object(&target) {
                None => return Err(format!("Object '{}' not found", target)),
                Some(o) if !matches!(o.data, ObjectData::Mesh { .. }) => {
                    return Err(format!("Object '{}' is not a mesh", target));
                }
                _ => {}
            }
            let multires_info = {
                let obj = scene.find_object(&target).unwrap();
                obj.modifiers.iter().enumerate().find_map(|(i, m)| match m {
                    Modifier::Multires {
                        levels,
                        sculpt_level,
                        smooth,
                        displacements,
                        masks,
                        enabled: true,
                    } if *sculpt_level > 0 && *levels > 0 => {
                        Some((i, *levels, *sculpt_level, *smooth, displacements.clone(), masks.clone()))
                    }
                    _ => None,
                })
            };
            if let Some((mod_idx, levels, sculpt_level, smooth, displacements, masks)) = multires_info {
                let target_level = sculpt_level.min(levels).min(4);
                let pre_mesh = {
                    let obj = scene.find_object(&target).unwrap();
                    let ObjectData::Mesh { mesh } = &obj.data else {
                        unreachable!();
                    };
                    if mod_idx == 0 {
                        mesh.clone()
                    } else {
                        evaluate_modifiers(mesh, &obj.modifiers[..mod_idx], |_| None)
                    }
                };
                let (mut sculpt_mesh, _, _) = evaluate_multires_sculpt_target(
                    &pre_mesh,
                    levels,
                    target_level,
                    smooth,
                    &displacements,
                );
                if let Some(level_masks) = masks.get(&target_level) {
                    let vids = sculpt_mesh.vert_ids();
                    if level_masks.len() == vids.len() {
                        for (vid, &m) in vids.into_iter().zip(level_masks.iter()) {
                            if let Some(v) = sculpt_mesh.vert_mut(vid) {
                                v.mask = m;
                            }
                        }
                    }
                }
                let count = apply_mask_operation(&mut sculpt_mesh, op, value, iterations);
                let new_masks: Vec<f32> = sculpt_mesh
                    .vert_ids()
                    .into_iter()
                    .map(|vid| sculpt_mesh.vert(vid).map(|v| v.mask).unwrap_or(0.0))
                    .collect();
                scene.push_undo(format!("sculpt_mask_multires:{}:L{}", target, target_level));
                let obj = scene.find_object_mut(&target).unwrap();
                if let Some(Modifier::Multires { masks, .. }) = obj.modifiers.get_mut(mod_idx) {
                    masks.insert(target_level, new_masks);
                }
                return Ok(ToolOutput::ok(
                    format!(
                        "Applied {:?} sculpt mask on '{}' Multires level {} ({} verts)",
                        op, target, target_level, count
                    ),
                    json!({ "object": target, "multires_level": target_level, "operation": op, "verts": count }),
                    true,
                ));
            }
            scene.push_undo(format!("sculpt_mask:{}", target));
            let obj = scene.find_object_mut(&target).unwrap();
            let ObjectData::Mesh { mesh } = &mut obj.data else {
                unreachable!();
            };
            let count = apply_mask_operation(mesh, op, value, iterations);
            Ok(ToolOutput::ok(
                format!("Applied {:?} sculpt mask on '{}' ({} verts)", op, target, count),
                json!({ "object": target, "operation": op, "verts": count }),
                true,
            ))
        }

        "shrinkwrap" => {
            let source = resolve_object_name(scene, &args)?;
            let target_name = args
                .get("target_object")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'target_object'")?;
            let offset = args.get("offset").and_then(|v| v.as_f64()).unwrap_or(0.002) as f32;
            let only_selected = args
                .get("only_selected")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let target_eval = scene
                .evaluated_mesh(target_name)
                .ok_or_else(|| format!("Target mesh '{}' not found", target_name))?;
            let src_inv = scene
                .object_world_matrix(&source)
                .inverse()
                .unwrap_or(Mat4::IDENTITY);
            let target_to_local = src_inv * scene.object_world_matrix(target_name);

            if scene.find_object(&source).is_none() {
                return Err(format!("Object '{}' not found", source));
            }
            scene.push_undo(format!("shrinkwrap:{}", source));
            let obj = scene.find_object_mut(&source).unwrap();
            let ObjectData::Mesh { mesh } = &mut obj.data else {
                return Err(format!("Object '{}' is not a mesh", source));
            };
            let wrapped = shrinkwrap_to_mesh(mesh, &target_eval, &target_to_local, offset, only_selected)?;
            Ok(ToolOutput::ok(
                format!("Shrinkwrapped {} vertices of '{}' onto '{}'", wrapped, source, target_name),
                json!({ "object": source, "target": target_name, "wrapped_verts": wrapped }),
                true,
            ))
        }

        "add_modifier" => {
            let target = resolve_object_name(scene, &args)?;
            let mod_val = args
                .get("modifier")
                .cloned()
                .unwrap_or_else(|| args.clone());
            let mut modifier: Modifier =
                serde_json::from_value(mod_val.clone()).map_err(|e| format!("Invalid modifier: {}", e))?;
            if let Modifier::Multires {
                levels,
                sculpt_level,
                ..
            } = &mut modifier
            {
                *levels = (*levels).min(4);
                if mod_val.get("sculpt_level").is_none() {
                    *sculpt_level = *levels;
                } else {
                    *sculpt_level = (*sculpt_level).min(*levels);
                }
            }
            if scene.find_object(&target).is_none() {
                return Err(format!("Object '{}' not found", target));
            }
            scene.push_undo(format!("add_modifier:{}", target));
            let mname = modifier.name().to_string();
            let obj = scene.find_object_mut(&target).unwrap();
            obj.modifiers.push(modifier);
            let idx = obj.modifiers.len() - 1;
            let eval_stats = scene.evaluated_mesh(&target).map(|m| m.stats());
            Ok(ToolOutput::ok(
                format!("Added {} modifier (#{} ) to '{}'", mname, idx, target),
                json!({ "object": target, "modifier_index": idx, "evaluated_stats": eval_stats }),
                true,
            ))
        }

        "modifier_ops" => {
            let target = resolve_object_name(scene, &args)?;
            let op = args
                .get("operation")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'operation'")?;
            let index = args.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            match op {
                "apply" => {
                    let mname = scene.apply_modifier(&target, index)?;
                    Ok(ToolOutput::ok(
                        format!("Applied {} modifier to '{}'", mname, target),
                        json!({ "object": target, "applied": mname }),
                        true,
                    ))
                }
                "remove" => {
                    if scene.find_object(&target).is_none() {
                        return Err(format!("Object '{}' not found", target));
                    }
                    scene.push_undo(format!("remove_modifier:{}", target));
                    let obj = scene.find_object_mut(&target).unwrap();
                    if index >= obj.modifiers.len() {
                        return Err("Modifier index out of bounds".into());
                    }
                    let removed = obj.modifiers.remove(index).name().to_string();
                    Ok(ToolOutput::ok(
                        format!("Removed {} modifier from '{}'", removed, target),
                        json!({ "object": target, "removed": removed }),
                        true,
                    ))
                }
                "subdivide" => {
                    let obj = scene
                        .find_object(&target)
                        .ok_or_else(|| format!("Object '{}' not found", target))?;
                    let Some(Modifier::Multires { levels, .. }) = obj.modifiers.get(index) else {
                        return Err(format!("Modifier #{} on '{}' is not a Multires modifier", index, target));
                    };
                    if *levels >= 4 {
                        return Err("Multires modifier is already at maximum level (4)".into());
                    }
                    scene.push_undo(format!("multires_subdivide:{}", target));
                    let obj_mut = scene.find_object_mut(&target).unwrap();
                    let (new_levels, new_sculpt) = if let Some(Modifier::Multires {
                        levels,
                        sculpt_level,
                        ..
                    }) = obj_mut.modifiers.get_mut(index)
                    {
                        *levels = (*levels + 1).min(4);
                        *sculpt_level = *levels;
                        (*levels, *sculpt_level)
                    } else {
                        unreachable!();
                    };
                    let eval_stats = scene.evaluated_mesh(&target).map(|m| m.stats());
                    Ok(ToolOutput::ok(
                        format!("Subdivided Multires on '{}' to level {}", target, new_levels),
                        json!({
                            "object": target,
                            "levels": new_levels,
                            "sculpt_level": new_sculpt,
                            "evaluated_stats": eval_stats
                        }),
                        true,
                    ))
                }
                "set_level" => {
                    let req_level_u64 = args
                        .get("level")
                        .or_else(|| args.get("sculpt_level"))
                        .and_then(|v| v.as_u64())
                        .ok_or("Missing integer 'level' for set_level")?;
                    let obj = scene
                        .find_object(&target)
                        .ok_or_else(|| format!("Object '{}' not found", target))?;
                    let Some(Modifier::Multires { levels, .. }) = obj.modifiers.get(index) else {
                        return Err(format!("Modifier #{} on '{}' is not a Multires modifier", index, target));
                    };
                    if req_level_u64 > *levels as u64 {
                        return Err(format!(
                            "Requested level {} exceeds Multires levels ({})",
                            req_level_u64, levels
                        ));
                    }
                    let req_level = req_level_u64 as u8;
                    scene.push_undo(format!("multires_set_level:{}:L{}", target, req_level));
                    let obj_mut = scene.find_object_mut(&target).unwrap();
                    if let Some(Modifier::Multires { sculpt_level, .. }) = obj_mut.modifiers.get_mut(index) {
                        *sculpt_level = req_level;
                    }
                    let eval_stats = scene.evaluated_mesh(&target).map(|m| m.stats());
                    Ok(ToolOutput::ok(
                        format!("Set Multires sculpt_level on '{}' to {}", target, req_level),
                        json!({
                            "object": target,
                            "sculpt_level": req_level,
                            "evaluated_stats": eval_stats
                        }),
                        true,
                    ))
                }
                "delete_higher" => {
                    let obj = scene
                        .find_object(&target)
                        .ok_or_else(|| format!("Object '{}' not found", target))?;
                    if !matches!(obj.modifiers.get(index), Some(Modifier::Multires { .. })) {
                        return Err(format!("Modifier #{} on '{}' is not a Multires modifier", index, target));
                    }
                    scene.push_undo(format!("multires_delete_higher:{}", target));
                    let obj_mut = scene.find_object_mut(&target).unwrap();
                    let kept_level = if let Some(Modifier::Multires {
                        levels,
                        sculpt_level,
                        displacements,
                        masks,
                        ..
                    }) = obj_mut.modifiers.get_mut(index)
                    {
                        let keep = (*sculpt_level).min(*levels);
                        displacements.retain(|&lv, _| lv <= keep);
                        masks.retain(|&lv, _| lv <= keep);
                        *levels = keep;
                        *sculpt_level = keep;
                        keep
                    } else {
                        unreachable!();
                    };
                    let eval_stats = scene.evaluated_mesh(&target).map(|m| m.stats());
                    Ok(ToolOutput::ok(
                        format!("Deleted Multires levels above {} on '{}'", kept_level, target),
                        json!({
                            "object": target,
                            "levels": kept_level,
                            "sculpt_level": kept_level,
                            "evaluated_stats": eval_stats
                        }),
                        true,
                    ))
                }
                "apply_base" => {
                    let obj = scene
                        .find_object(&target)
                        .ok_or_else(|| format!("Object '{}' not found", target))?;
                    if !matches!(obj.data, ObjectData::Mesh { .. }) {
                        return Err(format!("Object '{}' is not a mesh", target));
                    }
                    if !matches!(obj.modifiers.get(index), Some(Modifier::Multires { .. })) {
                        return Err(format!("Modifier #{} on '{}' is not a Multires modifier", index, target));
                    }
                    scene.push_undo(format!("multires_apply_base:{}", target));
                    let obj_mut = scene.find_object_mut(&target).unwrap();
                    let ObjectData::Mesh { mesh } = &mut obj_mut.data else {
                        unreachable!();
                    };
                    if let Some(Modifier::Multires {
                        levels,
                        sculpt_level,
                        smooth,
                        displacements,
                        ..
                    }) = obj_mut.modifiers.get_mut(index)
                    {
                        multires_apply_base(mesh, *levels, *sculpt_level, *smooth, displacements);
                    }
                    let base_stats = match &scene.find_object(&target).unwrap().data {
                        ObjectData::Mesh { mesh } => mesh.stats(),
                        _ => unreachable!(),
                    };
                    let eval_stats = scene.evaluated_mesh(&target).map(|m| m.stats());
                    Ok(ToolOutput::ok(
                        format!("Conformed base mesh of '{}' to Multires sculpted surface", target),
                        json!({
                            "object": target,
                            "base_stats": base_stats,
                            "evaluated_stats": eval_stats
                        }),
                        true,
                    ))
                }
                _ => Err(format!("Unknown modifier_ops operation '{}'", op)),
            }
        }

        "set_material" => {
            let mat_name = args
                .get("material_name")
                .and_then(|v| v.as_str())
                .unwrap_or("DefaultMat");
            let base_color = if let Some(bc) = args.get("base_color") {
                Some(serde_json::from_value::<[f32; 4]>(bc.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let metallic = args.get("metallic").and_then(|v| v.as_f64()).map(|x| x as f32);
            let roughness = args.get("roughness").and_then(|v| v.as_f64()).map(|x| x as f32);
            let emissive = if let Some(em) = args.get("emissive") {
                Some(serde_json::from_value::<[f32; 3]>(em.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let texture: Option<Option<ProceduralTexture>> = if let Some(tv) = args.get("texture") {
                if tv.is_null() {
                    Some(None)
                } else {
                    let pt: ProceduralTexture =
                        serde_json::from_value(tv.clone()).map_err(|e| format!("Invalid texture: {}", e))?;
                    Some(Some(pt))
                }
            } else {
                None
            };

            if let Some(target) = args.get("assign_to_object").and_then(Value::as_str) {
                if scene.find_object(target).is_none() { return Err(format!("Unknown material target '{target}'")); }
            }
            let normal_map: Option<Option<ProceduralTexture>> = if let Some(nv) = args.get("normal_map") {
                if nv.is_null() {
                    Some(None)
                } else {
                    let pt: ProceduralTexture = serde_json::from_value(nv.clone())
                        .map_err(|e| format!("Invalid normal_map: {}", e))?;
                    Some(Some(pt))
                }
            } else {
                None
            };
            let normal_strength = args
                .get("normal_strength")
                .and_then(|v| v.as_f64())
                .map(|x| x as f32);
            let bump_map: Option<Option<ProceduralTexture>> = if let Some(bv) = args.get("bump_map") {
                if bv.is_null() {
                    Some(None)
                } else {
                    let pt: ProceduralTexture = serde_json::from_value(bv.clone())
                        .map_err(|e| format!("Invalid bump_map: {}", e))?;
                    Some(Some(pt))
                }
            } else {
                None
            };
            let bump_strength = args
                .get("bump_strength")
                .and_then(|v| v.as_f64())
                .map(|x| x as f32);
            let alpha_mode: Option<AlphaMode> = if let Some(av) = args.get("alpha_mode") {
                if let Some(s) = av.as_str() {
                    let cutoff = args
                        .get("alpha_cutoff")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.5) as f32;
                    match s.to_lowercase().as_str() {
                        "opaque" => Some(AlphaMode::Opaque),
                        "blend" => Some(AlphaMode::Blend),
                        "mask" => Some(AlphaMode::Mask { cutoff: cutoff.clamp(0.0, 1.0) }),
                        other => return Err(format!("Unknown alpha_mode '{}'", other)),
                    }
                } else {
                    Some(
                        serde_json::from_value::<AlphaMode>(av.clone())
                            .map_err(|e| format!("Invalid alpha_mode: {}", e))?,
                    )
                }
            } else {
                None
            };
            let transmission = args
                .get("transmission")
                .and_then(|v| v.as_f64())
                .map(|x| (x as f32).clamp(0.0, 1.0));
            let ior = args
                .get("ior")
                .and_then(|v| v.as_f64())
                .map(|x| (x as f32).clamp(1.0, 3.0));
            let subsurface = args
                .get("subsurface")
                .and_then(|v| v.as_f64())
                .map(|x| (x as f32).clamp(0.0, 1.0));
            let subsurface_color = if let Some(sc) = args.get("subsurface_color") {
                Some(serde_json::from_value::<[f32; 3]>(sc.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };

            scene.set_material_with_texture(mat_name, base_color, metallic, roughness, emissive, texture);
            if let Some(m) = scene.data.materials.get_mut(mat_name) {
                if let Some(nm) = normal_map {
                    m.normal_map = nm;
                }
                if let Some(ns) = normal_strength {
                    m.normal_strength = ns.max(0.0);
                }
                if let Some(bm) = bump_map {
                    m.bump_map = bm;
                }
                if let Some(bs) = bump_strength {
                    m.bump_strength = bs.max(0.0);
                }
                if let Some(am) = alpha_mode {
                    m.alpha_mode = am;
                }
                if let Some(tr) = transmission {
                    m.transmission = tr;
                }
                if let Some(iv) = ior {
                    m.ior = iv;
                }
                if let Some(sss) = subsurface {
                    m.subsurface = sss;
                }
                if let Some(sc) = subsurface_color {
                    m.subsurface_color = sc;
                }
            }

            if let Some(obj_name) = args
                .get("assign_to_object")
                .and_then(|v| v.as_str())
            {
                let obj_owned = obj_name.to_string();
                let slot = scene.assign_material_slot(&obj_owned, mat_name)?;
                if let Some(ObjectData::Mesh { mesh }) =
                    scene.find_object_mut(&obj_owned).map(|o| &mut o.data)
                {
                    for fid in mesh.face_ids() {
                        if let Some(f) = mesh.face_mut(fid) {
                            f.material_index = slot;
                        }
                    }
                } else if let Some(obj) = scene.find_object_mut(&obj_owned) {
                    obj.materials.fill(mat_name.to_string());
                }
            } else if args.get("assign_to_selection").and_then(|v| v.as_bool()).unwrap_or(false) {
                if let Some(obj_owned) = scene.data.active_object.clone() {
                    let slot = scene.assign_material_slot(&obj_owned, mat_name)?;
                    if let Some(ObjectData::Mesh { mesh }) =
                        scene.find_object_mut(&obj_owned).map(|o| &mut o.data)
                    {
                        assign_material_to_selected(mesh, slot);
                    }
                }
            }

            Ok(ToolOutput::ok(
                format!("Updated material '{}'", mat_name),
                json!({ "material": scene.data.materials.get(mat_name) }),
                true,
            ))
        }

        "undo" => {
            let label = scene.undo()?;
            Ok(ToolOutput::ok(
                format!("Undid '{}'", label),
                json!({ "undid": label }),
                true,
            ))
        }

        "redo" => {
            let label = scene.redo()?;
            Ok(ToolOutput::ok(
                format!("Redid '{}'", label),
                json!({ "redid": label }),
                true,
            ))
        }

        "checkpoint" => {
            let op = args
                .get("operation")
                .and_then(|v| v.as_str())
                .unwrap_or("save");
            let cp_name = args
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or("Missing checkpoint 'name'")?;
            match op {
                "save" => {
                    scene.save_checkpoint(cp_name);
                    Ok(ToolOutput::ok(
                        format!("Saved checkpoint '{}'", cp_name),
                        json!({ "checkpoint": cp_name }),
                        false,
                    ))
                }
                "restore" => {
                    scene.restore_checkpoint(cp_name)?;
                    Ok(ToolOutput::ok(
                        format!("Restored checkpoint '{}'", cp_name),
                        json!({ "restored": cp_name }),
                        true,
                    ))
                }
                _ => Err(format!("Unknown checkpoint op '{}'", op)),
            }
        }

        "pick_surface" => {
            let options: RenderOptions = parse_field(&args, "camera")?;
            if args["camera"].get("view").is_none() {
                return Err("'camera.view' is required for surface picking".into());
            }
            let target = resolve_object_name(scene, &args)?;
            let pixels: Vec<[f32; 2]> = parse_field(&args, "pixels")?;
            if pixels.is_empty() || pixels.len() > 256 {
                return Err("Pass between 1 and 256 pixels".into());
            }
            if let Some(ref cam_name) = options.camera_object {
                let is_cam = scene
                    .find_object(cam_name)
                    .is_some_and(|o| matches!(o.data, ObjectData::Camera { .. }));
                if !is_cam {
                    return Err(format!("Camera object '{}' not found", cam_name));
                }
            }
            if options.view == blend_core::renderer::CameraView::Camera
                && options.camera_object.is_none()
                && scene.data.active_camera.is_none()
                && scene.data.render.camera.is_none()
            {
                return Err("Call set_camera or add_camera before picking view=camera".into());
            }
            let points = pick_viewport_surface(scene, &target, &options, &pixels)?;
            let hits = points.iter().flatten().count();
            Ok(ToolOutput::ok(
                format!("Picked {hits}/{} points on '{target}'", pixels.len()),
                json!({ "object": target, "points": points }),
                false,
            ))
        }

        "render_viewport" => {
            let opts: RenderOptions = serde_json::from_value(args.clone()).map_err(|err|err.to_string())?;
            if let Some(ref cam_name) = opts.camera_object {
                let is_cam = scene
                    .find_object(cam_name)
                    .is_some_and(|o| matches!(o.data, ObjectData::Camera { .. }));
                if !is_cam {
                    return Err(format!("Camera object '{}' not found", cam_name));
                }
            }
            if opts.view == blend_core::renderer::CameraView::Camera
                && opts.camera_object.is_none()
                && scene.data.active_camera.is_none()
                && scene.data.render.camera.is_none()
            {
                return Err("Call set_camera or add_camera before using view=camera".into());
            }
            let png = render_scene_png(scene, &opts);
            if let Some(save_path) = args.get("save_path").and_then(|v| v.as_str()) {
                std::fs::write(save_path, &png).map_err(|e| e.to_string())?;
            }
            let summary = scene.summary();
            Ok(ToolOutput::with_image(
                format!(
                    "Rendered {:?} ({:?}) {}x{} ({} bytes)",
                    opts.view,
                    opts.shading,
                    opts.width,
                    opts.height,
                    png.len()
                ),
                json!({
                    "view": opts.view,
                    "shading": opts.shading,
                    "png_bytes": png.len(),
                    "base64_preview_len": encode_base64(&png).len(),
                    "scene": summary
                }),
                png,
            ))
        }

        "export_model" => {
            let format = args.get("format").and_then(|v| v.as_str()).unwrap_or("glb");
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or("Missing export 'path'")?;
            match format {
                "glb" => {
                    let bytes = export_glb_bytes(scene)?;
                    std::fs::write(path, &bytes).map_err(|e| e.to_string())?;
                    Ok(ToolOutput::ok(
                        format!("Exported GLB ({} bytes) to {}", bytes.len(), path),
                        json!({ "path": path, "bytes": bytes.len() }),
                        false,
                    ))
                }
                "obj" => {
                    let txt = export_obj_string(scene);
                    std::fs::write(path, txt.as_bytes()).map_err(|e| e.to_string())?;
                    Ok(ToolOutput::ok(
                        format!("Exported OBJ ({} bytes) to {}", txt.len(), path),
                        json!({ "path": path, "bytes": txt.len() }),
                        false,
                    ))
                }
                "json" => {
                    let txt = serde_json::to_string_pretty(&scene.data).map_err(|e| e.to_string())?;
                    std::fs::write(path, txt.as_bytes()).map_err(|e| e.to_string())?;
                    Ok(ToolOutput::ok(
                        format!("Saved scene JSON to {}", path),
                        json!({ "path": path, "bytes": txt.len() }),
                        false,
                    ))
                }
                _ => Err(format!("Unsupported export format '{}'", format)),
            }
        }

        "import_file" => {
            let format = args.get("format").and_then(|v| v.as_str()).unwrap_or("obj");
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or("Missing import 'path'")?;
            let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            match format {
                "obj" => {
                    let names = import_obj_into_scene(scene, &content, "ImportedObj")?;
                    Ok(ToolOutput::ok(
                        format!("Imported {} object(s) from {}", names.len(), path),
                        json!({ "objects": names }),
                        true,
                    ))
                }
                "json" => {
                    let data: SceneData = serde_json::from_str(&content).map_err(|e| e.to_string())?;
                    data.render.validate()?;
                    scene.push_undo("load_scene");
                    scene.data = data;
                    scene.rebuild_all_caches();
                    Ok(ToolOutput::ok(
                        format!("Loaded scene JSON from {}", path),
                        json!({ "object_count": scene.data.objects.len() }),
                        true,
                    ))
                }
                _ => Err(format!("Unsupported import format '{}'", format)),
            }
        }

        "add_armature" | "edit_armature" | "pose_bone" | "skin_mesh" | "shape_key_ops" | "animation_ops" => rigging::dispatch(scene, name, args),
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
        if scene.data.active_object.as_deref() != Some(target) || scene.data.mode != InteractionMode::Edit {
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
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("Invalid '{}': {}", key, e)),
    }
}

fn parse_vec3_opt(args: &Value, key: &str, default: [f32; 3]) -> Result<[f32; 3], String> {
    match args.get(key) {
        None => Ok(default),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("Invalid '{}': {}", key, e)),
    }
}

pub fn mcp_tool_definitions() -> Value {
    let mut definitions = vec![
        json!({
            "name": "get_scene_info",
            "description": "Inspect the current 3D scene (Z-up right-handed coordinate system): all objects, world bounding boxes, mesh topology counts, active mode (object/edit), modifiers, and undo stack.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "set_mode",
            "description": "Switch between 'object' and 'edit' mode. Entering 'edit' mode targets the active or specified mesh object.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mode": { "type": "string", "enum": ["object", "edit"] },
                    "object": { "type": "string" }
                },
                "required": ["mode"]
            }
        }),
        json!({
            "name": "add_primitive",
            "description": "Add a Blender mesh primitive (cube, plane, grid, circle, cylinder, cone, uv_sphere, icosphere, torus) in Z-up space.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "type": { "type": "string", "enum": ["cube", "plane", "grid", "circle", "cylinder", "cone", "uv_sphere", "icosphere", "torus"] },
                    "name": { "type": "string" },
                    "location": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "rotation_deg": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "scale": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "size": { "type": "number" },
                    "radius": { "type": "number" },
                    "radius1": { "type": "number" },
                    "radius2": { "type": "number" },
                    "depth": { "type": "number" },
                    "vertices": { "type": "integer" },
                    "segments": { "type": "integer" },
                    "rings": { "type": "integer" },
                    "subdivisions": { "type": "integer" },
                    "major_segments": { "type": "integer" },
                    "minor_segments": { "type": "integer" },
                    "major_radius": { "type": "number" },
                    "minor_radius": { "type": "number" },
                    "cap_ends": { "type": "boolean" }
                },
                "required": ["type"]
            }
        }),
        json!({
            "name": "add_light",
            "description": "Add a scene light (sun, point with omnidirectional cube shadows, or physically sampled area light).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "light_kind": { "type": "string", "enum": ["sun", "point", "area"] },
                    "location": { "type": "array", "items": { "type": "number" } },
                    "rotation_deg": { "type": "array", "items": { "type": "number" } },
                    "color": { "type": "array", "items": { "type": "number" } },
                    "energy": { "type": "number" },
                    "size": { "type": "number" },
                    "size_y": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "add_camera",
            "description": "Add a selectable scene camera object (perspective or orthographic) with optional look-at target.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "location": { "type": "array", "items": { "type": "number" } },
                    "rotation_deg": { "type": "array", "items": { "type": "number" } },
                    "target": { "type": ["array", "null"], "items": { "type": "number" } },
                    "fov_deg": { "type": "number" },
                    "ortho_height": { "type": ["number", "null"] },
                    "near": { "type": "number" },
                    "far": { "type": "number" },
                    "set_active": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "set_active_camera",
            "description": "Select the active camera object for view=camera rendering and viewport preview (or null to clear).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "camera": { "type": ["string", "null"] }
                },
                "required": ["camera"]
            }
        }),
        json!({
            "name": "object_transform",
            "description": "Transform an object in Object mode, set parent/visibility, apply transforms into mesh geometry, or move origin to geometry center.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "location": { "type": "array", "items": { "type": "number" } },
                    "rotation_deg": { "type": "array", "items": { "type": "number" } },
                    "scale": { "type": "array", "items": { "type": "number" } },
                    "delta": { "type": "boolean" },
                    "visible": { "type": "boolean" },
                    "parent": { "type": ["string", "null"] },
                    "apply_transforms": { "type": "boolean" },
                    "origin_to_geometry": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "object_ops",
            "description": "Object-level operations: select_active, duplicate, delete, join, separate_selected, set_cursor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "operation": { "type": "string", "enum": ["select_active", "duplicate", "delete", "join", "separate_selected", "set_cursor"] },
                    "object": { "type": "string" },
                    "new_name": { "type": "string" },
                    "offset": { "type": "array", "items": { "type": "number" } },
                    "sources": { "type": "array", "items": { "type": "string" } },
                    "location": { "type": "array", "items": { "type": "number" } }
                },
                "required": ["operation"]
            }
        }),
        json!({
            "name": "select_elements",
            "description": "Edit-mode semantic, spatial, or topological selection (automatically enters Edit mode). Use by_normal, extreme, box, sphere, edge_loop, edge_ring, boundary, linked, more, less, face_group, or by_ids.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "select_mode": { "type": "string", "enum": ["vertex", "edge", "face"] },
                    "action": { "type": "string", "enum": ["set", "add", "subtract", "toggle"] },
                    "query": { "type": "string", "enum": ["all", "none", "invert", "by_ids", "box", "sphere", "by_normal", "extreme", "closest_to", "edge_loop", "edge_ring", "linked", "more", "less", "boundary", "face_group"] },
                    "ids": { "type": "array", "items": { "type": "integer" } },
                    "min": { "type": "array", "items": { "type": "number" } },
                    "max": { "type": "array", "items": { "type": "number" } },
                    "center": { "type": "array", "items": { "type": "number" } },
                    "radius": { "type": "number" },
                    "direction": { "type": ["array", "string"] },
                    "max_angle_deg": { "type": "number" },
                    "axis": { "type": "string", "enum": ["x", "y", "z"] },
                    "tolerance": { "type": "number" },
                    "point": { "type": "array", "items": { "type": "number" } },
                    "count": { "type": "integer" },
                    "seed_edge": { "type": "integer" },
                    "name": { "type": "string" },
                    "world_space": { "type": "boolean" }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "get_selection_info",
            "description": "Get detailed info about current Edit-mode selection (counts, centroid, average normal, AABB, element IDs).",
            "inputSchema": {
                "type": "object",
                "properties": { "object": { "type": "string" } }
            }
        }),
        json!({
            "name": "extrude_region",
            "description": "Blender Extrude Region (E key): extrudes selected faces/edges/verts along normal and/or offset, with optional cap scale and per-face individual extrude.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "along_normal": { "type": "number" },
                    "offset": { "type": "array", "items": { "type": "number" } },
                    "scale": { "type": "number" },
                    "individual": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "inset_faces",
            "description": "Blender Inset Faces (I key): insets selected faces with thickness and optional depth.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "thickness": { "type": "number" },
                    "depth": { "type": "number" },
                    "individual": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "bevel",
            "description": "Blender Bevel (Ctrl+B): chamfers or rounds selected edges (or vertices in Vertex mode) with offset and segment count.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "offset": { "type": "number" },
                    "segments": { "type": "integer" },
                    "profile": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "loop_cut",
            "description": "Blender Loop Cut (Ctrl+R): inserts edge loops across a quad strip starting from seed_edge or the edge closest to near_point.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "seed_edge": { "type": "integer" },
                    "near_point": { "type": "array", "items": { "type": "number" } },
                    "cuts": { "type": "integer" },
                    "slide": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "subdivide",
            "description": "Subdivide selected faces with optional spherical smoothness.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "cuts": { "type": "integer" },
                    "smoothness": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "bridge_edge_loops",
            "description": "Bridge two selected edge loops OR two disconnected opposing faces (auto-opens faces and bridges their boundary loops) with quad segments.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "segments": { "type": "integer" },
                    "twist": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "transform_selection",
            "description": "Translate, rotate, or scale selected Edit-mode geometry around a pivot (median, individual_origins, origin, cursor, custom), with optional Proportional Editing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "translate": { "type": "array", "items": { "type": "number" } },
                    "rotate_deg": { "type": "array", "items": { "type": "number" } },
                    "scale": { "type": "array", "items": { "type": "number" } },
                    "pivot": { "type": "object" },
                    "proportional": {
                        "type": "object",
                        "properties": {
                            "radius": { "type": "number" },
                            "falloff": { "type": "string", "enum": ["smooth", "sphere", "root", "linear", "sharp", "constant"] }
                        }
                    }
                }
            }
        }),
        json!({
            "name": "mesh_ops",
            "description": "Additional Edit-mode operators: make_face (F), merge_vertices (M), delete (X), smooth_vertices, to_sphere, flatten, poke_faces, triangulate, recalculate_normals, flip_normals, spin (lathe profile edges), box_project_uvs, shade_smooth, assign_face_group.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "operation": { "type": "string", "enum": ["make_face", "merge_vertices", "delete", "smooth_vertices", "to_sphere", "flatten", "poke_faces", "triangulate", "recalculate_normals", "flip_normals", "spin", "box_project_uvs", "shade_smooth", "assign_face_group", "set_edge_crease", "symmetrize_x", "edge_slide", "vert_slide", "grid_fill", "mark_seam", "unwrap_uvs", "uv_overlap_check"] },
                    "method": { "type": "string", "enum": ["lscm", "abf"] },
                    "clamp": { "type": "boolean" },
                    "direction": { "type": "array", "items": { "type": "number" } },
                    "span": { "type": "integer" },
                    "clear": { "type": "boolean" },
                    "margin": { "type": "number" },
                    "target": { "type": "string", "enum": ["vertices", "edges", "faces", "only_faces", "dissolve"] },
                    "merge_mode": { "type": "object" },
                    "axis": { "type": "string", "enum": ["x", "y", "z"] },
                    "iterations": { "type": "integer" },
                    "factor": { "type": "number" },
                    "offset": { "type": "number" },
                    "steps": { "type": "integer" },
                    "angle_deg": { "type": "number" },
                    "center": { "type": "array", "items": { "type": "number" } },
                    "smooth": { "type": "boolean" },
                    "only_selected": { "type": "boolean" },
                    "inside": { "type": "boolean" },
                    "scale": { "type": "number" },
                    "group_name": { "type": "string" }
                },
                "required": ["operation"]
            }
        }),
        json!({
            "name": "add_modifier",
            "description": "Add a non-destructive modifier: mirror, subdivision_surface, solidify, array, bevel, boolean, or multires (hierarchical sculpt levels).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "type": { "type": "string", "enum": ["mirror", "subdivision_surface", "solidify", "array", "bevel", "boolean", "multires"] },
                    "axis_x": { "type": "boolean" },
                    "axis_y": { "type": "boolean" },
                    "axis_z": { "type": "boolean" },
                    "bisect": { "type": "boolean" },
                    "merge_threshold": { "type": "number" },
                    "levels": { "type": "integer" },
                    "sculpt_level": { "type": "integer" },
                    "smooth": { "type": "boolean" },
                    "thickness": { "type": "number" },
                    "offset": { "type": "number" },
                    "count": { "type": "integer" },
                    "relative_offset": { "type": "array", "items": { "type": "number" } },
                    "constant_offset": { "type": "array", "items": { "type": "number" } },
                    "radial_angle_deg": { "type": "number" },
                    "radial_axis": { "type": "string", "enum": ["x", "y", "z"] },
                    "width": { "type": "number" },
                    "segments": { "type": "integer" },
                    "angle_limit_deg": { "type": "number" },
                    "operation": { "type": "string", "enum": ["union", "difference", "intersection"] },
                    "target_object": { "type": "string" }
                },
                "required": ["type"]
            }
        }),
        json!({
            "name": "modifier_ops",
            "description": "Apply or remove a modifier by index, or manage Multiresolution levels (subdivide, set_level, delete_higher, apply_base).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "operation": { "type": "string", "enum": ["apply", "remove", "subdivide", "set_level", "delete_higher", "apply_base"] },
                    "index": { "type": "integer" },
                    "level": { "type": "integer", "minimum": 0, "maximum": 4 }
                },
                "required": ["operation"]
            }
        }),
        json!({
            "name": "set_material",
            "description": "Create or update a PBR material with procedural textures (wood, checker, noise, voronoi), normal/bump maps, alpha blending/mask, transmission/IOR, and subsurface scattering.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "material_name": { "type": "string" },
                    "base_color": { "type": "array", "items": { "type": "number" } },
                    "metallic": { "type": "number" },
                    "roughness": { "type": "number" },
                    "emissive": { "type": "array", "items": { "type": "number" } },
                    "texture": { "type": ["object", "null"] },
                    "normal_map": { "type": ["object", "null"] },
                    "normal_strength": { "type": "number" },
                    "bump_map": { "type": ["object", "null"] },
                    "bump_strength": { "type": "number" },
                    "alpha_mode": { "type": ["string", "object"] },
                    "alpha_cutoff": { "type": "number" },
                    "transmission": { "type": "number" },
                    "ior": { "type": "number" },
                    "subsurface": { "type": "number" },
                    "subsurface_color": { "type": "array", "items": { "type": "number" } },
                    "assign_to_object": { "type": "string" },
                    "assign_to_selection": { "type": "boolean" }
                },
                "required": ["material_name"]
            }
        }),
        json!({
            "name": "undo",
            "description": "Undo the last modeling action.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "redo",
            "description": "Redo a previously undone action.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "checkpoint",
            "description": "Save or restore a named scene checkpoint.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "operation": { "type": "string", "enum": ["save", "restore"] },
                    "name": { "type": "string" }
                },
                "required": ["operation", "name"]
            }
        }),
        json!({
            "name": "pick_surface",
            "description": "Convert pixels in a single render_viewport image to world-space points on the requested object's evaluated mesh. Use the same camera and unchanged scene. Misses return null.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "camera": {
                        "type": "object",
                        "properties": {
                            "view": { "enum": ["camera", "front", "back", "left", "right", "top", "bottom", "iso", "perspective"] },
                            "width": { "type": "integer", "minimum": 128, "maximum": 2048 },
                            "height": { "type": "integer", "minimum": 128, "maximum": 2048 },
                            "eye": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                            "target": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 }
                        },
                        "required": ["view"]
                    },
                    "pixels": {
                        "description": "Zero-based pixel coordinates measured from the top left, in [x,y] order.",
                        "type": "array", "minItems": 1, "maxItems": 256,
                        "items": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 }
                    }
                },
                "required": ["camera", "pixels"]
            }
        }),
        json!({
            "name": "render_viewport",
            "description": "Render a visual snapshot of the current 3D model as a PNG image so you can inspect silhouette, proportions, topology, and selection.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "view": { "type": "string", "enum": ["camera", "quad", "perspective", "front", "back", "right", "left", "top", "bottom", "iso"] },
                    "shading": { "type": "string", "enum": ["solid", "solid_wireframe", "wireframe"] },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "eye": { "type": "array", "items": { "type": "number" } },
                    "target": { "type": "array", "items": { "type": "number" } },
                    "camera_object": { "type": "string" },
                    "show_grid": { "type": "boolean" },
                    "show_axes": { "type": "boolean" },
                    "cavity": { "type": "boolean" },
                    "rim_shading": { "type": "boolean" },
                    "save_path": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "export_model",
            "description": "Export the current scene to binary glTF (.glb), Wavefront (.obj), or scene JSON (.json).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "format": { "type": "string", "enum": ["glb", "obj", "json"] },
                    "path": { "type": "string" }
                },
                "required": ["format", "path"]
            }
        }),
        json!({
            "name": "import_file",
            "description": "Import a Wavefront .obj mesh or saved .json scene file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "format": { "type": "string", "enum": ["obj", "json"] },
                    "path": { "type": "string" }
                },
                "required": ["format", "path"]
            }
        }),
        json!({
            "name": "sculpt_stroke",
            "description": "Blender Sculpt-Mode brush stroke along a 3D polyline with optional X-symmetry, surface-ray snapping, and Dyntopo dynamic subdivision. Brushes: draw, clay, crease, grab, snake_hook, inflate, flatten, pinch, smooth, mask.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "brush": { "type": "string", "enum": ["draw", "clay", "crease", "grab", "snake_hook", "inflate", "flatten", "pinch", "smooth", "mask"] },
                    "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                    "radius": { "type": "number" },
                    "strength": { "type": "number" },
                    "invert": { "type": "boolean" },
                    "symmetry_x": { "type": "boolean" },
                    "world_space": { "type": "boolean" },
                    "snap_to_surface": { "type": "boolean" },
                    "ray_origin": { "type": "array", "items": { "type": "number" } },
                    "dyntopo": { "type": "boolean" },
                    "dyntopo_detail": { "type": "number" }
                },
                "required": ["brush", "points"]
            }
        }),
        json!({
            "name": "voxel_remesh",
            "description": "Rebuild closed overlapping shells as a quad mesh using narrow-band SDF + Surface Nets (up to 256 voxels per axis). Use blend_iterations during blockout to soften their joins, then sculpt fine details.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "voxel_size": { "type": "number" },
                    "smooth_iterations": { "type": "integer", "minimum": 0, "maximum": 10, "default": 1 },
                    "blend_iterations": { "type": "integer", "minimum": 0, "maximum": 8, "default": 0 },
                    "max_resolution": { "type": "integer", "minimum": 16, "maximum": 256, "default": 256 }
                }
            }
        }),
        json!({
            "name": "sculpt_mask",
            "description": "Manage the vertex sculpt mask on a mesh (clear, invert, fill, or smooth). Masked vertices (mask=1.0) are protected from sculpt brushes and dyntopo.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "operation": { "type": "string", "enum": ["clear", "invert", "fill", "smooth"] },
                    "value": { "type": "number" },
                    "iterations": { "type": "integer" }
                },
                "required": ["operation"]
            }
        }),
        json!({
            "name": "add_curve_mesh",
            "description": "Create a smooth tapered Catmull-Rom curve/tube/ribbon mesh (ideal for organic hair locks, eyebrows, eyelids, tentacles, pipes, handles) with optional mirror_x.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                    "radii": { "type": "array", "items": { "type": "number" } },
                    "radius": { "type": "number" },
                    "taper_start": { "type": "number" },
                    "taper_end": { "type": "number" },
                    "aspect_y": { "type": "number" },
                    "steps_per_segment": { "type": "integer" },
                    "ring_segments": { "type": "integer" },
                    "cap_ends": { "type": "boolean" },
                    "smooth": { "type": "boolean" },
                    "up_hint": { "type": "array", "items": { "type": "number" } },
                    "mirror_x": { "type": "boolean" },
                    "location": { "type": "array", "items": { "type": "number" } }
                },
                "required": ["points"]
            }
        }),
        json!({
            "name": "shrinkwrap",
            "description": "Snap vertices of an object cleanly onto the surface of target_object with an offset (e.g. wrap hair cap, clothing, or eyebrows onto head).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "target_object": { "type": "string" },
                    "offset": { "type": "number" },
                    "only_selected": { "type": "boolean" }
                },
                "required": ["target_object"]
            }
        }),
        json!({
            "name": "bisect_mesh",
            "description": "Planar slice cut across a mesh along (plane_co, plane_no), with optional clear_inner, clear_outer, and fill (caps the cut cross-section).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "plane_co": { "type": "array", "items": { "type": "number" } },
                    "plane_no": { "type": "array", "items": { "type": "number" } },
                    "clear_inner": { "type": "boolean" },
                    "clear_outer": { "type": "boolean" },
                    "fill": { "type": "boolean" },
                    "only_selected": { "type": "boolean" }
                },
                "required": ["plane_co", "plane_no"]
            }
        }),
        json!({
            "name": "knife_cut",
            "description": "Freeform or view-projected knife cut along a 3D polyline with occlusion/cut-through control and arbitrary interior face endpoints.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                    "world_space": { "type": "boolean" },
                    "only_selected": { "type": "boolean" },
                    "view_dir": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "occlude_geometry": { "type": "boolean" }
                },
                "required": ["points"]
            }
        }),
        json!({
            "name": "add_curve",
            "description": "Create a live editable Bezier Curve object with bevel profile (circle, square, ribbon, or custom 2D points), handles, taper, and cyclic support.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                    "bezier_points": { "type": "array", "items": { "type": "object" } },
                    "cyclic": { "type": "boolean" },
                    "resolution": { "type": "integer" },
                    "bevel_depth": { "type": "number" },
                    "aspect_y": { "type": "number" },
                    "taper_start": { "type": "number" },
                    "taper_end": { "type": "number" },
                    "cap_ends": { "type": "boolean" },
                    "smooth": { "type": "boolean" },
                    "up_hint": { "type": "array", "items": { "type": "number" } },
                    "profile": { "type": "object" },
                    "location": { "type": "array", "items": { "type": "number" } },
                    "rotation_deg": { "type": "array", "items": { "type": "number" } },
                    "scale": { "type": "array", "items": { "type": "number" } }
                }
            }
        }),
        json!({
            "name": "edit_curve",
            "description": "Modify a live editable Curve object's Bezier control points/handles, bevel_depth, resolution, profile, taper, or cyclic flag.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" },
                    "bezier_points": { "type": "array", "items": { "type": "object" } },
                    "update_point": { "type": "object" },
                    "cyclic": { "type": "boolean" },
                    "resolution": { "type": "integer" },
                    "bevel_depth": { "type": "number" },
                    "aspect_y": { "type": "number" },
                    "taper_start": { "type": "number" },
                    "taper_end": { "type": "number" },
                    "cap_ends": { "type": "boolean" },
                    "smooth": { "type": "boolean" },
                    "profile": { "type": "object" }
                }
            }
        }),
        json!({
            "name": "convert_curve_to_mesh",
            "description": "Bake a live editable Curve object into an editable BMesh object.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "object": { "type": "string" }
                }
            }
        }),
    ];
    production::register(&mut definitions);
    rigging::register(&mut definitions);
    Value::Array(definitions)
}
