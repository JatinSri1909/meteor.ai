use super::*;
#[test]
fn failed_curve_operations_preserve_objects_and_history() {
    let mut scene = Scene::new();
    dispatch_tool(
        &mut scene,
        "add_curve",
        json!({"name":"Stem","points":[[0,0,0],[0,0,1]],"location":[3,1,2]}),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({"name":"Petal","type":"cube"}),
    )
    .unwrap();
    let original = serde_json::to_value(&scene.data).unwrap();
    let depth = scene.summary().undo_depth;
    for (name, args) in [
        ("edit_curve", json!({"object":"Stem","bezier_points":[]})),
        (
            "edit_curve",
            json!({"object":"Stem","update_point":{"index":0,"co":[1,2,3],"handle_left":"bad"}}),
        ),
        (
            "object_transform",
            json!({"object":"Stem","apply_transforms":true}),
        ),
        (
            "object_ops",
            json!({"object":"Stem","operation":"join","sources":["Petal"]}),
        ),
        (
            "execute_batch",
            json!({"steps":[{"name":"add_primitive","arguments":{"type":"cube"}},{"name":"missing"}]}),
        ),
    ] {
        assert!(dispatch_tool(&mut scene, name, args).is_err());
        assert_eq!(original, serde_json::to_value(&scene.data).unwrap());
        assert_eq!(scene.summary().undo_depth, depth);
    }
}
#[test]
fn scatter_export_and_atomic_undo() {
    let mut scene = Scene::new();
    let steps = json!({"steps":[
    {"name":"add_primitive","arguments":{"name":"Ground","type":"plane"}},
    {"name":"add_primitive","arguments":{"name":"Seed","type":"cube","size":0.1}},
    {"name":"scatter_objects","arguments":{"name":"Plants","target":"Ground","source":"Seed","seed":14,"count":12}},
    {"name":"collection_ops","arguments":{"name":"Plants","offset":[0,0,1]}}
    ]});
    dispatch_tool(&mut scene, "execute_batch", steps.clone()).unwrap();
    let location = scene.data.objects[2].location;
    assert_eq!(location[2], 1.);
    assert_eq!(scene.data.collections["Plants"].len(), 12);
    assert!(scene.delete_object("Seed").is_err());
    let glb = export_glb_bytes(&scene).unwrap();
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc: Value = serde_json::from_slice(&glb[20..20 + len]).unwrap();
    assert_eq!(doc["nodes"].as_array().unwrap().len(), 14);
    assert_eq!(doc["meshes"].as_array().unwrap().len(), 2);
    scene.undo().unwrap();
    assert!(scene.data.objects.is_empty());
    dispatch_tool(&mut scene, "execute_batch", steps).unwrap();
    assert_eq!(scene.data.objects[2].location, location);
}
#[test]
fn studio_render_and_texture_round_trip() {
    let mut scene = Scene::new();
    for (name, args) in [
        (
            "add_primitive",
            json!({"name":"Backdrop","type":"cube","location":[0,1,1]}),
        ),
        ("add_text", json!({"name":"Label","text":"5K"})),
        (
            "set_camera",
            json!({"eye":[4,-4,3],"target":[0,0,1],"ortho_height":5}),
        ),
        ("add_light", json!({"light_kind":"sun"})),
        ("set_environment", json!({"background":[[1,0,1],[0,0,1]]})),
        (
            "set_render_settings",
            json!({"lighting":true,"shadows":true,"ao":0.4,"bloom":0.25,"pixel_size":2}),
        ),
        ("uv_project", json!({"object":"Label","mode":"xz"})),
    ] {
        dispatch_tool(&mut scene, name, args).unwrap();
    }
    let camera = json!({"view":"camera","width":144,"height":144,"shading":"solid","show_grid":false,"show_axes":false});
    let path = std::env::temp_dir().join(format!("blend-render-{}.png", std::process::id()));
    let png = dispatch_tool(&mut scene, "render_viewport", camera.clone())
        .unwrap()
        .image_png
        .unwrap();
    std::fs::write(&path, png).unwrap();
    let output = dispatch_tool(
        &mut scene,
        "compare_reference",
        json!({"path":path,"camera":camera}),
    )
    .unwrap();
    assert_eq!(output.data["mae"], 0.);
    dispatch_tool(
        &mut scene,
        "load_texture",
        json!({"path":path,"material_name":"Photo"}),
    )
    .unwrap();
    std::fs::remove_file(path).unwrap();
    dispatch_tool(
        &mut scene,
        "set_shader",
        json!({"assign_to_object":"Label","material_name":"Photo"}),
    )
    .unwrap();
    let encoded = serde_json::to_vec(&scene.data).unwrap();
    let loaded: SceneData = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(loaded.render.camera.unwrap().ortho_height, Some(5.));
    assert!(loaded.materials["Photo"].texture.is_some());
}
