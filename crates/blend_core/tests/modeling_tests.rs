use blend_core::bmesh::SelectMode;
use blend_core::curves::{build_curve_mesh, BevelProfile, CurveObject, CurveSweepSpec};
use blend_core::edit_ops::{
    self, bevel, bridge_edge_loops, delete_selected, extrude_region, extrude_region_opts,
    inset_faces, loop_cut, merge_vertices, spin, subdivide, transform_selection, DeleteTarget,
    FalloffType, MergeMode, PivotMode, ProportionalEdit,
};
use blend_core::export::{export_glb_bytes, export_obj_string, import_obj_into_scene};
use blend_core::material::ProceduralTexture;
use blend_core::math::{Axis, Mat4, Vec3};
use blend_core::modifiers::{evaluate_modifiers, BooleanOp, Modifier};
use blend_core::primitives::{create_primitive, CircleFill, PrimitiveSpec};
use blend_core::renderer::{pick_viewport_surface, render_scene_png, CameraView, RenderOptions, ShadingMode};
use blend_core::scene::{InteractionMode, ObjectData, Scene};
use blend_core::sculpt::{apply_mask_operation, apply_sculpt_stroke, shrinkwrap_to_mesh, voxel_remesh, voxel_remesh_with_blending, MaskOperation, SculptBrush, SculptStrokeParams};
use blend_core::selection::{apply_selection_query, ExtremeKind, SelectAction, SelectionQuery};

#[test]
fn test_primitives_manifold_and_valid() {
    let specs = vec![
        PrimitiveSpec::Cube { size: 2.0 },
        PrimitiveSpec::Cylinder {
            vertices: 16,
            radius: 1.0,
            depth: 2.0,
            cap_ends: true,
        },
        PrimitiveSpec::Cone {
            vertices: 16,
            radius1: 1.0,
            radius2: 0.0,
            depth: 2.0,
            cap_ends: true,
        },
        PrimitiveSpec::UvSphere {
            segments: 16,
            rings: 8,
            radius: 1.0,
        },
        PrimitiveSpec::Icosphere {
            subdivisions: 2,
            radius: 1.0,
        },
        PrimitiveSpec::Torus {
            major_segments: 16,
            minor_segments: 8,
            major_radius: 1.0,
            minor_radius: 0.25,
        },
    ];

    for spec in specs {
        let bm = create_primitive(&spec);
        assert!(bm.validate().is_ok(), "Invalid topology for {:?}", spec);
        let st = bm.stats();
        assert_eq!(st.boundary_edges, 0, "Expected closed solid for {:?}", spec);
        assert_eq!(st.non_manifold_edges, 0, "Non-manifold edges in {:?}", spec);
    }
}

#[test]
fn test_extrude_inset_loopcut_subdivide() {
    let mut bm = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    bm.select_mode = SelectMode::Face;

    // Select top face (+Z)
    let sum = apply_selection_query(
        &mut bm,
        &SelectionQuery::ByNormal {
            direction: [0.0, 0.0, 1.0],
            max_angle_deg: 10.0,
            world_space: false,
        },
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
    assert_eq!(sum.selected_faces, 1);

    // Extrude upward by 1.0
    let sum = extrude_region(&mut bm, 1.0, None, Some(0.5)).unwrap();
    assert_eq!(sum.selected_faces, 1);
    assert!(bm.validate().is_ok());
    assert_eq!(bm.stats().boundary_edges, 0);
    assert!((bm.aabb().max.z - 2.0).abs() < 1e-4);

    // Inset top face
    let sum = inset_faces(&mut bm, 0.1, -0.2, false).unwrap();
    assert_eq!(sum.selected_faces, 1);
    assert!(bm.validate().is_ok());
    assert_eq!(bm.stats().boundary_edges, 0);

    // Loop cut on a side edge
    let mut cube = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    let sum = loop_cut(&mut cube, Some(0), None, 2, 0.0).unwrap();
    assert!(sum.selected_edges >= 4);
    assert!(cube.validate().is_ok());
    assert_eq!(cube.stats().boundary_edges, 0);

    // Subdivide all faces
    let mut cube2 = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    apply_selection_query(&mut cube2, &SelectionQuery::All, SelectAction::Set, &Mat4::IDENTITY).unwrap();
    subdivide(&mut cube2, 1, 0.0).unwrap();
    assert_eq!(cube2.stats().faces, 24);
    assert_eq!(cube2.stats().quads, 24);
    assert_eq!(cube2.stats().boundary_edges, 0);
}

#[test]
fn test_bevel_cube_edges_and_rim() {
    // 1. Bevel all 12 edges of a cube with 2 segments (corners + strips)
    let mut cube = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    cube.select_mode = SelectMode::Edge;
    apply_selection_query(&mut cube, &SelectionQuery::All, SelectAction::Set, &Mat4::IDENTITY).unwrap();
    bevel(&mut cube, 0.15, 2, 0.5).unwrap();
    assert!(cube.validate().is_ok());
    assert_eq!(cube.stats().boundary_edges, 0);
    assert_eq!(cube.stats().non_manifold_edges, 0);

    // 2. Bevel top rim of a cylinder
    let mut cyl = create_primitive(&PrimitiveSpec::Cylinder {
        vertices: 12,
        radius: 1.0,
        depth: 2.0,
        cap_ends: true,
    });
    cyl.select_mode = SelectMode::Edge;
    apply_selection_query(
        &mut cyl,
        &SelectionQuery::Extreme {
            axis: Axis::Z,
            direction: ExtremeKind::Max,
            tolerance: 0.05,
            world_space: false,
        },
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
    bevel(&mut cyl, 0.1, 2, 0.5).unwrap();
    assert!(cyl.validate().is_ok());
    assert_eq!(cyl.stats().boundary_edges, 0);
}

#[test]
fn test_bridge_proportional_spin_and_dissolve() {
    // Bridge two open circles
    let mut bm = create_primitive(&PrimitiveSpec::Circle {
        vertices: 8,
        radius: 1.0,
        fill_type: CircleFill::Nothing,
    });
    let mut top = create_primitive(&PrimitiveSpec::Circle {
        vertices: 8,
        radius: 0.5,
        fill_type: CircleFill::Nothing,
    });
    top.transform_all(&Mat4::translation(Vec3::new(0.0, 0.0, 2.0)));
    let mut map = std::collections::HashMap::new();
    for vid in top.vert_ids() {
        map.insert(vid, bm.add_vert(top.vert(vid).unwrap().pos));
    }
    for eid in top.edge_ids() {
        let e = top.edge(eid).unwrap();
        let _ = bm.ensure_edge(map[&e.v1], map[&e.v2]);
    }
    apply_selection_query(&mut bm, &SelectionQuery::All, SelectAction::Set, &Mat4::IDENTITY).unwrap();
    bridge_edge_loops(&mut bm, 3, 0).unwrap();
    assert!(bm.validate().is_ok());
    assert_eq!(bm.stats().faces, 24); // 8 * 3 quads

    // Proportional edit on grid
    let mut grid = create_primitive(&PrimitiveSpec::Grid {
        x_subdivisions: 6,
        y_subdivisions: 6,
        size: 4.0,
    });
    grid.select_mode = SelectMode::Vertex;
    apply_selection_query(
        &mut grid,
        &SelectionQuery::ClosestTo {
            point: [0.0, 0.0, 0.0],
            count: 1,
            world_space: false,
        },
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
    transform_selection(
        &mut grid,
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        PivotMode::Median,
        Vec3::ZERO,
        Some(ProportionalEdit {
            radius: 1.8,
            falloff: FalloffType::Smooth,
        }),
    )
    .unwrap();
    let lifted = grid
        .vert_ids()
        .into_iter()
        .filter(|&v| grid.vert(v).unwrap().pos.z > 0.05)
        .count();
    assert!(lifted > 1, "Proportional edit should lift neighboring vertices");

    // Lathe / spin profile
    let mut prof = blend_core::bmesh::BMesh::new();
    let p0 = prof.add_vert(Vec3::new(0.3, 0.0, 0.0));
    let p1 = prof.add_vert(Vec3::new(0.6, 0.0, 0.5));
    let p2 = prof.add_vert(Vec3::new(0.4, 0.0, 1.0));
    prof.ensure_edge(p0, p1).unwrap();
    prof.ensure_edge(p1, p2).unwrap();
    prof.select_mode = SelectMode::Edge;
    apply_selection_query(&mut prof, &SelectionQuery::All, SelectAction::Set, &Mat4::IDENTITY).unwrap();
    spin(&mut prof, 12, 360.0, Axis::Z, [0.0, 0.0, 0.0]).unwrap();
    assert_eq!(prof.stats().faces, 24);

    // Dissolve one edge on a subdivided plane -> merges 2 quads into 1 n-gon
    let mut plane = create_primitive(&PrimitiveSpec::Grid {
        x_subdivisions: 2,
        y_subdivisions: 1,
        size: 2.0,
    });
    plane.select_mode = SelectMode::Edge;
    apply_selection_query(
        &mut plane,
        &SelectionQuery::Box {
            min: [-0.05, -0.5, -0.1],
            max: [0.05, 0.5, 0.1],
            world_space: false,
        },
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
    delete_selected(&mut plane, DeleteTarget::Dissolve).unwrap();
    assert_eq!(plane.stats().faces, 1);

    // Merge vertices
    let mut segs = create_primitive(&PrimitiveSpec::Plane { size: 2.0 });
    segs.select_mode = SelectMode::Vertex;
    apply_selection_query(
        &mut segs,
        &SelectionQuery::Extreme {
            axis: Axis::X,
            direction: ExtremeKind::Max,
            tolerance: 0.05,
            world_space: false,
        },
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
    merge_vertices(&mut segs, MergeMode::Center, Vec3::ZERO).unwrap();
    assert_eq!(segs.stats().vertices, 3);
    assert_eq!(segs.stats().faces, 1);
}

#[test]
fn test_modifiers_subsurf_solidify_mirror_array_boolean() {
    // Catmull-Clark level 2 on cube -> 6 * 4^2 = 96 quads
    let cube = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    let sub = evaluate_modifiers(
        &cube,
        &[Modifier::SubdivisionSurface {
            levels: 2,
            smooth: true,
            enabled: true,
        }],
        |_| None,
    );
    assert_eq!(sub.stats().quads, 96);
    assert_eq!(sub.stats().boundary_edges, 0);

    // Solidify open plane -> closed manifold box!
    let plane = create_primitive(&PrimitiveSpec::Plane { size: 2.0 });
    let solid = evaluate_modifiers(
        &plane,
        &[Modifier::Solidify {
            thickness: 0.2,
            offset: 0.0,
            fill_rim: true,
            enabled: true,
        }],
        |_| None,
    );
    assert_eq!(solid.stats().faces, 6);
    assert_eq!(solid.stats().boundary_edges, 0);

    // Mirror X on offset box
    let mut half = create_primitive(&PrimitiveSpec::Cube { size: 1.0 });
    half.transform_all(&Mat4::translation(Vec3::new(0.5, 0.0, 0.0)));
    let mirrored = evaluate_modifiers(
        &half,
        &[Modifier::Mirror {
            axis_x: true,
            axis_y: false,
            axis_z: false,
            merge_threshold: 0.01,
            bisect: false,
            enabled: true,
        }],
        |_| None,
    );
    assert!(mirrored.aabb().min.x < -0.9);
    assert!(mirrored.aabb().max.x > 0.9);

    // Array radial
    let spoke = create_primitive(&PrimitiveSpec::Cube { size: 0.2 });
    let arr = evaluate_modifiers(
        &spoke,
        &[Modifier::Array {
            count: 6,
            relative_offset: [0.0, 0.0, 0.0],
            constant_offset: [1.0, 0.0, 0.0],
            radial_angle_deg: 60.0,
            radial_axis: Some(Axis::Z),
            enabled: true,
        }],
        |_| None,
    );
    assert_eq!(arr.stats().faces, 36);

    // Boolean Difference
    let big = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    let mut cutter = create_primitive(&PrimitiveSpec::Cube { size: 1.0 });
    cutter.transform_all(&Mat4::translation(Vec3::new(0.6, 0.6, 0.6)));
    let diff = evaluate_modifiers(
        &big,
        &[Modifier::Boolean {
            operation: BooleanOp::Difference,
            target_object: "Cutter".into(),
            enabled: true,
        }],
        |name| if name == "Cutter" { Some(cutter.clone()) } else { None },
    );
    assert!(diff.stats().faces > 6);
}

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
    scene.find_object_mut(&mug).unwrap().modifiers.push(Modifier::SubdivisionSurface {
        levels: 1,
        smooth: true,
        enabled: true,
    });
    scene.set_material("Ceramic", Some([0.85, 0.32, 0.18, 1.0]), Some(0.05), Some(0.25), None);
    scene.assign_material_slot(&mug, "Ceramic").unwrap();
    if let Some(ObjectData::Mesh { mesh }) = scene.find_object_mut(&mug).map(|o| &mut o.data) {
        edit_ops::assign_material_to_selected(mesh, 1);
    }

    // Verify undo/redo & checkpoint
    scene.save_checkpoint("mug_v1");
    scene.add_primitive(Some("Temp"), &PrimitiveSpec::Cube { size: 1.0 }, [2.0, 0.0, 0.5], [0.0; 3], [1.0; 3]);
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
    apply_selection_query(&mut bm, &SelectionQuery::All, SelectAction::Set, &Mat4::IDENTITY).unwrap();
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
fn test_sculpt_brushes_curve_mesh_and_shrinkwrap() {
    // 1. Sculpt stroke with symmetry_x
    let mut sphere = create_primitive(&PrimitiveSpec::UvSphere {
        segments: 24,
        rings: 16,
        radius: 1.0,
    });
    let before_z = sphere.aabb().max.z;
    let hit = apply_sculpt_stroke(
        &mut sphere,
        &SculptStrokeParams {
            brush: SculptBrush::Draw,
            points: vec![[0.3, -0.8, 0.2], [0.4, -0.7, 0.3]],
            radius: 0.35,
            strength: 0.8,
            invert: false,
            symmetry_x: true,
            world_space: false,
            snap_to_surface: false,
            ray_origin: None,
            dyntopo: false,
            dyntopo_detail: 0.0,
        },
        &Mat4::IDENTITY,
    )
    .unwrap();
    assert!(hit > 0);
    let _ = before_z;

    apply_sculpt_stroke(
        &mut sphere,
        &SculptStrokeParams {
            brush: SculptBrush::Crease,
            points: vec![[-0.2, -0.95, 0.0], [0.2, -0.95, 0.0]],
            radius: 0.2,
            strength: 0.7,
            invert: false,
            symmetry_x: false,
            world_space: false,
            snap_to_surface: false,
            ray_origin: None,
            dyntopo: false,
            dyntopo_detail: 0.0,
        },
        &Mat4::IDENTITY,
    )
    .unwrap();
    assert!(sphere.validate().is_ok());

    // 2. Tapered Curve / Hair Strand Mesh
    let curve_bm = build_curve_mesh(&CurveSweepSpec {
        points: vec![[0.1, -0.2, 1.3], [0.25, -0.3, 1.2], [0.35, -0.1, 1.0]],
        radii: None,
        radius: 0.05,
        taper_start: 0.5,
        taper_end: 0.1,
        aspect_y: 0.4,
        steps_per_segment: 5,
        ring_segments: 8,
        cap_ends: true,
        smooth: true,
        up_hint: None,
        mirror_x: true,
    })
    .unwrap();
    assert!(curve_bm.validate().is_ok());
    assert_eq!(curve_bm.stats().boundary_edges, 0);

    // 3. Shrinkwrap plane onto sphere
    let mut patch = create_primitive(&PrimitiveSpec::Grid {
        x_subdivisions: 4,
        y_subdivisions: 4,
        size: 1.0,
    });
    patch.transform_all(&Mat4::translation(Vec3::new(0.0, 0.0, 1.5)));
    let wrapped = shrinkwrap_to_mesh(&mut patch, &sphere, &Mat4::IDENTITY, 0.02, false).unwrap();
    assert_eq!(wrapped, 25);
    assert!(patch.aabb().max.z < 1.2);
}

#[test]
fn test_voxel_remesh_dyntopo_ray_snap_mask_and_cavity_render() {
    // 1. Voxel Remesh on a Cube -> clean manifold all-quad mesh
    let mut cube = create_primitive(&PrimitiveSpec::Cube { size: 1.5 });
    let (v_cnt, f_cnt) = voxel_remesh(&mut cube, 0.16, 1).unwrap();
    assert!(v_cnt > 24 && f_cnt > 24);
    assert!(cube.validate().is_ok());
    let st = cube.stats();
    assert_eq!(st.boundary_edges, 0);
    assert_eq!(st.non_manifold_edges, 0);
    assert_eq!(st.triangles, 0);
    assert_eq!(st.ngons, 0);
    assert_eq!(st.quads, f_cnt);

    // 2. Surface-Ray Snapping + Dyntopo in sculpt_stroke
    let mut sphere = create_primitive(&PrimitiveSpec::UvSphere {
        segments: 16,
        rings: 12,
        radius: 1.0,
    });
    let verts_before = sphere.stats().vertices;
    let hits = apply_sculpt_stroke(
        &mut sphere,
        &SculptStrokeParams {
            brush: SculptBrush::Draw,
            // Points are far outside at y = -3.0; ray_origin snaps them onto the front surface!
            points: vec![[0.0, -3.0, 0.0], [0.25, -3.0, 0.15]],
            radius: 0.4,
            strength: 0.9,
            invert: false,
            symmetry_x: false,
            world_space: false,
            snap_to_surface: true,
            ray_origin: Some([0.0, -5.0, 0.0]),
            dyntopo: true,
            dyntopo_detail: 0.12,
        },
        &Mat4::IDENTITY,
    )
    .unwrap();
    assert!(hits > 0);
    assert!(sphere.stats().vertices > verts_before);
    assert!(sphere.validate().is_ok());

    // 3. Sculpt Masking: paint mask, verify masked verts stay frozen, invert/smooth/clear
    apply_sculpt_stroke(
        &mut sphere,
        &SculptStrokeParams {
            brush: SculptBrush::Mask,
            points: vec![[0.0, 1.0, 0.0]],
            radius: 0.45,
            strength: 1.5,
            invert: false,
            symmetry_x: false,
            world_space: false,
            snap_to_surface: true,
            ray_origin: None,
            dyntopo: false,
            dyntopo_detail: 0.0,
        },
        &Mat4::IDENTITY,
    )
    .unwrap();

    let frozen: Vec<(blend_core::bmesh::VertId, Vec3)> = sphere
        .vert_ids()
        .into_iter()
        .filter_map(|vid| {
            let v = sphere.vert(vid).unwrap();
            if v.mask >= 0.99 {
                Some((vid, v.pos))
            } else {
                None
            }
        })
        .collect();
    assert!(!frozen.is_empty());

    apply_sculpt_stroke(
        &mut sphere,
        &SculptStrokeParams {
            brush: SculptBrush::Inflate,
            points: vec![[0.0, 1.0, 0.0]],
            radius: 0.5,
            strength: 1.0,
            invert: false,
            symmetry_x: false,
            world_space: false,
            snap_to_surface: false,
            ray_origin: None,
            dyntopo: false,
            dyntopo_detail: 0.0,
        },
        &Mat4::IDENTITY,
    )
    .unwrap();

    for (vid, orig_pos) in &frozen {
        assert!(sphere.vert(*vid).unwrap().pos.distance(*orig_pos) < 1e-5);
    }

    apply_mask_operation(&mut sphere, MaskOperation::Smooth, 0.0, 2);
    apply_mask_operation(&mut sphere, MaskOperation::Invert, 0.0, 1);

    // 4. Render with Cavity + Rim shading + Mask overlay
    let mut scene = Scene::new();
    scene.data.objects.push(blend_core::scene::SceneObject {
        name: "Sculpted".into(),
        data: ObjectData::Mesh { mesh: sphere },
        parent: None,
        location: [0.0, 0.0, 0.0],
        rotation_deg: [0.0, 0.0, 0.0],
        scale: [1.0, 1.0, 1.0],
        visible: true,
        modifiers: Vec::new(),
        materials: vec!["DefaultMat".into()],
    });
    let png = render_scene_png(
        &scene,
        &RenderOptions {
            view: CameraView::Perspective,
            shading: ShadingMode::Solid,
            width: 256,
            height: 256,
            cavity: true,
            rim_shading: true,
            ..Default::default()
        },
    );
    assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

    // Clear mask
    if let Some(ObjectData::Mesh { mesh }) = scene.find_object_mut("Sculpted").map(|o| &mut o.data) {
        apply_mask_operation(mesh, MaskOperation::Clear, 0.0, 1);
        assert!(mesh.verts.iter().flatten().all(|v| v.mask == 0.0));
    }
}

#[test]
fn unwrap_splits_a_seam_inside_one_cylinder_island() {
    let mut mesh = create_primitive(&PrimitiveSpec::Cylinder {
        vertices: 12, radius: 1., depth: 2., cap_ends: false,
    });
    let seam = mesh.edge_ids().into_iter().find(|&id| {
        let edge = mesh.edge(id).unwrap();
        (mesh.vert(edge.v1).unwrap().pos.z - mesh.vert(edge.v2).unwrap().pos.z).abs() > 1.
    }).unwrap();
    let endpoint = mesh.edge(seam).unwrap().v1;
    mesh.edge_mut(seam).unwrap().seam = true;
    assert_eq!(edit_ops::unwrap_uvs(&mut mesh, 0.02, false).unwrap(), 1);
    let coords: Vec<_> = mesh.loops.iter().flatten()
        .filter(|corner| corner.vert == endpoint).map(|corner| corner.uv).collect();
    assert_eq!(coords.len(), 2);
    assert!((coords[0]-coords[1]).length() > 0.01);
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
    let points = pick_viewport_surface(&scene, "Target", &options, &[[255.5, 191.5], [0.0, 0.0]])
        .unwrap();
    let hit = Vec3::from_array(points[0].unwrap());
    assert!(hit.distance(Vec3::new(2.0, 1.0, 4.0)) < 1e-4);
    assert_eq!(points[1], None);
    let perspective = RenderOptions {
        view: CameraView::Perspective,
        eye: Some([2.0, -5.0, 4.0]),
        target: Some([2.0, 3.0, 4.0]),
        ..options
    };
    let points = pick_viewport_surface(&scene, "Target", &perspective, &[[255.5, 191.5]])
        .unwrap();
    assert!(Vec3::from_array(points[0].unwrap()).distance(hit) < 1e-4);

    let quad = RenderOptions { view: CameraView::Quad, ..perspective };
    let error = pick_viewport_surface(&scene, "Target", &quad, &[[255.5, 191.5]])
        .unwrap_err();
    assert!(error.contains("single view"));
}

#[test]
fn test_voxel_remesh_overlapping_union_snake_hook_and_dyntopo_collapse() {
    // 1. Overlapping joined meshes -> voxel_remesh produces solid union without hollow pocket
    let mut scene = Scene::new();
    let a = scene.add_primitive(Some("Head"), &PrimitiveSpec::Cube { size: 1.2 }, [0.0, 0.0, 0.0], [0.0; 3], [1.0; 3]);
    let b = scene.add_primitive(Some("Snout"), &PrimitiveSpec::Cube { size: 1.0 }, [0.5, 0.0, 0.0], [0.0; 3], [1.0; 3]);
    scene.join_objects(&[b], &a).unwrap();
    let ObjectData::Mesh { mesh: joined } = &mut scene.find_object_mut(&a).unwrap().data else {
        panic!("expected mesh");
    };
    let mut blended = joined.clone();
    let (vc, fc) = voxel_remesh(joined, 0.14, 1).unwrap();
    assert!(vc > 24 && fc > 24);
    assert!(joined.validate().is_ok());
    let st = joined.stats();
    assert_eq!(st.boundary_edges, 0);
    assert_eq!(st.non_manifold_edges, 0);
    // Single outer shell: check no vertex sits inside the overlap interior (x in 0.1..0.4, |y|<0.2, |z|<0.2)
    let interior_verts = joined
        .verts
        .iter()
        .flatten()
        .filter(|v| v.pos.x > 0.1 && v.pos.x < 0.4 && v.pos.y.abs() < 0.2 && v.pos.z.abs() < 0.2)
        .count();
    assert_eq!(interior_verts, 0, "Overlapping interior should be solid union, not hollow");
    voxel_remesh_with_blending(&mut blended, 0.14, 1, 3).unwrap();
    assert!(blended.validate().is_ok());
    assert_eq!(blended.stats().boundary_edges, 0);
    assert_eq!(blended.stats().non_manifold_edges, 0);
    // The exposed box corner rounds off compared with the unblended union.
    let corner = Vec3::new(-0.6, -0.6, 0.6);
    let corner_distance = |mesh: &blend_core::bmesh::BMesh| {
        mesh.verts.iter().flatten().map(|vertex| vertex.pos.distance(corner))
            .fold(f32::INFINITY, f32::min)
    };
    assert!(corner_distance(&blended) > corner_distance(joined) + 0.03);

    // 2. SnakeHook brush with Dyntopo pulls out geometry smoothly
    let mut sphere = create_primitive(&PrimitiveSpec::UvSphere {
        segments: 16,
        rings: 12,
        radius: 1.0,
    });
    let v_before = sphere.stats().vertices;
    let min_y_before = sphere.aabb().min.y;
    let hits = apply_sculpt_stroke(
        &mut sphere,
        &SculptStrokeParams {
            brush: SculptBrush::SnakeHook,
            points: vec![[0.0, -1.0, 0.0], [0.0, -1.7, 0.2]],
            radius: 0.45,
            strength: 1.0,
            invert: false,
            symmetry_x: false,
            world_space: false,
            snap_to_surface: false,
            ray_origin: None,
            dyntopo: true,
            dyntopo_detail: 0.14,
        },
        &Mat4::IDENTITY,
    )
    .unwrap();
    assert!(hits > 0);
    assert!(sphere.stats().vertices > v_before);
    assert!(sphere.aabb().min.y < min_y_before - 0.2);
    assert!(sphere.validate().is_ok());

    // 3. Dyntopo edge collapse on a dense sphere with large dyntopo_detail
    let mut dense = create_primitive(&PrimitiveSpec::UvSphere {
        segments: 24,
        rings: 16,
        radius: 1.0,
    });
    let dense_before = dense.stats().vertices;
    apply_sculpt_stroke(
        &mut dense,
        &SculptStrokeParams {
            brush: SculptBrush::Smooth,
            points: vec![[0.0, -1.0, 0.0]],
            radius: 0.6,
            strength: 0.5,
            invert: false,
            symmetry_x: false,
            world_space: false,
            snap_to_surface: true,
            ray_origin: None,
            dyntopo: true,
            dyntopo_detail: 0.55,
        },
        &Mat4::IDENTITY,
    )
    .unwrap();
    assert!(dense.stats().vertices < dense_before);
    assert!(dense.validate().is_ok());
}

#[test]
fn test_edit_mode_bisect_knife_slide_grid_fill_seam_uv_and_live_curves() {
    // 1. Bisect a Cube at z=0.2, clear outer (+Z), fill cap -> manifold closed half-cube
    let mut cube = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    edit_ops::bisect_mesh(&mut cube, [0.0, 0.0, 0.2], [0.0, 0.0, 1.0], false, true, true, false).unwrap();
    assert!(cube.validate().is_ok());
    assert_eq!(cube.stats().boundary_edges, 0);
    assert!((cube.aabb().max.z - 0.2).abs() < 1e-3);

    // 2. Knife Cut diagonally across a Plane -> splits 1 face into 2 faces
    let mut plane = create_primitive(&PrimitiveSpec::Plane { size: 2.0 });
    let f_before = plane.stats().faces;
    edit_ops::knife_cut(&mut plane, &[[-1.2, 0.0, 0.0], [1.2, 0.0, 0.0]], &Mat4::IDENTITY, false, false).unwrap();
    assert!(plane.stats().faces > f_before);
    assert!(plane.validate().is_ok());

    // 3. Edge Slide & Vertex Slide preserve silhouette
    let mut box_m = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    let orig_aabb = box_m.aabb();
    loop_cut(&mut box_m, None, Some([0.0, 1.0, 0.0]), 1, 0.0).unwrap();
    let mid_before: Vec<Vec3> = box_m
        .vert_ids()
        .into_iter()
        .filter_map(|v| box_m.vert(v).filter(|x| x.select).map(|x| x.pos))
        .collect();
    edit_ops::edge_slide(&mut box_m, 0.4, true).unwrap();
    let mid_after: Vec<Vec3> = box_m
        .vert_ids()
        .into_iter()
        .filter_map(|v| box_m.vert(v).filter(|x| x.select).map(|x| x.pos))
        .collect();
    assert!(mid_before.iter().zip(mid_after.iter()).any(|(a, b)| a.distance(*b) > 0.1));
    assert!((box_m.aabb().max.x - orig_aabb.max.x).abs() < 1e-4);
    assert!((box_m.aabb().max.z - orig_aabb.max.z).abs() < 1e-4);

    // Vertex slide on a single selected vertex
    let v0 = box_m.vert_ids()[0];
    let p0_before = box_m.vert(v0).unwrap().pos;
    for vid in box_m.vert_ids() {
        box_m.vert_mut(vid).unwrap().select = vid == v0;
    }
    edit_ops::vert_slide(&mut box_m, 0.25, true, Some([0.0, 0.0, 1.0])).unwrap();
    assert!(box_m.vert(v0).unwrap().pos.distance(p0_before) > 0.05);
    assert!(box_m.validate().is_ok());

    // 4. Structured Grid Fill on an open 8-sided cylinder top rim -> 2x2 quad grid (4 quads, 0 ngons)
    let mut cyl = create_primitive(&PrimitiveSpec::Cylinder {
        vertices: 8,
        radius: 1.0,
        depth: 2.0,
        cap_ends: false,
    });
    cyl.select_mode = SelectMode::Edge;
    apply_selection_query(
        &mut cyl,
        &SelectionQuery::Box {
            min: [-2.0, -2.0, 0.9],
            max: [2.0, 2.0, 1.1],
            world_space: false,
        },
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
    let gf = edit_ops::grid_fill(&mut cyl, Some(2), 0).unwrap();
    assert_eq!(gf.selected_faces, 4);
    assert_eq!(cyl.stats().ngons, 0);
    assert!(cyl.validate().is_ok());

    // 5. Seam-Based LSCM UV Unwrapping
    let mut uv_cube = create_primitive(&PrimitiveSpec::Cube { size: 1.0 });
    uv_cube.select_mode = SelectMode::Edge;
    apply_selection_query(
        &mut uv_cube,
        &SelectionQuery::Box {
            min: [-1.0, -1.0, 0.4],
            max: [1.0, 1.0, 0.6],
            world_space: false,
        },
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
    let marked = edit_ops::mark_seam(&mut uv_cube, false);
    assert!(marked >= 4);
    let islands = edit_ops::unwrap_uvs(&mut uv_cube, 0.02, false).unwrap();
    assert!(islands >= 2);
    for l in uv_cube.loops.iter().flatten() {
        assert!(l.uv.x >= 0.0 && l.uv.x <= 1.0 && l.uv.y >= 0.0 && l.uv.y <= 1.0);
    }

    // 6. Outward Winding Fix on build_curve_mesh -> directly compatible with voxel_remesh
    let mut tube = build_curve_mesh(&CurveSweepSpec {
        points: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 0.5], [0.2, 0.0, 1.0]],
        radii: None,
        radius: 0.25,
        taper_start: 1.0,
        taper_end: 1.0,
        aspect_y: 1.0,
        steps_per_segment: 4,
        ring_segments: 8,
        cap_ends: true,
        smooth: true,
        up_hint: None,
        mirror_x: false,
    })
    .unwrap();
    // Verify positive signed volume (outward normals) WITHOUT calling recalculate_normals
    let mut vol6 = 0.0f32;
    for fid in tube.face_ids() {
        let pts: Vec<Vec3> = tube.face_verts(fid).into_iter().map(|v| tube.vert(v).unwrap().pos).collect();
        let n = blend_core::math::polygon_normal_newell(&pts);
        for tri in blend_core::math::ear_clip_triangulate(&pts, n) {
            vol6 += pts[tri[0]].dot(pts[tri[1]].cross(pts[tri[2]]));
        }
    }
    assert!(vol6 > 0.0, "Swept curve mesh must wind outward (signed vol6 = {})", vol6);
    let (rv, rf) = voxel_remesh(&mut tube, 0.1, 1).unwrap();
    assert!(rv > 20 && rf > 20);

    // 7. Live Editable Bezier Curve Object (ObjectData::Curve) + Convert to Mesh
    let mut scene = Scene::new();
    let curve = CurveObject::from_control_points(
        &[[0.0, 0.0, 0.0], [0.5, 0.0, 0.5], [1.0, 0.2, 0.0]],
        false,
        0.1,
        BevelProfile::Square,
    )
    .unwrap();
    let cname = scene.add_curve(Some("Arch"), curve, [0.0; 3], [0.0; 3], [1.0; 3]).unwrap();
    assert!(scene.evaluated_mesh(&cname).unwrap().stats().faces > 10);
    let stats = scene.convert_curve_to_mesh(&cname).unwrap();
    assert!(stats.faces > 10);
    assert!(matches!(scene.find_object(&cname).unwrap().data, ObjectData::Mesh { .. }));
}

#[test]
fn test_view_projected_knife_cut_occlusion_and_interior_endpoints() {
    use blend_core::edit_ops::{knife_cut_with_options, KnifeCutOptions};
    use blend_core::math::Mat4;
    use blend_core::primitives::{create_primitive, PrimitiveSpec};

    // 1. Occluded view-projected cut on a Cube looking along +Y (hits front -Y face only)
    let mut cube_occ = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    let occ_res = knife_cut_with_options(
        &mut cube_occ,
        &[[-1.2, -2.0, 0.0], [1.2, -2.0, 0.0]],
        &Mat4::IDENTITY,
        KnifeCutOptions {
            world_space: false,
            only_selected: false,
            view_dir: Some([0.0, 1.0, 0.0]),
            occlude_geometry: true,
        },
    )
    .unwrap();
    assert!(occ_res.selected_edges >= 1, "Occluded view-projected cut should create cut edge");
    assert_eq!(
        cube_occ.face_ids().len(),
        7,
        "Occluded view-projected cut should split only the front face (6 -> 7)"
    );

    // 2. Cut-through (occlude_geometry = false) splits both front and back faces
    let mut cube_thru = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    let thru_res = knife_cut_with_options(
        &mut cube_thru,
        &[[-1.2, -2.0, 0.0], [1.2, -2.0, 0.0]],
        &Mat4::IDENTITY,
        KnifeCutOptions {
            world_space: false,
            only_selected: false,
            view_dir: Some([0.0, 1.0, 0.0]),
            occlude_geometry: false,
        },
    )
    .unwrap();
    assert!(thru_res.selected_edges >= 2);
    assert!(
        cube_thru.face_ids().len() > cube_occ.face_ids().len(),
        "Cut-through should split both front and back faces ({} vs {})",
        cube_thru.face_ids().len(),
        cube_occ.face_ids().len()
    );

    // 3. Arbitrary interior endpoints on a single Plane face
    let mut plane = create_primitive(&PrimitiveSpec::Plane { size: 2.0 });
    let before_verts = plane.vert_ids().len();
    let int_res = knife_cut_with_options(
        &mut plane,
        &[[-0.4, -0.25, 1.0], [0.4, 0.25, 1.0]],
        &Mat4::IDENTITY,
        KnifeCutOptions {
            world_space: false,
            only_selected: false,
            view_dir: Some([0.0, 0.0, -1.0]),
            occlude_geometry: true,
        },
    )
    .unwrap();
    assert!(
        plane.vert_ids().len() >= before_verts + 2,
        "Both interior endpoints should be inserted as vertices"
    );
    assert!(
        int_res.selected_edges >= 1,
        "Interior endpoints should be connected by a cut edge"
    );
    assert!(plane.face_ids().len() >= 5, "Plane should be cleanly subdivided around interior endpoints");
}

#[test]
fn knife_cut_preserves_concave_face_and_clips_at_occlusion() {
    use blend_core::bmesh::BMesh;
    use blend_core::edit_ops::{knife_cut_with_options, KnifeCutOptions};

    let options = KnifeCutOptions {
        view_dir: Some([0.0, 0.0, -1.0]),
        ..KnifeCutOptions::default()
    };
    let mut mesh = BMesh::new();
    let vertices = [
        [0., 0., 0.],
        [3., 0., 0.],
        [3., 1., 0.],
        [1., 1., 0.],
        [1., 3., 0.],
        [0., 3., 0.],
    ]
    .map(|p| mesh.add_vert(Vec3::from_array(p)));
    mesh.add_face(&vertices).unwrap();
    let cut = knife_cut_with_options(
        &mut mesh,
        &[[2.5, 0.5, 2.], [2.8, 0.7, 2.]],
        &Mat4::IDENTITY,
        options,
    )
    .unwrap();
    assert!(cut.selected_edges > 0);
    mesh.validate().unwrap();
    let area: f32 = mesh
        .face_ids()
        .iter()
        .map(|&fid| {
            let points: Vec<_> = mesh
                .face_verts(fid)
                .iter()
                .map(|&v| mesh.vert(v).unwrap().pos)
                .collect();
            let area = 0.5
                * points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .map(|(a, b)| a.cross(*b).z)
                    .sum::<f32>();
            assert!(area > 0.0, "All new faces must retain the original winding");
            area
        })
        .sum();
    assert!((area - 5.0).abs() < 1e-5);

    let mut layers = BMesh::new();
    for (extent, depth) in [(2., 0.), (1., 1.)] {
        let vertices = [
            [-extent, -extent, depth],
            [extent, -extent, depth],
            [extent, extent, depth],
            [-extent, extent, depth],
        ]
        .map(|p| layers.add_vert(Vec3::from_array(p)));
        layers.add_face(&vertices).unwrap();
    }
    let mut exposed = layers.clone();
    let cut = knife_cut_with_options(
        &mut exposed,
        &[[-3., 1.5, 2.], [3., 1.5, 2.]],
        &Mat4::IDENTITY,
        options,
    )
    .unwrap();
    assert_eq!(
        cut.selected_edges, 1,
        "The rear face is visible along the entire stroke"
    );
    let cut = knife_cut_with_options(
        &mut layers,
        &[[-3., 0.2, 2.], [3., 0.2, 2.]],
        &Mat4::IDENTITY,
        options,
    )
    .unwrap();
    assert!(
        cut.selected_edges >= 3,
        "Both exposed ends and the foreground should be cut"
    );
    let mut lengths = [0.0, 0.0];
    for eid in layers.edge_ids() {
        let edge = layers.edge(eid).unwrap();
        if edge.select {
            let [a, b] = [edge.v1, edge.v2].map(|v| layers.vert(v).unwrap().pos);
            if a.z == 0.0 {
                assert!(a.x.max(b.x) <= -1. + 1e-5 || a.x.min(b.x) >= 1. - 1e-5);
            }
            lengths[a.z as usize] += a.distance(b);
        }
    }
    assert!((lengths[0] - 2.).abs() < 1e-5 && (lengths[1] - 2.).abs() < 1e-5);
    layers.validate().unwrap();
}

#[test]
fn test_abf_uv_unwrap_and_overlap_diagnostics() {
    use blend_core::edit_ops::{diagnose_uv_overlaps, mark_seam, unwrap_uvs_with_options, UvUnwrapMethod};
    use blend_core::math::Vec2;
    use blend_core::primitives::{create_primitive, PrimitiveSpec};

    let mut cyl = create_primitive(&PrimitiveSpec::Cylinder {
        vertices: 12,
        radius: 1.0,
        depth: 2.0,
        cap_ends: true,
    });
    // Mark a vertical seam on the side wall
    for eid in cyl.edge_ids() {
        if let Some(e) = cyl.edge(eid) {
            let p1 = cyl.vert(e.v1).unwrap().pos;
            let p2 = cyl.vert(e.v2).unwrap().pos;
            if p1.x > 0.9 && p2.x > 0.9 && (p1.z - p2.z).abs() > 1.0 {
                cyl.edge_mut(eid).unwrap().select = true;
            }
        }
    }
    mark_seam(&mut cyl, false);

    let islands = unwrap_uvs_with_options(&mut cyl, 0.02, UvUnwrapMethod::Abf, false).unwrap();
    assert!(islands >= 1);
    let clean_report = diagnose_uv_overlaps(&cyl, false);
    assert!(clean_report.total_tris > 0);
    assert_eq!(clean_report.out_of_bounds_tris, 0);
    assert_eq!(clean_report.degenerate_tris, 0);

    // Deliberately create overlapping UVs on two faces of a cube and verify diagnostics catch it
    let mut cube = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    let fids = cube.face_ids();
    for &fid in &fids[0..2] {
        let loops = cube.face(fid).unwrap().loops.clone();
        let quad = [
            Vec2::new(0.1, 0.1),
            Vec2::new(0.6, 0.1),
            Vec2::new(0.6, 0.6),
            Vec2::new(0.1, 0.6),
        ];
        for (lid, uv) in loops.into_iter().zip(quad) {
            cube.loop_mut(lid).unwrap().uv = uv;
        }
    }
    let dirty_report = diagnose_uv_overlaps(&cube, false);
    assert!(
        dirty_report.overlapping_pairs > 0,
        "diagnose_uv_overlaps must detect overlapping UV faces"
    );
    assert!(dirty_report.overlapping_faces.len() >= 2);
}

#[test]
fn test_outline_text_kerning_editable_text_and_hierarchical_collections() {
    use blend_core::primitives::PrimitiveSpec;
    use blend_core::scene::{ObjectData, Scene};
    use blend_core::text::{FontMode, TextAlign, TextObject};

    // 1. Outline font + kerning check on "AV"
    let av_kerned = TextObject {
        text: "AV".into(),
        size: 1.0,
        depth: 0.1,
        font_mode: FontMode::Outline,
        kerning: true,
        letter_spacing: 0.0,
        stroke_width: 0.12,
        align: TextAlign::Center,
    };
    let av_unkerned = TextObject {
        kerning: false,
        ..av_kerned.clone()
    };
    let bm_kerned = av_kerned.to_bmesh().unwrap();
    let bm_unkerned = av_unkerned.to_bmesh().unwrap();
    let w_kerned = bm_kerned.aabb().size().x;
    let w_unkerned = bm_unkerned.aabb().size().x;
    assert!(
        w_kerned < w_unkerned,
        "Kerning on 'AV' should tighten advance width ({} < {})",
        w_kerned,
        w_unkerned
    );
    let center_x = bm_kerned.aabb().center().x;
    assert!(
        center_x.abs() < 0.05,
        "Center-aligned text should be centered near X=0 (got {})",
        center_x
    );

    // 2. Live editable ObjectData::Text + convert_text_to_mesh
    let mut scene = Scene::new();
    let tname = scene
        .add_text_object(
            Some("Title"),
            av_kerned,
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
        )
        .unwrap();
    assert!(matches!(
        scene.find_object(&tname).unwrap().data,
        ObjectData::Text { .. }
    ));
    assert!(scene.evaluated_mesh(&tname).is_some());
    let stats = scene.convert_text_to_mesh(&tname).unwrap();
    assert!(stats.faces > 0);
    assert!(matches!(
        scene.find_object(&tname).unwrap().data,
        ObjectData::Mesh { .. }
    ));

    // 3. Hierarchical collections + cycle detection
    let c1 = scene.add_primitive(Some("BoxA"), &PrimitiveSpec::Cube { size: 1.0 }, [0.0; 3], [0.0; 3], [1.0; 3]);
    let c2 = scene.add_primitive(Some("BoxB"), &PrimitiveSpec::Cube { size: 1.0 }, [2.0, 0.0, 0.0], [0.0; 3], [1.0; 3]);
    scene.data.collections.insert("Root".into(), vec![c1.clone()]);
    scene.data.collections.insert("Child".into(), vec![c2.clone()]);
    scene.set_collection_parent("Child", Some("Root")).unwrap();
    assert!(
        scene.set_collection_parent("Root", Some("Child")).is_err(),
        "Cycle Root -> Child -> Root must be rejected"
    );
    assert_eq!(scene.collection_descendants("Root"), vec!["Child".to_string()]);
    let members = scene.collection_members_recursive("Root");
    assert!(members.contains(&c1) && members.contains(&c2));
}

#[test]
fn test_multires_hierarchical_sculpt_coarse_edit_and_apply_base() {
    use blend_core::math::{Mat4, Vec3};
    use blend_core::modifiers::{
        encode_multires_displacements, evaluate_multires, evaluate_multires_sculpt_target,
        multires_apply_base,
    };
    use blend_core::primitives::{create_primitive, PrimitiveSpec};
    use blend_core::sculpt::{apply_sculpt_stroke, SculptBrush, SculptStrokeParams};
    use std::collections::HashMap;

    let mut base = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    let mut displacements: HashMap<u8, Vec<[f32; 3]>> = HashMap::new();

    // Evaluate level 2 un-sculpted limit mesh
    let limit_before = evaluate_multires(&base, 2, 2, true, &displacements);
    let max_z_limit = limit_before.aabb().max.z;

    // Sculpt a localized Draw bump on the top (+Z) of level 2
    let (mut sculpt_l2, ref_pos, ref_frames) =
        evaluate_multires_sculpt_target(&base, 2, 2, true, &displacements);
    let params = SculptStrokeParams {
        brush: SculptBrush::Draw,
        points: vec![[0.0, 0.0, max_z_limit]],
        radius: 0.45,
        strength: 0.9,
        invert: false,
        symmetry_x: false,
        world_space: false,
        snap_to_surface: false,
        ray_origin: None,
        dyntopo: false,
        dyntopo_detail: 0.0,
    };
    let hits = apply_sculpt_stroke(&mut sculpt_l2, &params, &Mat4::IDENTITY).unwrap();
    assert!(hits > 0);
    let deltas = encode_multires_displacements(&sculpt_l2, &ref_pos, &ref_frames);
    displacements.insert(2, deltas);

    // Base cage should remain untouched while level 2 has the sculpted bump
    let eval_l2 = evaluate_multires(&base, 2, 2, true, &displacements);
    let bump_height = eval_l2.aabb().max.z - max_z_limit;
    assert!(
        bump_height > 0.05,
        "Sculpted level-2 bump should raise max Z by > 0.05 (got {})",
        bump_height
    );
    assert!(
        (base.aabb().max.z - 1.0).abs() < 1e-4,
        "Level-0 base cage must stay untouched before coarse edit"
    );

    // Now edit coarse level-0 proportions (shift entire base mesh +0.5 along Z)
    for vid in base.vert_ids() {
        base.vert_mut(vid).unwrap().pos += Vec3::new(0.0, 0.0, 0.5);
    }
    base.recompute_normals();
    let eval_l2_shifted = evaluate_multires(&base, 2, 2, true, &displacements);
    assert!(
        (eval_l2_shifted.aabb().max.z - (eval_l2.aabb().max.z + 0.5)).abs() < 1e-3,
        "Level-2 sculpted detail must ride along cleanly with coarse base edits"
    );

    // apply_base should conform the base cage upward while keeping the evaluated level-2 surface intact
    let base_max_z_before = base.aabb().max.z;
    let eval_max_z_before = eval_l2_shifted.aabb().max.z;
    multires_apply_base(&mut base, 2, 2, true, &mut displacements);
    let eval_after_apply_base = evaluate_multires(&base, 2, 2, true, &displacements);
    assert!(
        (eval_after_apply_base.aabb().max.z - eval_max_z_before).abs() < 0.05,
        "apply_base must preserve the sculpted high-res surface ({} vs {})",
        eval_after_apply_base.aabb().max.z,
        eval_max_z_before
    );
    assert!(
        base.aabb().max.z >= base_max_z_before - 1e-3,
        "Base cage should remain valid after apply_base"
    );
}

#[test]
fn test_high_res_voxel_remesh_and_dyntopo_sliver_prevention() {
    use blend_core::math::Mat4;
    use blend_core::primitives::{create_primitive, PrimitiveSpec};
    use blend_core::sculpt::{
        apply_sculpt_stroke, mesh_sliver_stats, voxel_remesh_with_options, SculptBrush,
        SculptStrokeParams,
    };

    // 1. High-resolution narrow-band voxel_remesh exceeding the old 128 cap
    let mut low = create_primitive(&PrimitiveSpec::UvSphere {
        segments: 16,
        rings: 10,
        radius: 1.0,
    });
    let mut high = low.clone();
    let (_, low_faces) = voxel_remesh_with_options(&mut low, 0.02, 1, 0, 64).unwrap();
    let (high_verts, high_faces) = voxel_remesh_with_options(&mut high, 0.025, 1, 0, 160).unwrap();
    assert!(high_verts > 0 && high_faces > low_faces * 2,
        "High-res narrow-band remesh should yield significantly finer detail ({} vs {})",
        high_faces, low_faces
    );

    // 2. Aggressive Dyntopo Crease + Pinch strokes with sliver prevention
    let mut sphere = create_primitive(&PrimitiveSpec::UvSphere {
        segments: 20,
        rings: 12,
        radius: 1.0,
    });
    for brush in [SculptBrush::Crease, SculptBrush::Pinch] {
        let params = SculptStrokeParams {
            brush,
            points: vec![[-0.35, -0.92, 0.15], [0.0, -0.98, 0.15], [0.35, -0.92, 0.15]],
            radius: 0.35,
            strength: 0.85,
            invert: false,
            symmetry_x: true,
            world_space: false,
            snap_to_surface: true,
            ray_origin: None,
            dyntopo: true,
            dyntopo_detail: 0.09,
        };
        apply_sculpt_stroke(&mut sphere, &params, &Mat4::IDENTITY).unwrap();
    }
    let (severe_slivers, min_q) = mesh_sliver_stats(&sphere, 0.03);
    assert!(
        severe_slivers <= 2,
        "Dyntopo sliver prevention should eliminate pinched sliver triangles (found {}, min_q={})",
        severe_slivers,
        min_q
    );
}

#[test]
fn test_dyntopo_two_triangle_patch_preserves_faces_and_no_wire_edges() {
    use blend_core::bmesh::BMesh;
    use blend_core::math::{Mat4, Vec3};
    use blend_core::sculpt::{apply_sculpt_stroke, SculptBrush, SculptStrokeParams};

    // Case 1: Zero-strength stroke with coarse detail that triggers collapse checks on a 2-tri patch
    let mut bm_collapse = BMesh::new();
    let v0 = bm_collapse.add_vert(Vec3::new(-0.5, 0.0, 0.0));
    let v1 = bm_collapse.add_vert(Vec3::new(0.5, 0.0, 0.0));
    let v2 = bm_collapse.add_vert(Vec3::new(0.0, 0.5, 0.0));
    let v3 = bm_collapse.add_vert(Vec3::new(0.0, -0.5, 0.0));
    bm_collapse.add_face(&[v0, v1, v2]).unwrap();
    bm_collapse.add_face(&[v1, v0, v3]).unwrap();
    bm_collapse.recompute_normals();

    let params_collapse = SculptStrokeParams {
        brush: SculptBrush::Draw,
        points: vec![[0.0, 0.0, 0.0]],
        radius: 1.5,
        strength: 0.0,
        invert: false,
        symmetry_x: false,
        world_space: false,
        snap_to_surface: false,
        ray_origin: None,
        dyntopo: true,
        dyntopo_detail: 1.5,
    };
    apply_sculpt_stroke(&mut bm_collapse, &params_collapse, &Mat4::IDENTITY).unwrap();
    let stats_c = bm_collapse.stats();
    assert!(stats_c.faces >= 2, "2-triangle patch must not lose faces on collapse");
    let wire_edges_c = bm_collapse
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm_collapse.edge_faces(eid).is_empty())
        .count();
    assert_eq!(wire_edges_c, 0, "Collapse must not leave wire edges");

    // Case 2: Narrow diagonal that triggers edge flip on a 2-tri patch
    let mut bm_flip = BMesh::new();
    let a = bm_flip.add_vert(Vec3::new(-0.08, 0.0, 0.0));
    let b = bm_flip.add_vert(Vec3::new(0.08, 0.0, 0.0));
    let c = bm_flip.add_vert(Vec3::new(0.0, 1.0, 0.0));
    let d = bm_flip.add_vert(Vec3::new(0.0, -1.0, 0.0));
    bm_flip.add_face(&[a, b, c]).unwrap();
    bm_flip.add_face(&[b, a, d]).unwrap();
    bm_flip.recompute_normals();

    let params_flip = SculptStrokeParams {
        brush: SculptBrush::Draw,
        points: vec![[0.0, 0.0, 0.0]],
        radius: 2.0,
        strength: 0.0,
        invert: false,
        symmetry_x: false,
        world_space: false,
        snap_to_surface: false,
        ray_origin: None,
        dyntopo: true,
        dyntopo_detail: 0.25,
    };
    apply_sculpt_stroke(&mut bm_flip, &params_flip, &Mat4::IDENTITY).unwrap();
    let stats_f = bm_flip.stats();
    assert!(stats_f.faces >= 2, "2-triangle patch must keep faces after edge flip");
    let wire_edges_f = bm_flip
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm_flip.edge_faces(eid).is_empty())
        .count();
    assert_eq!(wire_edges_f, 0, "Edge flip must remove old diagonal without leaving wire edges");
}

#[test]
fn test_voxel_remesh_low_max_resolution_preserves_closed_rod() {
    use blend_core::primitives::{create_primitive, PrimitiveSpec};
    use blend_core::sculpt::voxel_remesh_with_options;

    let mut rod = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    for vid in rod.vert_ids() {
        if let Some(v) = rod.vert_mut(vid) {
            v.pos.y *= 0.12;
            v.pos.z *= 0.12;
        }
    }
    rod.recompute_normals();

    voxel_remesh_with_options(&mut rod, 0.04, 1, 0, 16).unwrap();
    let aabb = rod.aabb();
    assert!(
        aabb.max.x >= 0.85 && aabb.min.x <= -0.85,
        "Closed rod at max_resolution=16 must not be clipped (aabb={:?})",
        aabb
    );
    let boundary_edges = rod
        .edge_ids()
        .into_iter()
        .filter(|&eid| rod.edge_faces(eid).len() == 1)
        .count();
    assert_eq!(
        boundary_edges, 0,
        "Remeshed closed rod at max_resolution=16 must remain closed (found {} boundary edges)",
        boundary_edges
    );
}


#[test]
fn test_procedural_noise_voronoi_normal_bump_alpha_transmission_sss() {
    use blend_core::material::{AlphaMode, Material, ProceduralTexture};
    use blend_core::renderer::{render_scene_png, CameraView, RenderOptions, ShadingMode};
    use blend_core::scene::LightKind;

    // 1. Procedural Noise & Voronoi sampling + bump/normal map tangent normals
    let mut mat = Material { name: "AdvancedMat".into(), base_color: [0.85, 0.35, 0.25, 0.6], metallic: 0.1, roughness: 0.25, ..Default::default() };
    mat.texture = Some(ProceduralTexture::Noise {
        secondary_color: [0.15, 0.25, 0.75],
        scale: 6.0,
        octaves: 4,
        roughness: 0.55,
        seed: 7,
    });
    mat.bump_map = Some(ProceduralTexture::Voronoi {
        secondary_color: [0.1, 0.1, 0.1],
        scale: 8.0,
        randomness: 0.9,
        seed: 3,
    });
    mat.bump_strength = 1.2;
    mat.alpha_mode = AlphaMode::Blend;
    mat.transmission = 0.65;
    mat.ior = 1.48;
    mat.subsurface = 0.5;
    mat.subsurface_color = [1.0, 0.25, 0.15];

    let c_a = mat.sample_rgba(0.12, 0.34);
    let c_b = mat.sample_rgba(0.73, 0.81);
    assert!(
        (c_a[0] - c_b[0]).abs() + (c_a[1] - c_b[1]).abs() + (c_a[2] - c_b[2]).abs() > 0.01,
        "Procedural Noise should vary across UV coordinates"
    );
    assert!((c_a[3] - 0.6).abs() < 1e-4);

    let mut perturbed = false;
    for i in 1..10 {
        let u = i as f32 * 0.091;
        let v = i as f32 * 0.073;
        if let Some(tn) = mat.sample_normal_tangent(u, v) {
            if tn.x.abs() > 0.01 || tn.y.abs() > 0.01 {
                perturbed = true;
                break;
            }
        }
    }
    assert!(perturbed, "Voronoi bump_map must perturb tangent-space normals");
    let normal_png = mat.bake_normal_png(64).expect("bake_normal_png should produce PNG");
    assert_eq!(&normal_png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

    // 2. Render opaque backdrop behind a transmissive/alpha-blended sphere + SSS sphere
    let mut scene = Scene::new();
    scene.add_primitive(Some("Backdrop"), &PrimitiveSpec::Cube { size: 2.0 }, [0.0, 1.5, 0.0], [0.0; 3], [1.0; 3]);
    scene.add_primitive(
        Some("GlassSphere"),
        &PrimitiveSpec::UvSphere {
            segments: 16,
            rings: 10,
            radius: 0.8,
        },
        [0.0, -0.5, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene.data.materials.insert("AdvancedMat".into(), mat);
    let slot = scene.assign_material_slot("GlassSphere", "AdvancedMat").unwrap();
    if let Some(ObjectData::Mesh { mesh }) = scene.find_object_mut("GlassSphere").map(|o| &mut o.data) {
        for fid in mesh.face_ids() {
            if let Some(f) = mesh.face_mut(fid) {
                f.material_index = slot;
            }
        }
    }
    scene.add_light(
        Some("Key"),
        LightKind::Sun,
        [3.0, -4.0, 5.0],
        [45.0, 0.0, 30.0],
        [1.0, 0.96, 0.92],
        2.5,
    );
    scene.data.render.lighting = true;

    let png = render_scene_png(
        &scene,
        &RenderOptions {
            view: CameraView::Front,
            shading: ShadingMode::Solid,
            width: 160,
            height: 160,
            show_grid: false,
            show_axes: false,
            ..Default::default()
        },
    );
    assert_eq!(&png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    assert!(png.len() > 2000);
}

#[test]
fn test_omnidirectional_point_shadows_area_lights_and_hdr_environment() {
    use blend_core::math::Vec3;
    use blend_core::renderer::{render_scene_png, CameraView, RenderOptions, ShadingMode};
    use blend_core::scene::LightKind;
    use blend_core::studio::{HdrEnvironment, Light};

    // 1. Omnidirectional Point Cube Shadow: light at origin, occluders on both +X and -X
    let mut scene = Scene::new();
    scene.add_primitive(Some("OccluderPosX"), &PrimitiveSpec::Cube { size: 1.0 }, [1.5, 0.0, 0.0], [0.0; 3], [1.0; 3]);
    scene.add_primitive(Some("OccluderNegX"), &PrimitiveSpec::Cube { size: 1.0 }, [-1.5, 0.0, 0.0], [0.0; 3], [1.0; 3]);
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
    let lit_y = lights[0].shade(Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, -1.0, 0.0), base, 0.0, 0.6);
    let shadow_pos_x = lights[0].shade(Vec3::new(3.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), base, 0.0, 0.6);
    let shadow_neg_x = lights[0].shade(Vec3::new(-3.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), base, 0.0, 0.6);
    assert!(lit_y.x > 0.05, "Unoccluded +Y receiver should be lit ({:?})", lit_y);
    assert!(
        shadow_pos_x.x < lit_y.x * 0.25 && shadow_neg_x.x < lit_y.x * 0.25,
        "Omnidirectional cube shadow must occlude both +X ({:?}) and -X ({:?}) vs lit +Y ({:?})",
        shadow_pos_x,
        shadow_neg_x,
        lit_y
    );

    // 2. Physically sampled rectangular Area light
    let mut area_scene = Scene::new();
    area_scene.add_primitive(Some("Floor"), &PrimitiveSpec::Plane { size: 4.0 }, [0.0, 0.0, 0.0], [0.0; 3], [1.0; 3]);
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
    assert!(area_shade.x > 0.1, "Area light 3x3 emitter sampling should illuminate floor ({:?})", area_shade);

    // 3. Radiance .hdr RGBE parser + HDR IBL + ACES Filmic render
    let mut hdr_bytes = b"#?RADIANCE
FORMAT=32-bit_rle_rgbe

-Y 2 +X 4
".to_vec();
    for _ in 0..8 {
        // RGBE pixel: bright warm sky (exponent 130 => 2^(130-128) = 4.0)
        hdr_bytes.extend_from_slice(&[200, 180, 140, 130]);
    }
    let img = HdrEnvironment::load_equirectangular(&hdr_bytes).expect("Valid Radiance HDR should parse");
    assert_eq!((img.width, img.height), (4, 2));
    assert!(img.rgb[0] > 2.5, "RGBE decoded radiance should preserve HDR > 1.0 ({})", img.rgb[0]);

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

#[test]
fn test_multiple_cameras_and_glb_camera_light_material_export() {
    use blend_core::export::export_glb_bytes;
    use blend_core::material::{AlphaMode, Material, ProceduralTexture};
    use blend_core::renderer::{render_scene_png, CameraView, RenderOptions, ShadingMode};
    use blend_core::scene::LightKind;

    let mut scene = Scene::new();
    scene.add_primitive(Some("Hero"), &PrimitiveSpec::Cube { size: 1.5 }, [0.0, 0.0, 0.75], [0.0; 3], [1.0; 3]);

    let mut glass = Material { name: "Crystal".into(), base_color: [0.7, 0.9, 1.0, 0.55], metallic: 0.05, roughness: 0.15, ..Default::default() };
    glass.alpha_mode = AlphaMode::Blend;
    glass.transmission = 0.8;
    glass.ior = 1.52;
    glass.bump_map = Some(ProceduralTexture::Noise {
        secondary_color: [0.2, 0.2, 0.2],
        scale: 5.0,
        octaves: 3,
        roughness: 0.5,
        seed: 1,
    });
    scene.data.materials.insert("Crystal".into(), glass);
    let slot = scene.assign_material_slot("Hero", "Crystal").unwrap();
    if let Some(ObjectData::Mesh { mesh }) = scene.find_object_mut("Hero").map(|o| &mut o.data) {
        for fid in mesh.face_ids() {
            if let Some(f) = mesh.face_mut(fid) {
                f.material_index = slot;
            }
        }
    }

    let cam_a = scene
        .add_camera(Some("CamFront"), [0.0, -5.0, 1.0], [0.0, 0.0, 0.0], Some([0.0, 0.0, 0.75]), 45.0, None, 0.05, 100.0, true)
        .unwrap();
    let cam_b = scene
        .add_camera(Some("CamTopOrtho"), [0.0, 0.0, 6.0], [0.0, 0.0, 0.0], Some([0.0, 0.0, 0.75]), 45.0, Some(4.0), 0.05, 100.0, false)
        .unwrap();
    assert_eq!(scene.data.active_camera.as_deref(), Some(cam_a.as_str()));

    scene.add_light(Some("SunKey"), LightKind::Sun, [3.0, -3.0, 6.0], [40.0, 0.0, 20.0], [1.0, 0.98, 0.9], 3.0);
    scene.add_light_with_size(Some("AreaFill"), LightKind::Area, [-3.0, -2.0, 3.0], [0.0, 0.0, 0.0], [0.7, 0.85, 1.0], 2.0, 1.8, Some(1.2));

    let img_a = render_scene_png(
        &scene,
        &RenderOptions {
            view: CameraView::Camera,
            shading: ShadingMode::Solid,
            width: 128,
            height: 128,
            show_grid: false,
            show_axes: false,
            ..Default::default()
        },
    );
    scene.set_active_camera(Some(&cam_b)).unwrap();
    let img_b = render_scene_png(
        &scene,
        &RenderOptions {
            view: CameraView::Camera,
            shading: ShadingMode::Solid,
            width: 128,
            height: 128,
            show_grid: false,
            show_axes: false,
            ..Default::default()
        },
    );
    assert_ne!(img_a, img_b, "Switching active camera must change rendered image");

    // Export GLB and verify JSON chunk contains cameras, KHR_lights_punctual, normalTexture, transmission & IOR
    let glb = export_glb_bytes(&scene).expect("GLB export should succeed");
    assert_eq!(&glb[0..4], b"glTF");
    let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    let gltf: serde_json::Value = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();

    let cams = gltf["cameras"].as_array().expect("cameras array in GLB");
    assert_eq!(cams.len(), 2);
    assert_eq!(cams[0]["type"], "perspective");
    assert_eq!(cams[1]["type"], "orthographic");

    let lights = gltf["extensions"]["KHR_lights_punctual"]["lights"]
        .as_array()
        .expect("KHR_lights_punctual lights in GLB");
    assert_eq!(lights.len(), 2);
    assert_eq!(lights[0]["type"], "directional");
    assert_eq!(lights[1]["extras"]["meteor_light_kind"], "area");

    let exts: Vec<&str> = gltf["extensionsUsed"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(exts.contains(&"KHR_lights_punctual"));
    assert!(exts.contains(&"KHR_materials_transmission"));
    assert!(exts.contains(&"KHR_materials_ior"));

    let crystal = gltf["materials"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "Crystal")
        .expect("Crystal material in GLB");
    assert_eq!(crystal["alphaMode"], "BLEND");
    assert!(crystal["normalTexture"]["index"].is_u64());
    assert!(crystal["extensions"]["KHR_materials_transmission"]["transmissionFactor"].as_f64().unwrap() > 0.7);
    assert!((crystal["extensions"]["KHR_materials_ior"]["ior"].as_f64().unwrap() - 1.52).abs() < 1e-3);
}

#[test]
fn test_glb_camera_light_orientation_procedural_alpha_and_shadow_fixes() {
    use blend_core::export::export_glb_bytes;
    use blend_core::material::{AlphaMode, Material, ProceduralTexture};
    use blend_core::math::Vec3;
    use blend_core::scene::LightKind;
    use blend_core::studio::Light;

    // 1. Camera aimed at origin and unrotated Sun must use Y-up camera/light node orientation
    let mut scene = Scene::new();
    scene
        .add_camera(
            Some("AimedCam"),
            [0.0, -5.0, 0.0],
            [0.0, 0.0, 0.0],
            Some([0.0, 0.0, 0.0]),
            45.0,
            None,
            0.05,
            100.0,
            true,
        )
        .unwrap();
    scene.add_light(
        Some("SunDown"),
        LightKind::Sun,
        [0.0, 0.0, 5.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        3.0,
    );

    // 2. Procedural Noise material with alpha=0.5 must not double-apply alpha in baked PNG + GLB factor
    let mut noise_mat = Material {
        name: "HalfAlphaNoise".into(),
        base_color: [0.8, 0.4, 0.2, 0.5],
        alpha_mode: AlphaMode::Blend,
        ..Default::default()
    };
    noise_mat.texture = Some(ProceduralTexture::Noise {
        secondary_color: [0.2, 0.6, 0.9],
        scale: 4.0,
        octaves: 3,
        roughness: 0.5,
        seed: 9,
    });
    let baked_png = noise_mat.bake_texture_png(16).unwrap();
    let img_dec = image::load_from_memory(&baked_png).unwrap().to_rgba8();
    assert_eq!(
        img_dec.get_pixel(0, 0)[3],
        255,
        "Baked procedural PNG must keep alpha=255 so baseColorFactor applies base_color[3] once"
    );
    scene.data.materials.insert("HalfAlphaNoise".into(), noise_mat);

    let glb = export_glb_bytes(&scene).unwrap();
    let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    let gltf: serde_json::Value = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();

    let cam_node = gltf["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["name"] == "AimedCam")
        .unwrap();
    let cm: Vec<f32> = cam_node["matrix"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect();
    // Column 3 = translation (0, 0, +5); -Column 2 = forward (0, 0, -1); Column 1 = up (0, 1, 0)
    assert!((cm[12] - 0.0).abs() < 1e-4 && (cm[13] - 0.0).abs() < 1e-4 && (cm[14] - 5.0).abs() < 1e-4, "cam pos={:?}", &cm[12..15]);
    assert!(cm[8].abs() < 1e-4 && cm[9].abs() < 1e-4 && (-cm[10] - (-1.0)).abs() < 1e-4, "cam fwd={:?}", [-cm[8], -cm[9], -cm[10]]);
    assert!(cm[4].abs() < 1e-4 && (cm[5] - 1.0).abs() < 1e-4 && cm[6].abs() < 1e-4, "cam up={:?}", &cm[4..7]);

    let sun_node = gltf["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["name"] == "SunDown")
        .unwrap();
    let sm: Vec<f32> = sun_node["matrix"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect();
    // Unrotated Sun emits along -Z_local => in glTF Y-up must point straight down (0, -1, 0)
    assert!(
        sm[8].abs() < 1e-4 && (-sm[9] - (-1.0)).abs() < 1e-4 && sm[10].abs() < 1e-4,
        "Unrotated Sun forward in glTF Y-up should be (0, -1, 0), got {:?}",
        [-sm[8], -sm[9], -sm[10]]
    );

    let exported_noise = gltf["materials"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "HalfAlphaNoise")
        .unwrap();
    let factor_a = exported_noise["pbrMetallicRoughness"]["baseColorFactor"][3]
        .as_f64()
        .unwrap();
    assert!((factor_a - 0.5).abs() < 1e-4);

    // 3. Fully alpha-masked cutout plane must NOT cast a shadow
    let mut cutout_scene = Scene::new();
    cutout_scene.add_primitive(Some("Receiver"), &PrimitiveSpec::Plane { size: 4.0 }, [0.0, 0.0, 0.0], [0.0; 3], [1.0; 3]);
    cutout_scene.add_primitive(Some("Cutout"), &PrimitiveSpec::Plane { size: 2.0 }, [0.0, 0.0, 1.5], [0.0; 3], [1.0; 3]);
    let cutout_mat = Material {
        name: "InvisibleCutout".into(),
        base_color: [1.0, 1.0, 1.0, 0.0],
        alpha_mode: AlphaMode::Mask { cutoff: 0.5 },
        ..Default::default()
    };
    cutout_scene.data.materials.insert("InvisibleCutout".into(), cutout_mat);
    let slot = cutout_scene.assign_material_slot("Cutout", "InvisibleCutout").unwrap();
    if let Some(ObjectData::Mesh { mesh }) = cutout_scene.find_object_mut("Cutout").map(|o| &mut o.data) {
        for fid in mesh.face_ids() {
            if let Some(f) = mesh.face_mut(fid) {
                f.material_index = slot;
            }
        }
    }
    cutout_scene.add_light(Some("TopSun"), LightKind::Sun, [0.0, 0.0, 5.0], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], 2.0);
    cutout_scene.data.render.lighting = true;
    cutout_scene.data.render.shadows = true;
    let mut cutout_lights = Light::collect(&cutout_scene);
    Light::build_shadows(&mut cutout_lights, &cutout_scene, Vec3::ZERO, 3.0);
    let recv_lit = cutout_lights[0].shade(Vec3::ZERO, Vec3::Z, Vec3::Z, Vec3::new(1.0, 1.0, 1.0), 0.0, 0.8);
    assert!(
        recv_lit.x > 1.8,
        "Fully alpha-masked cutout must not darken receiver (got {:?})",
        recv_lit
    );

    // 4. Area light with central occluder blocking only the center sample must produce partial occlusion
    let mut area_scene = Scene::new();
    area_scene.add_primitive(Some("Floor"), &PrimitiveSpec::Plane { size: 6.0 }, [0.0, 0.0, 0.0], [0.0; 3], [1.0; 3]);
    area_scene.add_primitive(Some("CenterBlocker"), &PrimitiveSpec::Cube { size: 0.7 }, [0.0, 0.0, 1.5], [0.0; 3], [1.0; 3]);
    area_scene.add_light_with_size(
        Some("Softbox"),
        LightKind::Area,
        [0.0, 0.0, 3.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        8.0,
        4.0,
        Some(4.0),
    );
    area_scene.data.render.lighting = true;
    area_scene.data.render.shadows = true;
    let mut area_lights = Light::collect(&area_scene);
    Light::build_shadows(&mut area_lights, &area_scene, Vec3::ZERO, 4.0);
    let partial = area_lights[0].shade(Vec3::ZERO, Vec3::Z, Vec3::Z, Vec3::new(0.8, 0.8, 0.8), 0.0, 0.7);

    let mut unoccluded_scene = Scene::new();
    unoccluded_scene.add_primitive(Some("Floor"), &PrimitiveSpec::Plane { size: 6.0 }, [0.0, 0.0, 0.0], [0.0; 3], [1.0; 3]);
    unoccluded_scene.add_light_with_size(
        Some("Softbox"),
        LightKind::Area,
        [0.0, 0.0, 3.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        8.0,
        4.0,
        Some(4.0),
    );
    unoccluded_scene.data.render.lighting = true;
    unoccluded_scene.data.render.shadows = true;
    let mut unocc_lights = Light::collect(&unoccluded_scene);
    Light::build_shadows(&mut unocc_lights, &unoccluded_scene, Vec3::ZERO, 4.0);
    let full = unocc_lights[0].shade(Vec3::ZERO, Vec3::Z, Vec3::Z, Vec3::new(0.8, 0.8, 0.8), 0.0, 0.7);

    assert!(
        partial.x > full.x * 0.45 && partial.x < full.x * 0.95,
        "Area light with center blocker must exhibit partial per-sample occlusion (partial={:?}, full={:?})",
        partial,
        full
    );
}

#[test]
fn test_armature_fk_ik_constraints_and_skinning() {
    use blend_core::rigging::{Bone, BoneConstraint};

    let mut scene = Scene::new();
    let bones = vec![
        Bone::new("Upper", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], None),
        Bone::new("Lower", [0.0, 0.0, 1.0], [0.0, 0.0, 2.0], Some("Upper".into())),
    ];
    scene
        .add_armature(Some("Arm"), bones, [0.0; 3], [0.0; 3], [1.0; 3])
        .unwrap();

    // 1. FK hierarchy: local +Y runs along the bone, so rotating 90 deg around local X swings Lower tail to radius ~2.0 in XY plane
    scene
        .pose_bone("Arm", "Upper", None, Some([90.0, 0.0, 0.0]), None, false)
        .unwrap();
    if let blend_core::scene::ObjectData::Armature { armature } = &scene.find_object("Arm").unwrap().data {
        let eval = armature.evaluated_bones();
        let lower = eval.iter().find(|b| b.name == "Lower").unwrap();
        let radial = lower.tail[0].hypot(lower.tail[1]);
        assert!(
            (radial - 2.0).abs() < 1e-3 && lower.tail[2].abs() < 1e-3,
            "Expected Lower tail swung 90 deg to radial~2.0, z~0.0, got {:?}",
            lower.tail
        );
    } else {
        panic!("Arm is not an Armature");
    }

    // 2. LimitRotation constraint clamps Upper X rotation to <= 45 deg
    scene
        .set_bone_constraint(
            "Arm",
            "Upper",
            BoneConstraint::LimitRotation {
                min_deg: [-45.0, -180.0, -180.0],
                max_deg: [45.0, 180.0, 180.0],
                enabled: true,
            },
            true,
        )
        .unwrap();
    if let blend_core::scene::ObjectData::Armature { armature } = &scene.find_object("Arm").unwrap().data {
        let eval = armature.evaluated_bones();
        let lower = eval.iter().find(|b| b.name == "Lower").unwrap();
        let radial = lower.tail[0].hypot(lower.tail[1]);
        let expected = 2.0 * std::f32::consts::FRAC_PI_4.sin();
        assert!(
            (radial - expected).abs() < 1e-2,
            "LimitRotation should clamp tail radial to ~{expected}, got {:?} (radial={radial})",
            lower.tail
        );
    }

    // 3. CopyRotation: add Follower bone copying Upper's clamped 45 deg X rotation
    scene
        .add_bone_to_armature(
            "Arm",
            Bone::new("Follower", [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], None),
        )
        .unwrap();
    scene
        .set_bone_constraint(
            "Arm",
            "Follower",
            BoneConstraint::CopyRotation {
                target_bone: "Upper".into(),
                influence: 1.0,
                enabled: true,
            },
            true,
        )
        .unwrap();
    if let blend_core::scene::ObjectData::Armature { armature } = &scene.find_object("Arm").unwrap().data {
        let eval = armature.evaluated_bones();
        let follower = eval.iter().find(|b| b.name == "Follower").unwrap();
        assert!(
            follower.tail[2] < 0.8,
            "CopyRotation should tilt Follower by 45 deg (z < 0.8), got {:?}",
            follower.tail
        );
    }

    // 4. 2-bone CCD IK solver reaching target with pole_target
    scene.clear_bone_constraints("Arm", "Upper").unwrap();
    scene
        .pose_bone("Arm", "Upper", Some([0.0; 3]), Some([0.0; 3]), Some([1.0; 3]), false)
        .unwrap();
    let ik_target = [1.2, 0.0, 1.0];
    scene
        .set_bone_constraint(
            "Arm",
            "Lower",
            BoneConstraint::Ik {
                target: ik_target,
                chain_length: 2,
                iterations: 40,
                pole_target: Some([0.0, 2.0, 1.0]),
                enabled: true,
            },
            true,
        )
        .unwrap();
    if let blend_core::scene::ObjectData::Armature { armature } = &scene.find_object("Arm").unwrap().data {
        let eval = armature.evaluated_bones();
        let lower = eval.iter().find(|b| b.name == "Lower").unwrap();
        let err = (Vec3::from_array(lower.tail) - Vec3::from_array(ik_target)).length();
        assert!(
            err < 0.06,
            "2-bone CCD IK should reach {:?} within 0.06, got {:?} (err={err})",
            ik_target,
            lower.tail
        );
    }

    // 5. Auto-weighting + LBS skinning deforms a mesh cleanly
    scene.clear_bone_constraints("Arm", "Lower").unwrap();
    scene.remove_bone_from_armature("Arm", "Follower").unwrap();
    scene.add_primitive(
        Some("Limb"),
        &PrimitiveSpec::Cylinder {
            vertices: 12,
            radius: 0.25,
            depth: 2.0,
            cap_ends: true,
        },
        [0.0, 0.0, 1.0],
        [0.0; 3],
        [1.0; 3],
    );
    let weighted = scene.skin_mesh_auto_weights("Limb", "Arm", 4, 2.0, true).unwrap();
    assert!(weighted > 0);

    let rest_mesh = scene.evaluated_mesh("Limb").unwrap();
    let rest_max_r = rest_mesh
        .vert_ids()
        .iter()
        .map(|&v| {
            let p = rest_mesh.vert(v).unwrap().pos;
            p.x.hypot(p.y)
        })
        .fold(0.0_f32, f32::max);
    assert!(rest_max_r < 0.35);

    // Bend Lower bone 90 deg around local X -> upper half of cylinder bends outward
    scene
        .pose_bone("Arm", "Lower", None, Some([90.0, 0.0, 0.0]), None, false)
        .unwrap();
    let posed_mesh = scene.evaluated_mesh("Limb").unwrap();
    let posed_max_r = posed_mesh
        .vert_ids()
        .iter()
        .map(|&v| {
            let p = posed_mesh.vert(v).unwrap().pos;
            p.x.hypot(p.y)
        })
        .fold(0.0_f32, f32::max);
    assert!(
        posed_max_r > 0.75,
        "Skinned mesh top should bend significantly outward (rest_max_r={rest_max_r}, posed_max_r={posed_max_r})"
    );
}

#[test]
fn test_shape_keys_timeline_interpolation_and_animated_glb_export() {
    use blend_core::animation::{AnimationTarget, InterpolationMode};
    use blend_core::rigging::Bone;
    use std::collections::BTreeMap;

    let mut scene = Scene::new();
    scene.add_primitive(
        Some("Box"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 0.0, 0.5],
        [0.0; 3],
        [1.0; 3],
    );
    scene
        .add_armature(
            Some("Rig"),
            vec![
                Bone::new("Root", [0.0, 0.0, 0.0], [0.0, 0.0, 0.5], None),
                Bone::new("Tip", [0.0, 0.0, 0.5], [0.0, 0.0, 1.0], Some("Root".into())),
            ],
            [0.0; 3],
            [0.0; 3],
            [1.0; 3],
        )
        .unwrap();
    scene.skin_mesh_auto_weights("Box", "Rig", 4, 2.0, true).unwrap();

    // Add a ShapeKey lifting top vertices (+0.5 Z)
    let mut deltas = BTreeMap::new();
    if let blend_core::scene::ObjectData::Mesh { mesh } = &scene.find_object("Box").unwrap().data {
        for vid in mesh.vert_ids() {
            if mesh.vert(vid).unwrap().pos.z > 0.0 {
                deltas.insert(vid.0, [0.0, 0.0, 0.5]);
            }
        }
    }
    scene.add_shape_key("Box", "Stretch", deltas, 0.0).unwrap();

    // Verify ShapeKey deformation at value=1.0
    scene.set_shape_key_value("Box", "Stretch", 1.0).unwrap();
    let stretched = scene.evaluated_mesh("Box").unwrap();
    let max_z = stretched
        .vert_ids()
        .iter()
        .map(|&v| stretched.vert(v).unwrap().pos.z)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!((max_z - 1.0).abs() < 1e-3, "Expected top z=1.0 with Stretch=1.0, got {max_z}");

    // Keyframe tracks: Constant (ObjectLocation), Linear (BoneRotation), Bezier (ShapeKeyValue)
    let loc_target = AnimationTarget::ObjectLocation { object: "Box".into() };
    scene.insert_keyframe(loc_target.clone(), 0.0, vec![0.0, 0.0, 0.5], InterpolationMode::Constant).unwrap();
    scene.insert_keyframe(loc_target.clone(), 10.0, vec![2.0, 0.0, 0.5], InterpolationMode::Constant).unwrap();

    let bone_target = AnimationTarget::BoneRotation {
        armature: "Rig".into(),
        bone: "Tip".into(),
    };
    scene.insert_keyframe(bone_target.clone(), 0.0, vec![0.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();
    scene.insert_keyframe(bone_target.clone(), 20.0, vec![90.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();

    let sk_target = AnimationTarget::ShapeKeyValue {
        object: "Box".into(),
        shape_key: "Stretch".into(),
    };
    scene.insert_keyframe(sk_target.clone(), 0.0, vec![0.0], InterpolationMode::Bezier).unwrap();
    scene.insert_keyframe(sk_target.clone(), 10.0, vec![0.8], InterpolationMode::Bezier).unwrap();
    scene.insert_keyframe(sk_target.clone(), 20.0, vec![0.2], InterpolationMode::Bezier).unwrap();

    // Evaluate at frame 5: Constant still 0, Linear bone rot = 22.5, Bezier smoothly between 0 and 0.8
    scene.set_frame(5.0);
    assert!((scene.find_object("Box").unwrap().location[0] - 0.0).abs() < 1e-4);
    if let blend_core::scene::ObjectData::Armature { armature } = &scene.find_object("Rig").unwrap().data {
        let tip = armature.find_bone("Tip").unwrap();
        assert!((tip.pose_rotation_deg[0] - 22.5).abs() < 1e-3);
    }
    if let blend_core::scene::ObjectData::Mesh { mesh } = &scene.find_object("Box").unwrap().data {
        let sk_val = mesh.shape_keys[0].value;
        assert!(sk_val > 0.1 && sk_val < 0.75, "Bezier midpoint should be smooth, got {sk_val}");
    }

    // Evaluate at frame 10: Constant jumps to 2.0, Linear = 45.0, Bezier = 0.8
    scene.set_frame(10.0);
    assert!((scene.find_object("Box").unwrap().location[0] - 2.0).abs() < 1e-4);
    if let blend_core::scene::ObjectData::Mesh { mesh } = &scene.find_object("Box").unwrap().data {
        assert!((mesh.shape_keys[0].value - 0.8).abs() < 1e-3);
    }

    // Export animated .glb and inspect JSON chunk
    let glb = blend_core::export::export_glb_bytes(&scene).unwrap();
    assert_eq!(&glb[0..4], b"glTF");
    let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    let gltf: serde_json::Value = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();

    let skins = gltf["skins"].as_array().expect("GLB must contain skins[]");
    assert_eq!(skins.len(), 1);
    assert_eq!(skins[0]["joints"].as_array().unwrap().len(), 2);
    assert!(skins[0]["inverseBindMatrices"].is_number());

    let meshes = gltf["meshes"].as_array().expect("GLB must contain meshes[]");
    let prim = &meshes[0]["primitives"][0];
    assert!(prim["attributes"]["JOINTS_0"].is_number(), "Skinned mesh needs JOINTS_0");
    assert!(prim["attributes"]["WEIGHTS_0"].is_number(), "Skinned mesh needs WEIGHTS_0");
    assert!(
        prim["targets"].as_array().is_some_and(|t| !t.is_empty()),
        "Mesh with ShapeKey must export morph targets[]"
    );
    assert!(meshes[0]["weights"].as_array().is_some_and(|w| w.len() == 1));

    let anims = gltf["animations"].as_array().expect("GLB must contain animations[]");
    assert_eq!(anims.len(), 1);
    let channels = anims[0]["channels"].as_array().unwrap();
    let paths: Vec<&str> = channels
        .iter()
        .filter_map(|c| c["target"]["path"].as_str())
        .collect();
    assert!(paths.contains(&"translation"), "Expected translation channel, got {:?}", paths);
    assert!(paths.contains(&"rotation"), "Expected rotation channel, got {:?}", paths);
    assert!(paths.contains(&"weights"), "Expected morph weights channel, got {:?}", paths);
}

#[test]
fn test_skinned_mesh_offset_ik_glb_and_constant_interpolation_fixes() {
    use blend_core::animation::{AnimationTarget, InterpolationMode};
    use blend_core::export::export_glb_bytes;
    use blend_core::math::{Mat4, Vec3};
    use blend_core::rigging::{Bone, BoneConstraint, ShapeKey};
    use std::collections::BTreeMap;

    // Helper to read f32 accessor from GLB
    let read_f32_accessor = |glb: &[u8], gltf: &serde_json::Value, acc_idx: usize| -> Vec<f32> {
        let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
        let bin_start = 20 + json_len + 8; // skip BIN chunk header (8 bytes)
        let acc = &gltf["accessors"][acc_idx];
        let bv = &gltf["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
        let offset = bv["byteOffset"].as_u64().unwrap() as usize + acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let count = acc["count"].as_u64().unwrap() as usize;
        let comps = match acc["type"].as_str().unwrap() {
            "SCALAR" => 1,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            _ => 1,
        };
        let mut out = Vec::with_capacity(count * comps);
        for i in 0..(count * comps) {
            let p = bin_start + offset + i * 4;
            out.push(f32::from_le_bytes([glb[p], glb[p + 1], glb[p + 2], glb[p + 3]]));
        }
        out
    };

    // 1. Skinned mesh translated to X=3 must retain X=[2..4] placement via inverseBindMatrices
    let mut scene = Scene::new();
    let arm_name = scene
        .add_armature(
            Some("Rig"),
            vec![
                Bone::new("Root", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], None),
                Bone::new("Tip", [0.0, 0.0, 1.0], [0.0, 0.0, 2.0], Some("Root".into())),
            ],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
        )
        .unwrap();
    scene.add_primitive(
        Some("OffsetBox"),
        &PrimitiveSpec::Cube { size: 2.0 },
        [3.0, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene.skin_mesh_auto_weights("OffsetBox", &arm_name, 4, 2.0, true).unwrap();

    let glb_before_ik = export_glb_bytes(&scene).unwrap();
    let jl0 = u32::from_le_bytes([glb_before_ik[12], glb_before_ik[13], glb_before_ik[14], glb_before_ik[15]]) as usize;
    let gltf0: serde_json::Value = serde_json::from_slice(&glb_before_ik[20..20 + jl0]).unwrap();
    let ibm0 = read_f32_accessor(&glb_before_ik, &gltf0, gltf0["skins"][0]["inverseBindMatrices"].as_u64().unwrap() as usize);
    let ibm_root = Mat4::from_cols(
        [ibm0[0], ibm0[1], ibm0[2], ibm0[3]],
        [ibm0[4], ibm0[5], ibm0[6], ibm0[7]],
        [ibm0[8], ibm0[9], ibm0[10], ibm0[11]],
        [ibm0[12], ibm0[13], ibm0[14], ibm0[15]],
    );
    // Joint 0 global in Y-up is identity (at origin, aligned with Y-up via basis * local_rest * basis_inv)
    let j0_node = &gltf0["nodes"][gltf0["skins"][0]["joints"][0].as_u64().unwrap() as usize];
    let jt = j0_node["translation"].as_array().unwrap();
    let jq = j0_node["rotation"].as_array().unwrap();
    let rot_m = {
        let x = jq[0].as_f64().unwrap() as f32;
        let y = jq[1].as_f64().unwrap() as f32;
        let z = jq[2].as_f64().unwrap() as f32;
        let w = jq[3].as_f64().unwrap() as f32;
        Mat4::from_cols(
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y), 0.0],
            [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x), 0.0],
            [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y), 0.0],
            [jt[0].as_f64().unwrap() as f32, jt[1].as_f64().unwrap() as f32, jt[2].as_f64().unwrap() as f32, 1.0],
        )
    };
    let skin_xform = rot_m * ibm_root;
    let p_min_x = skin_xform.transform_point(Vec3::new(-1.0, 0.0, 0.0)).x;
    let p_max_x = skin_xform.transform_point(Vec3::new(1.0, 0.0, 0.0)).x;
    assert!(
        (p_min_x - 2.0).abs() < 1e-3 && (p_max_x - 4.0).abs() < 1e-3,
        "Skinned OffsetBox in GLB must span X=[2, 4], got [{}, {}]",
        p_min_x,
        p_max_x
    );

    // 2. IK pose must update exported GLB joint rotations
    scene
        .set_bone_constraint(
            &arm_name,
            "Tip",
            BoneConstraint::Ik {
                target: [1.3, 1.1, 0.4],
                chain_length: 2,
                iterations: 20,
                pole_target: None,
                enabled: true,
            },
            true,
        )
        .unwrap();
    let glb_after_ik = export_glb_bytes(&scene).unwrap();
    let jl1 = u32::from_le_bytes([glb_after_ik[12], glb_after_ik[13], glb_after_ik[14], glb_after_ik[15]]) as usize;
    let gltf1: serde_json::Value = serde_json::from_slice(&glb_after_ik[20..20 + jl1]).unwrap();
    let j0_rot_before = gltf0["nodes"][gltf0["skins"][0]["joints"][0].as_u64().unwrap() as usize]["rotation"].clone();
    let j0_rot_after = gltf1["nodes"][gltf1["skins"][0]["joints"][0].as_u64().unwrap() as usize]["rotation"].clone();
    assert_ne!(
        j0_rot_before, j0_rot_after,
        "IK pose must update joint rotation in GLB export"
    );

    // 3. Scalar value for ObjectLocation must be rejected
    assert!(
        scene
            .insert_keyframe(
                AnimationTarget::ObjectLocation {
                    object: "OffsetBox".into(),
                },
                0.0,
                vec![2.0],
                InterpolationMode::Linear,
            )
            .is_err(),
        "Scalar keyframe value for 3D ObjectLocation must fail validation"
    );

    // 4. Constant interpolation at frames 0, 12, 24 must evaluate frame 12 accurately & export STEP
    let mut anim_scene = Scene::new();
    anim_scene.add_primitive(Some("MorphCube"), &PrimitiveSpec::Cube { size: 1.0 }, [0.0; 3], [0.0; 3], [1.0; 3]);
    let mut deltas = BTreeMap::new();
    deltas.insert(0, [0.0, 0.0, 0.5]);
    anim_scene.add_shape_key("MorphCube", "Lift", deltas, 0.0).unwrap();
    let _ = ShapeKey::new("UnusedCheck");

    let loc_t = AnimationTarget::ObjectLocation { object: "MorphCube".into() };
    let sk_t = AnimationTarget::ShapeKeyValue { object: "MorphCube".into(), shape_key: "Lift".into() };
    anim_scene.insert_keyframe(loc_t.clone(), 0.0, vec![0.0, 0.0, 0.0], InterpolationMode::Constant).unwrap();
    anim_scene.insert_keyframe(loc_t.clone(), 12.0, vec![5.0, 0.0, 0.0], InterpolationMode::Constant).unwrap();
    anim_scene.insert_keyframe(loc_t, 24.0, vec![9.0, 0.0, 0.0], InterpolationMode::Constant).unwrap();

    anim_scene.insert_keyframe(sk_t.clone(), 0.0, vec![0.0], InterpolationMode::Constant).unwrap();
    anim_scene.insert_keyframe(sk_t.clone(), 12.0, vec![0.7], InterpolationMode::Constant).unwrap();
    anim_scene.insert_keyframe(sk_t, 24.0, vec![1.0], InterpolationMode::Constant).unwrap();

    anim_scene.set_frame(12.0);
    assert!(
        (anim_scene.find_object("MorphCube").unwrap().location[0] - 5.0).abs() < 1e-4,
        "Constant keyframe at frame 12 must hold frame-12 value 5.0"
    );
    let ObjectData::Mesh { mesh } = &anim_scene.find_object("MorphCube").unwrap().data else {
        unreachable!();
    };
    assert!(
        (mesh.shape_keys[0].value - 0.7).abs() < 1e-4,
        "Constant shape key at frame 12 must hold frame-12 value 0.7"
    );

    let anim_glb = export_glb_bytes(&anim_scene).unwrap();
    let jl2 = u32::from_le_bytes([anim_glb[12], anim_glb[13], anim_glb[14], anim_glb[15]]) as usize;
    let gltf2: serde_json::Value = serde_json::from_slice(&anim_glb[20..20 + jl2]).unwrap();
    let samplers = gltf2["animations"][0]["samplers"].as_array().unwrap();
    let channels = gltf2["animations"][0]["channels"].as_array().unwrap();

    let trans_ch = channels.iter().find(|c| c["target"]["path"] == "translation").unwrap();
    let trans_samp = &samplers[trans_ch["sampler"].as_u64().unwrap() as usize];
    assert_eq!(trans_samp["interpolation"], "STEP");
    let trans_vals = read_f32_accessor(&anim_glb, &gltf2, trans_samp["output"].as_u64().unwrap() as usize);
    assert!(
        (trans_vals[3] - 5.0).abs() < 1e-4,
        "GLB translation middle key (frame 12) must be 5.0, got {:?}",
        trans_vals
    );

    let weights_ch = channels.iter().find(|c| c["target"]["path"] == "weights").unwrap();
    let weights_samp = &samplers[weights_ch["sampler"].as_u64().unwrap() as usize];
    assert_eq!(weights_samp["interpolation"], "STEP");
    let weight_vals = read_f32_accessor(&anim_glb, &gltf2, weights_samp["output"].as_u64().unwrap() as usize);
    assert!(
        (weight_vals[1] - 0.7).abs() < 1e-4,
        "GLB morph weights middle key (frame 12) must be 0.7, got {:?}",
        weight_vals
    );
}

#[test]
fn test_glb_animation_constraints_mixed_interp_and_negative_frames() {
    use blend_core::animation::{AnimationTarget, InterpolationMode};
    use blend_core::export::export_glb_bytes;
    use blend_core::rigging::{Bone, BoneConstraint};
    use std::collections::BTreeMap;

    let read_f32_accessor = |glb: &[u8], gltf: &serde_json::Value, acc_idx: usize| -> Vec<f32> {
        let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
        let bin_start = 20 + json_len + 8;
        let acc = &gltf["accessors"][acc_idx];
        let bv = &gltf["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
        let offset = bv["byteOffset"].as_u64().unwrap() as usize
            + acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let count = acc["count"].as_u64().unwrap() as usize;
        let comps = match acc["type"].as_str().unwrap() {
            "SCALAR" => 1,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => 1,
        };
        let mut out = Vec::with_capacity(count * comps);
        for i in 0..(count * comps) {
            let p = bin_start + offset + i * 4;
            out.push(f32::from_le_bytes([glb[p], glb[p + 1], glb[p + 2], glb[p + 3]]));
        }
        out
    };

    let sample_linear_scalar = |times: &[f32], vals: &[f32], t: f32| -> f32 {
        for i in 0..times.len() - 1 {
            if t >= times[i] && t <= times[i + 1] {
                let u = (t - times[i]) / (times[i + 1] - times[i]).max(1e-6);
                return vals[i] + (vals[i + 1] - vals[i]) * u;
            }
        }
        *vals.last().unwrap()
    };

    let sample_linear_vec3 = |times: &[f32], vals: &[f32], t: f32| -> [f32; 3] {
        for i in 0..times.len() - 1 {
            if t >= times[i] && t <= times[i + 1] {
                let u = (t - times[i]) / (times[i + 1] - times[i]).max(1e-6);
                return [
                    vals[i * 3] + (vals[(i + 1) * 3] - vals[i * 3]) * u,
                    vals[i * 3 + 1] + (vals[(i + 1) * 3 + 1] - vals[i * 3 + 1]) * u,
                    vals[i * 3 + 2] + (vals[(i + 1) * 3 + 2] - vals[i * 3 + 2]) * u,
                ];
            }
        }
        [vals[vals.len() - 3], vals[vals.len() - 2], vals[vals.len() - 1]]
    };

    // 1. Bone with LimitRotation [0..0] + raw 90-deg keyframe must stay clamped at 0 deg during GLB playback
    let mut scene = Scene::new();
    let arm_name = scene
        .add_armature(
            Some("ConstrainedRig"),
            vec![Bone::new("LockedBone", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], None)],
            [0.0; 3],
            [0.0; 3],
            [1.0; 3],
        )
        .unwrap();
    scene
        .set_bone_constraint(
            &arm_name,
            "LockedBone",
            BoneConstraint::LimitRotation {
                min_deg: [0.0, 0.0, 0.0],
                max_deg: [0.0, 0.0, 0.0],
                enabled: true,
            },
            true,
        )
        .unwrap();
    let brot = AnimationTarget::BoneRotation {
        armature: arm_name,
        bone: "LockedBone".into(),
    };
    scene.insert_keyframe(brot.clone(), 0.0, vec![0.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();
    scene.insert_keyframe(brot, 24.0, vec![90.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();

    // 2. Mixed Constant -> Linear on both ObjectLocation and ShapeKeyValue
    scene.add_primitive(Some("Box"), &PrimitiveSpec::Cube { size: 1.0 }, [0.0; 3], [0.0; 3], [1.0; 3]);
    let mut deltas = BTreeMap::new();
    deltas.insert(0, [0.0, 0.0, 0.5]);
    scene.add_shape_key("Box", "Morph", deltas, 0.0).unwrap();

    let loc_t = AnimationTarget::ObjectLocation { object: "Box".into() };
    scene.insert_keyframe(loc_t.clone(), 0.0, vec![0.0, 0.0, 0.0], InterpolationMode::Constant).unwrap();
    scene.insert_keyframe(loc_t.clone(), 12.0, vec![4.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();
    scene.insert_keyframe(loc_t, 24.0, vec![8.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();

    let sk_t = AnimationTarget::ShapeKeyValue { object: "Box".into(), shape_key: "Morph".into() };
    scene.insert_keyframe(sk_t.clone(), 0.0, vec![0.0], InterpolationMode::Constant).unwrap();
    scene.insert_keyframe(sk_t.clone(), 12.0, vec![0.6], InterpolationMode::Linear).unwrap();
    scene.insert_keyframe(sk_t, 24.0, vec![1.0], InterpolationMode::Linear).unwrap();

    let glb = export_glb_bytes(&scene).unwrap();
    let jl = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    let gltf: serde_json::Value = serde_json::from_slice(&glb[20..20 + jl]).unwrap();
    let samplers = gltf["animations"][0]["samplers"].as_array().unwrap();
    let channels = gltf["animations"][0]["channels"].as_array().unwrap();

    // Verify LimitRotation bone channel holds frame-0 quaternion across the entire clip
    let rot_ch = channels.iter().find(|c| c["target"]["path"] == "rotation").unwrap();
    let rot_samp = &samplers[rot_ch["sampler"].as_u64().unwrap() as usize];
    let rot_vals = read_f32_accessor(&glb, &gltf, rot_samp["output"].as_u64().unwrap() as usize);
    let q0 = &rot_vals[0..4];
    for chunk in rot_vals.chunks_exact(4) {
        for k in 0..4 {
            assert!(
                (chunk[k] - q0[k]).abs() < 1e-4,
                "LimitRotation must hold bone rotation constant in GLB (expected {:?}, got {:?})",
                q0,
                chunk
            );
        }
    }

    // Verify mixed Constant -> Linear holds frame-0 value at frame 6 (t = 0.25s) and interpolates after frame 12 (t = 0.75s)
    let trans_ch = channels.iter().find(|c| c["target"]["path"] == "translation").unwrap();
    let trans_samp = &samplers[trans_ch["sampler"].as_u64().unwrap() as usize];
    let trans_t = read_f32_accessor(&glb, &gltf, trans_samp["input"].as_u64().unwrap() as usize);
    let trans_v = read_f32_accessor(&glb, &gltf, trans_samp["output"].as_u64().unwrap() as usize);
    assert!(
        sample_linear_vec3(&trans_t, &trans_v, 0.25)[0].abs() < 1e-3,
        "Mixed Constant->Linear translation at frame 6 must hold 0.0, got {:?}",
        sample_linear_vec3(&trans_t, &trans_v, 0.25)
    );
    assert!(
        (sample_linear_vec3(&trans_t, &trans_v, 0.75)[0] - 6.0).abs() < 1e-3,
        "Mixed Constant->Linear translation at frame 18 must be 6.0"
    );

    let w_ch = channels.iter().find(|c| c["target"]["path"] == "weights").unwrap();
    let w_samp = &samplers[w_ch["sampler"].as_u64().unwrap() as usize];
    let w_t = read_f32_accessor(&glb, &gltf, w_samp["input"].as_u64().unwrap() as usize);
    let w_v = read_f32_accessor(&glb, &gltf, w_samp["output"].as_u64().unwrap() as usize);
    assert!(
        sample_linear_scalar(&w_t, &w_v, 0.25).abs() < 1e-3,
        "Mixed Constant->Linear morph weight at frame 6 must hold 0.0, got {}",
        sample_linear_scalar(&w_t, &w_v, 0.25)
    );
    assert!(
        (sample_linear_scalar(&w_t, &w_v, 0.75) - 0.8).abs() < 1e-3,
        "Mixed Constant->Linear morph weight at frame 18 must be 0.8"
    );

    // 3. Negative frames (-24, -12, 0) must export strictly increasing timestamps [0.0, 0.5, 1.0]
    let mut neg_scene = Scene::new();
    neg_scene.add_primitive(Some("NegBox"), &PrimitiveSpec::Cube { size: 1.0 }, [0.0; 3], [0.0; 3], [1.0; 3]);
    let neg_t = AnimationTarget::ObjectLocation { object: "NegBox".into() };
    neg_scene.insert_keyframe(neg_t.clone(), -24.0, vec![0.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();
    neg_scene.insert_keyframe(neg_t.clone(), -12.0, vec![2.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();
    neg_scene.insert_keyframe(neg_t, 0.0, vec![4.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();
    let neg_glb = export_glb_bytes(&neg_scene).unwrap();
    let jl_neg = u32::from_le_bytes([neg_glb[12], neg_glb[13], neg_glb[14], neg_glb[15]]) as usize;
    let gltf_neg: serde_json::Value = serde_json::from_slice(&neg_glb[20..20 + jl_neg]).unwrap();
    let neg_times = read_f32_accessor(
        &neg_glb,
        &gltf_neg,
        gltf_neg["animations"][0]["samplers"][0]["input"].as_u64().unwrap() as usize,
    );
    assert_eq!(neg_times.len(), 3);
    assert!(
        (neg_times[0] - 0.0).abs() < 1e-5
            && (neg_times[1] - 0.5).abs() < 1e-5
            && (neg_times[2] - 1.0).abs() < 1e-5,
        "Negative frames -24, -12, 0 must export strictly increasing [0.0, 0.5, 1.0], got {:?}",
        neg_times
    );

    // 4. Mid-span LimitRotation clamp (0 -> 90 deg clamped at 45 deg) must reach 45 deg halfway at frame 12 (t = 0.5s)
    let mut lim_scene = Scene::new();
    let lim_arm = lim_scene
        .add_armature(
            Some("LimRig"),
            vec![Bone::new("LimBone", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], None)],
            [0.0; 3],
            [0.0; 3],
            [1.0; 3],
        )
        .unwrap();
    lim_scene
        .set_bone_constraint(
            &lim_arm,
            "LimBone",
            BoneConstraint::LimitRotation {
                min_deg: [0.0, 0.0, 0.0],
                max_deg: [45.0, 0.0, 0.0],
                enabled: true,
            },
            true,
        )
        .unwrap();
    let lim_rot = AnimationTarget::BoneRotation {
        armature: lim_arm.clone(),
        bone: "LimBone".into(),
    };
    lim_scene.insert_keyframe(lim_rot.clone(), 0.0, vec![0.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();
    lim_scene.insert_keyframe(lim_rot, 24.0, vec![90.0, 0.0, 0.0], InterpolationMode::Linear).unwrap();

    let lim_glb = export_glb_bytes(&lim_scene).unwrap();
    let jl_lim = u32::from_le_bytes([lim_glb[12], lim_glb[13], lim_glb[14], lim_glb[15]]) as usize;
    let gltf_lim: serde_json::Value = serde_json::from_slice(&lim_glb[20..20 + jl_lim]).unwrap();
    let lim_samp = &gltf_lim["animations"][0]["samplers"][0];
    let lim_t = read_f32_accessor(&lim_glb, &gltf_lim, lim_samp["input"].as_u64().unwrap() as usize);
    let lim_q = read_f32_accessor(&lim_glb, &gltf_lim, lim_samp["output"].as_u64().unwrap() as usize);
    // Sample quaternion at t = 0.5s (frame 12) and at t = 1.0s (frame 24): both must match 45 deg!
    let sample_quat = |times: &[f32], quats: &[f32], t: f32| -> [f32; 4] {
        for i in 0..times.len() - 1 {
            if t >= times[i] - 1e-5 && t <= times[i + 1] + 1e-5 {
                let u = ((t - times[i]) / (times[i + 1] - times[i]).max(1e-6)).clamp(0.0, 1.0);
                let q = [
                    quats[i * 4] * (1.0 - u) + quats[(i + 1) * 4] * u,
                    quats[i * 4 + 1] * (1.0 - u) + quats[(i + 1) * 4 + 1] * u,
                    quats[i * 4 + 2] * (1.0 - u) + quats[(i + 1) * 4 + 2] * u,
                    quats[i * 4 + 3] * (1.0 - u) + quats[(i + 1) * 4 + 3] * u,
                ];
                let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
                return [q[0] / len, q[1] / len, q[2] / len, q[3] / len];
            }
        }
        [quats[quats.len() - 4], quats[quats.len() - 3], quats[quats.len() - 2], quats[quats.len() - 1]]
    };
    let q_mid = sample_quat(&lim_t, &lim_q, 0.5);
    let q_end = sample_quat(&lim_t, &lim_q, 1.0);
    let dot_mid_end = (q_mid[0] * q_end[0] + q_mid[1] * q_end[1] + q_mid[2] * q_end[2] + q_mid[3] * q_end[3]).abs();
    assert!(
        dot_mid_end > 0.9999,
        "At frame 12 (t=0.5s), LimitRotation(45 deg) must already reach the clamped 45-deg end pose (dot={})",
        dot_mid_end
    );
}
