use super::*;
pub(super) fn dispatch(scene: &mut Scene, name: &str, args: Value) -> Result<ToolOutput, String> {
    match name {
        "add_primitive" => {
            let spec: PrimitiveSpec = serde_json::from_value(args.clone())
                .map_err(|e| format!("Invalid primitive spec: {}", e))?;
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [0.0, 0.0, 0.0])?;
            let rotation_deg = parse_vec3_opt(&args, "rotation_deg", [0.0, 0.0, 0.0])?;
            let scale = parse_vec3_opt(&args, "scale", [1.0, 1.0, 1.0])?;

            let created = scene.add_primitive(obj_name, &spec, location, rotation_deg, scale);
            let stats = scene.find_object(&created).and_then(|o| match &o.data {
                ObjectData::Mesh { mesh } => Some(mesh.stats()),
                _ => None,
            });
            Ok(ToolOutput::ok(
                format!("Created mesh '{}'", created),
                json!({ "name": created, "stats": stats }),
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

        "add_curve" => {
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [0.0, 0.0, 0.0])?;
            let rotation_deg = parse_vec3_opt(&args, "rotation_deg", [0.0, 0.0, 0.0])?;
            let scale = parse_vec3_opt(&args, "scale", [1.0, 1.0, 1.0])?;
            let cyclic = args
                .get("cyclic")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let bevel_depth = args
                .get("bevel_depth")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.05) as f32;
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
                curve.up_hint =
                    Some(serde_json::from_value(uh.clone()).map_err(|e| e.to_string())?);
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
            let ObjectData::Curve { mut curve } = scene.find_object(&target).unwrap().data.clone()
            else {
                unreachable!();
            };

            if let Some(bpv) = args.get("bezier_points") {
                curve.points = serde_json::from_value(bpv.clone())
                    .map_err(|e| format!("Invalid bezier_points: {}", e))?;
            }
            if let Some(up) = args.get("update_point") {
                let idx = up
                    .get("index")
                    .and_then(|v| v.as_u64())
                    .ok_or("update_point requires 'index'")? as usize;
                let pt = curve
                    .points
                    .get_mut(idx)
                    .ok_or_else(|| format!("Control point index {} out of range", idx))?;
                if let Some(co) = up.get("co") {
                    pt.co = serde_json::from_value(co.clone()).map_err(|e| e.to_string())?;
                }
                if let Some(hl) = up.get("handle_left") {
                    pt.handle_left =
                        serde_json::from_value(hl.clone()).map_err(|e| e.to_string())?;
                }
                if let Some(hr) = up.get("handle_right") {
                    pt.handle_right =
                        serde_json::from_value(hr.clone()).map_err(|e| e.to_string())?;
                }
                if let Some(r) = up.get("radius").and_then(|v| v.as_f64()) {
                    pt.radius = r as f32;
                }
                if let Some(td) = up.get("tilt_deg").and_then(|v| v.as_f64()) {
                    pt.tilt_deg = td as f32;
                }
            }
            if let Some(c) = args.get("cyclic").and_then(|v| v.as_bool()) {
                curve.cyclic = c;
            }
            if let Some(res) = args.get("resolution").and_then(|v| v.as_u64()) {
                curve.resolution = res as usize;
            }
            if let Some(bd) = args.get("bevel_depth").and_then(|v| v.as_f64()) {
                curve.bevel_depth = (bd as f32).max(0.0005);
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

        _ => Err(format!("Unknown tool {name}")),
    }
}
