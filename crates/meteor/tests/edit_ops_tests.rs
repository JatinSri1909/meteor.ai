use meteor::bmesh::SelectMode;
use meteor::edit_ops::{
    self, bevel, bridge_edge_loops, delete_selected, extrude_region, inset_faces, loop_cut,
    merge_vertices, spin, subdivide, transform_selection, DeleteTarget, FalloffType, MergeMode,
    PivotMode, ProportionalEdit,
};
use meteor::math::{Axis, Mat4, Vec3};
use meteor::primitives::{create_primitive, CircleFill, PrimitiveSpec};
use meteor::scene::{ObjectData, Scene};
use meteor::selection::{apply_selection_query, ExtremeKind, SelectAction, SelectionQuery};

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
    apply_selection_query(
        &mut cube2,
        &SelectionQuery::All,
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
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
    apply_selection_query(
        &mut cube,
        &SelectionQuery::All,
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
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
    apply_selection_query(
        &mut bm,
        &SelectionQuery::All,
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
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
    assert!(
        lifted > 1,
        "Proportional edit should lift neighboring vertices"
    );

    // Lathe / spin profile
    let mut prof = meteor::bmesh::BMesh::new();
    let p0 = prof.add_vert(Vec3::new(0.3, 0.0, 0.0));
    let p1 = prof.add_vert(Vec3::new(0.6, 0.0, 0.5));
    let p2 = prof.add_vert(Vec3::new(0.4, 0.0, 1.0));
    prof.ensure_edge(p0, p1).unwrap();
    prof.ensure_edge(p1, p2).unwrap();
    prof.select_mode = SelectMode::Edge;
    apply_selection_query(
        &mut prof,
        &SelectionQuery::All,
        SelectAction::Set,
        &Mat4::IDENTITY,
    )
    .unwrap();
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
fn unwrap_splits_a_seam_inside_one_cylinder_island() {
    let mut mesh = create_primitive(&PrimitiveSpec::Cylinder {
        vertices: 12,
        radius: 1.,
        depth: 2.,
        cap_ends: false,
    });
    let seam = mesh
        .edge_ids()
        .into_iter()
        .find(|&id| {
            let edge = mesh.edge(id).unwrap();
            (mesh.vert(edge.v1).unwrap().pos.z - mesh.vert(edge.v2).unwrap().pos.z).abs() > 1.
        })
        .unwrap();
    let endpoint = mesh.edge(seam).unwrap().v1;
    mesh.edge_mut(seam).unwrap().seam = true;
    assert_eq!(edit_ops::unwrap_uvs(&mut mesh, 0.02, false).unwrap(), 1);
    let coords: Vec<_> = mesh
        .loops
        .iter()
        .flatten()
        .filter(|corner| corner.vert == endpoint)
        .map(|corner| corner.uv)
        .collect();
    assert_eq!(coords.len(), 2);
    assert!((coords[0] - coords[1]).length() > 0.01);
}

#[test]
fn test_view_projected_knife_cut_occlusion_and_interior_endpoints() {
    use meteor::edit_ops::{knife_cut_with_options, KnifeCutOptions};
    use meteor::math::Mat4;
    use meteor::primitives::{create_primitive, PrimitiveSpec};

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
    assert!(
        occ_res.selected_edges >= 1,
        "Occluded view-projected cut should create cut edge"
    );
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
    assert!(
        plane.face_ids().len() >= 5,
        "Plane should be cleanly subdivided around interior endpoints"
    );
}

#[test]
fn knife_cut_preserves_concave_face_and_clips_at_occlusion() {
    use meteor::bmesh::BMesh;
    use meteor::edit_ops::{knife_cut_with_options, KnifeCutOptions};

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
    use meteor::edit_ops::{
        diagnose_uv_overlaps, mark_seam, unwrap_uvs_with_options, UvUnwrapMethod,
    };
    use meteor::math::Vec2;
    use meteor::primitives::{create_primitive, PrimitiveSpec};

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
fn test_procedural_noise_voronoi_normal_bump_alpha_transmission_sss() {
    use meteor::material::{AlphaMode, Material, ProceduralTexture};
    use meteor::renderer::{render_scene_png, CameraView, RenderOptions, ShadingMode};
    use meteor::scene::LightKind;

    // 1. Procedural Noise & Voronoi sampling + bump/normal map tangent normals
    let mut mat = Material {
        name: "AdvancedMat".into(),
        base_color: [0.85, 0.35, 0.25, 0.6],
        metallic: 0.1,
        roughness: 0.25,
        ..Default::default()
    };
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
    assert!(
        perturbed,
        "Voronoi bump_map must perturb tangent-space normals"
    );
    let normal_png = mat
        .bake_normal_png(64)
        .expect("bake_normal_png should produce PNG");
    assert_eq!(&normal_png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

    // 2. Render opaque backdrop behind a transmissive/alpha-blended sphere + SSS sphere
    let mut scene = Scene::new();
    scene.add_primitive(
        Some("Backdrop"),
        &PrimitiveSpec::Cube { size: 2.0 },
        [0.0, 1.5, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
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
    let slot = scene
        .assign_material_slot("GlassSphere", "AdvancedMat")
        .unwrap();
    if let Some(ObjectData::Mesh { mesh }) =
        scene.find_object_mut("GlassSphere").map(|o| &mut o.data)
    {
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
