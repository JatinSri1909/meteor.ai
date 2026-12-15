use super::*;
pub(super) fn dispatch(scene: &mut Scene, name: &str, args: Value) -> Result<ToolOutput, String> {
    match name {
        "set_mode" => {
            let mode: InteractionMode = parse_field(&args, "mode")?;
            let target = args.get("object").and_then(|v| v.as_str());
            scene.set_mode(mode, target)?;
            Ok(ToolOutput::ok(
                format!(
                    "Switched to {:?} mode (active={:?})",
                    mode, scene.data.active_object
                ),
                json!({ "mode": scene.data.mode, "active_object": scene.data.active_object }),
                true,
            ))
        }

        "select_elements" => {
            ensure_edit_mode(scene, &args)?;
            if let Some(m_val) = args.get("select_mode") {
                let sm: SelectMode =
                    serde_json::from_value(m_val.clone()).map_err(|e| e.to_string())?;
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
                    obj_name,
                    summary.selected_faces,
                    summary.selected_edges,
                    summary.selected_verts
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
            let along_normal = args
                .get("along_normal")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;
            let offset = if let Some(ov) = args.get("offset") {
                Some(serde_json::from_value::<[f32; 3]>(ov.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let scale = args.get("scale").and_then(|v| v.as_f64()).map(|x| x as f32);
            let individual = args
                .get("individual")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            scene.push_undo("extrude_region");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit::extrude_region_opts(bm, along_normal, offset, scale, individual)?;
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
            let thickness = args
                .get("thickness")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.1) as f32;
            let depth = args.get("depth").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let individual = args
                .get("individual")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            scene.push_undo("inset_faces");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit::inset_faces(bm, thickness, depth, individual)?;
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
            let summary = edit::bevel(bm, offset, segments, profile)?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!(
                    "Beveled selection (offset={}, segments={})",
                    offset, segments
                ),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "loop_cut" => {
            ensure_edit_mode(scene, &args)?;
            let seed_edge = args
                .get("seed_edge")
                .and_then(|v| v.as_u64())
                .map(|x| x as u32);
            let near_point = if let Some(pt) = args.get("near_point") {
                Some(serde_json::from_value::<[f32; 3]>(pt.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let cuts = args.get("cuts").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
            let slide = args.get("slide").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;

            scene.push_undo("loop_cut");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit::loop_cut(bm, seed_edge, near_point, cuts, slide)?;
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
            let smoothness = args
                .get("smoothness")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;

            scene.push_undo("subdivide");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = edit::subdivide(bm, cuts, smoothness)?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!(
                    "Subdivided selection (cuts={}, faces_now={})",
                    cuts, stats.faces
                ),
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
            let summary = edit::bridge_edge_loops(bm, segments, twist)?;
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
            let proportional: Option<ProportionalEdit> = if let Some(pv) = args.get("proportional")
            {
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
                .unwrap_or(meteor::math::Mat4::IDENTITY)
                .transform_point(cursor_world);
            let summary = edit::transform_selection(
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
                let object = scene
                    .find_object(&target)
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
                .unwrap_or(meteor::math::Mat4::IDENTITY)
                .transform_point(cursor_world);

            let summary = match op {
                "make_face" => edit::make_face(bm)?,
                "merge_vertices" => {
                    let mode: MergeMode = parse_field_or(&args, "merge_mode", MergeMode::Center)?;
                    edit::merge_vertices(bm, mode, cursor_local)?
                }
                "delete" => {
                    let target: DeleteTarget =
                        parse_field_or(&args, "target", DeleteTarget::Faces)?;
                    edit::delete_selected(bm, target)?
                }
                "smooth_vertices" => {
                    let iters =
                        args.get("iterations").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
                    let factor = args.get("factor").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
                    edit::smooth_vertices(bm, iters, factor)
                }
                "to_sphere" => {
                    let factor = args.get("factor").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                    let radius = args
                        .get("radius")
                        .and_then(|v| v.as_f64())
                        .map(|x| x as f32);
                    edit::to_sphere(bm, factor, radius)?
                }
                "flatten" => {
                    let axis: Axis = parse_field(&args, "axis")?;
                    edit::flatten(bm, axis)?
                }
                "poke_faces" => {
                    let offset = args.get("offset").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    edit::poke_faces(bm, offset)?
                }
                "triangulate" => edit::triangulate_selected(bm),
                "recalculate_normals" => {
                    let inside = args
                        .get("inside")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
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
                    let angle_deg = args
                        .get("angle_deg")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(360.0) as f32;
                    let axis: Axis = parse_field_or(&args, "axis", Axis::Z)?;
                    let center = parse_vec3_opt(&args, "center", [0.0, 0.0, 0.0])?;
                    edit::spin(bm, steps, angle_deg, axis, center)?
                }
                "box_project_uvs" => {
                    let scale = args.get("scale").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                    box_project_uvs(bm, scale);
                    summarize_selection(bm)
                }
                "shade_smooth" => {
                    let smooth = args.get("smooth").and_then(|v| v.as_bool()).unwrap_or(true);
                    let only_sel = args
                        .get("only_selected")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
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
                        Some(
                            serde_json::from_value::<[f32; 3]>(dv.clone())
                                .map_err(|e| e.to_string())?,
                        )
                    } else {
                        None
                    };
                    vert_slide(bm, factor, clamp, direction)?
                }
                "grid_fill" => {
                    let span = args
                        .get("span")
                        .and_then(|v| v.as_u64())
                        .map(|x| x as usize);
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
                    let only_sel = args
                        .get("only_selected")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let method = match args
                        .get("method")
                        .and_then(|v| v.as_str())
                        .unwrap_or("lscm")
                    {
                        "lscm" => UvUnwrapMethod::Lscm,
                        "abf" => UvUnwrapMethod::Abf,
                        other => {
                            return Err(format!(
                                "Unknown unwrap_uvs method '{}' (use 'lscm' or 'abf')",
                                other
                            ))
                        }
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

        "bisect_mesh" => {
            ensure_edit_mode(scene, &args)?;
            let plane_co: [f32; 3] = parse_field(&args, "plane_co")?;
            let plane_no: [f32; 3] = parse_field(&args, "plane_no")?;
            let clear_inner = args
                .get("clear_inner")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let clear_outer = args
                .get("clear_outer")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let fill = args.get("fill").and_then(|v| v.as_bool()).unwrap_or(false);
            let only_selected = args
                .get("only_selected")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            scene.push_undo("bisect_mesh");
            let (_, bm, _) = scene.active_mesh_mut()?;
            let summary = bisect_mesh(
                bm,
                plane_co,
                plane_no,
                clear_inner,
                clear_outer,
                fill,
                only_selected,
            )?;
            let stats = bm.stats();
            Ok(ToolOutput::ok(
                format!(
                    "Bisected mesh ({} cut edges selected)",
                    summary.selected_edges
                ),
                json!({ "selection": summary, "stats": stats }),
                true,
            ))
        }

        "knife_cut" => {
            ensure_edit_mode(scene, &args)?;
            let points: Vec<[f32; 3]> = parse_field(&args, "points")?;
            let world_space = args
                .get("world_space")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let only_selected = args
                .get("only_selected")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let view_dir: Option<[f32; 3]> =
                if args.get("view_dir").is_some() && !args["view_dir"].is_null() {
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

        _ => Err(format!("Unknown tool {name}")),
    }
}
