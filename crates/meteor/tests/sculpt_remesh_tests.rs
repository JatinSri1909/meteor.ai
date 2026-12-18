use meteor::curves::{build_curve_mesh, CurveSweepSpec};
use meteor::math::{Mat4, Vec3};
use meteor::primitives::{create_primitive, PrimitiveSpec};
use meteor::renderer::{render_scene_png, CameraView, RenderOptions, ShadingMode};
use meteor::scene::{ObjectData, Scene};
use meteor::sculpt::{
    apply_mask_operation, apply_sculpt_stroke, shrinkwrap_to_mesh, voxel_remesh,
    voxel_remesh_with_blending, MaskOperation, SculptBrush, SculptStrokeParams,
};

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

    let frozen: Vec<(meteor::bmesh::VertId, Vec3)> = sphere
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
    scene.data.objects.push(meteor::scene::SceneObject {
        name: "Sculpted".into(),
        data: ObjectData::Mesh { mesh: sphere },
        parent: None,
        location: [0.0, 0.0, 0.0],
        rotation_deg: [0.0, 0.0, 0.0],
        scale: [1.0, 1.0, 1.0],
        visible: true,
        modifiers: Vec::new(),
        materials: vec!["DefaultMat".into()],
        geometry_graph: None,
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
    if let Some(ObjectData::Mesh { mesh }) = scene.find_object_mut("Sculpted").map(|o| &mut o.data)
    {
        apply_mask_operation(mesh, MaskOperation::Clear, 0.0, 1);
        assert!(mesh.verts.iter().flatten().all(|v| v.mask == 0.0));
    }
}

#[test]
fn test_voxel_remesh_overlapping_union_snake_hook_and_dyntopo_collapse() {
    // 1. Overlapping joined meshes -> voxel_remesh produces solid union without hollow pocket
    let mut scene = Scene::new();
    let a = scene.add_primitive(
        Some("Head"),
        &PrimitiveSpec::Cube { size: 1.2 },
        [0.0, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    let b = scene.add_primitive(
        Some("Snout"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.5, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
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
    assert_eq!(
        interior_verts, 0,
        "Overlapping interior should be solid union, not hollow"
    );
    voxel_remesh_with_blending(&mut blended, 0.14, 1, 3).unwrap();
    assert!(blended.validate().is_ok());
    assert_eq!(blended.stats().boundary_edges, 0);
    assert_eq!(blended.stats().non_manifold_edges, 0);
    // The exposed box corner rounds off compared with the unblended union.
    let corner = Vec3::new(-0.6, -0.6, 0.6);
    let corner_distance = |mesh: &meteor::bmesh::BMesh| {
        mesh.verts
            .iter()
            .flatten()
            .map(|vertex| vertex.pos.distance(corner))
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
fn test_multires_hierarchical_sculpt_coarse_edit_and_apply_base() {
    use meteor::math::{Mat4, Vec3};
    use meteor::modifiers::{
        encode_multires_displacements, evaluate_multires, evaluate_multires_sculpt_target,
        multires_apply_base,
    };
    use meteor::primitives::{create_primitive, PrimitiveSpec};
    use meteor::sculpt::{apply_sculpt_stroke, SculptBrush, SculptStrokeParams};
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
    use meteor::math::Mat4;
    use meteor::primitives::{create_primitive, PrimitiveSpec};
    use meteor::sculpt::{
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
    assert!(
        high_verts > 0 && high_faces > low_faces * 2,
        "High-res narrow-band remesh should yield significantly finer detail ({} vs {})",
        high_faces,
        low_faces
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
            points: vec![
                [-0.35, -0.92, 0.15],
                [0.0, -0.98, 0.15],
                [0.35, -0.92, 0.15],
            ],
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
    use meteor::bmesh::BMesh;
    use meteor::math::{Mat4, Vec3};
    use meteor::sculpt::{apply_sculpt_stroke, SculptBrush, SculptStrokeParams};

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
    assert!(
        stats_c.faces >= 2,
        "2-triangle patch must not lose faces on collapse"
    );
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
    assert!(
        stats_f.faces >= 2,
        "2-triangle patch must keep faces after edge flip"
    );
    let wire_edges_f = bm_flip
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm_flip.edge_faces(eid).is_empty())
        .count();
    assert_eq!(
        wire_edges_f, 0,
        "Edge flip must remove old diagonal without leaving wire edges"
    );
}

#[test]
fn test_voxel_remesh_low_max_resolution_preserves_closed_rod() {
    use meteor::primitives::{create_primitive, PrimitiveSpec};
    use meteor::sculpt::voxel_remesh_with_options;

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
