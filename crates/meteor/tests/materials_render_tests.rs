use meteor::bmesh::SelectMode;
use meteor::edit_ops::{
    self, bridge_edge_loops, extrude_region, extrude_region_opts, inset_faces, transform_selection,
    PivotMode,
};
use meteor::export::{export_glb_bytes, export_obj_string, import_obj_into_scene};
use meteor::material::ProceduralTexture;
use meteor::math::{Mat4, Vec3};
use meteor::modifiers::Modifier;
use meteor::primitives::{create_primitive, PrimitiveSpec};
use meteor::renderer::{
    pick_viewport_surface, render_scene_png, CameraView, RenderOptions, ShadingMode,
};
use meteor::scene::{InteractionMode, ObjectData, Scene};
use meteor::selection::{apply_selection_query, SelectAction, SelectionQuery};

#[test]
fn test_coffee_mug_e2e_render_and_export() {
    let mut scene = Scene::new();
    let mug = scene.add_primitive(
        Some("CoffeeMug"),
        &PrimitiveSpec::Cylinder {
            vertices: 24,
            radius: 0.45,
            depth: 1.0,
            cap_ends: true,
        },
        [0.0, 0.0, 0.5],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    scene.set_mode(InteractionMode::Edit, Some(&mug)).unwrap();

    // Inset + extrude inward to hollow the mug
    {
        let (_, bm, wm) = scene.active_mesh_mut().unwrap();
        apply_selection_query(
            bm,
            &SelectionQuery::ByNormal {
                direction: [0.0, 0.0, 1.0],
                max_angle_deg: 5.0,
                world_space: false,
            },
            SelectAction::Set,
            &wm,
        )
        .unwrap();
        inset_faces(bm, 0.05, 0.0, false).unwrap();
        extrude_region(bm, -0.82, None, None).unwrap();
        edit_ops::set_shade_smooth(bm, true, false);
    }

    // Add Catmull-Clark Subdivision modifier and ceramic material
    scene
        .find_object_mut(&mug)
        .unwrap()
        .modifiers
        .push(Modifier::SubdivisionSurface {
            levels: 1,
            smooth: true,
            enabled: true,
        });
    scene.set_material(
        "Ceramic",
        Some([0.85, 0.32, 0.18, 1.0]),
        Some(0.05),
        Some(0.25),
        None,
    );
    scene.assign_material_slot(&mug, "Ceramic").unwrap();
    if let Some(ObjectData::Mesh { mesh }) = scene.find_object_mut(&mug).map(|o| &mut o.data) {
        edit_ops::assign_material_to_selected(mesh, 1);
    }

    // Verify undo/redo & checkpoint
    scene.save_checkpoint("mug_v1");
    scene.add_primitive(
        Some("Temp"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [2.0, 0.0, 0.5],
        [0.0; 3],
        [1.0; 3],
    );
    assert_eq!(scene.data.objects.len(), 2);
    scene.undo().unwrap();
    assert_eq!(scene.data.objects.len(), 1);
    scene.redo().unwrap();
    assert_eq!(scene.data.objects.len(), 2);
    scene.restore_checkpoint("mug_v1").unwrap();
    assert_eq!(scene.data.objects.len(), 1);

    // Render Quad PNG
    let png = render_scene_png(
        &scene,
        &RenderOptions {
            view: CameraView::Quad,
            shading: ShadingMode::SolidWireframe,
            width: 512,
            height: 512,
            ..Default::default()
        },
    );
    assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

    // Export GLB
    let glb = export_glb_bytes(&scene).unwrap();
    assert!(glb.starts_with(b"glTF"));
    assert!(glb.len() > 1000);

    // Export OBJ & re-import round-trip
    let obj_txt = export_obj_string(&scene);
    let mut scene2 = Scene::new();
    let imported = import_obj_into_scene(&mut scene2, &obj_txt, "Mug").unwrap();
    assert_eq!(imported.len(), 1);
}

#[test]
fn test_individual_extrude_face_bridge_and_wood_texture() {
    // 1. Individual per-face extrude + scale (like 4 tapered legs!)
    let mut bm = create_primitive(&PrimitiveSpec::Grid {
        x_subdivisions: 2,
        y_subdivisions: 1,
        size: 2.0,
    });
    bm.select_mode = SelectMode::Face;
    apply_selection_query(
        &mut bm,
        &SelectionQuery::All,
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
    extrude_region_opts(&mut bm, 1.0, None, Some(0.5), true).unwrap();
    assert!(bm.validate().is_ok());
    // Each of the 2 faces extruded independently around its own center -> 2 distinct top caps!
    assert_eq!(bm.stats().selected_faces, 2);

    // 2. IndividualOrigins pivot scaling on 2 separate islands
    transform_selection(
        &mut bm,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.5, 0.5, 1.0],
        PivotMode::IndividualOrigins,
        Vec3::ZERO,
        None,
    )
    .unwrap();
    assert!(bm.validate().is_ok());

    // 3. Face-based bridge_edge_loops: two opposing faces on two separate cubes joined into one mesh
    let mut c1 = create_primitive(&PrimitiveSpec::Cube { size: 1.0 });
    c1.transform_all(&Mat4::translation(Vec3::new(-1.5, 0.0, 0.0)));
    let mut c2 = create_primitive(&PrimitiveSpec::Cube { size: 1.0 });
    c2.transform_all(&Mat4::translation(Vec3::new(1.5, 0.0, 0.0)));
    let mut vmap = std::collections::HashMap::new();
    for vid in c2.vert_ids() {
        vmap.insert(vid, c1.add_vert(c2.vert(vid).unwrap().pos));
    }
    for fid in c2.face_ids() {
        let fv: Vec<_> = c2.face_verts(fid).into_iter().map(|v| vmap[&v]).collect();
        c1.add_face(&fv).unwrap();
    }
    c1.recompute_normals();
    c1.select_mode = SelectMode::Face;
    // Select the two inner opposing faces (+X on c1 and -X on c2)
    apply_selection_query(
        &mut c1,
        &SelectionQuery::Box {
            min: [-1.05, -0.2, -0.2],
            max: [-0.95, 0.2, 0.2],
            world_space: false,
        },
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
    apply_selection_query(
        &mut c1,
        &SelectionQuery::Box {
            min: [0.95, -0.2, -0.2],
            max: [1.05, 0.2, 0.2],
            world_space: false,
        },
        SelectAction::Add,
        &Mat4::IDENTITY,
    )
    .unwrap();
    assert_eq!(c1.stats().selected_faces, 2);
    bridge_edge_loops(&mut c1, 4, 0).unwrap();
    assert!(c1.validate().is_ok());
    assert_eq!(c1.stats().boundary_edges, 0);

    // 4. Procedural Wood texture + GLB embedding + Software Render
    let mut scene = Scene::new();
    let chair = scene.add_primitive(
        Some("WoodBlock"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 0.0, 0.5],
        [0.0; 3],
        [1.0; 3],
    );
    scene.set_material_with_texture(
        "OakWood",
        Some([0.70, 0.50, 0.31, 1.0]),
        Some(0.0),
        Some(0.45),
        None,
        Some(Some(ProceduralTexture::Wood {
            secondary_color: [0.48, 0.30, 0.16],
            ring_scale: 16.0,
            grain_scale: 4.5,
        })),
    );
    scene.assign_material_slot(&chair, "OakWood").unwrap();
    let glb = export_glb_bytes(&scene).unwrap();
    assert!(glb.starts_with(b"glTF"));
    let png = render_scene_png(&scene, &RenderOptions::default());
    assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
}

#[test]
fn test_viewport_pick_returns_world_space_hits_and_background_misses() {
    let mut scene = Scene::new();
    scene.add_primitive(
        Some("Target"),
        &PrimitiveSpec::Cube { size: 2.0 },
        [2.0, 3.0, 4.0],
        [0.0; 3],
        [1.0, 2.0, 1.0],
    );
    let options = RenderOptions {
        view: CameraView::Front,
        width: 512,
        height: 384,
        ..RenderOptions::default()
    };
    let points =
        pick_viewport_surface(&scene, "Target", &options, &[[255.5, 191.5], [0.0, 0.0]]).unwrap();
    let hit = Vec3::from_array(points[0].unwrap());
    assert!(hit.distance(Vec3::new(2.0, 1.0, 4.0)) < 1e-4);
    assert_eq!(points[1], None);
    let perspective = RenderOptions {
        view: CameraView::Perspective,
        eye: Some([2.0, -5.0, 4.0]),
        target: Some([2.0, 3.0, 4.0]),
        ..options
    };
    let points = pick_viewport_surface(&scene, "Target", &perspective, &[[255.5, 191.5]]).unwrap();
    assert!(Vec3::from_array(points[0].unwrap()).distance(hit) < 1e-4);

    let quad = RenderOptions {
        view: CameraView::Quad,
        ..perspective
    };
    let error = pick_viewport_surface(&scene, "Target", &quad, &[[255.5, 191.5]]).unwrap_err();
    assert!(error.contains("single view"));
}

#[test]
fn test_omnidirectional_point_shadows_area_lights_and_hdr_environment() {
    use meteor::math::Vec3;
    use meteor::renderer::{render_scene_png, CameraView, RenderOptions, ShadingMode};
    use meteor::scene::LightKind;
    use meteor::studio::{HdrEnvironment, Light};

    // 1. Omnidirectional Point Cube Shadow: light at origin, occluders on both +X and -X
    let mut scene = Scene::new();
    scene.add_primitive(
        Some("OccluderPosX"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [1.5, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene.add_primitive(
        Some("OccluderNegX"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [-1.5, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene.add_light(
        Some("CenterBulb"),
        LightKind::Point,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        12.0,
    );

    scene.data.render.lighting = true;
    scene.data.render.shadows = true;
    let mut lights = Light::collect(&scene);
    assert_eq!(lights.len(), 1);
    Light::build_shadows(&mut lights, &scene, Vec3::ZERO, 4.0);

    // Points behind both +X and -X occluders should be shadowed; point at +Y should be lit!
    let base = Vec3::new(0.8, 0.8, 0.8);
    let lit_y = lights[0].shade(
        Vec3::new(0.0, 3.0, 0.0),
        Vec3::new(0.0, -1.0, 0.0),
        Vec3::new(0.0, -1.0, 0.0),
        base,
        0.0,
        0.6,
    );
    let shadow_pos_x = lights[0].shade(
        Vec3::new(3.0, 0.0, 0.0),
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::new(-1.0, 0.0, 0.0),
        base,
        0.0,
        0.6,
    );
    let shadow_neg_x = lights[0].shade(
        Vec3::new(-3.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        base,
        0.0,
        0.6,
    );
    assert!(
        lit_y.x > 0.05,
        "Unoccluded +Y receiver should be lit ({:?})",
        lit_y
    );
    assert!(
        shadow_pos_x.x < lit_y.x * 0.25 && shadow_neg_x.x < lit_y.x * 0.25,
        "Omnidirectional cube shadow must occlude both +X ({:?}) and -X ({:?}) vs lit +Y ({:?})",
        shadow_pos_x,
        shadow_neg_x,
        lit_y
    );

    // 2. Physically sampled rectangular Area light
    let mut area_scene = Scene::new();
    area_scene.add_primitive(
        Some("Floor"),
        &PrimitiveSpec::Plane { size: 4.0 },
        [0.0, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    area_scene.add_light_with_size(
        Some("Softbox"),
        LightKind::Area,
        [0.0, 0.0, 3.0],
        [0.0, 0.0, 0.0],
        [1.0, 0.95, 0.9],
        6.0,
        2.0,
        Some(1.5),
    );
    area_scene.data.render.lighting = true;
    let area_lights = Light::collect(&area_scene);
    let area_shade = area_lights[0].shade_material(
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::Z,
        Vec3::Z,
        Vec3::new(0.8, 0.8, 0.8),
        0.0,
        0.4,
        0.2,
        Vec3::new(1.0, 0.3, 0.2),
    );
    assert!(
        area_shade.x > 0.1,
        "Area light 3x3 emitter sampling should illuminate floor ({:?})",
        area_shade
    );

    // 3. Radiance .hdr RGBE parser + HDR IBL + ACES Filmic render
    let mut hdr_bytes = b"#?RADIANCE
FORMAT=32-bit_rle_rgbe

-Y 2 +X 4
"
    .to_vec();
    for _ in 0..8 {
        // RGBE pixel: bright warm sky (exponent 130 => 2^(130-128) = 4.0)
        hdr_bytes.extend_from_slice(&[200, 180, 140, 130]);
    }
    let img =
        HdrEnvironment::load_equirectangular(&hdr_bytes).expect("Valid Radiance HDR should parse");
    assert_eq!((img.width, img.height), (4, 2));
    assert!(
        img.rgb[0] > 2.5,
        "RGBE decoded radiance should preserve HDR > 1.0 ({})",
        img.rgb[0]
    );

    area_scene.data.render.hdr_environment = Some(HdrEnvironment {
        equirectangular: Some(img),
        exposure: 1.1,
        ..Default::default()
    });
    let payload = area_scene.to_viewport_payload();
    let payload_env_img = payload
        .render
        .hdr_environment
        .as_ref()
        .and_then(|e| e.equirectangular.as_ref())
        .expect("Viewport payload must include equirectangular HDR preview");
    assert_eq!((payload_env_img.width, payload_env_img.height), (4, 2));
    assert!(payload_env_img.rgb[0] > 2.5);
    area_scene.data.render.lighting = true;
    let png = render_scene_png(
        &area_scene,
        &RenderOptions {
            view: CameraView::Perspective,
            shading: ShadingMode::Solid,
            width: 128,
            height: 128,
            show_grid: false,
            show_axes: false,
            ..Default::default()
        },
    );
    assert_eq!(&png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
}
