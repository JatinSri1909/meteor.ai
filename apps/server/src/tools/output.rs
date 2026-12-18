use super::*;
use meteor::renderer::{
    render_path_traced, render_scene_png_checked, CameraView, GpuTimings, PathTraceBackend,
    PathTraceOptions,
};

#[derive(Debug)]
pub(crate) struct RenderMetadata {
    pub backend: Option<PathTraceBackend>,
    pub fallback: Option<String>,
    pub gpu_timings: Option<GpuTimings>,
    pub preparation_ms: f64,
    pub png_ms: f64,
    pub effective_samples: Option<u32>,
    pub motion_time_samples: Option<u32>,
    pub fog_step_limited: bool,
}

pub(crate) fn render_request(
    scene: &Scene,
    args: &Value,
) -> Result<(RenderOptions, Vec<u8>, RenderMetadata), String> {
    let mut opts: RenderOptions =
        serde_json::from_value(args.clone()).map_err(|err| err.to_string())?;
    let path = match args.get("engine") {
        None => false,
        Some(value) => match value.as_str() {
            Some("raster") => false,
            Some("path_tracer") => true,
            _ => return Err("engine must be raster or path_tracer".into()),
        },
    };
    if path {
        if args.get("view").is_none() {
            opts.view = CameraView::Perspective;
        }
        if args.get("shading").is_none() {
            opts.shading = meteor::renderer::ShadingMode::Solid;
        }
    }
    if let Some(ref name) = opts.camera_object {
        if !scene
            .find_object(name)
            .is_some_and(|o| matches!(o.data, ObjectData::Camera { .. }))
        {
            return Err(format!("Camera object '{name}' not found"));
        }
    }
    if opts.view == CameraView::Camera
        && opts.camera_object.is_none()
        && scene.data.active_camera.is_none()
        && scene.data.render.camera.is_none()
    {
        return Err("Call set_camera or add_camera before using view=camera".into());
    }
    let (png, metadata) = if path {
        let settings = serde_json::from_value::<PathTraceOptions>(args.clone())
            .map_err(|err| err.to_string())?;
        let result = render_path_traced(scene, &opts, settings)?;
        (
            result.png,
            RenderMetadata {
                backend: Some(result.backend),
                fallback: result.fallback,
                gpu_timings: result.gpu_timings,
                preparation_ms: result.preparation_ms,
                png_ms: result.png_ms,
                effective_samples: Some(result.effective_samples),
                motion_time_samples: Some(result.motion_time_samples),
                fog_step_limited: result.fog_step_limited,
            },
        )
    } else {
        (
            render_scene_png_checked(scene, &opts)?,
            RenderMetadata {
                backend: None,
                fallback: None,
                gpu_timings: None,
                preparation_ms: 0.0,
                png_ms: 0.0,
                effective_samples: None,
                motion_time_samples: None,
                fog_step_limited: false,
            },
        )
    };
    Ok((opts, png, metadata))
}

fn optional_material_field<T: serde::de::DeserializeOwned>(
    args: &Value,
    key: &str,
    valid: impl FnOnce(&T) -> bool,
) -> Result<Option<Option<T>>, String> {
    let Some(input) = args.get(key) else {
        return Ok(None);
    };
    let value = serde_json::from_value::<Option<T>>(input.clone())
        .map_err(|err| format!("Invalid {key}: {err}"))?;
    if let Some(value) = &value {
        if !valid(value) {
            return Err(format!("Invalid {key}: value out of range"));
        }
    }
    Ok(Some(value))
}

pub(super) fn write_output_file(path: &str, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

pub(super) fn dispatch(scene: &mut Scene, name: &str, args: Value) -> Result<ToolOutput, String> {
    match name {
        "add_light" => {
            let light_kind: LightKind = parse_field_or(&args, "light_kind", LightKind::Sun)?;
            let obj_name = args.get("name").and_then(|v| v.as_str());
            let location = parse_vec3_opt(&args, "location", [3.0, -3.0, 5.0])?;
            let rotation_deg = parse_vec3_opt(&args, "rotation_deg", [45.0, 0.0, 35.0])?;
            let color = parse_vec3_opt(&args, "color", [1.0, 1.0, 1.0])?;
            let energy = args.get("energy").and_then(|v| v.as_f64()).unwrap_or(2.0) as f32;
            let size = args.get("size").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            let size_y = args
                .get("size_y")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32);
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
            let optics = if args.get("optics").is_some_and(|v| !v.is_null()) {
                let opt: meteor::studio::CameraOptics = parse_field(&args, "optics")?;
                opt.validate(fov_deg)?;
                Some(opt)
            } else if args.get("focus_distance").is_some()
                || args.get("f_stop").is_some()
                || args.get("sensor_height_mm").is_some()
            {
                let mut opt = meteor::studio::CameraOptics::default();
                if let Some(fd) = args.get("focus_distance").and_then(|v| v.as_f64()) {
                    opt.focus_distance = fd as f32;
                }
                if let Some(fs) = args.get("f_stop") {
                    opt.f_stop = if fs.is_null() {
                        None
                    } else {
                        Some(parse_field(&args, "f_stop")?)
                    };
                }
                if let Some(sh) = args.get("sensor_height_mm").and_then(|v| v.as_f64()) {
                    opt.sensor_height_mm = sh as f32;
                }
                opt.validate(fov_deg)?;
                Some(opt)
            } else {
                None
            };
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
            if let Some(opt) = optics {
                if let Some(obj) = scene.find_object_mut(&created) {
                    if let ObjectData::Camera { optics: dst, .. } = &mut obj.data {
                        *dst = Some(opt);
                    }
                }
            }
            Ok(ToolOutput::ok(
                format!("Added camera '{}'", created),
                json!({
                    "name": created,
                    "active_camera": scene.data.active_camera,
                    "optics": optics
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
            let metallic = args
                .get("metallic")
                .and_then(|v| v.as_f64())
                .map(|x| x as f32);
            let roughness = args
                .get("roughness")
                .and_then(|v| v.as_f64())
                .map(|x| x as f32);
            let emissive = if let Some(em) = args.get("emissive") {
                Some(serde_json::from_value::<[f32; 3]>(em.clone()).map_err(|e| e.to_string())?)
            } else {
                None
            };
            let texture: Option<Option<ProceduralTexture>> = if let Some(tv) = args.get("texture") {
                if tv.is_null() {
                    Some(None)
                } else {
                    let pt: ProceduralTexture = serde_json::from_value(tv.clone())
                        .map_err(|e| format!("Invalid texture: {}", e))?;
                    Some(Some(pt))
                }
            } else {
                None
            };

            if let Some(target) = args.get("assign_to_object").and_then(Value::as_str) {
                if scene.find_object(target).is_none() {
                    return Err(format!("Unknown material target '{target}'"));
                }
            }
            let normal_map: Option<Option<ProceduralTexture>> =
                if let Some(nv) = args.get("normal_map") {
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
            let bump_map: Option<Option<ProceduralTexture>> = if let Some(bv) = args.get("bump_map")
            {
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
                        "mask" => Some(AlphaMode::Mask {
                            cutoff: cutoff.clamp(0.0, 1.0),
                        }),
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

            let absorption_color =
                optional_material_field(&args, "absorption_color", |v: &[f32; 3]| {
                    v.iter().all(|c| (0.0..=1.0).contains(c))
                })?;
            let positive = |x: &f32| x.is_finite() && *x > 0.0;
            let absorption_distance =
                optional_material_field(&args, "absorption_distance", positive)?;
            let subsurface_radius =
                optional_material_field(&args, "subsurface_radius", |v: &[f32; 3]| {
                    v.iter().all(positive)
                })?;
            scene.set_material_with_texture(
                mat_name, base_color, metallic, roughness, emissive, texture,
            );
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
                if let Some(value) = absorption_color {
                    m.absorption_color = value;
                }
                if let Some(value) = absorption_distance {
                    m.absorption_distance = value;
                }
                if let Some(value) = subsurface_radius {
                    m.subsurface_radius = value;
                }
            }

            if let Some(obj_name) = args.get("assign_to_object").and_then(|v| v.as_str()) {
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
            } else if args
                .get("assign_to_selection")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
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
            if options.view == meteor::renderer::CameraView::Camera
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
            let (opts, png, metadata) = render_request(scene, &args)?;
            if let Some(save_path) = args.get("save_path").and_then(|v| v.as_str()) {
                write_output_file(save_path, &png)?;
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
                    "backend": metadata.backend,
                    "fallback": metadata.fallback,
                    "gpu_timings": metadata.gpu_timings,
                    "preparation_ms": metadata.preparation_ms,
                    "png_ms": metadata.png_ms,
                    "effective_samples": metadata.effective_samples,
                    "motion_time_samples": metadata.motion_time_samples,
                    "fog_step_limited": metadata.fog_step_limited,
                    "base64_preview_len": png.len().div_ceil(3) * 4,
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
                    write_output_file(path, &bytes)?;
                    Ok(ToolOutput::ok(
                        format!("Exported GLB ({} bytes) to {}", bytes.len(), path),
                        json!({ "path": path, "bytes": bytes.len() }),
                        false,
                    ))
                }
                "obj" => {
                    let txt = export_obj_string_checked(scene)?;
                    write_output_file(path, txt.as_bytes())?;
                    Ok(ToolOutput::ok(
                        format!("Exported OBJ ({} bytes) to {}", txt.len(), path),
                        json!({ "path": path, "bytes": txt.len() }),
                        false,
                    ))
                }
                "json" => {
                    let txt = meteor::io::json_scene::encode(&scene.data)?;
                    write_output_file(path, txt.as_bytes())?;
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
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            import_bytes(scene, format, &bytes)
        }

        _ => Err(format!("Unknown tool {name}")),
    }
}

pub(crate) fn import_bytes(
    scene: &mut Scene,
    format: &str,
    bytes: &[u8],
) -> Result<ToolOutput, String> {
    if format == "json" {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let data = meteor::io::json_scene::decode(text)?;
        scene.push_undo("import_json");
        scene.data = data;
        return Ok(ToolOutput::ok(
            "Opened scene",
            json!({"object_count": scene.data.objects.len()}),
            true,
        ));
    }

    let mut imported = Scene::new();
    imported.data = scene.data.clone();
    let (names, warnings) = match format {
        "obj" => {
            let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
            (
                import_obj_into_scene(&mut imported, text, "ImportedObj")?,
                Vec::new(),
            )
        }
        "glb" => meteor::io::import_glb_into_scene(&mut imported, bytes)?,
        _ => return Err(format!("Unsupported import format '{format}'")),
    };
    if names.is_empty() {
        return Err("The file contains no importable geometry".into());
    }
    imported.data.mode = InteractionMode::Object;
    imported.data.selected_objects = imported.data.active_object.iter().cloned().collect();
    scene.push_undo(format!("import_{format}"));
    scene.data = imported.data;
    let mut message = format!("Imported {} object(s)", names.len());
    if !warnings.is_empty() {
        message.push_str(". ");
        message.push_str(&warnings.join(" "));
    }
    Ok(ToolOutput::ok(
        message,
        json!({"objects": names, "warnings": warnings}),
        true,
    ))
}
