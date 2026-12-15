use super::*;
pub(super) fn dispatch(scene: &mut Scene, name: &str, args: Value) -> Result<ToolOutput, String> {
    match name {
        "add_modifier" => {
            let target = resolve_object_name(scene, &args)?;
            let mod_val = args
                .get("modifier")
                .cloned()
                .unwrap_or_else(|| args.clone());
            let mut modifier: Modifier = serde_json::from_value(mod_val.clone())
                .map_err(|e| format!("Invalid modifier: {}", e))?;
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
                        return Err(format!(
                            "Modifier #{} on '{}' is not a Multires modifier",
                            index, target
                        ));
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
                        format!(
                            "Subdivided Multires on '{}' to level {}",
                            target, new_levels
                        ),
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
                        return Err(format!(
                            "Modifier #{} on '{}' is not a Multires modifier",
                            index, target
                        ));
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
                    if let Some(Modifier::Multires { sculpt_level, .. }) =
                        obj_mut.modifiers.get_mut(index)
                    {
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
                        return Err(format!(
                            "Modifier #{} on '{}' is not a Multires modifier",
                            index, target
                        ));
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
                        std::sync::Arc::make_mut(displacements).retain(|&lv, _| lv <= keep);
                        std::sync::Arc::make_mut(masks).retain(|&lv, _| lv <= keep);
                        *levels = keep;
                        *sculpt_level = keep;
                        keep
                    } else {
                        unreachable!();
                    };
                    let eval_stats = scene.evaluated_mesh(&target).map(|m| m.stats());
                    Ok(ToolOutput::ok(
                        format!(
                            "Deleted Multires levels above {} on '{}'",
                            kept_level, target
                        ),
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
                        return Err(format!(
                            "Modifier #{} on '{}' is not a Multires modifier",
                            index, target
                        ));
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
                        multires_apply_base(
                            mesh,
                            *levels,
                            *sculpt_level,
                            *smooth,
                            std::sync::Arc::make_mut(displacements),
                        );
                    }
                    let base_stats = match &scene.find_object(&target).unwrap().data {
                        ObjectData::Mesh { mesh } => mesh.stats(),
                        _ => unreachable!(),
                    };
                    let eval_stats = scene.evaluated_mesh(&target).map(|m| m.stats());
                    Ok(ToolOutput::ok(
                        format!(
                            "Conformed base mesh of '{}' to Multires sculpted surface",
                            target
                        ),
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

        _ => Err(format!("Unknown tool {name}")),
    }
}
