use super::*;
use meteor::studio::{Camera, HdrEnvironment};
use meteor::{placement, text};

// Each changed link either starts or ends at label, so any new cycle includes it.
fn validate_collection_ancestry(
    parents: &std::collections::HashMap<String, String>,
    label: &str,
) -> Result<(), String> {
    let mut visited = std::collections::HashSet::new();
    let mut current = label;
    while let Some(parent) = parents.get(current) {
        if !visited.insert(current) {
            return Err(format!(
                "Collection '{}' would have a cyclic ancestry",
                label
            ));
        }
        current = parent;
    }
    Ok(())
}

pub(super) fn batch(scene: &mut Scene, args: &Value) -> Result<ToolOutput, String> {
    let steps = args["steps"].as_array().ok_or("Expected steps array")?;
    let mut pending = Scene::new();
    pending.data = scene.data.clone();
    pending.disable_history();
    let mut changes = 0;
    for (i, step) in steps.iter().enumerate() {
        let name = step["name"].as_str().ok_or("Every step requires a name")?;
        if matches!(
            name,
            "execute_batch"
                | "undo"
                | "redo"
                | "checkpoint"
                | "export_model"
                | "render_viewport"
                | "render_sequence"
                | "get_render_job"
                | "cancel_render_job"
                | "compare_reference"
        ) {
            return Err(format!("Run {name} outside the scene transaction"));
        }
        let result = dispatch_tool(
            &mut pending,
            name,
            step.get("arguments").cloned().unwrap_or(json!({})),
        )
        .map_err(|err| format!("Step {} ({name}): {err}", i + 1))?;
        if result.mutated {
            changes += 1;
        }
    }
    if changes > 0 {
        scene.push_undo("execute_batch");
        scene.data = pending.data;
    }
    Ok(ToolOutput::ok(
        format!("Completed {} steps", steps.len()),
        json!({"changes":changes}),
        changes > 0,
    ))
}

fn load_image(path: &str) -> Result<image::DynamicImage, String> {
    let mut reader = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|e| e.to_string())
}

fn compare(scene: &Scene, args: &Value) -> Result<ToolOutput, String> {
    let path: String = parse_field(args, "path")?;
    let reference = load_image(&path)?;
    let camera = &args["camera"];
    let (png, backend, fallback) = if camera.get("engine").is_some() {
        let (_, png, metadata) = output::render_request(scene, camera)?;
        (png, metadata.backend, metadata.fallback)
    } else {
        let opts: RenderOptions = parse_field(args, "camera")?;
        (
            meteor::renderer::render_scene_png_checked(scene, &opts)?,
            None,
            None,
        )
    };
    let render = image::load_from_memory(&png)
        .map_err(|e| e.to_string())?
        .into_rgb8();
    let reference = reference
        .resize_exact(
            render.width(),
            render.height(),
            image::imageops::FilterType::Triangle,
        )
        .into_rgb8();
    let mut difference = render.clone();
    let mut total = 0u64;
    for ((a, b), delta) in render
        .iter()
        .zip(reference.iter())
        .zip(difference.iter_mut())
    {
        *delta = a.abs_diff(*b);
        total += *delta as u64;
    }
    if let Some(path) = args["save_path"].as_str() {
        difference.save(path).map_err(|e| e.to_string())?;
    }
    let mae = total as f64 / (255. * render.len() as f64);
    Ok(ToolOutput::ok(
        format!("Normalized RGB mean absolute error {mae:.5}"),
        json!({"mae":mae,"backend":backend,"fallback":fallback}),
        false,
    ))
}

pub(super) fn dispatch(scene: &mut Scene, name: &str, args: Value) -> Result<ToolOutput, String> {
    let label = args["name"].as_str().unwrap_or(name);
    if matches!(
        name,
        "collection_ops" | "create_collection" | "scatter_objects"
    ) && args["name"].as_str().is_none_or(|v| v.trim().is_empty())
    {
        return Err("A nonempty collection name is required".into());
    }
    let result = match name {
        "compare_reference" => return compare(scene, &args),
        "load_texture" => {
            use meteor::material::{Material, TextureChannel, TextureSlot};
            let material: String = parse_field(&args, "material_name")?;
            let slot_str = args.get("slot").and_then(|v| v.as_str()).unwrap_or("color");
            let slot = TextureSlot::parse(slot_str)?;
            let clear = parse_field_or(&args, "clear", false)?;
            let path_opt: Option<String> = match args.get("path") {
                None | Some(Value::Null) => None,
                Some(_) => Some(parse_field(&args, "path")?),
            };
            if clear {
                if !scene.data.materials.contains_key(&material) {
                    return Err(format!("Material '{material}' not found"));
                }
                scene.push_undo("load_texture");
                if let Some(m) = scene.data.materials.get_mut(&material) {
                    m.clear_slot(slot);
                }
                json!({"material": material, "slot": slot.as_str(), "cleared": true})
            } else {
                let mut cfg = scene
                    .data
                    .materials
                    .get(&material)
                    .map(|m| m.slot_config(slot))
                    .unwrap_or_default();
                if args.get("uv_scale").is_some() {
                    cfg.uv_scale = parse_field(&args, "uv_scale")?;
                }
                if args.get("uv_offset").is_some() {
                    cfg.uv_offset = parse_field(&args, "uv_offset")?;
                }
                if let Some(ch_val) = args.get("channel") {
                    if let Some(ch_str) = ch_val.as_str() {
                        cfg.channel = TextureChannel::parse(ch_str)?;
                    } else if !ch_val.is_null() {
                        return Err("channel must be a string".into());
                    }
                }
                if let Some(m_val) = args.get("multiplier") {
                    if m_val.is_null() {
                        cfg.multiplier = None;
                    } else {
                        cfg.multiplier = Some(parse_field(&args, "multiplier")?);
                    }
                }
                if let Some(cm_val) = args.get("color_multiplier") {
                    if cm_val.is_null() {
                        cfg.color_multiplier = None;
                    } else {
                        cfg.color_multiplier = Some(parse_field(&args, "color_multiplier")?);
                    }
                }
                cfg.validate()?;

                let loaded = if let Some(path) = path_opt {
                    let image = load_image(&path)?.into_rgba8();
                    let (width, height) = image.dimensions();
                    let tex = ProceduralTexture::Image {
                        width,
                        height,
                        rgba: image.into_raw().into(),
                    };
                    Some((tex, width, height))
                } else {
                    if !scene
                        .data
                        .materials
                        .get(&material)
                        .is_some_and(|m| m.slot_texture(slot).is_some())
                    {
                        return Err(format!(
                            "Provide 'path' to load an image into '{}' slot '{}' (no existing map to update)",
                            material,
                            slot.as_str()
                        ));
                    }
                    None
                };

                scene.push_undo("load_texture");
                let entry = scene
                    .data
                    .materials
                    .entry(material.clone())
                    .or_insert_with(|| Material {
                        name: material.clone(),
                        ..Material::default()
                    });
                let (width, height) = if let Some((tex, w, h)) = loaded {
                    entry.set_slot_texture(slot, Some(tex));
                    (Some(w), Some(h))
                } else {
                    match entry.slot_texture(slot) {
                        Some(ProceduralTexture::Image { width, height, .. }) => {
                            (Some(*width), Some(*height))
                        }
                        _ => (None, None),
                    }
                };
                entry.set_slot_config(slot, cfg);
                json!({
                    "material": material,
                    "slot": slot.as_str(),
                    "width": width,
                    "height": height,
                    "uv_scale": cfg.uv_scale,
                    "uv_offset": cfg.uv_offset,
                    "channel": cfg.channel,
                    "multiplier": cfg.multiplier,
                    "color_multiplier": cfg.color_multiplier
                })
            }
        }
        "set_material_graph" => {
            let material: String = parse_field(&args, "material_name")?;
            let graph: meteor::shader_graph::MaterialGraph = parse_field(&args, "graph")?;
            let compiled = graph.validate_and_compile()?;
            let node_count = graph.nodes.len();
            let link_count = graph.links.len();
            let uv_only = compiled.is_uv_only();
            let uses_view = compiled.uses_view;
            let uses_curvature = compiled.uses_curvature;
            scene.push_undo("set_material_graph");
            let entry = scene
                .data
                .materials
                .entry(material.clone())
                .or_insert_with(|| meteor::material::Material {
                    name: material.clone(),
                    ..meteor::material::Material::default()
                });
            entry.graph = Some(graph);
            json!({
                "material": material,
                "nodes": node_count,
                "links": link_count,
                "uv_only": uv_only,
                "uses_view": uses_view,
                "uses_curvature": uses_curvature
            })
        }
        "set_camera_optics" => {
            let cam_name = args
                .get("camera")
                .or_else(|| args.get("object"))
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .or_else(|| scene.data.active_camera.clone());
            let clear = parse_field_or(&args, "clear", false)?;
            let build_optics = |existing: Option<meteor::studio::CameraOptics>| -> Result<Option<meteor::studio::CameraOptics>, String> {
                if clear {
                    return Ok(None);
                }
                if args.get("optics").is_some_and(|v| !v.is_null()) {
                    return Ok(Some(parse_field(&args, "optics")?));
                }
                let mut opt = existing.unwrap_or_default();
                if args.get("focus_distance").is_some() {
                    opt.focus_distance = parse_field(&args, "focus_distance")?;
                }
                if let Some(fs) = args.get("f_stop") {
                    opt.f_stop = if fs.is_null() {
                        None
                    } else {
                        Some(parse_field(&args, "f_stop")?)
                    };
                }
                if args.get("sensor_height_mm").is_some() {
                    opt.sensor_height_mm = parse_field(&args, "sensor_height_mm")?;
                }
                Ok(Some(opt))
            };
            if let Some(name) = cam_name {
                let existing = scene.find_object(&name).and_then(|o| match &o.data {
                    ObjectData::Camera { optics, .. } => *optics,
                    _ => None,
                });
                let next = build_optics(existing)?;
                scene.set_camera_optics(&name, next)?;
                json!({"camera": name, "optics": next})
            } else if let Some(mut cam) = scene.data.render.camera.clone() {
                let next = build_optics(cam.optics)?;
                if let Some(opt) = &next {
                    opt.validate(cam.fov_deg)?;
                }
                scene.push_undo("set_camera_optics");
                cam.optics = next;
                scene.data.render.camera = Some(cam);
                json!({"camera": "studio", "optics": next})
            } else {
                return Err("No active camera object or studio camera found".into());
            }
        }
        "clear_material_graph" => {
            let material: String = parse_field(&args, "material_name")?;
            if !scene.data.materials.contains_key(&material) {
                return Err(format!("Material '{material}' not found"));
            }
            scene.push_undo("clear_material_graph");
            if let Some(m) = scene.data.materials.get_mut(&material) {
                m.graph = None;
            }
            json!({"material": material, "cleared": true})
        }
        "set_camera" | "set_environment" | "set_render_settings" => {
            let mut settings = scene.data.render.clone();
            match name {
                "set_camera" => {
                    let mut cam = serde_json::from_value::<Camera>(args.clone())
                        .map_err(|e| e.to_string())?;
                    if cam.optics.is_none()
                        && (args.get("focus_distance").is_some()
                            || args.get("f_stop").is_some()
                            || args.get("sensor_height_mm").is_some())
                    {
                        let mut opt = meteor::studio::CameraOptics::default();
                        if args.get("focus_distance").is_some() {
                            opt.focus_distance = parse_field(&args, "focus_distance")?;
                        }
                        if let Some(fs) = args.get("f_stop") {
                            opt.f_stop = if fs.is_null() {
                                None
                            } else {
                                Some(parse_field(&args, "f_stop")?)
                            };
                        }
                        if args.get("sensor_height_mm").is_some() {
                            opt.sensor_height_mm = parse_field(&args, "sensor_height_mm")?;
                        }
                        cam.optics = Some(opt);
                    }
                    settings.camera = Some(cam);
                }
                "set_environment" => {
                    if args.get("background").is_some() {
                        settings.background = parse_field(&args, "background")?;
                    }
                    let clear_hdr = args
                        .get("clear_hdr")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                        || args.get("hdr").is_some_and(|v| v.is_null())
                        || args.get("hdr_environment").is_some_and(|v| v.is_null());
                    if clear_hdr {
                        settings.hdr_environment = None;
                    } else {
                        let hdr_obj = args
                            .get("hdr")
                            .or_else(|| args.get("hdr_environment"))
                            .filter(|v| v.is_object());
                        let has_flat_hdr = args.get("hdr_path").is_some()
                            || args.get("zenith_color").is_some()
                            || args.get("horizon_color").is_some()
                            || args.get("ground_color").is_some()
                            || args.get("sun_direction").is_some()
                            || args.get("sun_color").is_some()
                            || args.get("intensity").is_some()
                            || args.get("exposure").is_some()
                            || args.get("rotation_deg").is_some();
                        if hdr_obj.is_some() || has_flat_hdr {
                            let src = hdr_obj.unwrap_or(&args);
                            let mut env = settings.hdr_environment.clone().unwrap_or_default();
                            if src.get("zenith_color").is_some() {
                                env.zenith_color = parse_field(src, "zenith_color")?;
                            }
                            if src.get("horizon_color").is_some() {
                                env.horizon_color = parse_field(src, "horizon_color")?;
                            }
                            if src.get("ground_color").is_some() {
                                env.ground_color = parse_field(src, "ground_color")?;
                            }
                            if src.get("sun_direction").is_some() {
                                env.sun_direction = parse_field(src, "sun_direction")?;
                            }
                            if src.get("sun_color").is_some() {
                                env.sun_color = parse_field(src, "sun_color")?;
                            }
                            if src.get("intensity").is_some() {
                                env.intensity = parse_field(src, "intensity")?;
                            }
                            if src.get("exposure").is_some() {
                                env.exposure = parse_field(src, "exposure")?;
                            }
                            if src.get("rotation_deg").is_some() {
                                env.rotation_deg = parse_field(src, "rotation_deg")?;
                            }
                            let path_opt = src
                                .get("hdr_path")
                                .or_else(|| args.get("hdr_path"))
                                .and_then(|v| v.as_str());
                            if let Some(p) = path_opt {
                                let bytes = std::fs::read(p)
                                    .map_err(|e| format!("Failed to read HDR '{}': {}", p, e))?;
                                env.equirectangular =
                                    Some(HdrEnvironment::load_equirectangular(&bytes)?);
                            }
                            settings.hdr_environment = Some(env);
                        }
                    }
                    let clear_fog = args
                        .get("clear_fog")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                        || args.get("fog").is_some_and(|v| v.is_null());
                    if clear_fog {
                        settings.fog = None;
                    } else if let Some(fog_val) = args.get("fog").filter(|v| v.is_object()) {
                        let mut fog = settings.fog.clone().unwrap_or_default();
                        if fog_val.get("enabled").is_some() {
                            fog.enabled = parse_field(fog_val, "enabled")?;
                        }
                        if fog_val.get("extinction").is_some() {
                            fog.extinction = parse_field(fog_val, "extinction")?;
                        }
                        if fog_val.get("albedo").is_some() {
                            fog.albedo = parse_field(fog_val, "albedo")?;
                        }
                        if fog_val.get("anisotropy").is_some() {
                            fog.anisotropy = parse_field(fog_val, "anisotropy")?;
                        }
                        if fog_val.get("max_distance").is_some() {
                            fog.max_distance = parse_field(fog_val, "max_distance")?;
                        }
                        if fog_val.get("heterogeneous").is_some() {
                            fog.heterogeneous = parse_field(fog_val, "heterogeneous")?;
                        }
                        if fog_val.get("noise_scale").is_some() {
                            fog.noise_scale = parse_field(fog_val, "noise_scale")?;
                        }
                        if fog_val.get("noise_octaves").is_some() {
                            fog.noise_octaves = parse_field(fog_val, "noise_octaves")?;
                        }
                        if fog_val.get("noise_contrast").is_some() {
                            fog.noise_contrast = parse_field(fog_val, "noise_contrast")?;
                        }
                        if fog_val.get("noise_seed").is_some() {
                            fog.noise_seed = parse_field(fog_val, "noise_seed")?;
                        }
                        if fog_val.get("max_steps").is_some() {
                            fog.max_steps = parse_field(fog_val, "max_steps")?;
                        }
                        if fog_val.get("step_size").is_some() {
                            fog.step_size = parse_field(fog_val, "step_size")?;
                        }
                        settings.fog = Some(fog);
                    }
                }
                _ => {
                    settings.lighting = parse_field_or(&args, "lighting", settings.lighting)?;
                    settings.shadows = parse_field_or(&args, "shadows", settings.shadows)?;
                    settings.ao = parse_field_or(&args, "ao", settings.ao)?;
                    settings.bloom = parse_field_or(&args, "bloom", settings.bloom)?;
                    settings.pixel_size = parse_field_or(&args, "pixel_size", settings.pixel_size)?;
                    settings.shutter_frames =
                        parse_field_or(&args, "shutter_frames", settings.shutter_frames)?;
                    settings.motion_samples =
                        parse_field_or(&args, "motion_samples", settings.motion_samples)?;
                    if let Some(exp) = args.get("exposure").and_then(|v| v.as_f64()) {
                        let env = settings
                            .hdr_environment
                            .get_or_insert_with(HdrEnvironment::default);
                        env.exposure = exp as f32;
                    }
                    if let Some(passes) = render_jobs::parse_passes_arg(&args)? {
                        settings.passes = passes;
                    }
                }
            }
            settings.validate()?;
            scene.push_undo(name);
            scene.data.render = settings.clone();
            if let Some(ref mut env) = settings.hdr_environment {
                env.equirectangular = None;
            }
            json!(settings)
        }
        "uv_project" => {
            let target = resolve_object_name(scene, &args)?;
            let mode = args["mode"].as_str().unwrap_or("box");
            let scale = parse_field_or(&args, "scale", 1.)?;
            let offset = parse_field_or(&args, "offset", [0., 0.])?;
            let Some(ObjectData::Mesh { mesh }) = scene.find_object(&target).map(|o| &o.data)
            else {
                return Err("UV projection needs a mesh".into());
            };
            let mut projected = mesh.clone();
            projected.rebuild_caches();
            edit::project_uvs(&mut projected, mode, scale, offset)?;
            scene.push_undo(name);
            scene.find_object_mut(&target).unwrap().data = ObjectData::Mesh { mesh: projected };
            json!({"object":target,"mode":mode})
        }
        "create_collection" => {
            let members: Vec<String> = parse_field_or(&args, "objects", Vec::new())?;
            if members
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != members.len()
            {
                return Err("Duplicate collection member".into());
            }
            if members.iter().any(|n| scene.find_object(n).is_none()) {
                return Err("Unknown collection member".into());
            }
            let visible: Option<bool> = parse_field_or(&args, "visible", None)?;
            let parent: Option<String> = parse_field_or(&args, "parent", None)?;
            let children: Vec<String> = parse_field_or(&args, "children", Vec::new())?;
            if let Some(ref p) = parent {
                if p == label {
                    return Err(format!("Collection '{}' cannot be its own parent", label));
                }
                if !scene.data.collections.contains_key(p) {
                    return Err(format!("Parent collection '{}' not found", p));
                }
            }
            for ch in &children {
                if ch == label {
                    return Err(format!("Collection '{}' cannot be its own child", label));
                }
                if !scene.data.collections.contains_key(ch) {
                    return Err(format!("Child collection '{}' not found", ch));
                }
            }
            let mut parents = scene.data.collection_parents.clone();
            if let Some(parent) = parent {
                parents.insert(label.into(), parent);
            }
            for child in children {
                parents.insert(child, label.into());
            }
            validate_collection_ancestry(&parents, label)?;

            scene.push_undo(name);
            if let Some(show) = visible {
                for member in &members {
                    scene.find_object_mut(member).unwrap().visible = show;
                }
            }
            scene.data.collections.insert(label.into(), members.clone());
            scene.data.collection_parents = parents;
            let descendants = scene.collection_descendants(label);
            json!({
                "name": label,
                "objects": members,
                "parent": scene.data.collection_parents.get(label),
                "descendants": descendants
            })
        }
        "collection_ops" => {
            if !scene.data.collections.contains_key(label) {
                return Err("Unknown collection".into());
            }
            let offset: [f32; 3] = parse_field_or(&args, "offset", [0.; 3])?;
            let visibility: Option<bool> = parse_field_or(&args, "visible", None)?;
            let recursive: bool = parse_field_or(&args, "recursive", true)?;
            let parent_opt: Option<String> = parse_field_or(&args, "parent", None)?;
            let clear_parent: bool = parse_field_or(&args, "clear_parent", false)?;
            let add_objects: Vec<String> = parse_field_or(&args, "add_objects", Vec::new())?;
            let remove_objects: Vec<String> = parse_field_or(&args, "remove_objects", Vec::new())?;

            if add_objects.iter().any(|n| scene.find_object(n).is_none()) {
                return Err("Unknown object in add_objects".into());
            }

            let mut parents = scene.data.collection_parents.clone();
            if clear_parent {
                parents.remove(label);
            } else if let Some(parent) = parent_opt {
                if !scene.data.collections.contains_key(&parent) {
                    return Err(format!("Parent collection '{}' not found", parent));
                }
                parents.insert(label.into(), parent);
                validate_collection_ancestry(&parents, label)?;
            }

            scene.push_undo(name);
            scene.data.collection_parents = parents;
            if let Some(list) = scene.data.collections.get_mut(label) {
                for obj_name in &add_objects {
                    if !list.contains(obj_name) {
                        list.push(obj_name.clone());
                    }
                }
                if !remove_objects.is_empty() {
                    list.retain(|m| !remove_objects.contains(m));
                }
            }

            let members = if recursive {
                scene.collection_members_recursive(label)
            } else {
                scene
                    .data
                    .collections
                    .get(label)
                    .cloned()
                    .unwrap_or_default()
            };
            for member in &members {
                if let Some(obj) = scene.find_object_mut(member) {
                    if let Some(show) = visibility {
                        obj.visible = show;
                    }
                    for (p, d) in obj.location.iter_mut().zip(offset) {
                        *p += d;
                    }
                }
            }
            let descendants = scene.collection_descendants(label);
            json!({
                "objects": members,
                "parent": scene.data.collection_parents.get(label),
                "descendants": descendants
            })
        }
        "add_instance" => {
            let source: String = parse_field(&args, "source")?;
            let mut copy = if let Some(target) = args.get("target").and_then(|v| v.as_str()) {
                if args.get("location").is_some() || args.get("rotation_deg").is_some() {
                    return Err(
                        "Do not pass explicit location/rotation_deg when sampling a target surface"
                            .into(),
                    );
                }
                let tri_idx: usize = parse_field_or(&args, "triangle_index", 0)?;
                let bary: [f32; 2] = parse_field_or(&args, "barycentric", [0.3333, 0.3333])?;
                let offset: f32 = parse_field_or(&args, "offset", 0.0)?;
                let scale = parse_vec3_opt(&args, "scale", [1.0, 1.0, 1.0])?;
                let align_normal: bool = parse_field_or(&args, "align_normal", true)?;
                placement::sample_surface_instance(
                    scene,
                    &source,
                    target,
                    tri_idx,
                    bary,
                    offset,
                    scale,
                    align_normal,
                )?
            } else {
                let mut c = placement::instance(scene, &source)?;
                c.location = parse_vec3_opt(&args, "location", c.location)?;
                c.rotation_deg = parse_vec3_opt(&args, "rotation_deg", c.rotation_deg)?;
                c.scale = parse_vec3_opt(&args, "scale", c.scale)?;
                c
            };
            copy.name = scene.unique_name(label);
            scene.push_undo(name);
            let response = json!({"name":copy.name,"source":source,"location":copy.location,"rotation_deg":copy.rotation_deg,"scale":copy.scale});
            scene.data.active_object = Some(copy.name.clone());
            scene.data.objects.push(copy);
            response
        }
        "scatter_objects" => {
            if args["distribution"]
                .as_str()
                .is_some_and(|v| v != "surface")
            {
                return Err("Only surface scattering is supported".into());
            }
            let mut copies = placement::scatter(
                scene,
                placement::Scatter::deserialize(&args).map_err(|e| e.to_string())?,
            )?;
            let mut members = Vec::with_capacity(copies.len());
            let group = label.to_string();
            if scene.data.collections.contains_key(&group) {
                return Err("Choose a new scatter collection name".into());
            }
            for (i, copy) in copies.iter_mut().enumerate() {
                copy.name = scene.unique_name(&format!("{group}.{:04}", i + 1));
                members.push(copy.name.clone());
            }
            scene.push_undo(name);
            scene.data.objects.extend(copies);
            let output = json!({"collection":group,"count":members.len()});
            scene.data.collections.insert(group, members);
            output
        }
        "add_text" => {
            let location = parse_vec3_opt(&args, "location", [0.; 3])?;
            let rotation = parse_vec3_opt(&args, "rotation_deg", [0.; 3])?;
            let scale = parse_vec3_opt(&args, "scale", [1., 1., 1.])?;
            let text_str = args["text"].as_str().ok_or("Missing text")?.to_string();
            let size: f32 = parse_field_or(&args, "size", 1.)?;
            let depth: f32 = parse_field_or(&args, "depth", 0.1)?;
            let font_mode: text::FontMode =
                parse_field_or(&args, "font_mode", text::FontMode::Bitmap)?;
            let kerning: bool = parse_field_or(&args, "kerning", true)?;
            let letter_spacing: f32 = parse_field_or(&args, "letter_spacing", 0.0)?;
            let stroke_width: f32 = parse_field_or(&args, "stroke_width", 0.12)?;
            let align: text::TextAlign = parse_field_or(&args, "align", text::TextAlign::Left)?;
            let editable: bool = parse_field_or(&args, "editable", false)?;

            let text_obj = text::TextObject {
                text: text_str,
                size,
                depth,
                font_mode,
                kerning,
                letter_spacing,
                stroke_width,
                align,
            };

            if editable {
                let object =
                    scene.add_text_object(Some(label), text_obj, location, rotation, scale)?;
                let stats = scene.evaluated_mesh(&object).map(|m| m.stats());
                json!({"name": object, "kind": "text", "editable": true, "stats": stats})
            } else {
                let mesh = text_obj.to_bmesh()?;
                let stats = mesh.stats();
                let object = scene.add_empty(Some(label), location);
                let obj = scene.find_object_mut(&object).unwrap();
                obj.data = ObjectData::Mesh { mesh };
                obj.rotation_deg = rotation;
                obj.scale = scale;
                obj.materials.push("DefaultMat".into());
                json!({"name": object, "kind": "mesh", "editable": false, "stats": stats})
            }
        }
        "edit_text" => {
            let target = resolve_object_name(scene, &args)?;
            let existing = match scene.find_object(&target) {
                None => return Err(format!("Object '{}' not found", target)),
                Some(o) => match &o.data {
                    ObjectData::Text { text } => text.clone(),
                    _ => {
                        return Err(format!(
                            "Object '{}' is not an editable text object",
                            target
                        ))
                    }
                },
            };
            let mut updated = existing;
            if let Some(t) = args.get("text").and_then(|v| v.as_str()) {
                updated.text = t.to_string();
            }
            if args.get("size").is_some() {
                updated.size = parse_field(&args, "size")?;
            }
            if args.get("depth").is_some() {
                updated.depth = parse_field(&args, "depth")?;
            }
            if args.get("font_mode").is_some() {
                updated.font_mode = parse_field(&args, "font_mode")?;
            }
            if args.get("kerning").is_some() {
                updated.kerning = parse_field(&args, "kerning")?;
            }
            if args.get("letter_spacing").is_some() {
                updated.letter_spacing = parse_field(&args, "letter_spacing")?;
            }
            if args.get("stroke_width").is_some() {
                updated.stroke_width = parse_field(&args, "stroke_width")?;
            }
            if args.get("align").is_some() {
                updated.align = parse_field(&args, "align")?;
            }
            let eval = updated.to_bmesh()?;
            let stats = eval.stats();
            scene.push_undo(format!("edit_text:{}", target));
            scene.find_object_mut(&target).unwrap().data = ObjectData::Text {
                text: updated.clone(),
            };
            json!({"name": target, "text": updated, "stats": stats})
        }
        "convert_text_to_mesh" => {
            let target = resolve_object_name(scene, &args)?;
            let stats = scene.convert_text_to_mesh(&target)?;
            json!({"name": target, "stats": stats})
        }
        "set_geometry_graph" => {
            let graph_name: String = parse_field(&args, "name")?;
            let graph: meteor::scene::GeometryGraph = parse_field(&args, "graph")?;
            let param_count = graph.parameters.len();
            let node_count = graph.nodes.len();
            let link_count = graph.links.len();
            let revision = scene.set_geometry_graph(&graph_name, graph)?;
            json!({
                "name": graph_name,
                "revision": revision,
                "parameter_count": param_count,
                "node_count": node_count,
                "link_count": link_count
            })
        }
        "duplicate_geometry_graph" => {
            let source: String = parse_field(&args, "source")?;
            let new_name: String = parse_field(&args, "name")?;
            let revision = scene.duplicate_geometry_graph(&source, &new_name)?;
            json!({ "source": source, "name": new_name, "revision": revision })
        }
        "bind_geometry_graph" => {
            let target = resolve_object_name(scene, &args)?;
            let graph_opt: Option<String> = match args.get("graph") {
                None | Some(Value::Null) => None,
                Some(_) => Some(parse_field(&args, "graph")?),
            };
            let params: Option<std::collections::BTreeMap<String, meteor::scene::ParamValue>> =
                parse_field_or(&args, "parameters", None)?;
            let enabled: Option<bool> = parse_field_or(&args, "enabled", None)?;
            let binding =
                scene.bind_geometry_graph(&target, graph_opt.as_deref(), params, enabled)?;
            json!({ "object": target, "binding": binding })
        }
        "set_geometry_parameters" => {
            let target = resolve_object_name(scene, &args)?;
            let params: std::collections::BTreeMap<String, meteor::scene::ParamValue> =
                parse_field(&args, "parameters")?;
            let binding = scene.set_geometry_parameters(&target, params)?;
            json!({ "object": target, "binding": binding })
        }
        "inspect_geometry_graph" => {
            let obj_opt = args.get("object").and_then(|v| v.as_str());
            let graph_opt = args.get("graph").and_then(|v| v.as_str());
            let info = scene.inspect_geometry_graph(obj_opt, graph_opt)?;
            return Ok(ToolOutput::ok(
                format!(
                    "Inspected geometry graph '{}' ({} verts, {} faces, {} instances)",
                    info.graph, info.vert_count, info.face_count, info.instance_count
                ),
                json!(info),
                false,
            ));
        }
        "bake_geometry_graph" => {
            let target = resolve_object_name(scene, &args)?;
            let mode = args.get("mode").and_then(|v| v.as_str()).unwrap_or("mesh");
            let new_name = args.get("new_name").and_then(|v| v.as_str());
            let created = scene.bake_geometry_graph(&target, mode, new_name)?;
            json!({ "object": target, "mode": mode, "created": created })
        }
        "set_mesh_attribute" => {
            let target = resolve_object_name(scene, &args)?;
            let attr_name: String = parse_field(&args, "name")?;
            let domain: meteor::bmesh::AttributeDomain = parse_field(&args, "domain")?;
            let Some(ObjectData::Mesh { mesh }) = scene.find_object(&target).map(|o| &o.data)
            else {
                return Err(format!(
                    "Object '{target}' must be a Mesh to store attributes"
                ));
            };
            let mut updated = mesh.clone();
            if let Some(val_obj) = args.get("value") {
                let val: meteor::bmesh::AttributeValue =
                    serde_json::from_value(val_obj.clone()).map_err(|e| e.to_string())?;
                let only_selected: bool = parse_field_or(&args, "only_selected", false)?;
                match domain {
                    meteor::bmesh::AttributeDomain::Vertex => {
                        for vid in updated.vert_ids() {
                            if !only_selected || updated.vert(vid).is_some_and(|v| v.select) {
                                updated.set_vertex_attribute(&attr_name, vid, val)?;
                            }
                        }
                    }
                    meteor::bmesh::AttributeDomain::Face => {
                        for fid in updated.face_ids() {
                            if !only_selected || updated.face(fid).is_some_and(|f| f.select) {
                                updated.set_face_attribute(&attr_name, fid, val)?;
                            }
                        }
                    }
                }
            } else if let Some(entries) = args.get("entries").and_then(|v| v.as_array()) {
                for entry in entries {
                    let idx = entry["index"]
                        .as_u64()
                        .ok_or("Each entry needs integer 'index'")?
                        as u32;
                    let val: meteor::bmesh::AttributeValue =
                        serde_json::from_value(entry["value"].clone())
                            .map_err(|e| e.to_string())?;
                    match domain {
                        meteor::bmesh::AttributeDomain::Vertex => {
                            updated.set_vertex_attribute(
                                &attr_name,
                                meteor::bmesh::VertId(idx),
                                val,
                            )?;
                        }
                        meteor::bmesh::AttributeDomain::Face => {
                            updated.set_face_attribute(
                                &attr_name,
                                meteor::bmesh::FaceId(idx),
                                val,
                            )?;
                        }
                    }
                }
            } else {
                return Err("Provide either 'value' or 'entries' for set_mesh_attribute".into());
            }
            scene.push_undo(format!("set_mesh_attribute:{target}:{attr_name}"));
            scene.find_object_mut(&target).unwrap().data = ObjectData::Mesh { mesh: updated };
            json!({ "object": target, "name": attr_name, "domain": domain })
        }
        _ => return Err(format!("Unknown tool '{name}'")),
    };
    Ok(ToolOutput::ok(format!("{name} completed"), result, true))
}

pub(super) fn register(definitions: &mut Vec<Value>) {
    let point = json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3});
    let controls = json!({"co":point,"handle_left":point,"handle_right":point,"radius":{"type":"number"},"tilt_deg":{"type":"number"}});
    for def in definitions
        .iter_mut()
        .filter(|def| matches!(def["name"].as_str(), Some("add_curve" | "edit_curve")))
    {
        let props = &mut def["inputSchema"]["properties"];
        props["profile"] = json!({"type":"object","required":["kind"],"properties":{"kind":{"enum":["circle","ribbon","square","custom"]},"segments":{"type":"integer"},"points":{"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2},"minItems":3}}});
        props["bezier_points"] = json!({"type":"array","minItems":2,"items":{"type":"object","properties":controls,"required":["co","handle_left","handle_right"]}});
        if props.get("update_point").is_some() {
            props["update_point"] =
                json!({"type":"object","properties":controls,"required":["index"]});
            props["update_point"]["properties"]["index"] = json!({"type":"integer","minimum":0});
        }
    }
    let mut shader = definitions
        .iter()
        .find(|d| d["name"] == "set_material")
        .unwrap()
        .clone();
    shader["name"] = json!("set_shader");
    definitions.push(shader);
    let string = json!({"type":"string"});
    let number = json!({"type":"number"});
    let boolean = json!({"type":"boolean"});
    let integer = json!({"type":"integer","minimum":0});
    let triple = json!({"type":"array","items":number,"minItems":3,"maxItems":3});
    let pair = json!({"type":"array","items":number,"minItems":2,"maxItems":2});
    let mut render_camera = definitions
        .iter()
        .find(|d| d["name"] == "render_viewport")
        .unwrap()["inputSchema"]
        .clone();
    render_camera["properties"]
        .as_object_mut()
        .unwrap()
        .remove("save_path");
    if let Some(compare) = definitions
        .iter_mut()
        .find(|d| d["name"] == "compare_reference")
    {
        compare["description"] = json!("Compare a reconstruction diagnostic view, or provide camera and path to compare a scene render against an image.");
        compare["inputSchema"]["properties"]["camera"] = render_camera;
        compare["inputSchema"]["properties"]["path"] = string.clone();
        compare["inputSchema"]["dependentRequired"] = json!({"path":["camera"],"camera":["path"]});
    }
    let mut tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        definitions.push(json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required}}));
    };
    tool("execute_batch","Commit a list of scene edits as one undoable operation. Run history, renders and file outputs separately.",json!({"steps":{"type":"array","items":{"type":"object","required":["name"],"properties":{"name":string,"arguments":{"type":"object"}}}}}), &["steps"]);
    tool(
        "add_instance",
        "Link geometry to a source mesh or curve, with independent transform.",
        json!({"name":string,"source":string,"location":triple,"rotation_deg":triple,"scale":triple}),
        &["source"],
    );
    tool(
        "scatter_objects",
        "Scatter copies of a source mesh or curve across a target surface using seeded, area-weighted sampling. Use a unique collection name for each run.",
        json!({"name":string,"source":string,"target":string,"count":{"type":"integer","minimum":1,"maximum":10000},"seed":integer,"distribution":{"enum":["surface"]},"random_rotation":boolean,"scale_range":pair,"min_normal_z":number,"use_instances":boolean,"offset":number}),
        &["name", "target", "source", "count"],
    );
    tool(
        "add_text",
        "Create 3D lettering facing -Y using bitmap or proportional outline font with kerning and alignment. Set editable=true for a live editable Text object.",
        json!({"name":string,"text":string,"size":number,"depth":number,"font_mode":{"enum":["bitmap","outline"]},"kerning":boolean,"letter_spacing":number,"stroke_width":number,"align":{"enum":["left","center","right"]},"editable":boolean,"location":triple,"rotation_deg":triple,"scale":triple}),
        &["text"],
    );
    tool(
        "edit_text",
        "Update text string, font mode (bitmap/outline), size, depth, kerning, letter spacing, stroke width, or alignment on a live editable Text object.",
        json!({"object":string,"text":string,"size":number,"depth":number,"font_mode":{"enum":["bitmap","outline"]},"kerning":boolean,"letter_spacing":number,"stroke_width":number,"align":{"enum":["left","center","right"]}}),
        &[],
    );
    tool(
        "convert_text_to_mesh",
        "Bake a live editable Text object into a permanent editable BMesh.",
        json!({"object":string}),
        &[],
    );
    tool(
        "create_collection",
        "Create or replace a named collection with optional object membership, parent collection, child collections, and visibility.",
        json!({"name":string,"objects":{"type":"array","items":string,"uniqueItems":true},"visible":boolean,"parent":string,"children":{"type":"array","items":string,"uniqueItems":true}}),
        &["name"],
    );
    tool(
        "collection_ops",
        "Move, hide/show, reparent, or edit membership of a collection (recursively across nested child collections by default).",
        json!({"name":string,"offset":triple,"visible":boolean,"recursive":boolean,"parent":string,"clear_parent":boolean,"add_objects":{"type":"array","items":string},"remove_objects":{"type":"array","items":string}}),
        &["name"],
    );
    tool(
        "load_texture",
        "Embed a PNG/JPEG in a material slot (color/base_color, normal, bump, roughness, metallic, emissive, ao), update its UV transform/channel/multiplier without reloading, or clear the slot.",
        json!({
            "path":string,
            "material_name":string,
            "slot":{"enum":["color","base_color","normal","bump","roughness","metallic","emissive","ao","occlusion"]},
            "uv_scale":pair,
            "uv_offset":pair,
            "channel":{"enum":["r","g","b","a","luma"]},
            "multiplier":{"type":["number","null"]},
            "color_multiplier":{"type":["array","null"],"items":number,"minItems":3,"maxItems":3},
            "clear":boolean
        }),
        &["material_name"],
    );
    tool(
        "set_material_graph",
        "Atomically validate and replace a material's shader node graph (nodes, links, ColorRamp, Noise, Voronoi, Math, VectorMath, Fresnel, Mix, Mapping, SlotInput, Geometry, SurfaceOutput).",
        json!({
            "material_name": string,
            "graph": {
                "type": "object",
                "properties": {
                    "nodes": {"type": "array", "items": {"type": "object"}},
                    "links": {"type": "array", "items": {"type": "object"}}
                },
                "required": ["nodes"]
            }
        }),
        &["material_name", "graph"],
    );
    tool(
        "clear_material_graph",
        "Remove the shader node graph from a material, reverting to its base PBR properties and texture slots.",
        json!({"material_name": string}),
        &["material_name"],
    );
    tool(
        "uv_project",
        "Project normalized coordinates on all faces in object space.",
        json!({"object":string,"mode":{"enum":["box","xy","xz","yz","cylindrical"]},"scale":number,"offset":pair}),
        &["object"],
    );
    tool(
        "set_camera",
        "Set scene camera for view=camera. Specify ortho_height for orthographic projection, omit for perspective. Optionally configure thin-lens depth of field (focus_distance, f_stop, sensor_height_mm).",
        json!({
            "eye":triple,
            "target":triple,
            "ortho_height":number,
            "fov_deg":number,
            "focus_distance":number,
            "f_stop":{"type":["number","null"]},
            "sensor_height_mm":number,
            "optics":{"type":["object","null"]}
        }),
        &["eye","target"],
    );
    tool(
        "set_camera_optics",
        "Set or clear thin-lens depth of field optics (focus_distance, f_stop, sensor_height_mm) on a camera object or the studio camera.",
        json!({
            "camera":string,
            "focus_distance":number,
            "f_stop":{"type":["number","null"]},
            "sensor_height_mm":number,
            "optics":{"type":["object","null"]},
            "clear":boolean
        }),
        &[],
    );
    tool(
        "set_environment",
        "Set radial background colors and/or an HDR environment (procedural physical sky dome or Radiance .hdr/PNG/JPEG equirectangular map) with IBL and ACES Filmic exposure.",
        json!({
            "background":{"type":"array","items":triple,"minItems":2,"maxItems":2},
            "hdr":{"type":["object","null"]},
            "hdr_path":string,
            "zenith_color":triple,
            "horizon_color":triple,
            "ground_color":triple,
            "sun_direction":triple,
            "sun_color":triple,
            "intensity":number,
            "exposure":number,
            "rotation_deg":number,
            "clear_hdr":boolean,
            "fog":{"type":["object","null"]},
            "clear_fog":boolean
        }),
        &[],
    );
    tool("set_render_settings","Enable scene lights, shadow maps, screen-space ambient occlusion (0..1), bloom (0..4), pixel blocks (0..64), HDR exposure, motion blur (shutter_frames, motion_samples), and default diagnostic render passes.",json!({"lighting":boolean,"shadows":boolean,"ao":number,"bloom":number,"pixel_size":integer,"exposure":number,"shutter_frames":number,"motion_samples":integer,"passes":{"type":"array","items":{"type":"string","enum":["beauty","object_id","depth","normal","albedo","roughness","uv"]}}}),&[]);
    tool(
        "set_geometry_graph",
        "Validate and atomically create or replace a reusable procedural GeometryGraph definition (parameters, nodes, links).",
        json!({
            "name": string,
            "graph": {
                "type": "object",
                "properties": {
                    "version": integer,
                    "parameters": {"type": "array", "items": {"type": "object"}},
                    "nodes": {"type": "array", "items": {"type": "object"}},
                    "links": {"type": "array", "items": {"type": "object"}}
                },
                "required": ["nodes"]
            }
        }),
        &["name", "graph"],
    );
    tool(
        "duplicate_geometry_graph",
        "Duplicate an existing GeometryGraph under a new independent name.",
        json!({"source": string, "name": string}),
        &["source", "name"],
    );
    tool(
        "bind_geometry_graph",
        "Attach, replace, or detach (graph: null) a GeometryGraph binding on a mesh host with typed parameter overrides.",
        json!({
            "object": string,
            "graph": {"type": ["string", "null"]},
            "parameters": {"type": "object"},
            "enabled": boolean
        }),
        &[],
    );
    tool(
        "set_geometry_parameters",
        "Update one or more exposed procedural geometry parameters on a bound host in one undo step.",
        json!({"object": string, "parameters": {"type": "object"}}),
        &["parameters"],
    );
    tool(
        "inspect_geometry_graph",
        "Inspect a geometry graph or bound host (parameters, dependencies, warnings, bounds, attribute layers, and estimated realized counts) without mutation.",
        json!({"object": string, "graph": string}),
        &[],
    );
    tool(
        "bake_geometry_graph",
        "Bake a procedural host into a new editable Mesh ('mesh') or a collection of linked objects ('instances') in one undo step, preserving the original host.",
        json!({
            "object": string,
            "mode": {"enum": ["mesh", "instances"]},
            "new_name": string
        }),
        &[],
    );
    tool(
        "set_mesh_attribute",
        "Store named vertex or face attributes (float, vector, int, bool) on a native mesh.",
        json!({
            "object": string,
            "name": string,
            "domain": {"enum": ["vertex", "face"]},
            "value": {"type": "object"},
            "only_selected": boolean,
            "entries": {"type": "array", "items": {"type": "object"}}
        }),
        &["name", "domain"],
    );
}
