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
        (meteor::renderer::render_scene_png(scene, &opts), None, None)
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
            let path: String = parse_field(&args, "path")?;
            let material: String = parse_field(&args, "material_name")?;
            let slot = args.get("slot").and_then(|v| v.as_str()).unwrap_or("color");
            let image = load_image(&path)?.into_rgba8();
            let (width, height) = image.dimensions();
            let tex = ProceduralTexture::Image {
                width,
                height,
                rgba: image.into_raw().into(),
            };
            match slot {
                "color" | "base_color" => {
                    scene.set_material_with_texture(
                        &material,
                        None,
                        None,
                        None,
                        None,
                        Some(Some(tex)),
                    );
                }
                "normal" => {
                    scene.set_material_with_texture(&material, None, None, None, None, None);
                    if let Some(m) = scene.data.materials.get_mut(&material) {
                        m.normal_map = Some(tex);
                    }
                }
                "bump" => {
                    scene.set_material_with_texture(&material, None, None, None, None, None);
                    if let Some(m) = scene.data.materials.get_mut(&material) {
                        m.bump_map = Some(tex);
                    }
                }
                other => return Err(format!("Unknown texture slot '{}'", other)),
            }
            json!({"material":material,"slot":slot,"width":width,"height":height})
        }
        "set_camera" | "set_environment" | "set_render_settings" => {
            let mut settings = scene.data.render.clone();
            match name {
                "set_camera" => {
                    settings.camera = Some(
                        serde_json::from_value::<Camera>(args.clone())
                            .map_err(|e| e.to_string())?,
                    )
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
                }
                _ => {
                    settings.lighting = parse_field_or(&args, "lighting", settings.lighting)?;
                    settings.shadows = parse_field_or(&args, "shadows", settings.shadows)?;
                    settings.ao = parse_field_or(&args, "ao", settings.ao)?;
                    settings.bloom = parse_field_or(&args, "bloom", settings.bloom)?;
                    settings.pixel_size = parse_field_or(&args, "pixel_size", settings.pixel_size)?;
                    if let Some(exp) = args.get("exposure").and_then(|v| v.as_f64()) {
                        let env = settings
                            .hdr_environment
                            .get_or_insert_with(HdrEnvironment::default);
                        env.exposure = exp as f32;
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
            let mut copy = placement::instance(scene, &source)?;
            copy.location = parse_vec3_opt(&args, "location", copy.location)?;
            copy.rotation_deg = parse_vec3_opt(&args, "rotation_deg", copy.rotation_deg)?;
            copy.scale = parse_vec3_opt(&args, "scale", copy.scale)?;
            copy.name = scene.unique_name(label);
            scene.push_undo(name);
            let response = json!({"name":copy.name,"source":source});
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
        "Embed a PNG/JPEG in a material slot (color, normal, or bump), then assign with set_material.",
        json!({"path":string,"material_name":string,"slot":{"enum":["color","normal","bump"]}}),
        &["path", "material_name"],
    );
    tool(
        "uv_project",
        "Project normalized coordinates on all faces in object space.",
        json!({"object":string,"mode":{"enum":["box","xy","xz","yz","cylindrical"]},"scale":number,"offset":pair}),
        &["object"],
    );
    tool("set_camera","Set scene camera for view=camera. Specify ortho_height for orthographic projection, omit for perspective.",json!({"eye":triple,"target":triple,"ortho_height":number,"fov_deg":number}),&["eye","target"]);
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
            "clear_hdr":boolean
        }),
        &[],
    );
    tool("set_render_settings","Enable scene lights, shadow maps, screen-space ambient occlusion (0..1), bloom (0..4), pixel blocks (0..64), and HDR exposure.",json!({"lighting":boolean,"shadows":boolean,"ao":number,"bloom":number,"pixel_size":integer,"exposure":number}),&[]);
}
