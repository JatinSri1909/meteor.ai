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

#[test]
fn editing_and_geometry_mcp_tools_round_trip() {
    let mut scene = Scene::new();

    // 1. Live editable outline text -> edit_text -> convert_text_to_mesh
    let add_out = dispatch_tool(
        &mut scene,
        "add_text",
        json!({
            "name": "HeroSign",
            "text": "AV",
            "font_mode": "outline",
            "kerning": true,
            "align": "center",
            "editable": true
        }),
    )
    .unwrap();
    assert_eq!(add_out.data["kind"], "text");

    let edit_out = dispatch_tool(
        &mut scene,
        "edit_text",
        json!({ "object": "HeroSign", "text": "METEOR", "size": 1.5 }),
    )
    .unwrap();
    assert_eq!(edit_out.data["text"]["text"], "METEOR");

    let bake_out = dispatch_tool(
        &mut scene,
        "convert_text_to_mesh",
        json!({ "object": "HeroSign" }),
    )
    .unwrap();
    assert!(bake_out.data["stats"]["faces"].as_u64().unwrap() > 0);

    // 2. Hierarchical collections + recursive collection_ops + get_scene_info
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({"type": "cube", "name": "PropA"}),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({"type": "cube", "name": "PropB", "location": [2.0, 0.0, 0.0]}),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "create_collection",
        json!({"name": "Env", "objects": ["PropA"]}),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "create_collection",
        json!({"name": "Props", "objects": ["PropB"], "parent": "Env"}),
    )
    .unwrap();

    // Cycle should be rejected
    assert!(
        dispatch_tool(
            &mut scene,
            "collection_ops",
            json!({"name": "Env", "parent": "Props"})
        )
        .is_err(),
        "Cyclic collection reparenting must fail"
    );

    // Recursive offset moves both PropA and PropB
    dispatch_tool(
        &mut scene,
        "collection_ops",
        json!({"name": "Env", "offset": [0.0, 0.0, 3.0], "recursive": true}),
    )
    .unwrap();
    assert!((scene.find_object("PropA").unwrap().location[2] - 3.0).abs() < 1e-4);
    assert!((scene.find_object("PropB").unwrap().location[2] - 3.0).abs() < 1e-4);

    let info = dispatch_tool(&mut scene, "get_scene_info", json!({})).unwrap();
    assert_eq!(info.data["collection_parents"]["Props"], "Env");

    // 3. View-projected knife_cut + ABF unwrap_uvs + uv_overlap_check
    let kc = dispatch_tool(
        &mut scene,
        "knife_cut",
        json!({
            "object": "PropA",
            "points": [[-1.2, -2.0, 3.0], [1.2, -2.0, 3.0]],
            "view_dir": [0.0, 1.0, 0.0],
            "occlude_geometry": true
        }),
    )
    .unwrap();
    assert!(kc.data["selection"]["selected_edges"].as_u64().unwrap() >= 1);

    let abf = dispatch_tool(
        &mut scene,
        "mesh_ops",
        json!({ "object": "PropA", "operation": "unwrap_uvs", "method": "abf", "margin": 0.02 }),
    )
    .unwrap();
    assert_eq!(abf.data["method"], "abf");
    assert!(abf.data["uv_diagnostics"]["total_tris"].as_u64().unwrap() > 0);

    let diag = dispatch_tool(
        &mut scene,
        "mesh_ops",
        json!({ "object": "PropA", "operation": "uv_overlap_check" }),
    )
    .unwrap();
    assert!(diag.data["uv_diagnostics"]["total_tris"].as_u64().unwrap() > 0);
}

#[test]
fn uv_overlap_check_reports_folded_face_without_changing_scene_or_history() {
    let mut scene = Scene::new();
    import_obj_into_scene(&mut scene, "o Folded\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nvt 1 1\nf 1/1 2/2 3/3 4/4", "Folded").unwrap();
    let before = serde_json::to_value(&scene.data).unwrap();
    let result = dispatch_tool(
        &mut scene,
        "mesh_ops",
        json!({"object": "Folded", "operation": "uv_overlap_check"}),
    )
    .unwrap();
    assert_eq!(result.data["uv_diagnostics"]["overlapping_pairs"], 1);
    assert!(!result.mutated);
    assert_eq!(serde_json::to_value(&scene.data).unwrap(), before);
    assert_eq!(scene.undo().unwrap(), "import_obj");
}

#[test]
fn collection_changes_preserve_atomic_undo_and_redo() {
    let mut scene = Scene::new();
    for (tool, args) in [
        ("add_primitive", json!({"type": "cube", "name": "Prop"})),
        ("create_collection", json!({"name": "Parent"})),
        (
            "create_collection",
            json!({"name": "Child", "objects": ["Prop"]}),
        ),
    ] {
        dispatch_tool(&mut scene, tool, args).unwrap();
    }
    let before = serde_json::to_value(&scene.data).unwrap();
    dispatch_tool(
        &mut scene,
        "collection_ops",
        json!({"name": "Child", "parent": "Parent", "offset": [0, 0, 3]}),
    )
    .unwrap();
    let after = serde_json::to_value(&scene.data).unwrap();
    assert_eq!(scene.undo().unwrap(), "collection_ops");
    assert_eq!(serde_json::to_value(&scene.data).unwrap(), before);

    // The two requested links form a cycle even though the collections are
    // unparented in the current scene.
    let invalid = json!({"name": "Parent", "parent": "Child", "children": ["Child"],
        "objects": ["Prop"], "visible": false});
    assert!(dispatch_tool(&mut scene, "create_collection", invalid.clone()).is_err());
    assert_eq!(serde_json::to_value(&scene.data).unwrap(), before);
    assert_eq!(scene.redo().unwrap(), "collection_ops");
    assert_eq!(serde_json::to_value(&scene.data).unwrap(), after);

    scene.disable_history();
    assert!(dispatch_tool(&mut scene, "create_collection", invalid).is_err());
    assert_eq!(serde_json::to_value(&scene.data).unwrap(), after);
}

#[test]
fn multires_and_high_res_voxel_remesh_mcp_round_trip() {
    let mut scene = Scene::new();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({ "type": "cube", "name": "Head", "size": 2.0 }),
    )
    .unwrap();

    // Add Multires level 1 and subdivide to level 2
    let add_mr = dispatch_tool(
        &mut scene,
        "add_modifier",
        json!({ "object": "Head", "type": "multires", "levels": 1 }),
    )
    .unwrap();
    assert_eq!(add_mr.data["modifier_index"], 0);

    let sub = dispatch_tool(
        &mut scene,
        "modifier_ops",
        json!({ "object": "Head", "operation": "subdivide", "index": 0 }),
    )
    .unwrap();
    assert_eq!(sub.data["levels"], 2);
    assert_eq!(sub.data["sculpt_level"], 2);

    // Dyntopo on active Multires level > 0 must error without mutating undo history
    let depth_before = scene.summary().undo_depth;
    assert!(dispatch_tool(
        &mut scene,
        "sculpt_stroke",
        json!({
            "object": "Head",
            "brush": "draw",
            "points": [[0.0, 0.0, 1.0]],
            "radius": 0.4,
            "dyntopo": true
        })
    )
    .is_err());
    assert_eq!(scene.summary().undo_depth, depth_before);

    // Sculpt high-frequency detail on level 2
    let sc2 = dispatch_tool(
        &mut scene,
        "sculpt_stroke",
        json!({
            "object": "Head",
            "brush": "draw",
            "points": [[0.0, 0.0, 0.9]],
            "radius": 0.5,
            "strength": 0.8,
            "symmetry_x": false
        }),
    )
    .unwrap();
    assert_eq!(sc2.data["multires_level"], 2);
    assert!(sc2.data["affected"].as_u64().unwrap() > 0);

    // Drop to level 0, verify base cage still has 6 faces, then return to level 2
    dispatch_tool(
        &mut scene,
        "modifier_ops",
        json!({ "object": "Head", "operation": "set_level", "index": 0, "level": 0 }),
    )
    .unwrap();
    assert_eq!(scene.evaluated_mesh("Head").unwrap().face_ids().len(), 6);

    dispatch_tool(
        &mut scene,
        "modifier_ops",
        json!({ "object": "Head", "operation": "set_level", "index": 0, "level": 2 }),
    )
    .unwrap();
    assert_eq!(scene.evaluated_mesh("Head").unwrap().face_ids().len(), 96);

    // apply_base + delete_higher + apply
    dispatch_tool(
        &mut scene,
        "modifier_ops",
        json!({ "object": "Head", "operation": "apply_base", "index": 0 }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "modifier_ops",
        json!({ "object": "Head", "operation": "set_level", "index": 0, "level": 1 }),
    )
    .unwrap();
    let del_hi = dispatch_tool(
        &mut scene,
        "modifier_ops",
        json!({ "object": "Head", "operation": "delete_higher", "index": 0 }),
    )
    .unwrap();
    assert_eq!(del_hi.data["levels"], 1);

    dispatch_tool(
        &mut scene,
        "modifier_ops",
        json!({ "object": "Head", "operation": "apply", "index": 0 }),
    )
    .unwrap();
    assert!(scene.find_object("Head").unwrap().modifiers.is_empty());

    // High-res voxel_remesh parameter validation + execution
    assert!(dispatch_tool(
        &mut scene,
        "voxel_remesh",
        json!({ "object": "Head", "voxel_size": 0.05, "max_resolution": 512 })
    )
    .is_err());
    let vr = dispatch_tool(
        &mut scene,
        "voxel_remesh",
        json!({ "object": "Head", "voxel_size": 0.08, "max_resolution": 160 }),
    )
    .unwrap();
    assert_eq!(vr.data["max_resolution"], 160);
    assert!(vr.data["stats"]["faces"].as_u64().unwrap() > 100);
}

#[test]
fn voxel_remesh_preserves_multires_detail_and_multires_mask_protects_strokes() {
    let mut scene = Scene::new();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({ "type": "cube", "name": "SculptObj", "size": 2.0 }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "add_modifier",
        json!({ "object": "SculptObj", "type": "multires", "levels": 2, "sculpt_level": 2 }),
    )
    .unwrap();

    // 1. Mask the +Z pole on Multires level 2, then Draw at +Z: masked center should move much less than unmasked control
    let eval_before = scene.evaluated_mesh("SculptObj").unwrap();
    let max_z_before = eval_before.aabb().max.z;

    dispatch_tool(
        &mut scene,
        "sculpt_stroke",
        json!({
            "object": "SculptObj",
            "brush": "mask",
            "points": [[0.0, 0.0, max_z_before]],
            "radius": 0.8,
            "strength": 1.0
        }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "sculpt_stroke",
        json!({
            "object": "SculptObj",
            "brush": "draw",
            "points": [[0.0, 0.0, max_z_before]],
            "radius": 0.45,
            "strength": 0.9
        }),
    )
    .unwrap();
    let max_z_masked = scene.evaluated_mesh("SculptObj").unwrap().aabb().max.z;
    assert!(
        (max_z_masked - max_z_before).abs() < 0.05,
        "Multires Mask stroke must protect subsequent Draw stroke (before={}, after={})",
        max_z_before,
        max_z_masked
    );

    // 1b. sculpt_mask clear must clear the active Multires level-2 mask
    dispatch_tool(
        &mut scene,
        "sculpt_mask",
        json!({ "object": "SculptObj", "operation": "clear" }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "sculpt_stroke",
        json!({
            "object": "SculptObj",
            "brush": "draw",
            "points": [[0.0, 0.0, max_z_before]],
            "radius": 0.45,
            "strength": 0.9
        }),
    )
    .unwrap();
    let max_z_unmasked = scene.evaluated_mesh("SculptObj").unwrap().aabb().max.z;
    assert!(
        max_z_unmasked > max_z_before + 0.08,
        "sculpt_mask clear must clear Multires mask so Draw displaces +Z (before={}, after={})",
        max_z_before,
        max_z_unmasked
    );

    // 1c. set_level: 256 must be rejected rather than wrapping to u8(0)
    assert!(
        dispatch_tool(
            &mut scene,
            "modifier_ops",
            json!({ "object": "SculptObj", "operation": "set_level", "index": 0, "level": 256 })
        )
        .is_err(),
        "set_level: 256 must return an out-of-range error"
    );

    // 2. Sculpt an unmasked bump at -Z on Multires level 2, switch down to level 1, then voxel_remesh
    let min_z_before = eval_before.aabb().min.z;
    dispatch_tool(
        &mut scene,
        "sculpt_stroke",
        json!({
            "object": "SculptObj",
            "brush": "draw",
            "points": [[0.0, 0.0, min_z_before]],
            "radius": 0.5,
            "strength": 1.0
        }),
    )
    .unwrap();
    let min_z_sculpted = scene.evaluated_mesh("SculptObj").unwrap().aabb().min.z;
    assert!(
        min_z_sculpted < min_z_before - 0.1,
        "Unmasked Multires Draw stroke should push -Z outward"
    );
    dispatch_tool(
        &mut scene,
        "modifier_ops",
        json!({ "object": "SculptObj", "operation": "set_level", "index": 0, "level": 1 }),
    )
    .unwrap();

    dispatch_tool(
        &mut scene,
        "voxel_remesh",
        json!({ "object": "SculptObj", "voxel_size": 0.08 }),
    )
    .unwrap();
    let min_z_remeshed = scene.evaluated_mesh("SculptObj").unwrap().aabb().min.z;
    assert!(
        min_z_remeshed < min_z_before - 0.08,
        "voxel_remesh must bake and preserve Multires sculpted detail (before={}, sculpted={}, remeshed={})",
        min_z_before,
        min_z_sculpted,
        min_z_remeshed
    );
    assert!(
        scene.find_object("SculptObj").unwrap().modifiers.is_empty(),
        "Baked Multires modifier should be removed after voxel_remesh"
    );
}

#[test]
fn materials_lighting_hdr_cameras_and_export_mcp_round_trip() {
    let mut scene = Scene::new();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({ "type": "uv_sphere", "name": "Orb", "radius": 1.0 }),
    )
    .unwrap();

    let mat_res = dispatch_tool(
        &mut scene,
        "set_material",
        json!({
            "material_name": "JadeGlass",
            "base_color": [0.3, 0.85, 0.65, 0.75],
            "metallic": 0.05,
            "roughness": 0.2,
            "texture": { "kind": "noise", "secondary_color": [0.1, 0.45, 0.35], "scale": 5.0, "octaves": 4 },
            "bump_map": { "kind": "voronoi", "scale": 7.0, "randomness": 0.85 },
            "bump_strength": 0.8,
            "alpha_mode": "blend",
            "transmission": 0.6,
            "ior": 1.54,
            "subsurface": 0.45,
            "subsurface_color": [0.4, 1.0, 0.6],
            "assign_to_object": "Orb"
        }),
    )
    .unwrap();
    assert!((mat_res.data["material"]["ior"].as_f64().unwrap() - 1.54).abs() < 1e-4);

    dispatch_tool(
        &mut scene,
        "add_light",
        json!({ "name": "StudioArea", "light_kind": "area", "location": [2.0, -3.0, 4.0], "energy": 5.0, "size": 2.5, "size_y": 1.5 }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "add_light",
        json!({ "name": "RimBulb", "light_kind": "point", "location": [-2.5, 2.0, 2.5], "energy": 6.0 }),
    )
    .unwrap();

    dispatch_tool(
        &mut scene,
        "add_camera",
        json!({ "name": "MainCam", "location": [0.0, -4.5, 1.2], "target": [0.0, 0.0, 0.0], "fov_deg": 40.0, "set_active": true }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "add_camera",
        json!({ "name": "SideCam", "location": [4.5, 0.0, 1.0], "target": [0.0, 0.0, 0.0], "ortho_height": 3.5, "set_active": false }),
    )
    .unwrap();

    dispatch_tool(
        &mut scene,
        "set_environment",
        json!({
            "hdr": {
                "zenith_color": [0.2, 0.45, 0.9],
                "horizon_color": [0.85, 0.88, 0.95],
                "intensity": 1.2,
                "exposure": 1.15
            }
        }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "set_render_settings",
        json!({ "lighting": true, "shadows": true, "ao": 0.25, "bloom": 0.4, "exposure": 1.2 }),
    )
    .unwrap();

    let render_main = dispatch_tool(
        &mut scene,
        "render_viewport",
        json!({ "view": "camera", "shading": "solid", "width": 128, "height": 128, "show_grid": false }),
    )
    .unwrap();
    assert!(render_main.image_png.is_some());

    dispatch_tool(
        &mut scene,
        "set_active_camera",
        json!({ "camera": "SideCam" }),
    )
    .unwrap();
    assert_eq!(scene.data.active_camera.as_deref(), Some("SideCam"));

    let render_explicit = dispatch_tool(
        &mut scene,
        "render_viewport",
        json!({ "view": "camera", "camera_object": "MainCam", "shading": "solid", "width": 128, "height": 128 }),
    )
    .unwrap();
    assert!(render_explicit.image_png.is_some());

    // Verify GLB export includes cameras & lights via MCP tool
    let out_path = std::env::temp_dir().join("meteor_render_mcp_test.glb");
    let exp = dispatch_tool(
        &mut scene,
        "export_model",
        json!({ "format": "glb", "path": out_path.to_str().unwrap() }),
    )
    .unwrap();
    assert!(exp.data["bytes"].as_u64().unwrap() > 500);
    let _ = std::fs::remove_file(&out_path);
}

#[test]
fn rigging_skinning_shape_keys_and_animation_mcp_round_trip() {
    let mut scene = Scene::new();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({ "type": "cylinder", "name": "Body", "radius": 0.3, "depth": 2.0, "location": [0.0, 0.0, 1.0] }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "add_armature",
        json!({
            "name": "CharRig",
            "bones": [
                { "name": "Spine", "head": [0.0, 0.0, 0.0], "tail": [0.0, 0.0, 1.0] },
                { "name": "Chest", "parent": "Spine", "head": [0.0, 0.0, 1.0], "tail": [0.0, 0.0, 2.0] }
            ]
        }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "edit_armature",
        json!({
            "operation": "add_bone",
            "armature": "CharRig",
            "bone": "Head",
            "parent": "Chest",
            "head": [0.0, 0.0, 2.0],
            "tail": [0.0, 0.0, 2.5]
        }),
    )
    .unwrap();
    let skin = dispatch_tool(
        &mut scene,
        "skin_mesh",
        json!({ "operation": "bind_auto", "mesh": "Body", "armature": "CharRig" }),
    )
    .unwrap();
    assert!(skin.data["weighted_vertices"].as_u64().unwrap() > 0);

    dispatch_tool(
        &mut scene,
        "edit_armature",
        json!({
            "operation": "set_constraint",
            "armature": "CharRig",
            "bone": "Chest",
            "constraint": { "type": "limit_rotation", "min_deg": [-90.0, -60.0, -90.0], "max_deg": [90.0, 60.0, 90.0] }
        }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "pose_bone",
        json!({
            "armature": "CharRig",
            "bone": "Chest",
            "rotation_deg": [35.0, 0.0, 0.0]
        }),
    )
    .unwrap();

    dispatch_tool(
        &mut scene,
        "shape_key_ops",
        json!({ "operation": "add", "object": "Body", "name": "Breathe", "offset": [0.1, 0.0, 0.0], "value": 0.5 }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "shape_key_ops",
        json!({ "operation": "set_value", "object": "Body", "name": "Breathe", "value": 0.75 }),
    )
    .unwrap();

    dispatch_tool(
        &mut scene,
        "animation_ops",
        json!({ "operation": "set_range", "frame_start": 0, "frame_end": 24, "fps": 24 }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "animation_ops",
        json!({
            "operation": "insert_keyframe",
            "target": { "kind": "bone_rotation", "armature": "CharRig", "bone": "Chest" },
            "frame": 0,
            "value": [0.0, 0.0, 0.0],
            "interpolation": "linear"
        }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "animation_ops",
        json!({
            "operation": "insert_keyframe",
            "target": { "kind": "bone_rotation", "armature": "CharRig", "bone": "Chest" },
            "frame": 24,
            "value": [0.0, 40.0, 0.0],
            "interpolation": "linear"
        }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "animation_ops",
        json!({ "operation": "set_frame", "frame": 12 }),
    )
    .unwrap();

    // Render CPU viewport with visible armature overlay
    let render = dispatch_tool(
        &mut scene,
        "render_viewport",
        json!({ "view": "front", "shading": "solid", "width": 128, "height": 128 }),
    )
    .unwrap();
    assert!(render.image_png.is_some());

    // Export animated GLB and verify skins + animations exist
    let out_path = std::env::temp_dir().join("meteor_rig_mcp_test.glb");
    let exp = dispatch_tool(
        &mut scene,
        "export_model",
        json!({ "format": "glb", "path": out_path.to_str().unwrap() }),
    )
    .unwrap();
    assert!(exp.data["bytes"].as_u64().unwrap() > 500);
    let bytes = std::fs::read(&out_path).unwrap();
    let json_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    let gltf: serde_json::Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
    assert!(gltf["skins"].as_array().is_some_and(|s| !s.is_empty()));
    assert!(gltf["animations"].as_array().is_some_and(|a| !a.is_empty()));
    let _ = std::fs::remove_file(&out_path);

    // Reject scalar value on 3-component ObjectLocation keyframe
    assert!(dispatch_tool(
        &mut scene,
        "animation_ops",
        json!({
            "operation": "insert_keyframe",
            "frame": 0,
            "target": { "kind": "object_location", "object": "LimbMesh" },
            "value": 2.0
        })
    )
    .is_err());
}

#[test]
fn binary_updates_reuse_geometry_and_reject_obsolete_revisions() {
    let state = EngineState::new();
    state
        .execute_tool("add_primitive", json!({"name":"A / B","type":"cube"}))
        .unwrap();
    let get = || {
        serde_json::from_str::<Value>(&state.snapshot(true)).unwrap()["scene"]["objects"][0].clone()
    };
    let first = get();
    assert!(first["render_mesh"].is_null());
    assert_eq!(first["source_primitive"], "cube");
    let rev = first["mesh_rev"].as_str().unwrap();
    let path = format!("A%20%2F%20B/{rev}.bin");
    let bytes = state.mesh_bytes(&path).unwrap();
    assert_eq!(&bytes[..4], b"MET1");
    let word = |i: usize| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
    assert_eq!(word(1), 1);
    assert_eq!(word(8), 36);
    let legacy: Value = serde_json::from_str(&state.viewport_snapshot_json()).unwrap();
    let obj = &legacy["scene"]["objects"][0];
    assert!(obj.get("mesh_rev").is_none());
    assert_eq!(obj["source_primitive"], "cube");
    assert_eq!(legacy["tool_log"][0]["source_primitive"], "cube");
    assert_eq!(obj["render_mesh"]["indices"].as_array().unwrap().len(), 36);
    state
        .execute_tool(
            "object_transform",
            json!({"object":"A / B","location":[1,2,3]}),
        )
        .unwrap();
    assert_eq!(get()["mesh_rev"], rev);
    assert!(std::sync::Arc::ptr_eq(
        &bytes,
        &state.mesh_bytes(&path).unwrap()
    ));
    {
        let mut scene = state.scene.lock().unwrap();
        let ObjectData::Mesh { mesh } = &mut scene.data.objects[0].data else {
            panic!()
        };
        mesh.verts[0].as_mut().unwrap().mask = 1.0;
    }
    assert_ne!(get()["mesh_rev"], rev);
    assert!(state.mesh_bytes(&path).is_none());
    assert!(state.mesh_bytes("%GG/1.bin").is_none());
}

#[test]
fn figma_groups_atomic_undo_and_animation_policy() {
    let mut scene = Scene::new();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({"name":"Left","type":"cube","location":[-2,0,0]}),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({"name":"Right","type":"cube","location":[2,0,0]}),
    )
    .unwrap();

    // Multi-select + Group in one undo step
    dispatch_tool(
        &mut scene,
        "object_ops",
        json!({"operation":"select","objects":["Left","Right"],"action":"set"}),
    )
    .unwrap();
    assert_eq!(scene.data.selected_objects, vec!["Left", "Right"]);

    let undo_before_group = scene.summary().undo_depth;
    let grp = dispatch_tool(
        &mut scene,
        "object_ops",
        json!({"operation":"group","new_name":"Pair"}),
    )
    .unwrap();
    assert_eq!(grp.data["name"], "Pair");
    assert_eq!(scene.summary().undo_depth, undo_before_group + 1);
    assert_eq!(
        scene.find_object("Left").unwrap().parent.as_deref(),
        Some("Pair")
    );
    assert_eq!(
        scene.find_object("Right").unwrap().parent.as_deref(),
        Some("Pair")
    );

    // World positions preserved after grouping at centroid [0,0,0]
    let left_wm = scene.object_world_matrix("Left");
    assert!((left_wm.cols[3][0] - (-2.0)).abs() < 1e-4);

    // Move group -> children move together
    dispatch_tool(
        &mut scene,
        "object_transform",
        json!({"object":"Pair","location":[0,5,0]}),
    )
    .unwrap();
    assert!((scene.object_world_matrix("Right").cols[3][1] - 5.0).abs() < 1e-4);

    // Rename propagates to children + selection
    dispatch_tool(
        &mut scene,
        "object_ops",
        json!({"operation":"rename","object":"Pair","new_name":"RenamedPair"}),
    )
    .unwrap();
    assert_eq!(
        scene.find_object("Left").unwrap().parent.as_deref(),
        Some("RenamedPair")
    );
    assert_eq!(scene.data.active_object.as_deref(), Some("RenamedPair"));

    // Undo once + check redo stack is populated before testing failed atomic batches
    scene.undo().unwrap();
    let snap_before_fail = serde_json::to_value(&scene.data).unwrap();
    let undo_before_fail = scene.summary().undo_depth;
    let redo_before_fail = scene.summary().redo_depth;
    assert!(redo_before_fail > 0);

    // Failed reorder batch (nonexistent sibling) leaves scene, undo, and redo intact
    assert!(dispatch_tool(
        &mut scene,
        "object_ops",
        json!({"operation":"reorder","objects":["Left","MissingObj"],"parent":null})
    )
    .is_err());
    assert_eq!(serde_json::to_value(&scene.data).unwrap(), snap_before_fail);
    assert_eq!(scene.summary().undo_depth, undo_before_fail);
    assert_eq!(scene.summary().redo_depth, redo_before_fail);

    // Shear rejection on keep_transform reparenting under rotated+non-uniformly scaled parent
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({"name":"ScaledParent","type":"cube","scale":[2,1,1]}),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({"name":"RotChild","type":"cube","rotation_deg":[0,0,45]}),
    )
    .unwrap();
    scene.undo().unwrap(); // keep redo non-empty
    scene.redo().unwrap();
    let before_shear = serde_json::to_value(&scene.data).unwrap();
    let undo_shear = scene.summary().undo_depth;
    assert!(dispatch_tool(
        &mut scene,
        "object_transform",
        json!({"object":"RotChild","parent":"ScaledParent","keep_transform":true})
    )
    .is_err());
    assert_eq!(serde_json::to_value(&scene.data).unwrap(), before_shear);
    assert_eq!(scene.summary().undo_depth, undo_shear);

    // Animation policy: pure-translation grouping shifts ObjectLocation keyframes; rotated parent rejects
    dispatch_tool(
        &mut scene,
        "animation_ops",
        json!({
            "operation":"insert_keyframe",
            "target":{"kind":"object_location","object":"Left"},
            "frame":1,
            "value":[-2,0,0]
        }),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "object_ops",
        json!({"operation":"reorder","objects":["Left"],"parent":"Pair","keep_transform":true}),
    )
    .unwrap();
    // Rotated parent reparent on animated object must fail
    assert!(dispatch_tool(
        &mut scene,
        "object_transform",
        json!({"object":"Left","parent":"RotChild","keep_transform":true})
    )
    .is_err());

    // Unkeyed child under an animated parent cannot be detached with keep_transform=true
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({"name":"AnimParent","type":"cube","location":[0,0,0]}),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "add_primitive",
        json!({"name":"UnkeyedChild","type":"cube","location":[1,0,0]}),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "object_transform",
        json!({"object":"UnkeyedChild","parent":"AnimParent","keep_transform":false}),
    )
    .unwrap();
    dispatch_tool(
        &mut scene,
        "animation_ops",
        json!({
            "operation":"insert_keyframe",
            "target":{"kind":"object_location","object":"AnimParent"},
            "frame":1,
            "value":[0,0,0]
        }),
    )
    .unwrap();
    assert!(dispatch_tool(
        &mut scene,
        "object_transform",
        json!({"object":"UnkeyedChild","parent":null,"keep_transform":true})
    )
    .is_err());

    // Ungroup restores children to parent & removes empty group
    dispatch_tool(
        &mut scene,
        "object_ops",
        json!({"operation":"ungroup","object":"Pair"}),
    )
    .unwrap();
    assert!(scene.find_object("Pair").is_none());
    assert!(scene.find_object("Left").unwrap().parent.is_none());
}

#[test]
fn path_tracer_renders_indirect_light_without_changing_the_scene() {
    let mut scene = Scene::new();
    let fixture: Vec<Value> =
        serde_json::from_str(include_str!("../../../../examples/path_tracing.json")).unwrap();
    for step in fixture.iter().take(fixture.len() - 1) {
        dispatch_tool(
            &mut scene,
            step["name"].as_str().unwrap(),
            step["arguments"].clone(),
        )
        .unwrap();
    }
    let before = serde_json::to_value(&scene.data).unwrap();
    let undo_depth = scene.summary().undo_depth;
    let mut args = json!({"engine":"path_tracer","view":"camera","width":128,"height":128,
                          "samples":8,"max_bounces":1,"seed":42});
    let (opts, direct, _) = output::render_request(&scene, &args).unwrap();
    assert_eq!(opts.shading, meteor::renderer::ShadingMode::Solid);
    args["max_bounces"] = json!(6);
    let path = dispatch_tool(&mut scene, "render_viewport", args.clone()).unwrap();
    let indirect = path.image_png.unwrap();
    let luminance = |bytes: &[u8]| {
        image::load_from_memory(bytes)
            .unwrap()
            .into_rgb8()
            .as_raw()
            .iter()
            .map(|&v| u64::from(v))
            .sum::<u64>()
    };
    let direct_energy = luminance(&direct);
    assert!(
        direct_energy > 100_000,
        "area light should illuminate the box"
    );
    assert!(
        luminance(&indirect) > direct_energy * 11 / 10,
        "bounce light should brighten the scene"
    );
    assert_eq!(before, serde_json::to_value(&scene.data).unwrap());
    assert_eq!(undo_depth, scene.summary().undo_depth);

    args["view"] = json!("quad");
    assert!(output::render_request(&scene, &args)
        .unwrap_err()
        .contains("single view"));
    args["view"] = json!("camera");
    args["samples"] = json!(0);
    assert!(output::render_request(&scene, &args)
        .unwrap_err()
        .contains("samples"));
    let legacy = output::render_request(&scene, &json!({"width":128,"height":128})).unwrap();
    assert_eq!(legacy.0.view, meteor::renderer::CameraView::Quad);
    assert_eq!(
        legacy.0.shading,
        meteor::renderer::ShadingMode::SolidWireframe
    );
}

#[test]
fn path_tracing_material_properties_round_trip_and_undo() {
    let mut scene = Scene::new();
    let legacy: meteor::material::Material =
        serde_json::from_value(json!({"name":"Glass"})).unwrap();
    assert_eq!(legacy.absorption_color, None);
    dispatch_tool(
        &mut scene,
        "set_shader",
        json!({
            "material_name":"Glass","transmission":1.0,"absorption_color":[0.25,0.6,1],
            "absorption_distance":2,"subsurface_radius":[0.3,0.2,0.1]
        }),
    )
    .unwrap();
    let snapshot = serde_json::to_value(&scene.data).unwrap();
    let restored: SceneData = serde_json::from_value(snapshot.clone()).unwrap();
    assert_eq!(restored.materials["Glass"].absorption_distance, Some(2.0));
    assert_eq!(
        restored.materials["Glass"].subsurface_radius,
        Some([0.3, 0.2, 0.1])
    );
    assert!(dispatch_tool(
        &mut scene,
        "set_shader",
        json!({
            "material_name":"Glass","absorption_color":[2,0,0]
        })
    )
    .is_err());
    assert_eq!(serde_json::to_value(&scene.data).unwrap(), snapshot);
    dispatch_tool(
        &mut scene,
        "set_material",
        json!({"material_name":"Glass","absorption_distance":null}),
    )
    .unwrap();
    assert_eq!(scene.data.materials["Glass"].absorption_distance, None);
    scene.undo().unwrap();
    assert_eq!(scene.data.materials["Glass"].absorption_distance, Some(2.0));
}

#[test]
fn path_traced_glass_absorption_depends_on_world_space_thickness() {
    let mut scene = Scene::new();
    for (name, args) in [
        (
            "add_primitive",
            json!({"type":"cube","name":"Glass","size":1}),
        ),
        (
            "set_material",
            json!({"material_name":"Glass","assign_to_object":"Glass",
            "transmission":1,"ior":1,"roughness":0,"absorption_color":[0.4,0.8,1],
            "absorption_distance":1}),
        ),
        (
            "set_camera",
            json!({"eye":[0,-4,0],"target":[0,0,0],"ortho_height":2}),
        ),
        (
            "set_environment",
            json!({"zenith_color":[0.5,0.5,0.5],"horizon_color":[0.5,0.5,0.5],
            "ground_color":[0.5,0.5,0.5],"sun_color":[0,0,0]}),
        ),
    ] {
        dispatch_tool(&mut scene, name, args).unwrap();
    }
    let center = |scene: &Scene| {
        let args = json!({"engine":"path_tracer","view":"camera","width":128,"height":128,
                          "samples":1,"max_bounces":4});
        let (_, png, _) = output::render_request(scene, &args).unwrap();
        image::load_from_memory(&png)
            .unwrap()
            .into_rgb8()
            .get_pixel(64, 64)
            .0
    };
    let thin = center(&scene);
    dispatch_tool(
        &mut scene,
        "object_transform",
        json!({"object":"Glass","scale":[1,2,1]}),
    )
    .unwrap();
    let thick = center(&scene);
    assert!(thick[0] + 20 < thin[0], "{thin:?} vs {thick:?}");
    assert_eq!(thick[2], thin[2], "blue should pass without absorption");
}

#[test]
fn path_preview_settings_are_discoverable_and_preserve_legacy_defaults() {
    let scene = Scene::new();
    let mut args =
        json!({"engine":"path_tracer","width":128,"height":128,"samples":1,"max_bounces":1});
    let (_, original, info) = output::render_request(&scene, &args).unwrap();
    assert_eq!(info.backend, Some(meteor::renderer::PathTraceBackend::Cpu));
    args["backend"] = json!("cpu");
    args["denoise"] = json!(false);
    let (_, explicit, _) = output::render_request(&scene, &args).unwrap();
    assert_eq!(original, explicit);
    #[cfg(not(feature = "gpu"))]
    {
        args["backend"] = json!("auto");
        args["denoise"] = json!(true);
        let (_, auto, info) = output::render_request(&scene, &args).unwrap();
        assert_eq!(info.backend, Some(meteor::renderer::PathTraceBackend::Cpu));
        assert!(info.fallback.is_some());
        args["backend"] = json!("cpu");
        assert_eq!(auto, output::render_request(&scene, &args).unwrap().1);
        args["backend"] = json!("gpu");
        assert!(output::render_request(&scene, &args)
            .unwrap_err()
            .contains("--features gpu"));
    }
    let schemas = mcp_tool_definitions();
    let mut compare = schemas
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["name"] == "compare_reference");
    let schema = compare.next().unwrap();
    assert!(compare.next().is_none());
    let schema = &schema["inputSchema"]["properties"]["camera"]["properties"];
    assert_eq!(schema["backend"]["default"], "cpu");
    assert_eq!(schema["denoise"]["default"], false);
}

#[test]
fn pbr_slots_shader_graph_optics_motion_and_fog_mcp_round_trip() {
    let mut scene = Scene::new();
    let tools = mcp_tool_definitions();
    let names: std::collections::HashSet<&str> = tools
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for expected in [
        "load_texture",
        "set_material_graph",
        "clear_material_graph",
        "set_camera_optics",
        "set_environment",
        "set_render_settings",
    ] {
        assert!(names.contains(expected), "missing schema for {expected}");
    }

    // Create a tiny temporary PNG for load_texture
    let png_path = std::env::temp_dir().join("meteor_pbr_slot_test.png");
    let png_bytes = meteor::assets::png::encode_rgba_png(
        2,
        2,
        &[
            255, 64, 192, 255, 0, 255, 128, 255, 128, 0, 255, 255, 64, 128, 0, 255,
        ],
    );
    std::fs::write(&png_path, png_bytes).unwrap();

    // Load roughness map with UV transform and channel selection
    dispatch_tool(
        &mut scene,
        "load_texture",
        json!({
            "material_name": "TestPbr",
            "slot": "roughness",
            "path": png_path.to_str().unwrap(),
            "uv_scale": [2.0, 2.0],
            "uv_offset": [-0.25, 0.5],
            "channel": "g"
        }),
    )
    .expect("load roughness");
    assert!(scene.data.materials["TestPbr"].roughness_map.is_some());

    // Edit UV transform without reloading image
    dispatch_tool(
        &mut scene,
        "load_texture",
        json!({
            "material_name": "TestPbr",
            "slot": "roughness",
            "uv_scale": [3.0, 3.0]
        }),
    )
    .expect("edit uv transform");
    assert_eq!(
        scene.data.materials["TestPbr"]
            .slot_config(meteor::material::TextureSlot::Roughness)
            .uv_scale,
        [3.0, 3.0]
    );

    // Clear slot and undo restores it
    dispatch_tool(
        &mut scene,
        "load_texture",
        json!({
            "material_name": "TestPbr",
            "slot": "roughness",
            "clear": true
        }),
    )
    .expect("clear slot");
    assert!(scene.data.materials["TestPbr"].roughness_map.is_none());
    scene.undo().expect("undo clear");
    assert!(scene.data.materials["TestPbr"].roughness_map.is_some());
    let _ = std::fs::remove_file(&png_path);

    // Invalid shader graph must fail AND leave undo history untouched
    let undo_before = scene.summary().undo_depth;
    let err = dispatch_tool(
        &mut scene,
        "set_material_graph",
        json!({
            "material_name": "TestPbr",
            "graph": {
                "nodes": [
                    {"id": "g", "kind": "geometry"},
                    {"id": "out", "kind": "surface_output"}
                ],
                "links": [
                    {"from_node": "g", "from_socket": "position", "to_node": "out", "to_socket": "roughness"}
                ]
            }
        }),
    )
    .err()
    .expect("type mismatch should fail");
    assert!(err.contains("roughness"));
    assert_eq!(scene.summary().undo_depth, undo_before);
    assert!(scene.data.materials["TestPbr"].graph.is_none());

    // Valid shader graph succeeds and can be cleared
    dispatch_tool(
        &mut scene,
        "set_material_graph",
        json!({
            "material_name": "TestPbr",
            "graph": {
                "nodes": [
                    {"id": "fres", "kind": "fresnel", "ior": 1.5},
                    {"id": "out", "kind": "surface_output"}
                ],
                "links": [
                    {"from_node": "fres", "from_socket": "fac", "to_node": "out", "to_socket": "roughness"}
                ]
            }
        }),
    )
    .expect("valid graph");
    assert!(scene.data.materials["TestPbr"].graph.is_some());
    dispatch_tool(
        &mut scene,
        "clear_material_graph",
        json!({"material_name": "TestPbr"}),
    )
    .expect("clear graph");
    assert!(scene.data.materials["TestPbr"].graph.is_none());

    // Camera optics, motion blur, and volumetric fog
    dispatch_tool(
        &mut scene,
        "add_camera",
        json!({"name": "DofCam", "location": [0.0, -5.0, 1.0], "target": [0.0, 0.0, 0.0], "focus_distance": 5.0, "f_stop": 2.8}),
    )
    .expect("add camera with optics");
    dispatch_tool(
        &mut scene,
        "set_camera_optics",
        json!({"camera": "DofCam", "focus_distance": 3.5, "f_stop": 1.4}),
    )
    .expect("update camera optics");
    dispatch_tool(
        &mut scene,
        "set_render_settings",
        json!({"shutter_frames": 1.5, "motion_samples": 6}),
    )
    .expect("set motion blur");
    assert!((scene.data.render.shutter_frames - 1.5).abs() < 1e-6);
    assert_eq!(scene.data.render.motion_samples, 6);

    dispatch_tool(
        &mut scene,
        "set_environment",
        json!({
            "fog": {
                "enabled": true,
                "extinction": 0.08,
                "albedo": [0.9, 0.92, 0.95],
                "anisotropy": 0.4,
                "max_distance": 30.0
            }
        }),
    )
    .expect("set fog");
    assert!(scene.data.render.fog.as_ref().unwrap().is_active());
}

#[test]
fn selection_and_render_settings_respect_three_tier_revisions() {
    use std::sync::atomic::Ordering;

    let state = EngineState::new();
    state
        .execute_tool("add_primitive", json!({"type": "cube", "name": "A"}))
        .unwrap();
    state
        .execute_tool("add_primitive", json!({"type": "cube", "name": "B"}))
        .unwrap();
    let proj_after_model = state.revision.load(Ordering::Relaxed);
    let model_after_model = state.model_revision.load(Ordering::Relaxed);
    assert!(proj_after_model >= 2);
    assert_eq!(proj_after_model, model_after_model);

    // Viewport-only selection/cursor/mode must NOT bump project revision or model_revision
    state
        .execute_tool(
            "object_ops",
            json!({"operation": "select_active", "object": "A"}),
        )
        .unwrap();
    state
        .execute_tool(
            "object_ops",
            json!({"operation": "set_cursor", "location": [1.0, 2.0, 3.0]}),
        )
        .unwrap();
    assert_eq!(state.revision.load(Ordering::Relaxed), proj_after_model);
    assert_eq!(
        state.model_revision.load(Ordering::Relaxed),
        model_after_model
    );
    assert_eq!(
        state.scene.lock().unwrap().data.active_object.as_deref(),
        Some("A")
    );

    // Render settings bump project revision (dirty state) without invalidating model_revision
    state
        .execute_tool("set_render_settings", json!({"lighting": true}))
        .unwrap();
    assert_eq!(state.revision.load(Ordering::Relaxed), proj_after_model + 1);
    assert_eq!(
        state.model_revision.load(Ordering::Relaxed),
        model_after_model
    );
}

#[test]
fn png_output_is_compressed_well_below_uncompressed_size() {
    let w = 1920u32;
    let h = 1080u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            rgba[idx] = (x % 256) as u8;
            rgba[idx + 1] = (y % 256) as u8;
            rgba[idx + 2] = 128;
            rgba[idx + 3] = 255;
        }
    }
    let png = meteor::assets::png::encode_rgba_png(w, h, &rgba);
    // Uncompressed 1080p RGBA is ~8.3 MB; compressed should be well under 500 KB
    assert!(
        png.len() < 500_000,
        "expected compressed 1080p PNG < 500 KB, got {} bytes",
        png.len()
    );
    let decoded = image::load_from_memory(&png).expect("valid compressed PNG");
    assert_eq!(decoded.width(), w);
    assert_eq!(decoded.height(), h);
}

#[test]
fn diagnostic_passes_settings_override_undo_and_artifact_allowlist() {
    use std::sync::atomic::Ordering;

    let state = EngineState::new();
    state
        .execute_tool(
            "add_primitive",
            json!({"type": "cube", "name": "TestCube", "size": 1.0}),
        )
        .unwrap();

    // 1. Default passes via set_render_settings are saved, returned, and undoable
    let res = state
        .execute_tool(
            "set_render_settings",
            json!({"passes": ["beauty", "object_id", "depth"]}),
        )
        .unwrap();
    assert_eq!(res.data["passes"], json!(["beauty", "object_id", "depth"]));

    // JSON save/reopen round-trip preserves passes
    let json_text = meteor::io::json_scene::encode(&state.scene.lock().unwrap().data).unwrap();
    let decoded = meteor::io::json_scene::decode(&json_text).unwrap();
    assert_eq!(decoded.render.passes.len(), 3);

    // Undo restores empty passes
    state.execute_tool("undo", json!({})).unwrap();
    assert!(state.scene.lock().unwrap().data.render.passes.is_empty());

    // 2. Per-request override leaves scene and project revision untouched
    let rev_before = state.revision.load(Ordering::Relaxed);
    let model_rev_before = state.model_revision.load(Ordering::Relaxed);

    // Quad view must be rejected when diagnostics are requested
    let quad_err = state.execute_tool(
        "render_viewport",
        json!({"view": "quad", "width": 128, "height": 128, "passes": ["depth"]}),
    );
    assert!(quad_err.is_err());

    // Single view diagnostic render succeeds and exposes allowlisted artifacts
    let diag_out = state
        .execute_tool(
            "render_viewport",
            json!({
                "view": "perspective",
                "width": 128,
                "height": 128,
                "passes": ["beauty", "object_id", "depth"],
                "include_stats": true
            }),
        )
        .unwrap();
    assert_eq!(state.revision.load(Ordering::Relaxed), rev_before);
    assert_eq!(
        state.model_revision.load(Ordering::Relaxed),
        model_rev_before
    );
    assert!(state.scene.lock().unwrap().data.render.passes.is_empty());
    assert!(diag_out.image_png.is_some());

    let render_id = diag_out.data["render_id"].as_str().unwrap();
    // Allowlisted artifacts readable
    let (mime, manifest_bytes) = state
        .render_artifact(render_id, "manifest.json")
        .expect("manifest artifact readable");
    assert!(mime.contains("application/json"));
    let manifest: Value = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(manifest["schema_version"], 1);
    assert!(state.render_artifact(render_id, "object_id.u32").is_some());
    assert!(state.render_artifact(render_id, "depth.f32").is_some());

    // Traversal and unregistered paths must be rejected
    assert!(state
        .render_artifact(render_id, "../manifest.json")
        .is_none());
    assert!(state.render_artifact(render_id, "/etc/passwd").is_none());
    assert!(state
        .render_artifact(render_id, "nonexistent.bin")
        .is_none());
    assert!(state.render_artifact("../bad", "manifest.json").is_none());

    // Beauty-only request skips diagnostic work (no render_id / manifest)
    let beauty_out = state
        .execute_tool(
            "render_viewport",
            json!({"view": "perspective", "width": 128, "height": 128}),
        )
        .unwrap();
    assert!(beauty_out.data.get("render_id").is_none());
    assert!(beauty_out.data.get("manifest").is_none());
}

#[test]
fn sequence_animation_turntable_batch_exclusion_and_cancellation() {
    let state = EngineState::new();
    state
        .execute_tool(
            "add_primitive",
            json!({"type": "cube", "name": "Hero", "size": 1.0, "location": [0.0, 0.0, 0.5]}),
        )
        .unwrap();
    state
        .execute_tool(
            "add_camera",
            json!({"name": "Cam", "location": [4.0, -4.0, 3.0], "target": [0.0, 0.0, 0.5], "set_active": true}),
        )
        .unwrap();
    state
        .execute_tool(
            "animation_ops",
            json!({"operation": "insert_keyframe", "target": {"kind": "object_location", "object": "Hero"}, "frame": 1.0, "value": [-1.0, 0.0, 0.5]}),
        )
        .unwrap();
    state
        .execute_tool(
            "animation_ops",
            json!({"operation": "insert_keyframe", "target": {"kind": "object_location", "object": "Hero"}, "frame": 5.0, "value": [1.0, 0.0, 0.5]}),
        )
        .unwrap();

    // execute_batch must reject render_sequence
    let batch_err = state.execute_tool(
        "execute_batch",
        json!({"steps": [{"name": "render_sequence", "arguments": {"mode": "turntable"}}]}),
    );
    assert!(batch_err.is_err());

    // Synchronous animation render to explicit output_dir
    let anim_dir = std::env::temp_dir().join(format!("meteor_seq_anim_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&anim_dir);
    let anim_out = state
        .execute_tool_with_sync_sequences(
            "render_sequence",
            json!({
                "mode": "animation",
                "engine": "raster",
                "view": "camera",
                "width": 128,
                "height": 128,
                "frame_start": 1.0,
                "frame_end": 5.0,
                "step": 2.0,
                "passes": ["beauty", "object_id", "depth"],
                "outputs": ["frames", "sheet", "gif"],
                "output_dir": anim_dir.to_string_lossy()
            }),
            true,
        )
        .unwrap();
    assert_eq!(anim_out.data["status"], "completed");
    assert_eq!(anim_out.data["completed_frames"], 3);
    assert!(anim_dir.join("manifest.json").exists());
    assert!(anim_dir.join("frames/frame_0001.png").exists());
    assert!(anim_dir.join("frames/frame_0001_object_id.u32").exists());
    assert!(anim_dir.join("preview.gif").exists());

    // Overwrite protection: re-running into non-empty dir without overwrite=true fails
    let overwrite_err = state.execute_tool_with_sync_sequences(
        "render_sequence",
        json!({
            "mode": "animation",
            "width": 128,
            "height": 128,
            "frame_start": 1.0,
            "frame_end": 2.0,
            "output_dir": anim_dir.to_string_lossy()
        }),
        true,
    );
    assert!(overwrite_err.is_err());

    // Turntable synchronous render does not mutate active camera or camera objects
    let cam_before = state.scene.lock().unwrap().data.active_camera.clone();
    let turn_out = state
        .execute_tool_with_sync_sequences(
            "render_sequence",
            json!({
                "mode": "turntable",
                "engine": "raster",
                "width": 128,
                "height": 128,
                "views": 4,
                "outputs": ["frames", "sheet"]
            }),
            true,
        )
        .unwrap();
    assert_eq!(turn_out.data["status"], "completed");
    assert_eq!(turn_out.data["completed_frames"], 4);
    assert_eq!(state.scene.lock().unwrap().data.active_camera, cam_before);

    // Background job + immediate cancel -> reaches terminal state (cancelled or completed) cleanly with valid manifest
    let bg_start = state
        .execute_tool(
            "render_sequence",
            json!({
                "mode": "turntable",
                "engine": "path_tracer",
                "samples": 2,
                "max_bounces": 2,
                "width": 128,
                "height": 128,
                "views": 24,
                "outputs": ["frames"]
            }),
        )
        .unwrap();
    let job_id = bg_start.data["job_id"].as_str().unwrap().to_string();
    // Mutate live scene while job runs — must not panic or corrupt isolated snapshot
    state
        .execute_tool(
            "object_transform",
            json!({"object": "Hero", "location": [9.0, 9.0, 9.0]}),
        )
        .unwrap();
    state
        .execute_tool("cancel_render_job", json!({"job_id": job_id}))
        .unwrap();

    let mut final_status = String::new();
    let mut final_manifest_path = String::new();
    for _ in 0..100 {
        let poll = state
            .execute_tool("get_render_job", json!({"job_id": job_id}))
            .unwrap();
        let st = poll.data["status"].as_str().unwrap().to_string();
        if !matches!(st.as_str(), "queued" | "running") {
            final_status = st;
            final_manifest_path = poll.data["manifest_path"].as_str().unwrap().to_string();
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        matches!(final_status.as_str(), "cancelled" | "completed"),
        "Expected terminal status, got '{final_status}'"
    );
    let partial_manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&final_manifest_path).unwrap()).unwrap();
    assert_eq!(partial_manifest["schema_version"], 1);
    assert_eq!(partial_manifest["status"], final_status);

    let _ = std::fs::remove_dir_all(&anim_dir);
}

#[test]
fn review_regressions_recipe_open_manifest_failure_reservation_and_camera_metadata() {
    // 1. P1: Interactive recipe opening skips render_sequence without unknown-tool errors
    let anim_recipe = include_str!("../../../../examples/sequence_animation.json");
    let turn_recipe = include_str!("../../../../examples/sequence_turntable.json");
    let anim_scene = crate::replay_for_editor(anim_recipe, false).expect("open animation recipe");
    assert!(anim_scene.objects.iter().any(|o| o.name == "HeroCube"));
    let turn_scene = crate::replay_for_editor(turn_recipe, false).expect("open turntable recipe");
    assert!(turn_scene.objects.iter().any(|o| o.name == "SculptTorus"));

    // 2. P1: Manifest write failure marks job failed (never completed)
    let state = EngineState::new();
    state
        .execute_tool(
            "add_primitive",
            json!({"type": "cube", "name": "Box", "size": 1.0}),
        )
        .unwrap();
    let bad_dir = std::env::temp_dir().join(format!("meteor_bad_manifest_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&bad_dir);
    // Create a directory at manifest.json so atomic rename into manifest.json fails
    std::fs::create_dir_all(bad_dir.join("manifest.json")).unwrap();
    let fail_res = state.execute_tool_with_sync_sequences(
        "render_sequence",
        json!({
            "mode": "turntable",
            "width": 128,
            "height": 128,
            "views": 1,
            "outputs": ["frames"],
            "output_dir": bad_dir.to_string_lossy(),
            "overwrite": true
        }),
        true,
    );
    assert!(
        fail_res.is_err(),
        "Unwritable manifest.json must fail the job"
    );
    let _ = std::fs::remove_dir_all(&bad_dir);

    // 3. P2: Sequence frame records include full CameraManifest & backend metadata,
    //    and turntable freezes motion blur by default
    state
        .execute_tool(
            "animation_ops",
            json!({"operation": "insert_keyframe", "target": {"kind": "object_location", "object": "Box"}, "frame": 1.0, "value": [0.0, 0.0, 0.0]}),
        )
        .unwrap();
    state
        .execute_tool(
            "animation_ops",
            json!({"operation": "insert_keyframe", "target": {"kind": "object_location", "object": "Box"}, "frame": 2.0, "value": [5.0, 0.0, 0.0]}),
        )
        .unwrap();
    state
        .execute_tool(
            "set_render_settings",
            json!({"shutter_frames": 1.0, "motion_samples": 4}),
        )
        .unwrap();

    let cam_out = state
        .execute_tool_with_sync_sequences(
            "render_sequence",
            json!({
                "mode": "turntable",
                "engine": "path_tracer",
                "samples": 2,
                "max_bounces": 2,
                "width": 128,
                "height": 128,
                "views": 2,
                "outputs": ["frames"]
            }),
            true,
        )
        .unwrap();
    let manifest_path = cam_out.data["manifest_path"].as_str().unwrap();
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(manifest_path).unwrap()).unwrap();
    let f0 = &manifest["frames"][0];
    assert_eq!(f0["beauty_backend"], "cpu");
    assert_eq!(f0["camera"]["projection"], "perspective");
    assert_eq!(f0["camera"]["view_matrix"].as_array().unwrap().len(), 16);
    assert_eq!(
        f0["camera"]["projection_matrix"].as_array().unwrap().len(),
        16
    );
    assert_eq!(
        f0["camera"]["view_proj_matrix"].as_array().unwrap().len(),
        16
    );
    assert!(f0["camera"]["near"].as_f64().unwrap() > 0.0);
    assert!(f0["camera"]["far"].as_f64().unwrap() > f0["camera"]["near"].as_f64().unwrap());

    // 4. P1: Concurrent destination directory reservation blocks overlapping write to same output_dir
    let shared_dir = std::env::temp_dir().join(format!("meteor_shared_dir_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&shared_dir);
    let job1 = state
        .execute_tool(
            "render_sequence",
            json!({
                "mode": "turntable",
                "engine": "path_tracer",
                "samples": 8,
                "max_bounces": 4,
                "width": 128,
                "height": 128,
                "views": 12,
                "outputs": ["frames"],
                "output_dir": shared_dir.to_string_lossy(),
                "overwrite": true
            }),
        )
        .unwrap();
    let job1_id = job1.data["job_id"].as_str().unwrap().to_string();
    let dup_err = state.execute_tool(
        "render_sequence",
        json!({
            "mode": "turntable",
            "width": 128,
            "height": 128,
            "views": 2,
            "outputs": ["frames"],
            "output_dir": shared_dir.to_string_lossy(),
            "overwrite": true
        }),
    );
    assert!(
        dup_err.is_err(),
        "Second job targeting an actively reserved output_dir must be rejected"
    );
    state
        .execute_tool("cancel_render_job", json!({"job_id": job1_id}))
        .unwrap();
    for _ in 0..100 {
        let poll = state
            .execute_tool("get_render_job", json!({"job_id": job1_id}))
            .unwrap();
        if !matches!(poll.data["status"].as_str(), Some("queued" | "running")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&shared_dir);
}
