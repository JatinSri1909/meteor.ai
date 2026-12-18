use meteor::bmesh::{AttributeDomain, AttributeValue};
use meteor::math::Vec3;
use meteor::modifiers::Modifier;
use meteor::passes::render_diagnostic_passes;
use meteor::primitives::PrimitiveSpec;
use meteor::renderer::{CameraView, RenderOptions, ShadingMode};
use meteor::scene::{GeometryGraph, ParamValue, Scene};
use meteor::studio::RenderPass;
use std::collections::BTreeMap;

fn stair_graph() -> GeometryGraph {
    serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [
                { "id": "steps", "label": "Steps", "default": 12, "min": 1, "max": 128 },
                { "id": "rise", "label": "Rise", "default": 0.18, "min": 0.05, "max": 1.0, "units": "m" },
                { "id": "run", "label": "Run", "default": 0.28, "min": 0.05, "max": 2.0, "units": "m" },
                { "id": "width", "label": "Width", "default": 1.2, "min": 0.2, "max": 10.0, "units": "m" }
            ],
            "nodes": [
                { "id": "in", "kind": "group_input" },
                { "id": "half_rise", "kind": "math", "op": "mul", "b": 0.5 },
                { "id": "half_run", "kind": "math", "op": "mul", "b": 0.5 },
                { "id": "tread_size", "kind": "vector_math", "op": "combine" },
                { "id": "tread_center", "kind": "vector_math", "op": "combine" },
                { "id": "tread", "kind": "box" },
                { "id": "step_offset", "kind": "vector_math", "op": "combine" },
                { "id": "repeat", "kind": "repeat" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "in", "from_socket": "rise", "to_node": "half_rise", "to_socket": "a" },
                { "from_node": "in", "from_socket": "run", "to_node": "half_run", "to_socket": "a" },
                { "from_node": "in", "from_socket": "width", "to_node": "tread_size", "to_socket": "x" },
                { "from_node": "in", "from_socket": "run", "to_node": "tread_size", "to_socket": "y" },
                { "from_node": "in", "from_socket": "rise", "to_node": "tread_size", "to_socket": "z" },
                { "from_node": "half_run", "from_socket": "value", "to_node": "tread_center", "to_socket": "y" },
                { "from_node": "half_rise", "from_socket": "value", "to_node": "tread_center", "to_socket": "z" },
                { "from_node": "tread_size", "from_socket": "vector", "to_node": "tread", "to_socket": "size" },
                { "from_node": "tread_center", "from_socket": "vector", "to_node": "tread", "to_socket": "center" },
                { "from_node": "in", "from_socket": "run", "to_node": "step_offset", "to_socket": "y" },
                { "from_node": "in", "from_socket": "rise", "to_node": "step_offset", "to_socket": "z" },
                { "from_node": "tread", "from_socket": "geometry", "to_node": "repeat", "to_socket": "geometry" },
                { "from_node": "in", "from_socket": "steps", "to_node": "repeat", "to_socket": "count" },
                { "from_node": "step_offset", "from_socket": "vector", "to_node": "repeat", "to_socket": "translation_step" },
                { "from_node": "repeat", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap()
}

#[test]
fn milestone1_reusable_staircase_overrides_bevel_roundtrip_and_cycle_rejection() {
    let mut scene = Scene::new();
    scene
        .set_geometry_graph("StraightStair", stair_graph())
        .unwrap();
    scene.add_primitive(
        Some("EastStair"),
        &PrimitiveSpec::Plane { size: 0.1 },
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    scene.add_primitive(
        Some("WestStair"),
        &PrimitiveSpec::Plane { size: 0.1 },
        [3.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );

    scene
        .bind_geometry_graph("EastStair", Some("StraightStair"), None, Some(true))
        .unwrap();
    let mut west_params = BTreeMap::new();
    west_params.insert("steps".into(), ParamValue::Int(8));
    scene
        .bind_geometry_graph(
            "WestStair",
            Some("StraightStair"),
            Some(west_params),
            Some(true),
        )
        .unwrap();

    // 12 steps * 0.18 rise = 2.16 height; 12 * 0.28 run = 3.36 run
    let east_b = scene.object_world_aabb("EastStair").unwrap();
    let east_size = east_b.max - east_b.min;
    assert!(
        (east_size.z - 2.16).abs() < 1e-3,
        "Expected height 2.16, got {}",
        east_size.z
    );
    assert!(
        (east_size.y - 3.36).abs() < 1e-3,
        "Expected run 3.36, got {}",
        east_size.y
    );
    assert!(
        (east_size.x - 1.2).abs() < 1e-3,
        "Expected width 1.2, got {}",
        east_size.x
    );

    // Independent override on WestStair (8 steps -> height 1.44)
    let west_b = scene.object_world_aabb("WestStair").unwrap();
    assert!(((west_b.max.z - west_b.min.z) - 1.44).abs() < 1e-3);

    // Downstream Bevel modifier runs on top of graph output
    scene
        .find_object_mut("EastStair")
        .unwrap()
        .modifiers
        .push(Modifier::Bevel {
            width: 0.01,
            segments: 1,
            angle_limit_deg: 30.0,
            enabled: true,
        });
    let beveled_faces = scene.evaluated_mesh("EastStair").unwrap().face_ids().len();
    assert!(
        beveled_faces > 12 * 6,
        "Bevel should add faces on top of procedural treads"
    );

    // Save -> reload -> undo parameter change
    let mut upd = BTreeMap::new();
    upd.insert("steps".into(), ParamValue::Int(16));
    scene.set_geometry_parameters("EastStair", upd).unwrap();
    let json_text = meteor::io::json_scene::encode(&scene.data).unwrap();
    let reloaded = meteor::io::json_scene::decode(&json_text).unwrap();
    let mut reloaded_scene = Scene::new();
    reloaded_scene.data = reloaded;
    let reloaded_b = reloaded_scene.object_world_aabb("EastStair").unwrap();
    assert!(((reloaded_b.max.z - reloaded_b.min.z) - 2.88).abs() < 1e-2);

    assert!(scene.undo().is_ok());
    let undone_b = scene.object_world_aabb("EastStair").unwrap();
    assert!(((undone_b.max.z - undone_b.min.z) - 2.16).abs() < 1e-2);

    // Cross-object cycle rejection: ObjA reads ObjB, ObjB tries to read ObjA -> must fail & leave scene unchanged
    scene.add_primitive(
        Some("ObjA"),
        &PrimitiveSpec::Plane { size: 1.0 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    scene.add_primitive(
        Some("ObjB"),
        &PrimitiveSpec::Plane { size: 1.0 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    let read_b: GeometryGraph = serde_json::from_str(
        r#"{"version":1,"nodes":[{"id":"r","kind":"object_input","object":"ObjB"},{"id":"o","kind":"group_output"}],"links":[{"from_node":"r","from_socket":"geometry","to_node":"o","to_socket":"geometry"}]}"#
    ).unwrap();
    let read_a: GeometryGraph = serde_json::from_str(
        r#"{"version":1,"nodes":[{"id":"r","kind":"object_input","object":"ObjA"},{"id":"o","kind":"group_output"}],"links":[{"from_node":"r","from_socket":"geometry","to_node":"o","to_socket":"geometry"}]}"#
    ).unwrap();
    scene.set_geometry_graph("ReadB", read_b).unwrap();
    scene.set_geometry_graph("ReadA", read_a).unwrap();
    scene
        .bind_geometry_graph("ObjA", Some("ReadB"), None, Some(true))
        .unwrap();
    let undo_before = scene.summary().undo_depth;
    let cycle_err = scene.bind_geometry_graph("ObjB", Some("ReadA"), None, Some(true));
    assert!(
        cycle_err.is_err(),
        "Cross-object dependency cycle must be rejected"
    );
    assert_eq!(
        scene.summary().undo_depth,
        undo_before,
        "Rejected edit must not push undo"
    );
    assert!(scene.find_object("ObjB").unwrap().geometry_graph.is_none());
}

#[test]
fn milestone2_named_attributes_split_join_and_procedural_terrain() {
    let mut scene = Scene::new();
    scene.add_primitive(
        Some("Patch"),
        &PrimitiveSpec::Plane { size: 2.0 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    if let Some(meteor::scene::ObjectData::Mesh { mesh }) =
        scene.find_object_mut("Patch").map(|o| &mut o.data)
    {
        let verts = mesh.vert_ids();
        mesh.set_vertex_attribute("weight", verts[0], AttributeValue::Float(0.0))
            .unwrap();
        mesh.set_vertex_attribute("weight", verts[1], AttributeValue::Float(1.0))
            .unwrap();
        mesh.set_vertex_attribute("weight", verts[2], AttributeValue::Float(1.0))
            .unwrap();
        mesh.set_vertex_attribute("weight", verts[3], AttributeValue::Float(0.0))
            .unwrap();
        let fid = mesh.face_ids()[0];
        mesh.set_face_attribute("label", fid, AttributeValue::Int(7))
            .unwrap();

        // Split edge between verts[0] (0.0) and verts[1] (1.0) at t=0.5 -> interpolated weight == 0.5
        let eid = mesh.find_edge(verts[0], verts[1]).unwrap();
        let (mid_v, _, _) = mesh.split_edge(eid, 0.5).unwrap();
        let w = mesh
            .get_attribute("weight", AttributeDomain::Vertex)
            .unwrap()
            .get(mid_v.0 as usize);
        assert_eq!(w, AttributeValue::Float(0.5));

        // Join a copy -> preserves vertex weights, face labels, and UVs
        let copy = mesh.clone();
        mesh.append_bmesh_with_attributes(&copy, None).unwrap();
        let fids = mesh.face_ids();
        assert_eq!(fids.len(), 2);
        let label_layer = mesh.get_attribute("label", AttributeDomain::Face).unwrap();
        assert_eq!(label_layer.get(fids[0].0 as usize), AttributeValue::Int(7));
        assert_eq!(label_layer.get(fids[1].0 as usize), AttributeValue::Int(7));
    }

    // Procedural terrain: Grid + Noise + SetPosition -> repeatable vertices & finite normals
    let terrain_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "nodes": [
                { "id": "g", "kind": "grid", "size_x": 8.0, "size_y": 8.0, "subdivisions_x": 8, "subdivisions_y": 8 },
                { "id": "n", "kind": "noise", "scale": 0.4, "octaves": 3, "seed": 11, "world_space": false },
                { "id": "off", "kind": "vector_math", "op": "combine" },
                { "id": "setp", "kind": "set_position" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "n", "from_socket": "value", "to_node": "off", "to_socket": "z" },
                { "from_node": "g", "from_socket": "geometry", "to_node": "setp", "to_socket": "geometry" },
                { "from_node": "off", "from_socket": "vector", "to_node": "setp", "to_socket": "offset" },
                { "from_node": "setp", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene
        .set_geometry_graph("TerrainGraph", terrain_graph.clone())
        .unwrap();
    scene.add_primitive(
        Some("Terrain"),
        &PrimitiveSpec::Plane { size: 0.1 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    scene
        .bind_geometry_graph("Terrain", Some("TerrainGraph"), None, Some(true))
        .unwrap();

    let mut scene2 = Scene::new();
    scene2
        .set_geometry_graph("TerrainGraph", terrain_graph)
        .unwrap();
    scene2.add_primitive(
        Some("Terrain"),
        &PrimitiveSpec::Plane { size: 0.1 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    scene2
        .bind_geometry_graph("Terrain", Some("TerrainGraph"), None, Some(true))
        .unwrap();

    let bm1 = scene.evaluated_mesh("Terrain").unwrap();
    let bm2 = scene2.evaluated_mesh("Terrain").unwrap();
    assert_eq!(bm1.vert_ids().len(), 81);
    let mut z_min = f32::INFINITY;
    let mut z_max = f32::NEG_INFINITY;
    for vid in bm1.vert_ids() {
        let v1 = bm1.vert(vid).unwrap();
        let v2 = bm2.vert(vid).unwrap();
        assert_eq!(v1.pos, v2.pos, "Seeded terrain must be repeatable");
        assert!(v1.normal.x.is_finite() && v1.normal.y.is_finite() && v1.normal.z.is_finite());
        z_min = z_min.min(v1.pos.z);
        z_max = z_max.max(v1.pos.z);
    }
    assert!(
        z_max > z_min + 0.05,
        "Noise displacement should produce relief"
    );
}

#[test]
fn milestone3_curve_sweep_trim_and_cache_isolation() {
    let mut scene = Scene::new();
    let curve = meteor::curves::CurveObject::from_control_points(
        &[
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ],
        true,
        0.1,
        meteor::curves::BevelProfile::default(),
    )
    .unwrap();
    scene
        .add_curve(Some("TrimPath"), curve, [0.0; 3], [0.0; 3], [1.0; 3])
        .unwrap();

    let trim_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "nodes": [
                { "id": "c", "kind": "curve_input", "object": "TrimPath" },
                { "id": "p", "kind": "profile", "shape": "custom", "width": 0.15, "height": 0.2, "points": [[-1,-1],[1,-1],[0.5,0.5],[-1,1]] },
                { "id": "s", "kind": "curve_to_mesh", "resolution": 8, "radius": 1.0, "cap_ends": true },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "c", "from_socket": "curve", "to_node": "s", "to_socket": "curve" },
                { "from_node": "p", "from_socket": "profile", "to_node": "s", "to_socket": "profile" },
                { "from_node": "s", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("TrimGraph", trim_graph).unwrap();
    scene.add_primitive(
        Some("TrimA"),
        &PrimitiveSpec::Plane { size: 0.1 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    scene
        .bind_geometry_graph("TrimA", Some("TrimGraph"), None, Some(true))
        .unwrap();

    let aabb_before = scene.object_world_aabb("TrimA").unwrap();
    assert!(scene.evaluated_mesh("TrimA").unwrap().face_ids().len() > 20);

    // Move a Bézier control point on TrimPath -> TrimA updates automatically
    if let Some(meteor::scene::ObjectData::Curve { curve }) =
        scene.find_object_mut("TrimPath").map(|o| &mut o.data)
    {
        curve.points[1].co[0] = 4.0;
    }
    let aabb_after = scene.object_world_aabb("TrimA").unwrap();
    assert!(
        aabb_after.max.x > aabb_before.max.x + 1.5,
        "Moving curve handle must refresh trim geometry"
    );
}

#[test]
fn milestone4_5_field_scatter_proximity_exclusion_scale_invariance_diagnostics_and_bake() {
    let mut scene = Scene::new();
    scene.add_primitive(
        Some("Ground"),
        &PrimitiveSpec::Grid {
            size: 10.0,
            x_subdivisions: 12,
            y_subdivisions: 12,
        },
        [0.0, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene.add_primitive(
        Some("PathBlock"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 0.0, 0.0],
        [0.0; 3],
        [1.0, 10.0, 0.2],
    );
    scene.add_primitive(
        Some("Pine"),
        &PrimitiveSpec::Cone {
            vertices: 8,
            radius1: 0.3,
            radius2: 0.0,
            depth: 1.0,
            cap_ends: true,
        },
        [12.0, 0.0, 0.5],
        [0.0; 3],
        [1.0; 3],
    );

    let scatter_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [
                { "id": "count", "label": "Count", "default": 24, "min": 0, "max": 200 },
                { "id": "clearance", "label": "Clearance", "default": 1.0, "min": 0.0, "max": 5.0 },
                { "id": "scale_max", "label": "Scale Max", "default": 1.2, "min": 0.1, "max": 4.0 }
            ],
            "nodes": [
                { "id": "in", "kind": "group_input" },
                { "id": "g", "kind": "object_input", "object": "Ground" },
                { "id": "prox", "kind": "proximity", "target": "PathBlock" },
                { "id": "ok", "kind": "compare", "op": "gt" },
                { "id": "dist", "kind": "distribute_points_on_faces", "seed": 7, "allow_partial": true },
                { "id": "inst", "kind": "instance_on_points", "source": "Pine", "scale_min": 0.8, "random_yaw": true, "seed": 7 },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "prox", "from_socket": "value", "to_node": "ok", "to_socket": "a" },
                { "from_node": "in", "from_socket": "clearance", "to_node": "ok", "to_socket": "b" },
                { "from_node": "g", "from_socket": "geometry", "to_node": "dist", "to_socket": "geometry" },
                { "from_node": "ok", "from_socket": "selection", "to_node": "dist", "to_socket": "selection" },
                { "from_node": "in", "from_socket": "count", "to_node": "dist", "to_socket": "count" },
                { "from_node": "dist", "from_socket": "points", "to_node": "inst", "to_socket": "points" },
                { "from_node": "in", "from_socket": "scale_max", "to_node": "inst", "to_socket": "scale_max" },
                { "from_node": "inst", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("Foliage", scatter_graph).unwrap();
    scene.add_primitive(
        Some("Forest"),
        &PrimitiveSpec::Plane { size: 0.1 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    scene
        .bind_geometry_graph("Forest", Some("Foliage"), None, Some(true))
        .unwrap();

    let insts_before = scene.generated_instances("Forest");
    assert_eq!(insts_before.len(), 24);
    // Hard proximity exclusion: PathBlock spans x in [-0.5, 0.5], clearance 1.0 -> |x| > 1.49
    for inst in &insts_before {
        let pos = Vec3::new(
            inst.transform[3][0],
            inst.transform[3][1],
            inst.transform[3][2],
        );
        assert!(
            pos.x.abs() > 1.45,
            "Accepted placement at x={} violated path clearance",
            pos.x
        );
    }

    // Scale-only change MUST preserve exact placement positions
    let mut s_upd = BTreeMap::new();
    s_upd.insert("scale_max".into(), ParamValue::Float(2.5));
    scene.set_geometry_parameters("Forest", s_upd).unwrap();
    let insts_after = scene.generated_instances("Forest");
    assert_eq!(insts_after.len(), insts_before.len());
    let mut any_scale_changed = false;
    for (a, b) in insts_before.iter().zip(&insts_after) {
        assert_eq!(
            a.transform[3], b.transform[3],
            "Scale-only change must preserve positions"
        );
        let len_a = Vec3::new(a.transform[0][0], a.transform[0][1], a.transform[0][2]).length();
        let len_b = Vec3::new(b.transform[0][0], b.transform[0][1], b.transform[0][2]).length();
        if (len_b - len_a).abs() > 1e-3 {
            any_scale_changed = true;
        }
    }
    assert!(
        any_scale_changed,
        "Raising scale_max from 1.2 to 2.5 must actually change instance scales"
    );

    // Instance-only host has valid world AABB, diagnostic object_id visibility, OBJ export, and baking
    assert!(scene.object_world_aabb("Forest").is_some());
    let diag = render_diagnostic_passes(
        &scene,
        &RenderOptions {
            view: CameraView::Top,
            shading: ShadingMode::Solid,
            width: 128,
            height: 128,
            ..RenderOptions::default()
        },
        &[RenderPass::ObjectId],
        None,
    )
    .unwrap();
    let forest_id = diag.objects.iter().find(|o| o.name == "Forest").unwrap().id;
    let forest_px = diag
        .object_id
        .as_ref()
        .unwrap()
        .iter()
        .filter(|&&id| id == forest_id)
        .count();
    assert!(
        forest_px > 0,
        "Instance-only procedural host must appear in diagnostic object_id pass"
    );

    let obj_out = meteor::io::export_obj_string(&scene);
    assert!(
        obj_out.contains("o Forest\n"),
        "OBJ export must include procedural host Forest"
    );
    let mut obj_reimport = Scene::new();
    let imported_names =
        meteor::io::import_obj_into_scene(&mut obj_reimport, &obj_out, "Imported").unwrap();
    assert!(
        imported_names.iter().any(|n| n == "Forest"),
        "Re-imported OBJ must contain Forest"
    );
    assert!(
        obj_reimport
            .evaluated_mesh("Forest")
            .unwrap()
            .face_ids()
            .len()
            > 24,
        "Re-imported OBJ Forest must contain realized instance geometry"
    );

    let baked = scene
        .bake_geometry_graph("Forest", "mesh", Some("ForestBaked"))
        .unwrap();
    assert_eq!(baked, vec!["ForestBaked"]);
    assert!(
        scene
            .find_object("Forest")
            .unwrap()
            .geometry_graph
            .is_some(),
        "Original host preserved after bake"
    );
    assert!(
        scene
            .evaluated_mesh("ForestBaked")
            .unwrap()
            .face_ids()
            .len()
            > 24
    );
}

fn add_prim(scene: &mut Scene, name: &str, spec: PrimitiveSpec) {
    scene.add_primitive(
        Some(name),
        &spec,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
}

fn build_forest_scene(hide_prototype: bool) -> Scene {
    let mut scene = Scene::new();
    add_prim(
        &mut scene,
        "Ground",
        PrimitiveSpec::Grid {
            size: 16.0,
            x_subdivisions: 8,
            y_subdivisions: 8,
        },
    );
    add_prim(&mut scene, "TreeProto", PrimitiveSpec::Cube { size: 0.8 });
    if hide_prototype {
        scene.find_object_mut("TreeProto").unwrap().visible = false;
    }
    add_prim(&mut scene, "Forest", PrimitiveSpec::Cube { size: 0.1 });
    let graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [
                { "id": "count", "label": "Count", "default": 16, "min": 1, "max": 200 },
                { "id": "seed", "label": "Seed", "default": 7, "min": 0, "max": 9999 },
                { "id": "scale_min", "label": "Scale Min", "default": 0.7, "min": 0.1, "max": 5.0 },
                { "id": "scale_max", "label": "Scale Max", "default": 1.3, "min": 0.1, "max": 5.0 }
            ],
            "nodes": [
                { "id": "in", "kind": "group_input" },
                { "id": "ground", "kind": "object_input", "object": "Ground" },
                { "id": "pts", "kind": "distribute_points_on_faces", "min_distance": 0.8 },
                { "id": "inst", "kind": "instance_on_points", "source": "TreeProto", "align_normal": true },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "ground", "from_socket": "geometry", "to_node": "pts", "to_socket": "geometry" },
                { "from_node": "in", "from_socket": "count", "to_node": "pts", "to_socket": "count" },
                { "from_node": "in", "from_socket": "seed", "to_node": "pts", "to_socket": "seed" },
                { "from_node": "pts", "from_socket": "points", "to_node": "inst", "to_socket": "points" },
                { "from_node": "in", "from_socket": "scale_min", "to_node": "inst", "to_socket": "scale_min" },
                { "from_node": "in", "from_socket": "scale_max", "to_node": "inst", "to_socket": "scale_max" },
                { "from_node": "inst", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("ForestGraph", graph).unwrap();
    scene
        .bind_geometry_graph("Forest", Some("ForestGraph"), None, Some(true))
        .unwrap();
    scene
}

#[test]
fn regression_glb_export_preserves_procedural_instances_and_hidden_prototype() {
    let scene = build_forest_scene(true);
    let insts = scene.generated_instances("Forest");
    assert_eq!(insts.len(), 16);
    let expected_aabb = scene.object_world_aabb("Forest").unwrap();

    let glb_bytes = meteor::io::export_glb_bytes(&scene).unwrap();
    let mut imported = Scene::new();
    let (names, _clips) = meteor::io::import_glb_into_scene(&mut imported, &glb_bytes).unwrap();

    let inst_names: Vec<&String> = names
        .iter()
        .filter(|n| n.starts_with("Forest_inst_"))
        .collect();
    assert_eq!(
        inst_names.len(),
        16,
        "GLB export/reimport must preserve all 16 procedural instances even when prototype is hidden"
    );

    let mut imported_min = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
    let mut imported_max = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for name in inst_names {
        let b = imported
            .object_world_aabb(name)
            .expect("reimported instance must have bounds");
        imported_min = imported_min.min(b.min);
        imported_max = imported_max.max(b.max);
    }
    assert!(
        (imported_min - expected_aabb.min).length() < 0.05,
        "Reimported min {:?} should match expected {:?}",
        imported_min,
        expected_aabb.min
    );
    assert!(
        (imported_max - expected_aabb.max).length() < 0.05,
        "Reimported max {:?} should match expected {:?}",
        imported_max,
        expected_aabb.max
    );
}

#[test]
fn regression_bake_mesh_preserves_distinct_host_and_source_materials() {
    let mut scene = Scene::new();
    add_prim(
        &mut scene,
        "Ground",
        PrimitiveSpec::Grid {
            size: 10.0,
            x_subdivisions: 4,
            y_subdivisions: 4,
        },
    );
    add_prim(&mut scene, "Pine", PrimitiveSpec::Cube { size: 0.6 });
    add_prim(&mut scene, "Grove", PrimitiveSpec::Cube { size: 0.1 });

    scene.set_material(
        "GroveMat",
        Some([0.8, 0.2, 0.1, 1.0]),
        Some(0.0),
        Some(0.5),
        None,
    );
    scene.set_material(
        "PineMat",
        Some([0.1, 0.7, 0.2, 1.0]),
        Some(0.0),
        Some(0.6),
        None,
    );
    scene.find_object_mut("Grove").unwrap().materials = vec!["GroveMat".into()];
    scene.find_object_mut("Pine").unwrap().materials = vec!["PineMat".into()];

    let graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "ground", "kind": "object_input", "object": "Ground" },
                { "id": "pts", "kind": "distribute_points_on_faces", "count": 4, "seed": 11 },
                { "id": "inst", "kind": "instance_on_points", "source": "Pine" },
                { "id": "join", "kind": "join_geometry" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "ground", "from_socket": "geometry", "to_node": "join", "to_socket": "a" },
                { "from_node": "ground", "from_socket": "geometry", "to_node": "pts", "to_socket": "geometry" },
                { "from_node": "pts", "from_socket": "points", "to_node": "inst", "to_socket": "points" },
                { "from_node": "inst", "from_socket": "geometry", "to_node": "join", "to_socket": "b" },
                { "from_node": "join", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("GroveGraph", graph).unwrap();
    scene
        .bind_geometry_graph("Grove", Some("GroveGraph"), None, Some(true))
        .unwrap();

    let baked_names = scene
        .bake_geometry_graph("Grove", "mesh", Some("GroveBaked"))
        .unwrap();
    assert_eq!(baked_names, vec!["GroveBaked"]);

    let baked_obj = scene.find_object("GroveBaked").unwrap();
    assert!(
        baked_obj.materials.len() >= 2,
        "Baked mesh must preserve distinct host and instance source materials (got {})",
        baked_obj.materials.len()
    );
    let baked_mesh = scene.evaluated_mesh("GroveBaked").unwrap();
    let used_mats: std::collections::HashSet<usize> = baked_mesh
        .faces
        .iter()
        .flatten()
        .map(|f| f.material_index)
        .collect();
    assert!(
        used_mats.len() >= 2,
        "Baked faces must reference both host and instance material slots (got {:?})",
        used_mats
    );
}

#[test]
fn regression_linked_instance_evaluates_downstream_modifiers() {
    let mut scene = Scene::new();
    add_prim(&mut scene, "BaseCube", PrimitiveSpec::Cube { size: 1.0 });
    let base_faces = scene.evaluated_mesh("BaseCube").unwrap().face_ids().len();

    let mut inst_obj = meteor::scene::placement::instance(&scene, "BaseCube").unwrap();
    inst_obj.name = "BeveledInst".into();
    inst_obj.modifiers.push(Modifier::Bevel {
        width: 0.1,
        segments: 2,
        angle_limit_deg: 30.0,
        enabled: true,
    });
    scene.data.objects.push(inst_obj);

    let inst_faces = scene
        .evaluated_mesh("BeveledInst")
        .unwrap()
        .face_ids()
        .len();
    assert!(
        inst_faces > base_faces,
        "Linked instance with Bevel modifier must have more faces than base ({} vs {})",
        inst_faces,
        base_faces
    );
}

#[test]
fn regression_failed_graph_propagates_error_across_eval_bake_export_render_and_viewport() {
    let mut scene = Scene::new();
    add_prim(&mut scene, "TempTarget", PrimitiveSpec::Cube { size: 1.0 });
    add_prim(&mut scene, "Broken", PrimitiveSpec::Cube { size: 1.0 });
    let bad_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "missing", "kind": "object_input", "object": "TempTarget" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "missing", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("BadGraph", bad_graph).unwrap();
    scene
        .bind_geometry_graph("Broken", Some("BadGraph"), None, Some(true))
        .unwrap();
    scene.delete_object("TempTarget").unwrap();

    assert!(scene.evaluated_geometry_checked("Broken").is_err());
    assert!(scene.geometry_graph_error("Broken").is_some());
    assert!(scene.check_procedural_errors().is_err());
    assert_eq!(
        scene.evaluated_mesh("Broken").unwrap().face_ids().len(),
        0,
        "Failed graph must NOT silently fall back to placeholder cube"
    );
    assert!(scene
        .bake_geometry_graph("Broken", "mesh", Some("BrokenBake"))
        .is_err());
    assert!(meteor::io::export_glb_bytes(&scene).is_err());

    let opts = RenderOptions {
        view: CameraView::Front,
        shading: ShadingMode::Solid,
        width: 64,
        height: 64,
        ..RenderOptions::default()
    };
    assert!(render_diagnostic_passes(&scene, &opts, &[RenderPass::Beauty], None).is_err());
    assert!(meteor::renderer::render_path_traced_cancellable(
        &scene,
        &opts,
        meteor::renderer::PathTraceOptions::default(),
        None
    )
    .is_err());

    let payload = scene.to_viewport_payload();
    let vp_obj = payload
        .objects
        .iter()
        .find(|o| o.name == "Broken")
        .expect("Broken object in viewport payload");
    assert!(
        vp_obj.geometry_graph_error.is_some(),
        "Viewport payload must expose geometry_graph_error"
    );
}

#[test]
fn regression_parameter_edit_targeted_cache_invalidation() {
    let mut scene = Scene::new();
    scene
        .set_geometry_graph("StraightStair", stair_graph())
        .unwrap();
    add_prim(&mut scene, "StairA", PrimitiveSpec::Cube { size: 0.1 });
    add_prim(&mut scene, "StairB", PrimitiveSpec::Cube { size: 0.1 });
    scene
        .bind_geometry_graph("StairA", Some("StraightStair"), None, Some(true))
        .unwrap();
    scene
        .bind_geometry_graph("StairB", Some("StraightStair"), None, Some(true))
        .unwrap();

    let render_a_before = scene.render_mesh("StairA").unwrap();
    let render_b_before = scene.render_mesh("StairB").unwrap();

    let mut params = BTreeMap::new();
    params.insert("steps".into(), ParamValue::Int(6));
    scene.set_geometry_parameters("StairA", params).unwrap();

    let render_a_after = scene.render_mesh("StairA").unwrap();
    let render_b_after = scene.render_mesh("StairB").unwrap();

    assert!(
        !std::sync::Arc::ptr_eq(&render_a_before, &render_a_after),
        "Modified object StairA must be re-evaluated"
    );
    assert!(
        std::sync::Arc::ptr_eq(&render_b_before, &render_b_after),
        "Unrelated object StairB must retain its cached Arc<RenderMesh>"
    );
}

#[test]
fn regression_transitive_dependency_invalidation_chain() {
    let mut scene = Scene::new();
    add_prim(
        &mut scene,
        "Terrain",
        PrimitiveSpec::Grid {
            size: 8.0,
            x_subdivisions: 4,
            y_subdivisions: 4,
        },
    );
    add_prim(
        &mut scene,
        "ScatterSurface",
        PrimitiveSpec::Cube { size: 0.1 },
    );
    add_prim(&mut scene, "Tree", PrimitiveSpec::Cube { size: 0.5 });
    add_prim(&mut scene, "Forest", PrimitiveSpec::Cube { size: 0.1 });

    let surface_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "src", "kind": "object_input", "object": "Terrain" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "src", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    let forest_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "surf", "kind": "object_input", "object": "ScatterSurface" },
                { "id": "pts", "kind": "distribute_points_on_faces", "count": 6, "seed": 5 },
                { "id": "inst", "kind": "instance_on_points", "source": "Tree" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "surf", "from_socket": "geometry", "to_node": "pts", "to_socket": "geometry" },
                { "from_node": "pts", "from_socket": "points", "to_node": "inst", "to_socket": "points" },
                { "from_node": "inst", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene
        .set_geometry_graph("SurfaceGraph", surface_graph)
        .unwrap();
    scene
        .set_geometry_graph("ForestGraph", forest_graph)
        .unwrap();
    scene
        .bind_geometry_graph("ScatterSurface", Some("SurfaceGraph"), None, Some(true))
        .unwrap();
    scene
        .bind_geometry_graph("Forest", Some("ForestGraph"), None, Some(true))
        .unwrap();

    let z_before = scene.generated_instances("Forest")[0].transform[3][2];
    scene.find_object_mut("Terrain").unwrap().location = [0.0, 0.0, 5.0];
    let z_after = scene.generated_instances("Forest")[0].transform[3][2];

    assert!(
        (z_after - z_before - 5.0).abs() < 1e-3,
        "Transitive Terrain -> ScatterSurface -> Forest change must move instances by +5.0 (got {} -> {})",
        z_before,
        z_after
    );
}

#[test]
fn regression_legacy_uv_coordinates_preserved_during_mesh_join() {
    let mut legacy = meteor::primitives::create_primitive(&PrimitiveSpec::Cube { size: 1.0 });
    for l in legacy.loops.iter_mut().flatten() {
        l.uv = meteor::math::Vec2::new(0.25, 0.75);
        l.has_uv = false;
    }
    let mut target = meteor::bmesh::BMesh::new();
    target.append_bmesh_with_attributes(&legacy, None).unwrap();

    assert!(!target.face_ids().is_empty());
    for fid in target.face_ids() {
        assert!(
            target.face_has_valid_uvs(fid),
            "Joined face from legacy nonzero UVs must report valid UVs"
        );
    }
    let any_uv = target
        .loops
        .iter()
        .flatten()
        .any(|l| (l.uv.x - 0.25).abs() < 1e-5 && (l.uv.y - 0.75).abs() < 1e-5);
    assert!(any_uv, "Legacy nonzero UVs must survive mesh joining");
}

#[test]
fn regression_atomic_instance_materialization_rejects_existing_collection_and_clean_undo() {
    let mut scene = build_forest_scene(false);
    scene
        .data
        .collections
        .insert("ExistingCol".into(), Default::default());
    let obj_count_before = scene.data.objects.len();

    let err = scene.bake_geometry_graph("Forest", "instances", Some("ExistingCol"));
    assert!(
        err.is_err(),
        "Materializing instances into an existing collection must fail"
    );
    assert_eq!(
        scene.data.objects.len(),
        obj_count_before,
        "Failed materialization must not mutate scene objects"
    );

    let created = scene
        .bake_geometry_graph("Forest", "instances", Some("FreshCol"))
        .unwrap();
    assert_eq!(created.len(), 16);
    assert!(scene.data.collections.contains_key("FreshCol"));
    assert_eq!(scene.data.objects.len(), obj_count_before + 16);

    scene.undo().unwrap();
    assert_eq!(
        scene.data.objects.len(),
        obj_count_before,
        "Undo must cleanly revert all materialized instances"
    );
    assert!(
        !scene.data.collections.contains_key("FreshCol"),
        "Undo must cleanly remove materialized collection"
    );
}

#[test]
fn regression_curve_sweep_validation_and_cache_isolation() {
    let mut scene = Scene::new();
    add_prim(&mut scene, "Unrelated", PrimitiveSpec::Cube { size: 1.0 });
    let unrelated_before = scene.render_mesh("Unrelated").unwrap();

    let curve = meteor::curves::CurveObject::from_control_points(
        &[[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        false,
        0.1,
        meteor::curves::BevelProfile::default(),
    )
    .unwrap();
    scene
        .add_curve(Some("TempCurve"), curve, [0.0; 3], [0.0; 3], [1.0; 3])
        .unwrap();
    add_prim(&mut scene, "Trim", PrimitiveSpec::Cube { size: 0.1 });
    let bad_sweep: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "path", "kind": "curve_input", "object": "TempCurve" },
                { "id": "prof", "kind": "profile", "shape": "circle", "width": 0.2, "height": 0.2 },
                { "id": "sweep", "kind": "curve_to_mesh" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "path", "from_socket": "curve", "to_node": "sweep", "to_socket": "curve" },
                { "from_node": "prof", "from_socket": "profile", "to_node": "sweep", "to_socket": "profile" },
                { "from_node": "sweep", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("BadSweep", bad_sweep).unwrap();
    scene
        .bind_geometry_graph("Trim", Some("BadSweep"), None, Some(true))
        .unwrap();
    assert!(scene.evaluated_geometry_checked("Trim").is_ok());
    scene.delete_object("TempCurve").unwrap();

    assert!(scene.evaluated_geometry_checked("Trim").is_err());
    let unrelated_after = scene.render_mesh("Unrelated").unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&unrelated_before, &unrelated_after),
        "Binding or failing a sweep graph on Trim must not evict unrelated cached objects"
    );
}

#[test]
fn regression_field_driven_instancing_determinism_and_seed_variation() {
    let mut scene = build_forest_scene(false);
    let scene_fresh = build_forest_scene(false);
    let run1 = scene.generated_instances("Forest");
    let run2 = scene_fresh.generated_instances("Forest");
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(&run2) {
        assert_eq!(a.transform, b.transform, "Same seed must be deterministic");
    }

    let mut params = BTreeMap::new();
    params.insert("seed".into(), ParamValue::Int(99));
    scene.set_geometry_parameters("Forest", params).unwrap();
    let run3 = scene.generated_instances("Forest");
    assert_eq!(run3.len(), run1.len());
    let any_moved = run1
        .iter()
        .zip(&run3)
        .any(|(a, b)| a.transform[3] != b.transform[3]);
    assert!(any_moved, "Different seed must change scattered placements");
}

#[test]
fn regression_subgraph_update_invalidates_parent_dependents_only() {
    let mut scene = Scene::new();
    scene
        .set_geometry_graph("UnrelatedGraph", stair_graph())
        .unwrap();
    add_prim(&mut scene, "Bystander", PrimitiveSpec::Cube { size: 0.1 });
    scene
        .bind_geometry_graph("Bystander", Some("UnrelatedGraph"), None, Some(true))
        .unwrap();
    let bystander_before = scene.render_mesh("Bystander").unwrap();

    let child_v1: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "b", "kind": "box", "size": [1.0, 1.0, 1.0] },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "b", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    let parent_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "sub", "kind": "group_reference", "graph": "ChildBox" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "sub", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("ChildBox", child_v1).unwrap();
    scene
        .set_geometry_graph("ParentGraph", parent_graph)
        .unwrap();
    add_prim(&mut scene, "Host", PrimitiveSpec::Cube { size: 0.1 });
    scene
        .bind_geometry_graph("Host", Some("ParentGraph"), None, Some(true))
        .unwrap();

    let aabb_before = scene.object_world_aabb("Host").unwrap();
    assert!((aabb_before.size().x - 1.0).abs() < 1e-3);

    let child_v2: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "b", "kind": "box", "size": [3.0, 1.0, 1.0] },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "b", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("ChildBox", child_v2).unwrap();

    let aabb_after = scene.object_world_aabb("Host").unwrap();
    assert!(
        (aabb_after.size().x - 3.0).abs() < 1e-3,
        "Updating child subgraph must invalidate parent host (got width {})",
        aabb_after.size().x
    );
    let bystander_after = scene.render_mesh("Bystander").unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&bystander_before, &bystander_after),
        "Updating ChildBox must not evict unrelated Bystander"
    );
}

#[test]
fn failed_graph_rejected_by_raster_and_obj_export() {
    let mut scene = Scene::new();
    add_prim(&mut scene, "TempTarget", PrimitiveSpec::Cube { size: 1.0 });
    add_prim(&mut scene, "Broken", PrimitiveSpec::Cube { size: 1.0 });
    let bad_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "missing", "kind": "object_input", "object": "TempTarget" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "missing", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("BadGraph", bad_graph).unwrap();
    scene
        .bind_geometry_graph("Broken", Some("BadGraph"), None, Some(true))
        .unwrap();
    scene.delete_object("TempTarget").unwrap();

    let opts = RenderOptions {
        view: CameraView::Front,
        shading: ShadingMode::Solid,
        width: 128,
        height: 128,
        ..RenderOptions::default()
    };
    assert!(
        meteor::renderer::render_scene_png_checked(&scene, &opts).is_err(),
        "Checked raster renderer must reject scenes with failed geometry graphs"
    );
    assert!(
        meteor::io::export_obj_string_checked(&scene).is_err(),
        "Checked OBJ export must reject scenes with failed geometry graphs"
    );
}

#[test]
fn realize_instances_preserves_source_material_slots() {
    let mut scene = Scene::new();
    add_prim(
        &mut scene,
        "Ground",
        PrimitiveSpec::Grid {
            size: 10.0,
            x_subdivisions: 4,
            y_subdivisions: 4,
        },
    );
    add_prim(&mut scene, "Pine", PrimitiveSpec::Cube { size: 0.6 });
    add_prim(&mut scene, "Grove", PrimitiveSpec::Cube { size: 0.1 });

    scene.set_material(
        "GroveMat",
        Some([0.8, 0.2, 0.1, 1.0]),
        Some(0.0),
        Some(0.5),
        None,
    );
    scene.set_material(
        "PineMat",
        Some([0.1, 0.7, 0.2, 1.0]),
        Some(0.0),
        Some(0.6),
        None,
    );
    scene.find_object_mut("Grove").unwrap().materials = vec!["GroveMat".into()];
    scene.find_object_mut("Pine").unwrap().materials = vec!["PineMat".into()];

    let graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "ground", "kind": "object_input", "object": "Ground" },
                { "id": "pts", "kind": "distribute_points_on_faces", "count": 4, "seed": 11 },
                { "id": "inst", "kind": "instance_on_points", "source": "Pine" },
                { "id": "join", "kind": "join_geometry" },
                { "id": "realize", "kind": "realize_instances" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "ground", "from_socket": "geometry", "to_node": "join", "to_socket": "a" },
                { "from_node": "ground", "from_socket": "geometry", "to_node": "pts", "to_socket": "geometry" },
                { "from_node": "pts", "from_socket": "points", "to_node": "inst", "to_socket": "points" },
                { "from_node": "inst", "from_socket": "geometry", "to_node": "join", "to_socket": "b" },
                { "from_node": "join", "from_socket": "geometry", "to_node": "realize", "to_socket": "geometry" },
                { "from_node": "realize", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("RealizedGrove", graph).unwrap();
    scene
        .bind_geometry_graph("Grove", Some("RealizedGrove"), None, Some(true))
        .unwrap();

    let eval = scene.evaluated_geometry_checked("Grove").unwrap();
    assert!(
        eval.instances.is_empty(),
        "RealizeInstances should flatten instances"
    );
    assert_eq!(
        eval.materials,
        vec!["GroveMat".to_string(), "PineMat".to_string()],
        "RealizeInstances must preserve both host and source material slots"
    );
    assert_eq!(
        scene.evaluated_materials("Grove"),
        vec!["GroveMat".to_string(), "PineMat".to_string()]
    );
    let used_slots: std::collections::HashSet<usize> = eval
        .mesh
        .faces
        .iter()
        .flatten()
        .map(|f| f.material_index)
        .collect();
    assert!(
        used_slots.contains(&0) && used_slots.contains(&1),
        "Realized faces must reference both host (0) and source (1) material slots (got {:?})",
        used_slots
    );

    let payload = scene.to_viewport_payload();
    let vp_grove = payload.objects.iter().find(|o| o.name == "Grove").unwrap();
    assert_eq!(
        vp_grove.materials.len(),
        2,
        "Viewport payload must expose realized material table"
    );
}

#[test]
fn graph_definition_edit_preserves_unrelated_graph_cache() {
    let mut scene = Scene::new();
    let box_graph = |width: f32| -> GeometryGraph {
        serde_json::from_str(&format!(
            r#"{{
                "version": 1,
                "parameters": [],
                "nodes": [
                    {{ "id": "b", "kind": "box", "size": [{width}, 1.0, 1.0] }},
                    {{ "id": "out", "kind": "group_output" }}
                ],
                "links": [
                    {{ "from_node": "b", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }}
                ]
            }}"#
        ))
        .unwrap()
    };

    scene.set_geometry_graph("GraphA", box_graph(1.0)).unwrap();
    scene.set_geometry_graph("GraphB", box_graph(2.0)).unwrap();
    add_prim(&mut scene, "HostA", PrimitiveSpec::Cube { size: 0.1 });
    add_prim(&mut scene, "HostB", PrimitiveSpec::Cube { size: 0.1 });
    scene
        .bind_geometry_graph("HostA", Some("GraphA"), None, Some(true))
        .unwrap();
    scene
        .bind_geometry_graph("HostB", Some("GraphB"), None, Some(true))
        .unwrap();

    let mesh_a_before = scene.render_mesh("HostA").unwrap();
    let mesh_b_before = scene.render_mesh("HostB").unwrap();

    // Editing GraphA must invalidate HostA while keeping HostB's cached Arc<RenderMesh>
    scene.set_geometry_graph("GraphA", box_graph(4.0)).unwrap();

    let mesh_a_after = scene.render_mesh("HostA").unwrap();
    let mesh_b_after = scene.render_mesh("HostB").unwrap();
    assert!(
        !std::sync::Arc::ptr_eq(&mesh_a_before, &mesh_a_after),
        "HostA must re-evaluate after GraphA is edited"
    );
    assert!(
        std::sync::Arc::ptr_eq(&mesh_b_before, &mesh_b_after),
        "Unrelated procedural host HostB must retain its cached Arc<RenderMesh>"
    );
}

#[test]
fn compiled_graph_cache_discards_obsolete_revisions() {
    let mut scene = Scene::new();
    let box_graph = |width: f32| -> GeometryGraph {
        serde_json::from_str(&format!(
            r#"{{
                "version": 1,
                "parameters": [],
                "nodes": [
                    {{ "id": "b", "kind": "box", "size": [{width}, 1.0, 1.0] }},
                    {{ "id": "out", "kind": "group_output" }}
                ],
                "links": [
                    {{ "from_node": "b", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }}
                ]
            }}"#
        ))
        .unwrap()
    };
    add_prim(&mut scene, "Host", PrimitiveSpec::Cube { size: 0.1 });
    scene
        .set_geometry_graph("IterGraph", box_graph(1.0))
        .unwrap();
    scene
        .bind_geometry_graph("Host", Some("IterGraph"), None, Some(true))
        .unwrap();

    for step in 1..=6 {
        scene
            .set_geometry_graph("IterGraph", box_graph(step as f32))
            .unwrap();
        let _ = scene.evaluated_geometry_checked("Host").unwrap();
        assert_eq!(
            scene.compiled_graph_cache_len(),
            1,
            "Compiled graph cache must discard obsolete revisions (step {step})"
        );
    }
}

fn build_realized_grove_scene(hide_sources: bool) -> Scene {
    let mut scene = Scene::new();
    add_prim(
        &mut scene,
        "Ground",
        PrimitiveSpec::Grid {
            size: 10.0,
            x_subdivisions: 4,
            y_subdivisions: 4,
        },
    );
    add_prim(&mut scene, "Pine", PrimitiveSpec::Cube { size: 1.5 });
    add_prim(&mut scene, "Grove", PrimitiveSpec::Cube { size: 0.1 });

    scene.set_material(
        "GroveMat",
        Some([0.9, 0.1, 0.1, 1.0]),
        Some(0.0),
        Some(0.2),
        None,
    );
    scene.set_material(
        "PineMat",
        Some([0.1, 0.85, 0.15, 1.0]),
        Some(0.0),
        Some(0.9),
        None,
    );
    scene.find_object_mut("Grove").unwrap().materials = vec!["GroveMat".into()];
    scene.find_object_mut("Pine").unwrap().materials = vec!["PineMat".into()];
    if hide_sources {
        scene.find_object_mut("Ground").unwrap().visible = false;
        scene.find_object_mut("Pine").unwrap().visible = false;
    }

    let graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "ground", "kind": "object_input", "object": "Ground" },
                { "id": "pts", "kind": "distribute_points_on_faces", "count": 6, "seed": 11 },
                { "id": "inst", "kind": "instance_on_points", "source": "Pine" },
                { "id": "join", "kind": "join_geometry" },
                { "id": "realize", "kind": "realize_instances" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "ground", "from_socket": "geometry", "to_node": "join", "to_socket": "a" },
                { "from_node": "ground", "from_socket": "geometry", "to_node": "pts", "to_socket": "geometry" },
                { "from_node": "pts", "from_socket": "points", "to_node": "inst", "to_socket": "points" },
                { "from_node": "inst", "from_socket": "geometry", "to_node": "join", "to_socket": "b" },
                { "from_node": "join", "from_socket": "geometry", "to_node": "realize", "to_socket": "geometry" },
                { "from_node": "realize", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("RealizedGrove", graph).unwrap();
    scene
        .bind_geometry_graph("Grove", Some("RealizedGrove"), None, Some(true))
        .unwrap();
    scene
}

#[test]
fn realized_materials_survive_glb_roundtrip() {
    let scene = build_realized_grove_scene(true);
    let glb_bytes = meteor::io::export_glb_bytes(&scene).unwrap();

    let mut imported = Scene::new();
    let (names, _clips) = meteor::io::import_glb_into_scene(&mut imported, &glb_bytes).unwrap();
    let grove_name = names
        .iter()
        .find(|n| n.as_str() == "Grove")
        .expect("GLB roundtrip must include realized Grove");
    let grove_obj = imported.find_object(grove_name).unwrap();
    assert_eq!(
        grove_obj.materials.len(),
        2,
        "GLB roundtrip must preserve exactly the two realized materials on Grove (got {:?})",
        grove_obj.materials
    );
    let mut red_slot = None;
    let mut green_slot = None;
    for (slot_idx, mat_name) in grove_obj.materials.iter().enumerate() {
        let mat = imported
            .data
            .materials
            .get(mat_name)
            .expect("imported material must exist in scene table");
        if mat.base_color[0] > 0.7 && mat.base_color[1] < 0.3 && (mat.roughness - 0.2).abs() < 0.05
        {
            red_slot = Some(slot_idx);
        }
        if mat.base_color[1] > 0.7 && mat.base_color[0] < 0.3 && (mat.roughness - 0.9).abs() < 0.05
        {
            green_slot = Some(slot_idx);
        }
    }
    let red_slot = red_slot.expect("GLB roundtrip must preserve red GroveMat identity & roughness");
    let green_slot =
        green_slot.expect("GLB roundtrip must preserve green PineMat identity & roughness");
    assert_ne!(red_slot, green_slot);

    let grove_mesh = imported.evaluated_mesh(grove_name).unwrap();
    let red_faces = grove_mesh
        .faces
        .iter()
        .flatten()
        .filter(|f| f.material_index == red_slot)
        .count();
    let green_faces = grove_mesh
        .faces
        .iter()
        .flatten()
        .filter(|f| f.material_index == green_slot)
        .count();
    assert!(
        red_faces >= 16,
        "Expected ground faces assigned to GroveMat slot (got {red_faces})"
    );
    assert!(
        green_faces >= 36,
        "Expected 6 pine cube instances assigned to PineMat slot (got {green_faces})"
    );
}

#[test]
fn diagnostic_albedo_and_roughness_use_realized_materials() {
    let scene = build_realized_grove_scene(true);
    let diag = render_diagnostic_passes(
        &scene,
        &RenderOptions {
            view: CameraView::Top,
            shading: ShadingMode::Solid,
            width: 128,
            height: 128,
            ..RenderOptions::default()
        },
        &[RenderPass::Albedo, RenderPass::Roughness],
        None,
    )
    .unwrap();

    let albedo = diag.albedo.as_ref().expect("albedo pass present");
    let mut red_px = 0usize;
    let mut green_px = 0usize;
    for &[r, g, _b] in albedo {
        if r > 0.5 && g < 0.2 {
            red_px += 1;
        }
        if g > 0.5 && r < 0.2 {
            green_px += 1;
        }
    }
    assert!(
        red_px > 0 && green_px > 0,
        "Diagnostic albedo must show both host red ({red_px}px) and realized pine green ({green_px}px)"
    );

    let rough = diag.roughness.as_ref().expect("roughness pass present");
    let mut low_r = 0usize;
    let mut high_r = 0usize;
    for &r in rough {
        if r.is_finite() && r > 0.05 {
            if r < 0.35 {
                low_r += 1;
            } else if r > 0.75 {
                high_r += 1;
            }
        }
    }
    assert!(
        low_r > 0 && high_r > 0,
        "Diagnostic roughness must distinguish host roughness ~0.2 ({low_r}px) and realized pine ~0.9 ({high_r}px)"
    );
}

#[test]
fn repeat_preserves_realized_material_slots() {
    let mut scene = Scene::new();
    add_prim(
        &mut scene,
        "Ground",
        PrimitiveSpec::Grid {
            size: 6.0,
            x_subdivisions: 2,
            y_subdivisions: 2,
        },
    );
    add_prim(&mut scene, "Pine", PrimitiveSpec::Cube { size: 0.6 });
    add_prim(&mut scene, "Row", PrimitiveSpec::Cube { size: 0.1 });

    scene.set_material(
        "GroundMat",
        Some([0.8, 0.2, 0.1, 1.0]),
        Some(0.0),
        Some(0.5),
        None,
    );
    scene.set_material(
        "PineMat",
        Some([0.1, 0.7, 0.2, 1.0]),
        Some(0.0),
        Some(0.6),
        None,
    );
    scene.find_object_mut("Row").unwrap().materials = vec!["GroundMat".into()];
    scene.find_object_mut("Pine").unwrap().materials = vec!["PineMat".into()];

    let graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "ground", "kind": "object_input", "object": "Ground" },
                { "id": "pts", "kind": "distribute_points_on_faces", "count": 2, "seed": 3 },
                { "id": "inst", "kind": "instance_on_points", "source": "Pine" },
                { "id": "join", "kind": "join_geometry" },
                { "id": "realize", "kind": "realize_instances" },
                { "id": "rep", "kind": "repeat", "count": 2, "translation_step": [8.0, 0.0, 0.0] },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "ground", "from_socket": "geometry", "to_node": "join", "to_socket": "a" },
                { "from_node": "ground", "from_socket": "geometry", "to_node": "pts", "to_socket": "geometry" },
                { "from_node": "pts", "from_socket": "points", "to_node": "inst", "to_socket": "points" },
                { "from_node": "inst", "from_socket": "geometry", "to_node": "join", "to_socket": "b" },
                { "from_node": "join", "from_socket": "geometry", "to_node": "realize", "to_socket": "geometry" },
                { "from_node": "realize", "from_socket": "geometry", "to_node": "rep", "to_socket": "geometry" },
                { "from_node": "rep", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("RepeatRealized", graph).unwrap();
    scene
        .bind_geometry_graph("Row", Some("RepeatRealized"), None, Some(true))
        .unwrap();

    let eval = scene.evaluated_geometry_checked("Row").unwrap();
    assert_eq!(
        eval.materials,
        vec!["GroundMat".to_string(), "PineMat".to_string()],
        "Repeat must preserve realized material table"
    );
    let used_slots: std::collections::HashSet<usize> = eval
        .mesh
        .faces
        .iter()
        .flatten()
        .map(|f| f.material_index)
        .collect();
    assert!(used_slots.contains(&0) && used_slots.contains(&1));
}

#[test]
fn join_geometry_remaps_distinct_material_tables() {
    let mut scene = Scene::new();
    add_prim(
        &mut scene,
        "Ground",
        PrimitiveSpec::Grid {
            size: 8.0,
            x_subdivisions: 2,
            y_subdivisions: 2,
        },
    );
    add_prim(&mut scene, "Pine", PrimitiveSpec::Cube { size: 0.6 });
    add_prim(&mut scene, "Rock", PrimitiveSpec::Cube { size: 0.5 });
    add_prim(&mut scene, "Combined", PrimitiveSpec::Cube { size: 0.1 });

    scene.set_material(
        "PineMat",
        Some([0.1, 0.7, 0.2, 1.0]),
        Some(0.0),
        Some(0.6),
        None,
    );
    scene.set_material(
        "RockMat",
        Some([0.5, 0.5, 0.5, 1.0]),
        Some(0.0),
        Some(0.8),
        None,
    );
    scene.find_object_mut("Pine").unwrap().materials = vec!["PineMat".into()];
    scene.find_object_mut("Rock").unwrap().materials = vec!["RockMat".into()];

    let graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "ground", "kind": "object_input", "object": "Ground" },
                { "id": "pts_a", "kind": "distribute_points_on_faces", "count": 2, "seed": 1 },
                { "id": "pts_b", "kind": "distribute_points_on_faces", "count": 2, "seed": 2 },
                { "id": "inst_a", "kind": "instance_on_points", "source": "Pine" },
                { "id": "inst_b", "kind": "instance_on_points", "source": "Rock" },
                { "id": "real_a", "kind": "realize_instances" },
                { "id": "real_b", "kind": "realize_instances" },
                { "id": "join", "kind": "join_geometry" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "ground", "from_socket": "geometry", "to_node": "pts_a", "to_socket": "geometry" },
                { "from_node": "ground", "from_socket": "geometry", "to_node": "pts_b", "to_socket": "geometry" },
                { "from_node": "pts_a", "from_socket": "points", "to_node": "inst_a", "to_socket": "points" },
                { "from_node": "pts_b", "from_socket": "points", "to_node": "inst_b", "to_socket": "points" },
                { "from_node": "inst_a", "from_socket": "geometry", "to_node": "real_a", "to_socket": "geometry" },
                { "from_node": "inst_b", "from_socket": "geometry", "to_node": "real_b", "to_socket": "geometry" },
                { "from_node": "real_a", "from_socket": "geometry", "to_node": "join", "to_socket": "a" },
                { "from_node": "real_b", "from_socket": "geometry", "to_node": "join", "to_socket": "b" },
                { "from_node": "join", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene.set_geometry_graph("JoinTwoRealized", graph).unwrap();
    scene
        .bind_geometry_graph("Combined", Some("JoinTwoRealized"), None, Some(true))
        .unwrap();

    let eval = scene.evaluated_geometry_checked("Combined").unwrap();
    assert_eq!(
        eval.materials,
        vec!["PineMat".to_string(), "RockMat".to_string()],
        "JoinGeometry must merge and remap distinct realized material tables"
    );
    let used_slots: std::collections::HashSet<usize> = eval
        .mesh
        .faces
        .iter()
        .flatten()
        .map(|f| f.material_index)
        .collect();
    assert!(
        used_slots.contains(&0) && used_slots.contains(&1),
        "Joined faces must reference both remapped material slots (got {:?})",
        used_slots
    );
}

#[test]
fn prototype_material_change_invalidates_realized_host() {
    let mut scene = build_realized_grove_scene(false);
    assert_eq!(
        scene.evaluated_materials("Grove"),
        vec!["GroveMat".to_string(), "PineMat".to_string()]
    );

    // Swap prototype's material slot WITHOUT changing prototype geometry
    scene.set_material(
        "AutumnMat",
        Some([0.9, 0.5, 0.1, 1.0]),
        Some(0.0),
        Some(0.6),
        None,
    );
    scene.find_object_mut("Pine").unwrap().materials = vec!["AutumnMat".into()];

    assert_eq!(
        scene.evaluated_materials("Grove"),
        vec!["GroveMat".to_string(), "AutumnMat".to_string()],
        "Changing prototype material slots must invalidate cached realized host materials"
    );
}

#[test]
fn identity_group_preserves_realized_materials() {
    let mut scene = build_realized_grove_scene(false);
    let identity_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "in", "kind": "group_input" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "in", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    let wrapped_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "ground", "kind": "object_input", "object": "Ground" },
                { "id": "pts", "kind": "distribute_points_on_faces", "count": 6, "seed": 11 },
                { "id": "inst", "kind": "instance_on_points", "source": "Pine" },
                { "id": "join", "kind": "join_geometry" },
                { "id": "realize", "kind": "realize_instances" },
                { "id": "id_group", "kind": "group_reference", "graph": "IdentityGroup" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "ground", "from_socket": "geometry", "to_node": "join", "to_socket": "a" },
                { "from_node": "ground", "from_socket": "geometry", "to_node": "pts", "to_socket": "geometry" },
                { "from_node": "pts", "from_socket": "points", "to_node": "inst", "to_socket": "points" },
                { "from_node": "inst", "from_socket": "geometry", "to_node": "join", "to_socket": "b" },
                { "from_node": "join", "from_socket": "geometry", "to_node": "realize", "to_socket": "geometry" },
                { "from_node": "realize", "from_socket": "geometry", "to_node": "id_group", "to_socket": "geometry" },
                { "from_node": "id_group", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene
        .set_geometry_graph("IdentityGroup", identity_graph)
        .unwrap();
    scene
        .set_geometry_graph("WrappedRealizedGrove", wrapped_graph)
        .unwrap();
    scene
        .bind_geometry_graph("Grove", Some("WrappedRealizedGrove"), None, Some(true))
        .unwrap();

    let eval = scene.evaluated_geometry_checked("Grove").unwrap();
    assert_eq!(
        eval.materials,
        vec!["GroveMat".to_string(), "PineMat".to_string()],
        "Identity group must preserve realized material table"
    );
    assert_eq!(
        scene.evaluated_materials("Grove"),
        vec!["GroveMat".to_string(), "PineMat".to_string()]
    );
}

#[test]
fn identity_group_preserves_unrealized_instances() {
    let mut scene = build_forest_scene(false);
    let expected = scene.generated_instances("Forest");
    assert_eq!(expected.len(), 16);

    let identity_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "in", "kind": "group_input" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "in", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    let wrapped_forest: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [
                { "id": "count", "label": "Count", "default": 16, "min": 1, "max": 200 },
                { "id": "seed", "label": "Seed", "default": 7, "min": 0, "max": 9999 },
                { "id": "scale_min", "label": "Scale Min", "default": 0.7, "min": 0.1, "max": 5.0 },
                { "id": "scale_max", "label": "Scale Max", "default": 1.3, "min": 0.1, "max": 5.0 }
            ],
            "nodes": [
                { "id": "in", "kind": "group_input" },
                { "id": "ground", "kind": "object_input", "object": "Ground" },
                { "id": "pts", "kind": "distribute_points_on_faces", "min_distance": 0.8 },
                { "id": "inst", "kind": "instance_on_points", "source": "TreeProto", "align_normal": true },
                { "id": "id_group", "kind": "group_reference", "graph": "IdentityGroup" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "ground", "from_socket": "geometry", "to_node": "pts", "to_socket": "geometry" },
                { "from_node": "in", "from_socket": "count", "to_node": "pts", "to_socket": "count" },
                { "from_node": "in", "from_socket": "seed", "to_node": "pts", "to_socket": "seed" },
                { "from_node": "pts", "from_socket": "points", "to_node": "inst", "to_socket": "points" },
                { "from_node": "in", "from_socket": "scale_min", "to_node": "inst", "to_socket": "scale_min" },
                { "from_node": "in", "from_socket": "scale_max", "to_node": "inst", "to_socket": "scale_max" },
                { "from_node": "inst", "from_socket": "geometry", "to_node": "id_group", "to_socket": "geometry" },
                { "from_node": "id_group", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene
        .set_geometry_graph("IdentityGroup", identity_graph)
        .unwrap();
    scene
        .set_geometry_graph("WrappedForestGraph", wrapped_forest)
        .unwrap();
    scene
        .bind_geometry_graph("Forest", Some("WrappedForestGraph"), None, Some(true))
        .unwrap();

    let actual = scene.generated_instances("Forest");
    assert_eq!(
        actual.len(),
        expected.len(),
        "Identity group must preserve all unrealized generated instances"
    );
    for (a, b) in actual.iter().zip(&expected) {
        assert_eq!(a.source, b.source);
        assert_eq!(a.transform, b.transform);
    }
}

#[test]
fn nested_subgraph_world_space_invalidates_on_host_move() {
    let mut scene = Scene::new();
    add_prim(&mut scene, "Anchor", PrimitiveSpec::Cube { size: 2.0 });
    add_prim(&mut scene, "Host", PrimitiveSpec::Cube { size: 0.1 });

    let child_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "obj", "kind": "object_input", "object": "Anchor" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "obj", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    let parent_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "sub", "kind": "group_reference", "graph": "ReadAnchorChild" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "sub", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene
        .set_geometry_graph("ReadAnchorChild", child_graph)
        .unwrap();
    scene
        .set_geometry_graph("ReadAnchorParent", parent_graph)
        .unwrap();
    scene
        .bind_geometry_graph("Host", Some("ReadAnchorParent"), None, Some(true))
        .unwrap();

    // Warm the cache at origin
    let aabb_initial = scene.object_world_aabb("Host").unwrap();
    assert!(aabb_initial.center().x.abs() < 1e-3);

    // Move Host +5 along X; ObjectInput in child graph keeps Anchor at world X=0
    scene.find_object_mut("Host").unwrap().location = [5.0, 0.0, 0.0];
    let aabb_moved = scene.object_world_aabb("Host").unwrap();
    assert!(
        aabb_moved.center().x.abs() < 1e-3,
        "Moving host must invalidate nested world-space subgraph cache (expected center.x ~ 0.0, got {})",
        aabb_moved.center().x
    );
}

#[test]
fn hidden_dependency_failure_propagates_through_repeat_and_checked_export() {
    let mut scene = Scene::new();
    add_prim(&mut scene, "TempTarget", PrimitiveSpec::Cube { size: 1.0 });
    add_prim(
        &mut scene,
        "HiddenSource",
        PrimitiveSpec::Cube { size: 0.1 },
    );
    add_prim(&mut scene, "Host", PrimitiveSpec::Cube { size: 0.1 });
    scene.find_object_mut("HiddenSource").unwrap().visible = false;

    let hidden_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "src", "kind": "object_input", "object": "TempTarget" },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "src", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    let host_graph: GeometryGraph = serde_json::from_str(
        r#"{
            "version": 1,
            "parameters": [],
            "nodes": [
                { "id": "hidden", "kind": "object_input", "object": "HiddenSource" },
                { "id": "rep", "kind": "repeat", "count": 3, "translation_step": [2.0, 0.0, 0.0] },
                { "id": "out", "kind": "group_output" }
            ],
            "links": [
                { "from_node": "hidden", "from_socket": "geometry", "to_node": "rep", "to_socket": "geometry" },
                { "from_node": "rep", "from_socket": "geometry", "to_node": "out", "to_socket": "geometry" }
            ]
        }"#,
    )
    .unwrap();
    scene
        .set_geometry_graph("HiddenGraph", hidden_graph)
        .unwrap();
    scene.set_geometry_graph("HostGraph", host_graph).unwrap();
    scene
        .bind_geometry_graph("HiddenSource", Some("HiddenGraph"), None, Some(true))
        .unwrap();
    scene
        .bind_geometry_graph("Host", Some("HostGraph"), None, Some(true))
        .unwrap();

    // Break the hidden dependency by deleting TempTarget
    scene.delete_object("TempTarget").unwrap();

    assert!(
        scene.evaluated_geometry_checked("HiddenSource").is_err(),
        "Hidden source must report evaluation error"
    );
    assert!(
        scene.evaluated_geometry_checked("Host").is_err(),
        "Visible host referencing broken hidden source through Repeat must fail evaluation"
    );
    assert!(
        scene.check_procedural_errors().is_err(),
        "check_procedural_errors() must reject broken hidden dependency"
    );
    assert!(
        meteor::io::export_obj_string_checked(&scene).is_err(),
        "Checked OBJ export must reject broken hidden dependency"
    );
    assert!(
        meteor::io::export_glb_bytes(&scene).is_err(),
        "GLB export must reject broken hidden dependency"
    );
    let opts = RenderOptions {
        view: CameraView::Front,
        shading: ShadingMode::Solid,
        width: 128,
        height: 128,
        ..RenderOptions::default()
    };
    assert!(
        meteor::renderer::render_scene_png_checked(&scene, &opts).is_err(),
        "Checked raster render must reject broken hidden dependency"
    );
}
