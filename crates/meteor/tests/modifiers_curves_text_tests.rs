use meteor::bmesh::SelectMode;
use meteor::curves::{build_curve_mesh, BevelProfile, CurveObject, CurveSweepSpec};
use meteor::edit_ops::{self, loop_cut};
use meteor::math::{Axis, Mat4, Vec3};
use meteor::modifiers::{evaluate_modifiers, BooleanOp, Modifier};
use meteor::primitives::{create_primitive, PrimitiveSpec};
use meteor::scene::{ObjectData, Scene};
use meteor::sculpt::voxel_remesh;
use meteor::selection::{apply_selection_query, SelectAction, SelectionQuery};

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
        |name| {
            if name == "Cutter" {
                Some(cutter.clone())
            } else {
                None
            }
        },
    );
    assert!(diff.stats().faces > 6);
}

#[test]
fn test_edit_mode_bisect_knife_slide_grid_fill_seam_uv_and_live_curves() {
    // 1. Bisect a Cube at z=0.2, clear outer (+Z), fill cap -> manifold closed half-cube
    let mut cube = create_primitive(&PrimitiveSpec::Cube { size: 2.0 });
    edit_ops::bisect_mesh(
        &mut cube,
        [0.0, 0.0, 0.2],
        [0.0, 0.0, 1.0],
        false,
        true,
        true,
        false,
    )
    .unwrap();
    assert!(cube.validate().is_ok());
    assert_eq!(cube.stats().boundary_edges, 0);
    assert!((cube.aabb().max.z - 0.2).abs() < 1e-3);

    // 2. Knife Cut diagonally across a Plane -> splits 1 face into 2 faces
    let mut plane = create_primitive(&PrimitiveSpec::Plane { size: 2.0 });
    let f_before = plane.stats().faces;
    edit_ops::knife_cut(
        &mut plane,
        &[[-1.2, 0.0, 0.0], [1.2, 0.0, 0.0]],
        &Mat4::IDENTITY,
        false,
        false,
    )
    .unwrap();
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
    assert!(mid_before
        .iter()
        .zip(mid_after.iter())
        .any(|(a, b)| a.distance(*b) > 0.1));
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
        let pts: Vec<Vec3> = tube
            .face_verts(fid)
            .into_iter()
            .map(|v| tube.vert(v).unwrap().pos)
            .collect();
        let n = meteor::math::polygon_normal_newell(&pts);
        for tri in meteor::math::ear_clip_triangulate(&pts, n) {
            vol6 += pts[tri[0]].dot(pts[tri[1]].cross(pts[tri[2]]));
        }
    }
    assert!(
        vol6 > 0.0,
        "Swept curve mesh must wind outward (signed vol6 = {})",
        vol6
    );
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
    let cname = scene
        .add_curve(Some("Arch"), curve, [0.0; 3], [0.0; 3], [1.0; 3])
        .unwrap();
    assert!(scene.evaluated_mesh(&cname).unwrap().stats().faces > 10);
    let stats = scene.convert_curve_to_mesh(&cname).unwrap();
    assert!(stats.faces > 10);
    assert!(matches!(
        scene.find_object(&cname).unwrap().data,
        ObjectData::Mesh { .. }
    ));
}

#[test]
fn test_outline_text_kerning_editable_text_and_hierarchical_collections() {
    use meteor::primitives::PrimitiveSpec;
    use meteor::scene::{ObjectData, Scene};
    use meteor::text::{FontMode, TextAlign, TextObject};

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
    let c1 = scene.add_primitive(
        Some("BoxA"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    let c2 = scene.add_primitive(
        Some("BoxB"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [2.0, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene
        .data
        .collections
        .insert("Root".into(), vec![c1.clone()]);
    scene
        .data
        .collections
        .insert("Child".into(), vec![c2.clone()]);
    scene.set_collection_parent("Child", Some("Root")).unwrap();
    assert!(
        scene.set_collection_parent("Root", Some("Child")).is_err(),
        "Cycle Root -> Child -> Root must be rejected"
    );
    assert_eq!(
        scene.collection_descendants("Root"),
        vec!["Child".to_string()]
    );
    let members = scene.collection_members_recursive("Root");
    assert!(members.contains(&c1) && members.contains(&c2));
}
