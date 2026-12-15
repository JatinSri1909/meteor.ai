use super::*;
pub(super) fn dispatch(scene: &mut Scene, name: &str, args: Value) -> Result<ToolOutput, String> {
    match name {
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
                    } if *sculpt_level > 0 && *levels > 0 => Some((
                        i,
                        *levels,
                        *sculpt_level,
                        *smooth,
                        displacements.clone(),
                        masks.clone(),
                    )),
                    _ => None,
                })
            };

            if let Some((mod_idx, levels, sculpt_level, smooth, displacements, masks)) =
                multires_info
            {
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
                let new_deltas =
                    encode_multires_displacements(&sculpt_mesh, &ref_positions, &ref_frames);
                let new_masks: Vec<f32> = sculpt_mesh
                    .vert_ids()
                    .into_iter()
                    .map(|vid| sculpt_mesh.vert(vid).map(|v| v.mask).unwrap_or(0.0))
                    .collect();
                let stats = sculpt_mesh.stats();

                scene.push_undo(format!(
                    "sculpt_stroke_multires:{}:L{}",
                    target, target_level
                ));
                let obj = scene.find_object_mut(&target).unwrap();
                if let Some(Modifier::Multires {
                    displacements,
                    masks,
                    ..
                }) = obj.modifiers.get_mut(mod_idx)
                {
                    std::sync::Arc::make_mut(displacements).insert(target_level, new_deltas);
                    std::sync::Arc::make_mut(masks).insert(target_level, new_masks);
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
                format!(
                    "Applied {:?} sculpt stroke on '{}' ({} vert hits)",
                    params.brush, target, affected
                ),
                json!({ "object": target, "affected": affected, "stats": stats }),
                true,
            ))
        }

        "voxel_remesh" => {
            let target = resolve_object_name(scene, &args)?;
            let voxel_size = args
                .get("voxel_size")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.06) as f32;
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
                    .ok_or_else(|| {
                        "'max_resolution' must be an integer from 16 through 256".to_string()
                    })?,
            };
            match scene.find_object(&target) {
                None => return Err(format!("Object '{}' not found", target)),
                Some(o) if !matches!(o.data, ObjectData::Mesh { .. }) => {
                    return Err(format!("Object '{}' is not a mesh", target));
                }
                _ => {}
            }
            let last_multires_idx = scene.find_object(&target).and_then(|o| {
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
                    format!(
                        "Voxel remeshed '{}' -> {} verts, {} quad faces",
                        target, verts, faces
                    ),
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
                format!(
                    "Voxel remeshed '{}' -> {} verts, {} quad faces",
                    target, verts, faces
                ),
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
                    } if *sculpt_level > 0 && *levels > 0 => Some((
                        i,
                        *levels,
                        *sculpt_level,
                        *smooth,
                        displacements.clone(),
                        masks.clone(),
                    )),
                    _ => None,
                })
            };
            if let Some((mod_idx, levels, sculpt_level, smooth, displacements, masks)) =
                multires_info
            {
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
                    std::sync::Arc::make_mut(masks).insert(target_level, new_masks);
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
                format!(
                    "Applied {:?} sculpt mask on '{}' ({} verts)",
                    op, target, count
                ),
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
            let wrapped =
                shrinkwrap_to_mesh(mesh, &target_eval, &target_to_local, offset, only_selected)?;
            Ok(ToolOutput::ok(
                format!(
                    "Shrinkwrapped {} vertices of '{}' onto '{}'",
                    wrapped, source, target_name
                ),
                json!({ "object": source, "target": target_name, "wrapped_verts": wrapped }),
                true,
            ))
        }

        _ => Err(format!("Unknown tool {name}")),
    }
}
