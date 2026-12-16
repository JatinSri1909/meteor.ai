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

            let delta_mode = args.get("delta").and_then(|v| v.as_bool()).unwrap_or(false);
            let keep_transform = args
                .get("keep_transform")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let location = if let Some(loc) = args.get("location") {
                Some(serde_json::from_value(loc.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let rotation_deg = if let Some(rot) = args.get("rotation_deg") {
                Some(serde_json::from_value(rot.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let scale = if let Some(sc) = args.get("scale") {
                Some(serde_json::from_value(sc.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let visible = args.get("visible").and_then(|v| v.as_bool());
            let parent = args
                .get("parent")
                .map(|parent_val| parent_val.as_str().map(|s| s.to_string()));

            scene.update_object_transform(
                &target,
                meteor::scene::ObjectTransformUpdate {
                    location,
                    rotation_deg,
                    scale,
                    delta: delta_mode,
                    visible,
                    parent,
                    keep_transform,
                },
            )?;
            let obj = scene.find_object(&target).unwrap();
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
                "select" => {
                    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("set");
                    let mut objects: Vec<String> = if let Some(arr) = args.get("objects") {
                        serde_json::from_value(arr.clone()).map_err(|e| e.to_string())?
                    } else {
                        Vec::new()
                    };
                    if let Some(single) = args.get("object").and_then(|v| v.as_str()) {
                        if !objects.iter().any(|o| o == single) {
                            objects.push(single.to_string());
                        }
                    }
                    let active = args.get("active").and_then(|v| v.as_str());
                    scene.select_objects(&objects, active, action)?;
                    Ok(ToolOutput::ok(
                        format!(
                            "Selection updated ({} selected)",
                            scene.data.selected_objects.len()
                        ),
                        json!({
                            "active_object": scene.data.active_object,
                            "selected_objects": scene.data.selected_objects
                        }),
                        true,
                    ))
                }
                "group" => {
                    let objects: Vec<String> = if let Some(arr) = args.get("objects") {
                        serde_json::from_value(arr.clone()).map_err(|e| e.to_string())?
                    } else if let Some(single) = args.get("object").and_then(|v| v.as_str()) {
                        vec![single.to_string()]
                    } else {
                        scene.data.selected_objects.clone()
                    };
                    let new_name = args.get("new_name").and_then(|v| v.as_str());
                    let group_name = scene.group_objects(&objects, new_name)?;
                    Ok(ToolOutput::ok(
                        format!("Grouped {} object(s) into '{}'", objects.len(), group_name),
                        json!({
                            "name": group_name,
                            "selected_objects": scene.data.selected_objects
                        }),
                        true,
                    ))
                }
                "ungroup" => {
                    let target = resolve_object_name(scene, &args)?;
                    let children = scene.ungroup_object(&target)?;
                    Ok(ToolOutput::ok(
                        format!("Ungrouped '{}' ({} child(ren))", target, children.len()),
                        json!({ "ungrouped": target, "children": children }),
                        true,
                    ))
                }
                "rename" => {
                    let target = resolve_object_name(scene, &args)?;
                    let new_name = args
                        .get("new_name")
                        .and_then(|v| v.as_str())
                        .ok_or("Missing 'new_name'")?;
                    let renamed = scene.rename_object(&target, new_name)?;
                    Ok(ToolOutput::ok(
                        format!("Renamed '{}' to '{}'", target, renamed),
                        json!({ "old_name": target, "name": renamed }),
                        true,
                    ))
                }
                "reorder" => {
                    let mut objects: Vec<String> = if let Some(arr) = args.get("objects") {
                        serde_json::from_value(arr.clone()).map_err(|e| e.to_string())?
                    } else {
                        Vec::new()
                    };
                    if let Some(single) = args.get("object").and_then(|v| v.as_str()) {
                        if !objects.iter().any(|o| o == single) {
                            objects.push(single.to_string());
                        }
                    }
                    let parent = args.get("parent").and_then(|v| v.as_str());
                    let before = args.get("before").and_then(|v| v.as_str());
                    let keep_transform = args
                        .get("keep_transform")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    scene.reorder_objects(&objects, parent, before, keep_transform)?;
                    Ok(ToolOutput::ok(
                        format!("Reordered {} object(s)", objects.len()),
                        json!({ "objects": objects, "parent": parent, "before": before }),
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
                    let recursive = args
                        .get("recursive")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if let Some(arr) = args.get("objects") {
                        let objects: Vec<String> =
                            serde_json::from_value(arr.clone()).map_err(|e| e.to_string())?;
                        let deleted = scene.delete_objects(&objects, recursive)?;
                        Ok(ToolOutput::ok(
                            format!("Deleted {} object(s)", deleted.len()),
                            json!({ "deleted": deleted }),
                            true,
                        ))
                    } else {
                        let target = resolve_object_name(scene, &args)?;
                        if recursive {
                            let deleted = scene.delete_objects(&[target.clone()], true)?;
                            Ok(ToolOutput::ok(
                                format!("Deleted '{}' and its descendants", target),
                                json!({ "deleted": deleted }),
                                true,
                            ))
                        } else {
                            scene.delete_object(&target)?;
                            Ok(ToolOutput::ok(
                                format!("Deleted object '{}'", target),
                                json!({ "deleted": target }),
                                true,
                            ))
                        }
                    }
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
