use meteor::io::media::{
    probe_media_capabilities, FrameSheetWriter, GifStreamWriter, Mp4StreamWriter,
};
use meteor::material::{AlphaMode, Material, ProceduralTexture};
use meteor::math::Vec3;
use meteor::passes::{
    compute_object_stats, normalize_passes, render_diagnostic_passes, write_diagnostic_bundle,
};
use meteor::placement;
use meteor::primitives::PrimitiveSpec;
use meteor::renderer::{
    pick_viewport_surface, render_path_traced, CameraView, PathTraceBackend, PathTraceOptions,
    RenderOptions, ShadingMode,
};
use meteor::scene::Scene;
use meteor::sequence::{
    derive_frame_seed, frame_render_options, plan_sequence, SequenceMode, SequenceRequest,
};
use meteor::shader_graph::MaterialGraph;
use meteor::studio::RenderPass;

fn temp_test_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "meteor_diag_test_{}_{}_{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn diagnostic_ids_depth_world_reconstruction_and_occlusion() {
    let mut scene = Scene::new();
    // Floor at z = 0
    scene.add_primitive(
        Some("Floor"),
        &PrimitiveSpec::Plane { size: 12.0 },
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    // Touching cube: size=1 centered at z=0.5 -> bottom at z=0.0
    scene.add_primitive(
        Some("CubeTouch"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [-1.2, 0.0, 0.5],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    // Raised cube: size=1 centered at z=1.1 -> bottom at z=0.6 (gap of 0.6 above floor)
    scene.add_primitive(
        Some("CubeRaised"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [1.2, 0.0, 1.1],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    // Linked instance of CubeTouch
    let mut inst = placement::instance(&scene, "CubeTouch").unwrap();
    inst.name = "CubeInst".into();
    inst.location = [0.0, 2.0, 0.5];
    scene.data.objects.push(inst);

    // Fully occluded small cube hidden behind CubeTouch from eye=(0,-6,1.5)
    scene.add_primitive(
        Some("HiddenCube"),
        &PrimitiveSpec::Cube { size: 0.3 },
        [-1.2, 0.8, 0.4],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );

    // Alpha-cutout plane in front of CubeInst with 2x2 alpha mask (top transparent, bottom opaque)
    scene.add_primitive(
        Some("CutoutPlane"),
        &PrimitiveSpec::Plane { size: 1.5 },
        [0.0, -2.0, 0.8],
        [90.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    let rgba = vec![
        255, 0, 0, 255, // bottom-left opaque
        255, 0, 0, 255, // bottom-right opaque
        0, 255, 0, 0, // top-left transparent
        0, 255, 0, 0, // top-right transparent
    ];
    let mut mat = Material {
        name: "CutoutMat".into(),
        alpha_mode: AlphaMode::Mask { cutoff: 0.5 },
        texture: Some(ProceduralTexture::Image {
            width: 2,
            height: 2,
            rgba: rgba.into(),
        }),
        ..Material::default()
    };
    mat.base_color = [1.0, 1.0, 1.0, 1.0];
    scene.data.materials.insert("CutoutMat".into(), mat);
    let slot = scene
        .assign_material_slot("CutoutPlane", "CutoutMat")
        .unwrap();
    if let Some(meteor::scene::ObjectData::Mesh { mesh }) =
        scene.find_object_mut("CutoutPlane").map(|o| &mut o.data)
    {
        for fid in mesh.face_ids() {
            if let Some(f) = mesh.face_mut(fid) {
                f.material_index = slot;
            }
        }
    }

    let opts = RenderOptions {
        view: CameraView::Perspective,
        shading: ShadingMode::Solid,
        width: 160,
        height: 128,
        eye: Some([0.0, -6.0, 1.5]),
        target: Some([0.0, 0.0, 0.5]),
        fov_deg: Some(45.0),
        ..RenderOptions::default()
    };
    let passes = vec![
        RenderPass::Beauty,
        RenderPass::ObjectId,
        RenderPass::Depth,
        RenderPass::Normal,
        RenderPass::Albedo,
        RenderPass::Roughness,
        RenderPass::Uv,
    ];
    let diag = render_diagnostic_passes(&scene, &opts, &passes, None).unwrap();
    let stats = compute_object_stats(&diag).expect("object_stats");

    // Verify sorted object ID assignment and instance_source
    let inst_entry = diag
        .objects
        .iter()
        .find(|o| o.name == "CubeInst")
        .expect("CubeInst in object table");
    assert_eq!(inst_entry.instance_source.as_deref(), Some("CubeTouch"));

    // HiddenCube must be listed with 0 visible pixels
    let hidden_stat = stats
        .iter()
        .find(|s| s.name == "HiddenCube")
        .expect("HiddenCube in stats");
    assert_eq!(hidden_stat.pixel_count, 0);
    assert!(hidden_stat.bbox_px.is_none());

    // Visible objects must have positive pixel counts
    for name in ["Floor", "CubeTouch", "CubeRaised", "CutoutPlane"] {
        let st = stats.iter().find(|s| s.name == name).unwrap();
        assert!(st.pixel_count > 0, "{name} should be visible");
    }

    // Reconstruct world point on CubeTouch and compare with pick_viewport_surface
    let touch_stat = stats.iter().find(|s| s.name == "CubeTouch").unwrap();
    let bbox = touch_stat.bbox_px.unwrap();
    let cx = (bbox[0] + bbox[2]) / 2;
    let cy = (bbox[1] + bbox[3]) / 2;
    let idx = (cy * diag.width + cx) as usize;
    let id_at_c = diag.object_id.as_ref().unwrap()[idx];
    assert_eq!(id_at_c, touch_stat.id);

    let depth_at_c = diag.depth.as_ref().unwrap()[idx];
    assert!(depth_at_c > 0.0);
    let recon = diag
        .camera
        .reconstruct_world_point(
            diag.width,
            diag.height,
            cx as f32 + 0.5,
            cy as f32 + 0.5,
            depth_at_c,
        )
        .expect("reconstructed point");
    let picked =
        pick_viewport_surface(&scene, "CubeTouch", &opts, &[[cx as f32, cy as f32]]).unwrap();
    let p_arr = picked[0].expect("pick_viewport_surface should hit CubeTouch");
    let diff = (recon - Vec3::from_array(p_arr)).length();
    assert!(
        diff < 1e-3,
        "Reconstructed world point {recon:?} vs pick {p_arr:?} diff={diff}"
    );

    // Analytic camera-space depth check: dot(world_pt - eye, forward) == depth_at_c
    let eye = Vec3::from_array(diag.camera.eye);
    let fwd = Vec3::from_array(diag.camera.forward);
    let analytic_depth = (recon - eye).dot(fwd);
    assert!((analytic_depth - depth_at_c).abs() < 1e-3);

    // Measure minimum Z of visible pixels for CubeTouch (~0.0) vs CubeRaised (~0.6)
    let min_z_for = |target_id: u32| -> f32 {
        let ids = diag.object_id.as_ref().unwrap();
        let depths = diag.depth.as_ref().unwrap();
        let mut min_z = f32::INFINITY;
        for y in 0..diag.height {
            for x in 0..diag.width {
                let i = (y * diag.width + x) as usize;
                if ids[i] == target_id && depths[i] > 0.0 {
                    if let Some(pt) = diag.camera.reconstruct_world_point(
                        diag.width,
                        diag.height,
                        x as f32 + 0.5,
                        y as f32 + 0.5,
                        depths[i],
                    ) {
                        min_z = min_z.min(pt.z);
                    }
                }
            }
        }
        min_z
    };
    let touch_min_z = min_z_for(touch_stat.id);
    let raised_stat = stats.iter().find(|s| s.name == "CubeRaised").unwrap();
    let raised_min_z = min_z_for(raised_stat.id);
    assert!(
        touch_min_z < 0.15,
        "Touching cube min_z={touch_min_z} should be near floor"
    );
    assert!(
        raised_min_z > 0.50,
        "Raised cube min_z={raised_min_z} should have measurable gap above floor"
    );
}

#[test]
fn diagnostic_coverage_uv_valid_graph_roughness_and_beauty_parity() {
    let mut scene = Scene::new();
    scene.add_primitive(
        Some("TestPlane"),
        &PrimitiveSpec::Plane { size: 2.0 },
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    // Assign a shader graph driving roughness = 0.77 and linear base_color = [0.2, 0.6, 0.4]
    let graph: MaterialGraph = serde_json::from_str(
        r#"{
            "nodes": [
                {"id": "c", "kind": "color_value", "color": [0.2, 0.6, 0.4]},
                {"id": "r", "kind": "value", "value": 0.77},
                {"id": "out", "kind": "surface_output"}
            ],
            "links": [
                {"from_node": "c", "from_socket": "color", "to_node": "out", "to_socket": "base_color"},
                {"from_node": "r", "from_socket": "value", "to_node": "out", "to_socket": "roughness"}
            ]
        }"#,
    )
    .unwrap();
    let mut mat = Material {
        name: "GraphMat".into(),
        graph: Some(graph),
        ..Material::default()
    };
    mat.base_color = [1.0, 1.0, 1.0, 1.0];
    scene.data.materials.insert("GraphMat".into(), mat);
    let slot = scene.assign_material_slot("TestPlane", "GraphMat").unwrap();
    if let Some(meteor::scene::ObjectData::Mesh { mesh }) =
        scene.find_object_mut("TestPlane").map(|o| &mut o.data)
    {
        for fid in mesh.face_ids() {
            if let Some(f) = mesh.face_mut(fid) {
                f.material_index = slot;
            }
        }
    }

    let opts = RenderOptions {
        view: CameraView::Top,
        shading: ShadingMode::Solid,
        width: 64,
        height: 64,
        ..RenderOptions::default()
    };

    // Request only albedo + roughness + uv (no depth/object_id) -> coverage AND uv_valid must be produced
    let (passes, has_diag) =
        normalize_passes(&[RenderPass::Albedo, RenderPass::Roughness, RenderPass::Uv]);
    assert!(has_diag);
    let diag = render_diagnostic_passes(&scene, &opts, &passes, None).unwrap();
    assert!(
        diag.coverage.is_some(),
        "coverage mask required when neither depth nor object_id present"
    );
    assert!(
        diag.uv_valid.is_some(),
        "uv_valid mask required when uv requested"
    );

    let center = ((diag.height / 2) * diag.width + (diag.width / 2)) as usize;
    assert_eq!(diag.coverage.as_ref().unwrap()[center], 1);
    // Plane primitive has valid UVs -> uv_valid must be 1
    assert_eq!(diag.uv_valid.as_ref().unwrap()[center], 1);
    // Background corner pixel has coverage == 0 and uv_valid == 0
    assert_eq!(diag.coverage.as_ref().unwrap()[0], 0);
    assert_eq!(diag.uv_valid.as_ref().unwrap()[0], 0);
    let alb = diag.albedo.as_ref().unwrap()[center];
    assert!(
        (alb[0] - 0.2).abs() < 1e-3 && (alb[1] - 0.6).abs() < 1e-3 && (alb[2] - 0.4).abs() < 1e-3
    );
    let rough = diag.roughness.as_ref().unwrap()[center];
    assert!((rough - 0.77).abs() < 1e-3);

    // Fixed CPU seed beauty PNG must be byte-identical whether diagnostics run or not
    let pt_opts = PathTraceOptions {
        samples: 2,
        max_bounces: 2,
        seed: 42,
        denoise: false,
        backend: PathTraceBackend::Cpu,
    };
    let res_a = render_path_traced(&scene, &opts, pt_opts).unwrap();
    let _diag2 = render_diagnostic_passes(&scene, &opts, &passes, None).unwrap();
    let res_b = render_path_traced(&scene, &opts, pt_opts).unwrap();
    assert_eq!(
        res_a.png, res_b.png,
        "Beauty PNG bytes must match identically"
    );

    // Bundle write & manifest round-trip
    let dir = temp_test_dir("bundle");
    let manifest =
        write_diagnostic_bundle(&dir, "", &res_a.png, &diag, 42, "cpu", None, true).unwrap();
    assert_eq!(manifest.schema_version, 1);
    assert!(dir.join("manifest.json").exists());
    assert!(dir.join("beauty.png").exists());
    assert!(dir.join("albedo.f32").exists());
    assert!(dir.join("coverage.u8").exists());
    assert!(dir.join("uv_valid.u8").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn animation_and_turntable_sequence_planning_rules() {
    let mut scene = Scene::new();
    scene.data.animation.fps = 24.0;
    scene.add_primitive(
        Some("Box"),
        &PrimitiveSpec::Cube { size: 2.0 },
        [1.0, 2.0, 1.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );

    // 24 FPS timeline, frames 1..=47 step 2 -> 24 frames at 12 FPS = 2.0 s
    let req = SequenceRequest {
        mode: SequenceMode::Animation,
        frame_start: Some(1.0),
        frame_end: Some(47.0),
        step: 2.0,
        seed: 7,
        ..SequenceRequest::default()
    };
    let plan = plan_sequence(&scene, &req).unwrap();
    assert_eq!(plan.frames.len(), 24);
    assert!((plan.output_fps - 12.0).abs() < 1e-4);
    assert!((plan.duration_sec - 2.0).abs() < 1e-4);
    assert_eq!(plan.frames[0].source_frame, 1.0);
    assert_eq!(plan.frames[23].source_frame, 47.0);
    assert_eq!(plan.frames[0].seed, derive_frame_seed(7, 0));
    assert_ne!(plan.frames[0].seed, plan.frames[1].seed);

    // Fractional & negative frames
    let frac_req = SequenceRequest {
        mode: SequenceMode::Animation,
        frame_start: Some(-1.0),
        frame_end: Some(0.5),
        step: 0.5,
        ..SequenceRequest::default()
    };
    let frac_plan = plan_sequence(&scene, &frac_req).unwrap();
    assert_eq!(frac_plan.frames.len(), 4);
    assert!((frac_plan.frames[0].source_frame - (-1.0)).abs() < 1e-5);
    assert!((frac_plan.frames[3].source_frame - 0.5).abs() < 1e-5);

    // Turntable 360° with 12 views -> 0, 30, ..., 330 (no duplicate 360°), constant orbit radius
    let turn_req = SequenceRequest {
        mode: SequenceMode::Turntable,
        views: 12,
        start_angle: 0.0,
        sweep: 360.0,
        elevation: 20.0,
        ..SequenceRequest::default()
    };
    let turn_plan = plan_sequence(&scene, &turn_req).unwrap();
    assert_eq!(turn_plan.frames.len(), 12);
    let pivot = Vec3::from_array(turn_plan.pivot.unwrap());
    let radius0 = (Vec3::from_array(turn_plan.frames[0].eye.unwrap()) - pivot).length();
    for (i, f) in turn_plan.frames.iter().enumerate() {
        let expected_angle = (i as f32) * 30.0;
        assert!((f.angle_deg.unwrap() - expected_angle).abs() < 1e-4);
        let r = (Vec3::from_array(f.eye.unwrap()) - pivot).length();
        assert!(
            (r - radius0).abs() < 1e-3,
            "Turntable radius must remain constant"
        );
    }

    // Partial sweep (views >= 2) includes both endpoints
    let partial_req = SequenceRequest {
        mode: SequenceMode::Turntable,
        views: 3,
        start_angle: -45.0,
        sweep: 90.0,
        ..SequenceRequest::default()
    };
    let partial_plan = plan_sequence(&scene, &partial_req).unwrap();
    assert_eq!(partial_plan.frames.len(), 3);
    assert!((partial_plan.frames[0].angle_deg.unwrap() - (-45.0)).abs() < 1e-4);
    assert!((partial_plan.frames[1].angle_deg.unwrap() - 0.0).abs() < 1e-4);
    assert!((partial_plan.frames[2].angle_deg.unwrap() - 45.0).abs() < 1e-4);

    // Explicit angles + orthographic height
    let explicit_req = SequenceRequest {
        mode: SequenceMode::Turntable,
        angles: Some(vec![0.0, 90.0, 180.0]),
        ortho_height: Some(5.0),
        ..SequenceRequest::default()
    };
    let explicit_plan = plan_sequence(&scene, &explicit_req).unwrap();
    assert_eq!(explicit_plan.frames.len(), 3);
    let (frame_opts, _) = frame_render_options(&explicit_req, &explicit_plan.frames[1]);
    assert_eq!(frame_opts.ortho_height, Some(5.0));

    // Empty scene turntable succeeds gracefully with finite fallback pivot and radius
    let empty_scene = Scene::new();
    let empty_plan = plan_sequence(&empty_scene, &turn_req).unwrap();
    assert_eq!(empty_plan.frames.len(), 12);
    assert!(empty_plan.orbit_radius.unwrap().is_finite() && empty_plan.orbit_radius.unwrap() > 0.0);
}

#[test]
fn review_media_sheet_gif_and_mp4_probe() {
    let dir = temp_test_dir("media");
    let w = 65u32;
    let h = 49u32;
    let mut sheet = FrameSheetWriter::new(dir.clone(), w, h, 2, 64);
    let mut gif = GifStreamWriter::new(dir.join("out.gif"), 10.0).unwrap();

    for i in 0..5u8 {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.chunks_exact_mut(4) {
            px[0] = i * 50;
            px[1] = 120;
            px[2] = 255 - i * 50;
            px[3] = 255;
        }
        sheet.push_frame(w, h, &rgba, format!("f{i}")).unwrap();
        gif.push_rgba_frame(w, h, &rgba).unwrap();
    }

    let sheets = sheet.finish().unwrap();
    assert_eq!(sheets.len(), 1);
    let sheet_img = image::open(dir.join(&sheets[0])).unwrap();
    assert!(sheet_img.width() > 0 && sheet_img.height() > 0);

    let gif_path = gif.finish().unwrap();
    assert!(gif_path.exists());
    let gif_bytes = std::fs::read(&gif_path).unwrap();
    assert!(gif_bytes.starts_with(b"GIF89a"));

    let caps = probe_media_capabilities();
    assert!(caps.frames && caps.sheet && caps.gif);
    if caps.mp4 {
        let mut mp4 = Mp4StreamWriter::new(dir.join("out.mp4"), w, h, 10.0).unwrap();
        assert_eq!(mp4.display_crop(), Some([w, h]));
        let rgba = vec![128u8; (w * h * 4) as usize];
        mp4.push_rgba_frame(&rgba).unwrap();
        mp4.push_rgba_frame(&rgba).unwrap();
        let mp4_path = mp4.finish().unwrap();
        assert!(mp4_path.exists());
        assert!(std::fs::metadata(&mp4_path).unwrap().len() > 128);
    } else {
        assert!(caps.mp4_unavailable_reason.is_some());
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn per_triangle_uv_validity_all_zero_vs_missing_and_cancellable_render() {
    use meteor::bmesh::BMesh;
    use meteor::math::Vec2;
    use meteor::passes::render_diagnostic_passes_cancellable;
    use meteor::renderer::render_path_traced_cancellable;
    use meteor::scene::ObjectData;
    use std::sync::atomic::AtomicBool;

    // Single mesh with TWO side-by-side quads:
    // Left quad (x in [-2, 0]): authored all-zero UVs via add_face_with_uvs -> uv_valid MUST be 1
    // Right quad (x in [0, 2]): no UVs via add_face -> uv_valid MUST be 0
    let mut bm = BMesh::new();
    let v0 = bm.add_vert(Vec3::new(-2.0, -1.0, 0.0));
    let v1 = bm.add_vert(Vec3::new(0.0, -1.0, 0.0));
    let v2 = bm.add_vert(Vec3::new(0.0, 1.0, 0.0));
    let v3 = bm.add_vert(Vec3::new(-2.0, 1.0, 0.0));
    bm.add_face_with_uvs(&[v0, v1, v2, v3], &[Vec2::ZERO; 4], 0, false)
        .unwrap();

    let v4 = bm.add_vert(Vec3::new(0.0, -1.0, 0.0));
    let v5 = bm.add_vert(Vec3::new(2.0, -1.0, 0.0));
    let v6 = bm.add_vert(Vec3::new(2.0, 1.0, 0.0));
    let v7 = bm.add_vert(Vec3::new(0.0, 1.0, 0.0));
    bm.add_face(&[v4, v5, v6, v7]).unwrap();

    let mut scene = Scene::new();
    scene.add_primitive(
        Some("MixedUv"),
        &PrimitiveSpec::Plane { size: 1.0 },
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    scene.find_object_mut("MixedUv").unwrap().data = ObjectData::Mesh { mesh: bm };

    let opts = RenderOptions {
        view: CameraView::Top,
        shading: ShadingMode::Solid,
        width: 128,
        height: 128,
        ..RenderOptions::default()
    };
    let passes = vec![RenderPass::Uv];
    let diag = render_diagnostic_passes(&scene, &opts, &passes, None).unwrap();
    let uv_valid = diag.uv_valid.as_ref().unwrap();
    let y = (diag.height / 2) as usize;
    let left_x = (diag.width / 3) as usize;
    let right_x = (2 * diag.width / 3) as usize;
    assert_eq!(
        uv_valid[y * diag.width as usize + left_x],
        1,
        "Authored all-zero UV face must be valid"
    );
    assert_eq!(
        uv_valid[y * diag.width as usize + right_x],
        0,
        "Unauthored UV face must be invalid"
    );

    // Pre-cancelled token immediately aborts both path tracing and diagnostic passes
    let cancelled = AtomicBool::new(true);
    let pt_err = render_path_traced_cancellable(
        &scene,
        &opts,
        PathTraceOptions {
            samples: 16,
            max_bounces: 4,
            seed: 0,
            denoise: false,
            backend: PathTraceBackend::Cpu,
        },
        Some(&cancelled),
    );
    assert!(pt_err.is_err());
    let diag_err =
        render_diagnostic_passes_cancellable(&scene, &opts, &passes, None, Some(&cancelled));
    assert!(diag_err.is_err());

    // GIF FPS > 100 rejected, and disk budget enforced
    let gif_over_fps = SequenceRequest {
        mode: SequenceMode::Turntable,
        views: 4,
        output_fps: Some(120.0),
        outputs: vec![meteor::sequence::SequenceOutputKind::Gif],
        ..SequenceRequest::default()
    };
    assert!(plan_sequence(&scene, &gif_over_fps).is_err());

    let over_budget = SequenceRequest {
        mode: SequenceMode::Turntable,
        views: 4,
        width: 256,
        height: 256,
        max_output_bytes: Some(1024),
        ..SequenceRequest::default()
    };
    assert!(plan_sequence(&scene, &over_budget).is_err());
}

#[test]
fn imported_obj_and_glb_without_uvs_report_invalid_uv_and_inherited_passes_budget() {
    // 1. OBJ without vt lines -> uv_valid MUST be 0
    let obj_text = "\
o NoUvQuad
v -1.0 -1.0 0.0
v 1.0 -1.0 0.0
v 1.0 1.0 0.0
v -1.0 1.0 0.0
f 1 2 3 4
";
    let mut obj_scene = Scene::new();
    meteor::io::import_obj_into_scene(&mut obj_scene, obj_text, "ObjNoUv").unwrap();
    let opts = RenderOptions {
        view: CameraView::Top,
        shading: ShadingMode::Solid,
        width: 128,
        height: 128,
        ..RenderOptions::default()
    };
    let diag_obj = render_diagnostic_passes(&obj_scene, &opts, &[RenderPass::Uv], None).unwrap();
    let center = ((diag_obj.height / 2) * diag_obj.width + (diag_obj.width / 2)) as usize;
    assert_eq!(
        diag_obj.uv_valid.as_ref().unwrap()[center],
        0,
        "OBJ without vt must produce uv_valid == 0"
    );

    // 2. Minimal GLB triangle with POSITION only (no TEXCOORD_0) -> uv_valid MUST be 0
    let mut bin_data: Vec<u8> = Vec::new();
    for pt in [[-1.0f32, 0.0, -1.0], [1.0, 0.0, -1.0], [0.0, 0.0, 1.0]] {
        for c in pt {
            bin_data.extend_from_slice(&c.to_le_bytes());
        }
    }
    let gltf_json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0,"name":"GlbNoUv"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-1,0,-1],"max":[1,0,1]}}]}}"#,
        bin_data.len(),
        bin_data.len()
    );
    let mut json_bytes = gltf_json.into_bytes();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    while bin_data.len() % 4 != 0 {
        bin_data.push(0);
    }
    let total_len = (12 + 8 + json_bytes.len() + 8 + bin_data.len()) as u32;
    let mut glb = Vec::with_capacity(total_len as usize);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&total_len.to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F534Au32.to_le_bytes()); // JSON
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin_data.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E4942u32.to_le_bytes()); // BIN
    glb.extend_from_slice(&bin_data);

    let mut glb_scene = Scene::new();
    meteor::io::import_glb_into_scene(&mut glb_scene, &glb).unwrap();
    let diag_glb = render_diagnostic_passes(&glb_scene, &opts, &[RenderPass::Uv], None).unwrap();
    let g_center = ((diag_glb.height / 2) * diag_glb.width + (diag_glb.width / 2)) as usize;
    assert_eq!(
        diag_glb.uv_valid.as_ref().unwrap()[g_center],
        0,
        "GLB without TEXCOORD_0 must produce uv_valid == 0"
    );

    // 3. Inherited scene.data.render.passes must be included in disk budget estimation
    let mut budget_scene = Scene::new();
    budget_scene.add_primitive(
        Some("Box"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    let base_req = SequenceRequest {
        mode: SequenceMode::Turntable,
        views: 10,
        width: 512,
        height: 512,
        passes: None,
        ..SequenceRequest::default()
    };
    let beauty_only_est = plan_sequence(&budget_scene, &base_req)
        .unwrap()
        .estimated_disk_bytes;
    budget_scene.data.render.passes = vec![
        RenderPass::Beauty,
        RenderPass::ObjectId,
        RenderPass::Depth,
        RenderPass::Normal,
        RenderPass::Albedo,
        RenderPass::Roughness,
        RenderPass::Uv,
    ];
    let inherited_est = plan_sequence(&budget_scene, &base_req)
        .unwrap()
        .estimated_disk_bytes;
    assert!(
        inherited_est > beauty_only_est * 10,
        "Inherited diagnostic passes must substantially increase estimated_disk_bytes ({inherited_est} vs {beauty_only_est})"
    );
}
