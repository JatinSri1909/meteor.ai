use super::*;
use blend_core::studio::Camera;
use blend_core::{placement, text};

pub(super) fn batch(scene: &mut Scene, args: &Value) -> Result<ToolOutput, String> {
    let steps = args["steps"].as_array().ok_or("Expected steps array")?;
    let mut pending = Scene::new();
    pending.data = scene.data.clone();
    pending.rebuild_all_caches();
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
    let opts: RenderOptions = parse_field(args, "camera")?;
    let render = image::load_from_memory(&render_scene_png(scene, &opts))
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
        json!({"mae":mae}),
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
            let image = load_image(&path)?.into_rgba8();
            let (width, height) = image.dimensions();
            let tex = ProceduralTexture::Image {
                width,
                height,
                rgba: image.into_raw().into(),
            };
            scene.set_material_with_texture(&material, None, None, None, None, Some(Some(tex)));
            json!({"material":material,"width":width,"height":height})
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
                "set_environment" => settings.background = parse_field(&args, "background")?,
                _ => {
                    settings.lighting = parse_field_or(&args, "lighting", settings.lighting)?;
                    settings.shadows = parse_field_or(&args, "shadows", settings.shadows)?;
                    settings.ao = parse_field_or(&args, "ao", settings.ao)?;
                    settings.bloom = parse_field_or(&args, "bloom", settings.bloom)?;
                    settings.pixel_size = parse_field_or(&args, "pixel_size", settings.pixel_size)?;
                }
            }
            settings.validate()?;
            scene.push_undo(name);
            scene.data.render = settings;
            json!(scene.data.render)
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
            edit_ops::project_uvs(&mut projected, mode, scale, offset)?;
            scene.push_undo(name);
            scene.find_object_mut(&target).unwrap().data = ObjectData::Mesh { mesh: projected };
            json!({"object":target,"mode":mode})
        }
        "create_collection" => {
            let members: Vec<String> = parse_field(&args, "objects")?;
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
            scene.push_undo(name);
            if let Some(show) = visible {
                for member in &members {
                    scene.find_object_mut(member).unwrap().visible = show;
                }
            }
            scene.data.collections.insert(label.into(), members.clone());
            json!({"name":label,"objects":members})
        }
        "collection_ops" => {
            let members = scene
                .data
                .collections
                .get(label)
                .ok_or("Unknown collection")?
                .clone();
            let offset: [f32; 3] = parse_field_or(&args, "offset", [0.; 3])?;
            let visibility: Option<bool> = parse_field_or(&args, "visible", None)?;
            scene.push_undo(name);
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
            json!({"objects":members})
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
            let mesh = text::text_mesh(
                args["text"].as_str().ok_or("Missing text")?,
                parse_field_or(&args, "size", 1.)?,
                parse_field_or(&args, "depth", 0.1)?,
            )?;
            let object = scene.add_empty(Some(label), location);
            let obj = scene.find_object_mut(&object).unwrap();
            obj.data = ObjectData::Mesh { mesh };
            obj.rotation_deg = rotation;
            obj.materials.push("DefaultMat".into());
            json!({"name":object})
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
        "Extrude bitmap lettering facing -Y. Size is glyph height.",
        json!({"name":string,"text":string,"size":number,"depth":number,"location":triple,"rotation_deg":triple}),
        &["text"],
    );
    tool(
        "create_collection",
        "Create or replace named membership and optionally set visibility.",
        json!({"name":string,"objects":{"type":"array","items":string,"uniqueItems":true},"visible":boolean}),
        &["name", "objects"],
    );
    tool(
        "collection_ops",
        "Move or hide/show collection members.",
        json!({"name":string,"offset":triple,"visible":boolean}),
        &["name"],
    );
    tool(
        "load_texture",
        "Embed a PNG/JPEG in a material, then assign with set_material.",
        json!({"path":string,"material_name":string}),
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
        "Set radial background center and edge RGB triples.",
        json!({"background":{"type":"array","items":triple,"minItems":2,"maxItems":2}}),
        &["background"],
    );
    tool("set_render_settings","Enable scene lights, shadow maps, screen-space ambient occlusion (0..1), bloom (0..4) and pixel blocks (0..64).",json!({"lighting":boolean,"shadows":boolean,"ao":number,"bloom":number,"pixel_size":integer}),&[]);
    tool("compare_reference","Compare render to a resized reference, returning normalized RGB mean absolute error and optional difference image.",json!({"camera":{"type":"object"},"path":string,"save_path":string}),&["camera","path"]);
}
