use super::*;
use blend_core::animation::{AnimationTarget, InterpolationMode};
use blend_core::math::Vec3;
use blend_core::rigging::{Bone, BoneConstraint};
use std::collections::BTreeMap;

pub(super) fn dispatch(scene: &mut Scene, name: &str, args: Value) -> Result<ToolOutput, String> {
    match name {
        "add_armature" => {
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [0.0, 0.0, 0.0])?;
            let rotation_deg = parse_vec3_opt(&args, "rotation_deg", [0.0, 0.0, 0.0])?;
            let scale = parse_vec3_opt(&args, "scale", [1.0, 1.0, 1.0])?;
            let bones: Vec<Bone> = if let Some(b_val) = args.get("bones") {
                serde_json::from_value(b_val.clone())
                    .map_err(|e| format!("Invalid bones list: {}", e))?
            } else {
                Vec::new()
            };
            let created = scene.add_armature(obj_name, bones, location, rotation_deg, scale)?;
            let bone_count = match scene.find_object(&created).map(|o| &o.data) {
                Some(ObjectData::Armature { armature }) => armature.bones.len(),
                _ => 0,
            };
            Ok(ToolOutput::ok(
                format!("Created armature '{}' ({} bones)", created, bone_count),
                json!({ "name": created, "bone_count": bone_count }),
                true,
            ))
        }

        "edit_armature" => {
            let armature_name = args
                .get("armature")
                .or_else(|| args.get("object"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| scene.data.active_object.clone())
                .ok_or("Missing 'armature' name")?;
            let op = args
                .get("operation")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'operation' (add_bone, remove_bone, reparent_bone, set_constraint, clear_constraints)")?;
            match op {
                "add_bone" => {
                    let bname = args
                        .get("bone")
                        .or_else(|| args.get("name"))
                        .and_then(|v| v.as_str())
                        .ok_or("Missing bone name")?;
                    let head = parse_vec3_opt(&args, "head", [0.0, 0.0, 0.0])?;
                    let tail = parse_vec3_opt(&args, "tail", [0.0, 0.0, 1.0])?;
                    let parent = args
                        .get("parent")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    let roll_deg = args
                        .get("roll_deg")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0) as f32;
                    let mut bone = Bone::new(bname, head, tail, parent);
                    bone.roll_deg = roll_deg;
                    scene.add_bone_to_armature(&armature_name, bone)?;
                    Ok(ToolOutput::ok(
                        format!("Added bone '{}' to '{}'", bname, armature_name),
                        json!({ "armature": armature_name, "bone": bname }),
                        true,
                    ))
                }
                "remove_bone" => {
                    let bname = args
                        .get("bone")
                        .and_then(|v| v.as_str())
                        .ok_or("Missing 'bone' name")?;
                    scene.remove_bone_from_armature(&armature_name, bname)?;
                    Ok(ToolOutput::ok(
                        format!("Removed bone '{}' from '{}'", bname, armature_name),
                        json!({ "armature": armature_name, "removed": bname }),
                        true,
                    ))
                }
                "reparent_bone" => {
                    let bname = args
                        .get("bone")
                        .and_then(|v| v.as_str())
                        .ok_or("Missing 'bone' name")?;
                    let new_parent = args
                        .get("parent")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    scene.reparent_bone_in_armature(&armature_name, bname, new_parent.clone())?;
                    Ok(ToolOutput::ok(
                        format!("Reparented bone '{}' in '{}'", bname, armature_name),
                        json!({ "armature": armature_name, "bone": bname, "parent": new_parent }),
                        true,
                    ))
                }
                "set_constraint" => {
                    let bname = args
                        .get("bone")
                        .and_then(|v| v.as_str())
                        .ok_or("Missing 'bone' name")?;
                    let c_val = args
                        .get("constraint")
                        .ok_or("Missing 'constraint' object")?;
                    let constraint: BoneConstraint = serde_json::from_value(c_val.clone())
                        .map_err(|e| format!("Invalid constraint: {}", e))?;
                    let replace = args
                        .get("replace")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    scene.set_bone_constraint(&armature_name, bname, constraint, replace)?;
                    Ok(ToolOutput::ok(
                        format!("Set constraint on '{}:{}'", armature_name, bname),
                        json!({ "armature": armature_name, "bone": bname }),
                        true,
                    ))
                }
                "clear_constraints" => {
                    let bname = args
                        .get("bone")
                        .and_then(|v| v.as_str())
                        .ok_or("Missing 'bone' name")?;
                    scene.clear_bone_constraints(&armature_name, bname)?;
                    Ok(ToolOutput::ok(
                        format!("Cleared constraints on '{}:{}'", armature_name, bname),
                        json!({ "armature": armature_name, "bone": bname }),
                        true,
                    ))
                }
                _ => Err(format!("Unknown edit_armature operation '{}'", op)),
            }
        }

        "pose_bone" => {
            let armature_name = args
                .get("armature")
                .or_else(|| args.get("object"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| scene.data.active_object.clone())
                .ok_or("Missing 'armature' name")?;
            let bone_name = args
                .get("bone")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'bone' name")?;
            let reset = args
                .get("reset")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let location = if args.get("location").is_some() {
                Some(parse_vec3_opt(&args, "location", [0.0; 3])?)
            } else {
                None
            };
            let rotation_deg = if args.get("rotation_deg").is_some() {
                Some(parse_vec3_opt(&args, "rotation_deg", [0.0; 3])?)
            } else {
                None
            };
            let scale = if args.get("scale").is_some() {
                Some(parse_vec3_opt(&args, "scale", [1.0; 3])?)
            } else {
                None
            };
            if reset || location.is_some() || rotation_deg.is_some() || scale.is_some() {
                scene.pose_bone(&armature_name, bone_name, location, rotation_deg, scale, reset)?;
            }
            if let Some(ik_target_val) = args.get("ik_target") {
                if !ik_target_val.is_null() {
                    let target: [f32; 3] = serde_json::from_value(ik_target_val.clone())
                        .map_err(|e| format!("Invalid ik_target: {}", e))?;
                    let chain_length = args
                        .get("chain_length")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(2) as usize;
                    let iterations = args
                        .get("iterations")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(24) as usize;
                    let pole_target = if let Some(pt) = args.get("pole_target").filter(|v| !v.is_null())
                    {
                        Some(
                            serde_json::from_value::<[f32; 3]>(pt.clone())
                                .map_err(|e| format!("Invalid pole_target: {}", e))?,
                        )
                    } else {
                        None
                    };
                    scene.set_bone_constraint(
                        &armature_name,
                        bone_name,
                        BoneConstraint::Ik {
                            target,
                            chain_length,
                            iterations,
                            pole_target,
                            enabled: true,
                        },
                        true,
                    )?;
                }
            }
            let eval_bone = scene
                .find_object(&armature_name)
                .and_then(|o| match &o.data {
                    ObjectData::Armature { armature } => armature
                        .evaluated_bones()
                        .into_iter()
                        .find(|b| b.name == bone_name),
                    _ => None,
                });
            Ok(ToolOutput::ok(
                format!("Posed bone '{}:{}'", armature_name, bone_name),
                json!({ "armature": armature_name, "bone": eval_bone }),
                true,
            ))
        }

        "skin_mesh" => {
            let mesh_name = args
                .get("object")
                .or_else(|| args.get("mesh"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| scene.data.active_object.clone())
                .ok_or("Missing mesh 'object' name")?;
            let op = args
                .get("operation")
                .and_then(|v| v.as_str())
                .unwrap_or("bind_auto");
            match op {
                "bind_auto" => {
                    let armature_name = args
                        .get("armature")
                        .and_then(|v| v.as_str())
                        .ok_or("Missing 'armature' name")?;
                    let max_influences = args
                        .get("max_influences")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(4) as usize;
                    let falloff_power = args
                        .get("falloff_power")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(3.0) as f32;
                    let add_modifier = args
                        .get("add_modifier")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let weighted = scene.skin_mesh_auto_weights(
                        &mesh_name,
                        armature_name,
                        max_influences,
                        falloff_power,
                        add_modifier,
                    )?;
                    Ok(ToolOutput::ok(
                        format!(
                            "Bound '{}' to armature '{}' ({} vertices weighted)",
                            mesh_name, armature_name, weighted
                        ),
                        json!({
                            "object": mesh_name,
                            "armature": armature_name,
                            "weighted_vertices": weighted
                        }),
                        true,
                    ))
                }
                "set_weights" => {
                    let bone_name = args
                        .get("bone")
                        .and_then(|v| v.as_str())
                        .ok_or("Missing 'bone' name")?;
                    let weight = args
                        .get("weight")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0) as f32;
                    let normalize = args
                        .get("normalize")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let vert_indices: Vec<u32> = if let Some(arr) = args.get("vertices") {
                        serde_json::from_value(arr.clone())
                            .map_err(|e| format!("Invalid vertices array: {}", e))?
                    } else if let Some(center_val) = args.get("center") {
                        let center = Vec3::from_array(
                            serde_json::from_value::<[f32; 3]>(center_val.clone())
                                .map_err(|e| e.to_string())?,
                        );
                        let radius = args
                            .get("radius")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(1.0) as f32;
                        let wm = scene.object_world_matrix(&mesh_name);
                        match scene.find_object(&mesh_name).map(|o| &o.data) {
                            Some(ObjectData::Mesh { mesh }) => mesh
                                .vert_ids()
                                .into_iter()
                                .filter(|&vid| {
                                    wm.transform_point(mesh.vert(vid).unwrap().pos)
                                        .distance(center)
                                        <= radius
                                })
                                .map(|v| v.0)
                                .collect(),
                            _ => return Err(format!("Object '{}' is not a mesh", mesh_name)),
                        }
                    } else {
                        match scene.find_object(&mesh_name).map(|o| &o.data) {
                            Some(ObjectData::Mesh { mesh }) => mesh
                                .vert_ids()
                                .into_iter()
                                .filter(|&vid| mesh.vert(vid).unwrap().select)
                                .map(|v| v.0)
                                .collect(),
                            _ => return Err(format!("Object '{}' is not a mesh", mesh_name)),
                        }
                    };
                    let updated = scene.set_vertex_weights(
                        &mesh_name,
                        bone_name,
                        &vert_indices,
                        weight,
                        normalize,
                    )?;
                    Ok(ToolOutput::ok(
                        format!("Updated weight '{}' on {} vertices of '{}'", bone_name, updated, mesh_name),
                        json!({ "object": mesh_name, "bone": bone_name, "updated_vertices": updated }),
                        true,
                    ))
                }
                _ => Err(format!("Unknown skin_mesh operation '{}'", op)),
            }
        }

        "shape_key_ops" => {
            let mesh_name = resolve_object_name(scene, &args)?;
            let op = args
                .get("operation")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'operation' (add, set_value, remove, list)")?;
            match op {
                "list" => {
                    let keys: Vec<Value> = match scene.find_object(&mesh_name).map(|o| &o.data) {
                        Some(ObjectData::Mesh { mesh }) => mesh
                            .shape_keys
                            .iter()
                            .map(|sk| {
                                json!({
                                    "name": sk.name,
                                    "value": sk.value,
                                    "min": sk.min,
                                    "max": sk.max,
                                    "delta_count": sk.deltas.len()
                                })
                            })
                            .collect(),
                        _ => return Err(format!("Object '{}' is not a mesh", mesh_name)),
                    };
                    Ok(ToolOutput::ok(
                        format!("Listed {} shape keys on '{}'", keys.len(), mesh_name),
                        json!({ "object": mesh_name, "shape_keys": keys }),
                        false,
                    ))
                }
                "add" => {
                    let key_name = args
                        .get("name")
                        .or_else(|| args.get("shape_key"))
                        .and_then(|v| v.as_str())
                        .ok_or("Missing shape key 'name'")?;
                    let value = args
                        .get("value")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0) as f32;
                    let mut deltas: BTreeMap<u32, [f32; 3]> = BTreeMap::new();
                    if let Some(d_obj) = args.get("deltas").and_then(|v| v.as_object()) {
                        for (k, v) in d_obj {
                            let vid: u32 = k
                                .parse()
                                .map_err(|_| format!("Invalid vertex index '{}'", k))?;
                            let d: [f32; 3] = serde_json::from_value(v.clone())
                                .map_err(|e| format!("Invalid delta for vert {}: {}", vid, e))?;
                            deltas.insert(vid, d);
                        }
                    } else if let Some(off_val) = args.get("offset") {
                        let offset: [f32; 3] = serde_json::from_value(off_val.clone())
                            .map_err(|e| format!("Invalid offset: {}", e))?;
                        let center_opt = if let Some(c) = args.get("center") {
                            Some(Vec3::from_array(
                                serde_json::from_value::<[f32; 3]>(c.clone())
                                    .map_err(|e| e.to_string())?,
                            ))
                        } else {
                            None
                        };
                        let radius = args
                            .get("radius")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(1.0) as f32;
                        let only_selected = args
                            .get("only_selected")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let wm = scene.object_world_matrix(&mesh_name);
                        let ObjectData::Mesh { mesh } = &scene
                            .find_object(&mesh_name)
                            .ok_or_else(|| format!("Mesh '{}' not found", mesh_name))?
                            .data
                        else {
                            return Err(format!("Object '{}' is not a mesh", mesh_name));
                        };
                        for vid in mesh.vert_ids() {
                            let v = mesh.vert(vid).unwrap();
                            if only_selected && !v.select {
                                continue;
                            }
                            let factor = if let Some(c) = center_opt {
                                let d = wm.transform_point(v.pos).distance(c);
                                if d >= radius {
                                    0.0
                                } else {
                                    let t = 1.0 - d / radius.max(1e-5);
                                    t * t * (3.0 - 2.0 * t)
                                }
                            } else {
                                1.0
                            };
                            if factor > 1e-5 {
                                deltas.insert(
                                    vid.0,
                                    [offset[0] * factor, offset[1] * factor, offset[2] * factor],
                                );
                            }
                        }
                    }
                    let count = deltas.len();
                    scene.add_shape_key(&mesh_name, key_name, deltas, value)?;
                    Ok(ToolOutput::ok(
                        format!(
                            "Added shape key '{}' on '{}' ({} vertices)",
                            key_name, mesh_name, count
                        ),
                        json!({
                            "object": mesh_name,
                            "shape_key": key_name,
                            "delta_count": count,
                            "value": value
                        }),
                        true,
                    ))
                }
                "set_value" => {
                    let key_name = args
                        .get("name")
                        .or_else(|| args.get("shape_key"))
                        .and_then(|v| v.as_str())
                        .ok_or("Missing shape key 'name'")?;
                    let value = args
                        .get("value")
                        .and_then(|v| v.as_f64())
                        .ok_or("Missing 'value'")? as f32;
                    let clamped = scene.set_shape_key_value(&mesh_name, key_name, value)?;
                    Ok(ToolOutput::ok(
                        format!("Set shape key '{}:{}' = {:.3}", mesh_name, key_name, clamped),
                        json!({ "object": mesh_name, "shape_key": key_name, "value": clamped }),
                        true,
                    ))
                }
                "remove" => {
                    let key_name = args
                        .get("name")
                        .or_else(|| args.get("shape_key"))
                        .and_then(|v| v.as_str())
                        .ok_or("Missing shape key 'name'")?;
                    scene.remove_shape_key(&mesh_name, key_name)?;
                    Ok(ToolOutput::ok(
                        format!("Removed shape key '{}' from '{}'", key_name, mesh_name),
                        json!({ "object": mesh_name, "removed": key_name }),
                        true,
                    ))
                }
                _ => Err(format!("Unknown shape_key_ops operation '{}'", op)),
            }
        }

        "animation_ops" => {
            let op = args
                .get("operation")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'operation' (set_frame, set_range, insert_keyframe, delete_keyframe, list_tracks, clear_tracks)")?;
            match op {
                "set_frame" => {
                    let frame = args
                        .get("frame")
                        .and_then(|v| v.as_f64())
                        .ok_or("Missing 'frame'")? as f32;
                    scene.set_frame(frame);
                    Ok(ToolOutput::ok(
                        format!("Set timeline frame to {:.2}", frame),
                        json!({
                            "current_frame": scene.data.animation.current_frame,
                            "frame_start": scene.data.animation.frame_start,
                            "frame_end": scene.data.animation.frame_end,
                            "fps": scene.data.animation.fps
                        }),
                        true,
                    ))
                }
                "set_range" => {
                    let start = args
                        .get("frame_start")
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(scene.data.animation.frame_start);
                    let end = args
                        .get("frame_end")
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(scene.data.animation.frame_end);
                    let fps = args
                        .get("fps")
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(scene.data.animation.fps);
                    if end < start {
                        return Err("frame_end must be >= frame_start".into());
                    }
                    if fps <= 0.0 || !fps.is_finite() {
                        return Err("fps must be > 0".into());
                    }
                    scene.push_undo("animation_set_range");
                    scene.data.animation.frame_start = start;
                    scene.data.animation.frame_end = end;
                    scene.data.animation.fps = fps;
                    Ok(ToolOutput::ok(
                        format!("Set animation range {:.0}..{:.0} @ {:.1} fps", start, end, fps),
                        json!(scene.data.animation),
                        true,
                    ))
                }
                "insert_keyframe" => {
                    let target: AnimationTarget = serde_json::from_value(
                        args.get("target")
                            .cloned()
                            .ok_or("Missing 'target' object")?,
                    )
                    .map_err(|e| format!("Invalid animation target: {}", e))?;
                    let frame = args
                        .get("frame")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(scene.data.animation.current_frame as f64)
                        as f32;
                    let value: Vec<f32> = if let Some(v) = args.get("value") {
                        if let Some(f) = v.as_f64() {
                            vec![f as f32]
                        } else {
                            serde_json::from_value(v.clone())
                                .map_err(|e| format!("Invalid keyframe value: {}", e))?
                        }
                    } else {
                        return Err("Missing 'value' for keyframe".into());
                    };
                    let interp: InterpolationMode = parse_field_or(
                        &args,
                        "interpolation",
                        InterpolationMode::Linear,
                    )?;
                    scene.insert_keyframe(target.clone(), frame, value.clone(), interp)?;
                    Ok(ToolOutput::ok(
                        format!("Inserted keyframe at frame {:.2}", frame),
                        json!({
                            "target": target,
                            "frame": frame,
                            "value": value,
                            "interpolation": interp
                        }),
                        true,
                    ))
                }
                "delete_keyframe" => {
                    let target: AnimationTarget = serde_json::from_value(
                        args.get("target")
                            .cloned()
                            .ok_or("Missing 'target' object")?,
                    )
                    .map_err(|e| format!("Invalid animation target: {}", e))?;
                    let frame = args
                        .get("frame")
                        .and_then(|v| v.as_f64())
                        .ok_or("Missing 'frame'")? as f32;
                    let removed = scene.delete_keyframe(&target, frame);
                    Ok(ToolOutput::ok(
                        format!("Delete keyframe at frame {:.2}: {}", frame, removed),
                        json!({ "removed": removed, "frame": frame }),
                        removed,
                    ))
                }
                "list_tracks" => Ok(ToolOutput::ok(
                    format!("{} animation tracks", scene.data.animation.tracks.len()),
                    json!(scene.data.animation),
                    false,
                )),
                "clear_tracks" => {
                    scene.push_undo("clear_animation_tracks");
                    scene.data.animation.tracks.clear();
                    Ok(ToolOutput::ok(
                        "Cleared all animation tracks",
                        json!({ "tracks": 0 }),
                        true,
                    ))
                }
                _ => Err(format!("Unknown animation_ops operation '{}'", op)),
            }
        }

        _ => Err(format!("Unknown rigging/animation tool '{}'", name)),
    }
}

pub(super) fn register(definitions: &mut Vec<Value>) {
    let string = json!({ "type": "string" });
    let number = json!({ "type": "number" });
    let boolean = json!({ "type": "boolean" });
    let triple = json!({ "type": "array", "items": number, "minItems": 3, "maxItems": 3 });
    let mut tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        definitions.push(json!({
            "name": name,
            "description": description,
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": required
            }
        }));
    };

    tool(
        "add_armature",
        "Create an Armature object (ObjectData::Armature) with a hierarchy of bones for rigging, IK/FK posing, and skeletal skinning.",
        json!({
            "name": string,
            "bones": { "type": "array", "items": { "type": "object" } },
            "location": triple,
            "rotation_deg": triple,
            "scale": triple
        }),
        &[],
    );
    tool(
        "edit_armature",
        "Add, remove, or reparent bones in an Armature, or attach/clear IK, CopyRotation, LimitRotation, and TrackTo bone constraints.",
        json!({
            "armature": string,
            "operation": { "enum": ["add_bone", "remove_bone", "reparent_bone", "set_constraint", "clear_constraints"] },
            "bone": string,
            "head": triple,
            "tail": triple,
            "parent": { "type": ["string", "null"] },
            "roll_deg": number,
            "constraint": { "type": "object" },
            "replace": boolean
        }),
        &["operation"],
    );
    tool(
        "pose_bone",
        "Set FK pose transform (location, rotation_deg, scale) or solve an IK target/pole_target constraint on a bone in an Armature.",
        json!({
            "armature": string,
            "bone": string,
            "location": triple,
            "rotation_deg": triple,
            "scale": triple,
            "reset": boolean,
            "ik_target": { "type": ["array", "null"], "items": number },
            "pole_target": { "type": ["array", "null"], "items": number },
            "chain_length": { "type": "integer", "minimum": 1 },
            "iterations": { "type": "integer", "minimum": 1 }
        }),
        &["bone"],
    );
    tool(
        "skin_mesh",
        "Bind a mesh to an Armature with automatic distance-based vertex weights (bind_auto) or manually paint/set vertex weight groups (set_weights).",
        json!({
            "object": string,
            "operation": { "enum": ["bind_auto", "set_weights"] },
            "armature": string,
            "bone": string,
            "weight": number,
            "normalize": boolean,
            "vertices": { "type": "array", "items": { "type": "integer" } },
            "center": triple,
            "radius": number,
            "max_influences": { "type": "integer", "minimum": 1, "maximum": 8 },
            "falloff_power": number,
            "add_modifier": boolean
        }),
        &[],
    );
    tool(
        "shape_key_ops",
        "Create, evaluate, list, or remove Shape Keys (blendshapes / morph targets) on a mesh using explicit vertex deltas or radial/selection offsets.",
        json!({
            "object": string,
            "operation": { "enum": ["add", "set_value", "remove", "list"] },
            "name": string,
            "value": number,
            "deltas": { "type": "object" },
            "offset": triple,
            "center": triple,
            "radius": number,
            "only_selected": boolean
        }),
        &["operation"],
    );
    tool(
        "animation_ops",
        "Control timeline playback frame/range and insert, delete, or list keyframes with Constant, Linear, or Bezier interpolation for objects, bones, and shape keys.",
        json!({
            "operation": { "enum": ["set_frame", "set_range", "insert_keyframe", "delete_keyframe", "list_tracks", "clear_tracks"] },
            "frame": number,
            "frame_start": number,
            "frame_end": number,
            "fps": number,
            "target": { "type": "object" },
            "value": { "type": ["number", "array"] },
            "interpolation": { "enum": ["constant", "linear", "bezier"] }
        }),
        &["operation"],
    );
}
