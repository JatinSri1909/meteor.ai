use super::*;
pub(super) fn dispatch(scene: &mut Scene, name: &str, args: Value) -> Result<ToolOutput, String> {
    match name {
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
            let apply = args
                .get("apply_transforms")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let origin_geo = args
                .get("origin_to_geometry")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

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
                    for (dst, src) in obj.location.iter_mut().zip(v.iter()) {
                        *dst += *src;
                    }
                } else {
                    obj.location = v;
                }
            }
            if let Some(rot) = args.get("rotation_deg") {
                let v: [f32; 3] = serde_json::from_value(rot.clone()).map_err(|e| e.to_string())?;
                if delta_mode {
                    for (dst, src) in obj.rotation_deg.iter_mut().zip(v.iter()) {
                        *dst += *src;
                    }
                } else {
                    obj.rotation_deg = v;
                }
            }
            if let Some(sc) = args.get("scale") {
                let v: [f32; 3] = serde_json::from_value(sc.clone()).map_err(|e| e.to_string())?;
                if delta_mode {
                    for (dst, src) in obj.scale.iter_mut().zip(v.iter()) {
                        *dst *= *src;
                    }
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
                    let target = args
                        .get("object")
                        .and_then(|v| v.as_str())
                        .ok_or("Missing 'object'")?;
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

        _ => Err(format!("Unknown tool {name}")),
    }
}
