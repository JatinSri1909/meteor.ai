use meteor::animation::{AnimationTarget, InterpolationMode};
use meteor::assets::hdr::{Camera, CameraOptics, HdrEnvironment, VolumetricFog};
use meteor::assets::material::{
    Material, ProceduralTexture, TextureChannel, TextureSlot, TextureSlotConfig,
};
use meteor::assets::shader_graph::{
    ColorRampStop, GraphEvalInput, GraphScratch, MaterialGraph, MathOp, MixMode, RampInterpolation,
    ShaderLink, ShaderNode, ShaderNodeKind,
};
use meteor::export::{export_glb_bytes, import_glb_into_scene, json_scene};
use meteor::math::Vec3;
use meteor::primitives::PrimitiveSpec;
use meteor::renderer::{
    render_path_traced, CameraView, PathTraceBackend, PathTraceOptions, RenderOptions, ShadingMode,
};
use meteor::scene::{LightKind, Scene};

fn decode_rgb(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory(png).expect("valid PNG").into_rgb8();
    let (w, h) = img.dimensions();
    (w, h, img.into_raw())
}

fn mean_luma(rgb: &[u8]) -> f64 {
    let mut sum = 0.0;
    for px in rgb.as_chunks::<3>().0 {
        sum += 0.2126 * px[0] as f64 + 0.7152 * px[1] as f64 + 0.0722 * px[2] as f64;
    }
    sum / (rgb.len() / 3) as f64 / 255.0
}

fn mae(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let total: u64 = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as u64).sum();
    total as f64 / (255.0 * a.len() as f64)
}

#[test]
fn phase1_pbr_slots_uv_transforms_channels_emissive_ao_and_glb_roundtrip() {
    // Asymmetric 2x2 image with distinct channels:
    // top-left (u=0.25, v=0.75): R=255, G=51, B=204, A=255
    // top-right (u=0.75, v=0.75): R=0, G=255, B=102, A=255
    // bottom-left (u=0.25, v=0.25): R=128, G=0, B=255, A=255
    // bottom-right (u=0.75, v=0.25): R=64, G=128, B=0, A=255
    let tex = ProceduralTexture::Image {
        width: 2,
        height: 2,
        rgba: vec![
            255, 51, 204, 255, 0, 255, 102, 255, 128, 0, 255, 255, 64, 128, 0, 255,
        ]
        .into(),
    };

    let mut mat = Material {
        name: "PbrTest".into(),
        metallic: 0.0,             // default 0 must NOT suppress metallic_map
        emissive: [0.0, 0.0, 0.0], // default black must NOT suppress emissive_map
        ..Material::default()
    };
    mat.roughness_map = Some(tex.clone());
    mat.set_slot_config(
        TextureSlot::Roughness,
        TextureSlotConfig {
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            channel: TextureChannel::G,
            multiplier: None,
            color_multiplier: None,
        },
    );
    mat.metallic_map = Some(tex.clone());
    mat.set_slot_config(
        TextureSlot::Metallic,
        TextureSlotConfig {
            uv_scale: [2.0, 2.0],
            uv_offset: [-0.5, 0.0], // negative offset + repeat wrapping
            channel: TextureChannel::B,
            multiplier: None,
            color_multiplier: None,
        },
    );
    mat.ao_map = Some(tex.clone());
    mat.set_slot_config(
        TextureSlot::Ao,
        TextureSlotConfig {
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            channel: TextureChannel::R,
            multiplier: None,
            color_multiplier: None,
        },
    );

    let s_tl = mat.sample_surface(0.25, 0.75);
    assert!((s_tl.roughness - 51.0 / 255.0).abs() < 1e-3);
    assert!((s_tl.ao - 1.0).abs() < 1e-3);
    // Metallic map has scale=2, offset=-0.5: u' = 0.25*2 - 0.5 = 0.0 (seam), v' = 0.75*2 = 1.5 -> 0.5
    assert!(
        s_tl.metallic > 0.1,
        "metallic_map must not be suppressed by metallic=0.0"
    );

    // Slot clearing restores base material values
    mat.clear_slot(TextureSlot::Roughness);
    assert!((mat.sample_roughness(0.25, 0.75) - mat.roughness).abs() < 1e-6);

    // Partially emissive panel lights a diffuse receiver in path tracing even with constant emissive == [0,0,0]
    let mut scene = Scene::new();
    let panel = scene.add_primitive(
        Some("Panel"),
        &PrimitiveSpec::Plane { size: 2.0 },
        [0.0, 0.0, 2.0],
        [180.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    let receiver = scene.add_primitive(
        Some("Floor"),
        &PrimitiveSpec::Plane { size: 4.0 },
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    // Half-bright, half-black emissive image
    let em_tex = ProceduralTexture::Image {
        width: 2,
        height: 2,
        rgba: vec![
            255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255,
        ]
        .into(),
    };
    let mut em_mat = Material {
        name: "EmPanel".into(),
        emissive: [0.0, 0.0, 0.0],
        emissive_map: Some(em_tex),
        ..Material::default()
    };
    em_mat.set_slot_config(
        TextureSlot::Emissive,
        TextureSlotConfig {
            multiplier: Some(8.0),
            ..TextureSlotConfig::default()
        },
    );
    scene.data.materials.insert("EmPanel".into(), em_mat);
    scene.find_object_mut(&panel).unwrap().materials = vec!["EmPanel".into()];

    let mut floor_mat = Material {
        name: "FloorMat".into(),
        base_color: [0.8, 0.8, 0.8, 1.0],
        roughness: 0.9,
        ..Material::default()
    };
    scene
        .data
        .materials
        .insert("FloorMat".into(), floor_mat.clone());
    scene.find_object_mut(&receiver).unwrap().materials = vec!["FloorMat".into()];
    // Dark HDR environment so only the textured emissive panel lights the floor
    scene.data.render.hdr_environment = Some(HdrEnvironment {
        zenith_color: [0.0; 3],
        horizon_color: [0.0; 3],
        ground_color: [0.0; 3],
        sun_color: [0.0; 3],
        intensity: 0.0,
        ..HdrEnvironment::default()
    });
    scene.data.render.camera = Some(Camera {
        eye: [0.0, -3.0, 1.0],
        target: [0.0, 0.0, 0.0],
        ortho_height: None,
        fov_deg: 45.0,
        optics: None,
    });

    let view = RenderOptions {
        width: 128,
        height: 128,
        view: CameraView::Camera,
        shading: ShadingMode::Solid,
        ..RenderOptions::default()
    };
    let pt_opts = PathTraceOptions {
        samples: 16,
        max_bounces: 3,
        seed: 7,
        backend: PathTraceBackend::Cpu,
        denoise: false,
    };
    let out_no_ao = render_path_traced(&scene, &view, pt_opts).expect("path trace");
    let (_, _, rgb_no_ao) = decode_rgb(&out_no_ao.png);
    let lit_luma = mean_luma(&rgb_no_ao);
    assert!(
        lit_luma > 0.05,
        "partially emissive panel should light the diffuse floor (luma={lit_luma})"
    );

    // Adding a black AO map to the floor must leave path-traced direct light unchanged!
    floor_mat.ao_map = Some(ProceduralTexture::Image {
        width: 2,
        height: 2,
        rgba: vec![0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255].into(),
    });
    scene.data.materials.insert("FloorMat".into(), floor_mat);
    let out_with_ao = render_path_traced(&scene, &view, pt_opts).expect("path trace with ao");
    let (_, _, rgb_with_ao) = decode_rgb(&out_with_ao.png);
    assert_eq!(
        rgb_no_ao, rgb_with_ao,
        "baked AO must leave path-traced direct lighting unchanged"
    );

    // JSON round-trip & GLB round-trip for ORM + emissive + UV transform
    let mut glb_scene = Scene::new();
    let cube = glb_scene.add_primitive(
        Some("PbrCube"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    let mut m_glb = Material {
        name: "GlbPbr".into(),
        texture: Some(tex.clone()),
        roughness_map: Some(tex.clone()),
        metallic_map: Some(tex.clone()),
        ao_map: Some(tex.clone()),
        emissive_map: Some(tex),
        ..Material::default()
    };
    m_glb.set_slot_config(
        TextureSlot::Color,
        TextureSlotConfig {
            uv_scale: [2.0, 3.0],
            uv_offset: [0.25, -0.5],
            ..TextureSlotConfig::default()
        },
    );
    glb_scene.data.materials.insert("GlbPbr".into(), m_glb);
    glb_scene.find_object_mut(&cube).unwrap().materials = vec!["GlbPbr".into()];

    let json = json_scene::encode(&glb_scene.data).expect("encode json");
    let decoded = json_scene::decode(&json).expect("decode json");
    assert!(decoded.materials["GlbPbr"].roughness_map.is_some());
    assert_eq!(
        decoded.materials["GlbPbr"]
            .slot_config(TextureSlot::Color)
            .uv_scale,
        [2.0, 3.0]
    );

    let glb_bytes = export_glb_bytes(&glb_scene).expect("export glb");
    let mut imported = Scene::new();
    let (names, _warnings) = import_glb_into_scene(&mut imported, &glb_bytes).expect("import glb");
    assert!(!names.is_empty());
    let imp_mat = imported
        .data
        .materials
        .values()
        .find(|m| m.name.starts_with("GlbPbr"))
        .expect("imported GlbPbr material");
    assert!(imp_mat.roughness_map.is_some());
    assert!(imp_mat.metallic_map.is_some());
    assert!(imp_mat.ao_map.is_some());
    assert!(imp_mat.emissive_map.is_some());
    assert_eq!(
        imp_mat.slot_config(TextureSlot::Roughness).channel,
        TextureChannel::G
    );
    assert_eq!(
        imp_mat.slot_config(TextureSlot::Metallic).channel,
        TextureChannel::B
    );
    assert_eq!(
        imp_mat.slot_config(TextureSlot::Ao).channel,
        TextureChannel::R
    );
    let color_cfg = imp_mat.slot_config(TextureSlot::Color);
    assert!((color_cfg.uv_scale[0] - 2.0).abs() < 1e-4);
    assert!((color_cfg.uv_scale[1] - 3.0).abs() < 1e-4);
    assert!((color_cfg.uv_offset[0] - 0.25).abs() < 1e-4);
}

#[test]
fn phase2_shader_graph_chipped_paint_fresnel_and_validation() {
    // Chipped paint graph: curvature + mapped seeded noise -> Math(Add) -> ColorRamp -> Mix(paint, metal)
    let chipped_paint = MaterialGraph {
        nodes: vec![
            ShaderNode {
                id: "geom".into(),
                kind: ShaderNodeKind::Geometry,
            },
            ShaderNode {
                id: "map".into(),
                kind: ShaderNodeKind::Mapping {
                    scale: [4.0, 4.0, 4.0],
                    offset: [0.1, 0.2, 0.0],
                    rotation_deg: [0.0, 0.0, 0.0],
                },
            },
            ShaderNode {
                id: "noise".into(),
                kind: ShaderNodeKind::Noise {
                    scale: 5.0,
                    octaves: 4,
                    roughness: 0.55,
                    seed: 42,
                },
            },
            ShaderNode {
                id: "combine".into(),
                kind: ShaderNodeKind::Math {
                    op: MathOp::Add,
                    a: 0.0,
                    b: 0.0,
                    clamp: true,
                },
            },
            ShaderNode {
                id: "ramp".into(),
                kind: ShaderNodeKind::ColorRamp {
                    interpolation: RampInterpolation::Linear,
                    stops: vec![
                        ColorRampStop {
                            position: 0.3,
                            color: [0.0, 0.0, 0.0],
                            alpha: 0.0,
                        },
                        ColorRampStop {
                            position: 0.7,
                            color: [1.0, 1.0, 1.0],
                            alpha: 1.0,
                        },
                    ],
                },
            },
            ShaderNode {
                id: "mix_color".into(),
                kind: ShaderNodeKind::Mix {
                    mode: MixMode::Color,
                    factor: 0.5,
                    a_scalar: 0.0,
                    b_scalar: 1.0,
                    a_color: [0.75, 0.12, 0.1],  // red paint
                    b_color: [0.85, 0.85, 0.88], // bare steel
                },
            },
            ShaderNode {
                id: "mix_metal".into(),
                kind: ShaderNodeKind::Mix {
                    mode: MixMode::Scalar,
                    factor: 0.5,
                    a_scalar: 0.0,
                    b_scalar: 1.0,
                    a_color: [0.0; 3],
                    b_color: [1.0; 3],
                },
            },
            ShaderNode {
                id: "out".into(),
                kind: ShaderNodeKind::SurfaceOutput,
            },
        ],
        links: vec![
            ShaderLink {
                from_node: "geom".into(),
                from_socket: "position".into(),
                to_node: "map".into(),
                to_socket: "vector".into(),
            },
            ShaderLink {
                from_node: "map".into(),
                from_socket: "vector".into(),
                to_node: "noise".into(),
                to_socket: "vector".into(),
            },
            ShaderLink {
                from_node: "geom".into(),
                from_socket: "curvature".into(),
                to_node: "combine".into(),
                to_socket: "a".into(),
            },
            ShaderLink {
                from_node: "noise".into(),
                from_socket: "fac".into(),
                to_node: "combine".into(),
                to_socket: "b".into(),
            },
            ShaderLink {
                from_node: "combine".into(),
                from_socket: "value".into(),
                to_node: "ramp".into(),
                to_socket: "fac".into(),
            },
            ShaderLink {
                from_node: "ramp".into(),
                from_socket: "alpha".into(),
                to_node: "mix_color".into(),
                to_socket: "fac".into(),
            },
            ShaderLink {
                from_node: "ramp".into(),
                from_socket: "alpha".into(),
                to_node: "mix_metal".into(),
                to_socket: "fac".into(),
            },
            ShaderLink {
                from_node: "mix_color".into(),
                from_socket: "result".into(),
                to_node: "out".into(),
                to_socket: "base_color".into(),
            },
            ShaderLink {
                from_node: "mix_metal".into(),
                from_socket: "result".into(),
                to_node: "out".into(),
                to_socket: "metallic".into(),
            },
        ],
    };

    let compiled = chipped_paint
        .validate_and_compile()
        .expect("chipped paint graph compiles");
    assert!(compiled.uses_curvature);
    assert!(compiled.uses_position);
    assert!(!compiled.is_uv_only());

    let mat = Material::default();
    let mut scratch = GraphScratch::new();
    let flat_input = GraphEvalInput {
        uv: [0.5, 0.5],
        object_position: Vec3::new(0.2, 0.3, 0.1),
        normal: Vec3::Z,
        view: Vec3::Z,
        curvature: -0.5,
    };
    let edge_input = GraphEvalInput {
        curvature: 0.9,
        ..flat_input
    };
    let s_flat = mat.evaluate_surface(Some(&compiled), &flat_input, &mut scratch);
    let s_edge = mat.evaluate_surface(Some(&compiled), &edge_input, &mut scratch);
    // High curvature edge chips through to bare metal
    assert!(s_edge.metallic > s_flat.metallic + 0.5);
    assert!(s_edge.base_color[2] > s_flat.base_color[2] + 0.3);
    // Deterministic seeded noise
    let s_edge_again = mat.evaluate_surface(Some(&compiled), &edge_input, &mut scratch);
    assert_eq!(s_edge, s_edge_again);

    // Fresnel mask changes with view angle
    let fresnel_graph = MaterialGraph {
        nodes: vec![
            ShaderNode {
                id: "fres".into(),
                kind: ShaderNodeKind::Fresnel { ior: 1.5 },
            },
            ShaderNode {
                id: "out".into(),
                kind: ShaderNodeKind::SurfaceOutput,
            },
        ],
        links: vec![ShaderLink {
            from_node: "fres".into(),
            from_socket: "fac".into(),
            to_node: "out".into(),
            to_socket: "roughness".into(),
        }],
    };
    let compiled_fres = fresnel_graph
        .validate_and_compile()
        .expect("fresnel compiles");
    assert!(compiled_fres.uses_view);
    let s_normal = mat.evaluate_surface(
        Some(&compiled_fres),
        &GraphEvalInput {
            uv: [0.0, 0.0],
            object_position: Vec3::ZERO,
            normal: Vec3::Z,
            view: Vec3::Z,
            curvature: 0.0,
        },
        &mut scratch,
    );
    let s_grazing = mat.evaluate_surface(
        Some(&compiled_fres),
        &GraphEvalInput {
            uv: [0.0, 0.0],
            object_position: Vec3::ZERO,
            normal: Vec3::Z,
            view: Vec3::new(0.99, 0.0, 0.14).normalized(),
            curvature: 0.0,
        },
        &mut scratch,
    );
    assert!(s_grazing.roughness > s_normal.roughness + 0.3);

    // Validation rejects cycles, type errors, dangling links, invalid stops
    let cycle_graph = MaterialGraph {
        nodes: vec![
            ShaderNode {
                id: "m1".into(),
                kind: ShaderNodeKind::Math {
                    op: MathOp::Add,
                    a: 0.0,
                    b: 1.0,
                    clamp: false,
                },
            },
            ShaderNode {
                id: "m2".into(),
                kind: ShaderNodeKind::Math {
                    op: MathOp::Add,
                    a: 0.0,
                    b: 1.0,
                    clamp: false,
                },
            },
            ShaderNode {
                id: "out".into(),
                kind: ShaderNodeKind::SurfaceOutput,
            },
        ],
        links: vec![
            ShaderLink {
                from_node: "m1".into(),
                from_socket: "value".into(),
                to_node: "m2".into(),
                to_socket: "a".into(),
            },
            ShaderLink {
                from_node: "m2".into(),
                from_socket: "value".into(),
                to_node: "m1".into(),
                to_socket: "a".into(),
            },
        ],
    };
    assert!(cycle_graph.validate_and_compile().is_err());

    let type_err_graph = MaterialGraph {
        nodes: vec![
            ShaderNode {
                id: "geom".into(),
                kind: ShaderNodeKind::Geometry,
            },
            ShaderNode {
                id: "out".into(),
                kind: ShaderNodeKind::SurfaceOutput,
            },
        ],
        links: vec![ShaderLink {
            from_node: "geom".into(),
            from_socket: "position".into(),
            to_node: "out".into(),
            to_socket: "roughness".into(),
        }],
    };
    let err = type_err_graph.validate_and_compile().unwrap_err();
    assert!(
        err.contains("geom") && err.contains("roughness"),
        "err={err}"
    );
}

#[test]
fn phase3_thin_lens_depth_of_field_optics_and_pinhole_baseline() {
    let opt1 = CameraOptics {
        focus_distance: 4.0,
        f_stop: Some(2.0),
        sensor_height_mm: 24.0,
    };
    let opt2 = CameraOptics {
        f_stop: Some(4.0),
        ..opt1
    };
    let r1 = opt1.lens_radius(45.0).unwrap();
    let r2 = opt2.lens_radius(45.0).unwrap();
    assert!(
        (r1 - 2.0 * r2).abs() < 1e-6,
        "doubling f-stop must halve lens radius"
    );
    assert!(CameraOptics {
        focus_distance: 0.001, // shorter than focal length
        f_stop: Some(2.0),
        sensor_height_mm: 24.0,
    }
    .validate(45.0)
    .is_err());

    // Build scene with near, focused, and far targets
    let mut scene = Scene::new();
    scene.add_primitive(
        Some("Near"),
        &PrimitiveSpec::Cube { size: 0.8 },
        [-0.5, 1.6, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene.add_primitive(
        Some("Focus"),
        &PrimitiveSpec::Cube { size: 0.6 },
        [0.0, 4.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene.add_primitive(
        Some("Far"),
        &PrimitiveSpec::Cube { size: 0.6 },
        [0.7, 7.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene.data.render.camera = Some(Camera {
        eye: [0.0, 0.0, 0.0],
        target: [0.0, 4.0, 0.0],
        ortho_height: None,
        fov_deg: 45.0,
        optics: None,
    });
    let view = RenderOptions {
        width: 128,
        height: 128,
        view: CameraView::Camera,
        shading: ShadingMode::Solid,
        ..RenderOptions::default()
    };
    let pt_opts = PathTraceOptions {
        samples: 12,
        max_bounces: 2,
        seed: 11,
        backend: PathTraceBackend::Cpu,
        denoise: false,
    };
    let baseline = render_path_traced(&scene, &view, pt_opts).expect("pinhole");
    let (_, _, rgb_base) = decode_rgb(&baseline.png);

    // Setting optics with f_stop = None must reproduce pinhole baseline bit-for-bit
    scene.data.render.camera.as_mut().unwrap().optics = Some(CameraOptics {
        focus_distance: 4.0,
        f_stop: None,
        sensor_height_mm: 24.0,
    });
    let disabled = render_path_traced(&scene, &view, pt_opts).expect("disabled dof");
    let (_, _, rgb_disabled) = decode_rgb(&disabled.png);
    assert_eq!(rgb_base, rgb_disabled);

    // Enabling shallow f-stop blurs out-of-focus targets
    scene.data.render.camera.as_mut().unwrap().optics = Some(CameraOptics {
        focus_distance: 4.0,
        f_stop: Some(0.25),
        sensor_height_mm: 24.0,
    });
    let shallow = render_path_traced(&scene, &view, pt_opts).expect("shallow dof");
    let (_, _, rgb_shallow) = decode_rgb(&shallow.png);
    assert!(
        mae(&rgb_base, &rgb_shallow) > 0.005,
        "shallow DOF mae={}",
        mae(&rgb_base, &rgb_shallow)
    );
}

#[test]
fn phase4_motion_blur_preserves_editor_state_and_blurs_moving_bar() {
    let mut scene = Scene::new();
    let bar = scene.add_primitive(
        Some("Bar"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [-1.0, 0.0, 0.0],
        [0.0; 3],
        [0.7, 0.7, 2.4],
    );
    scene.data.animation.frame_start = 1.0;
    scene.data.animation.frame_end = 10.0;
    scene.data.animation.current_frame = 5.0;
    scene
        .insert_keyframe(
            AnimationTarget::ObjectLocation {
                object: bar.clone(),
            },
            1.0,
            vec![-2.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    scene
        .insert_keyframe(
            AnimationTarget::ObjectLocation {
                object: bar.clone(),
            },
            10.0,
            vec![2.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    scene.set_frame(5.0);
    let undo_before = scene.summary().undo_depth;
    let loc_before = scene.find_object(&bar).unwrap().location;

    scene.data.render.camera = Some(Camera {
        eye: [0.0, -5.0, 0.0],
        target: [0.0, 0.0, 0.0],
        ortho_height: None,
        fov_deg: 45.0,
        optics: None,
    });
    let view = RenderOptions {
        width: 128,
        height: 128,
        view: CameraView::Camera,
        shading: ShadingMode::Solid,
        ..RenderOptions::default()
    };
    let pt_opts = PathTraceOptions {
        samples: 16,
        max_bounces: 2,
        seed: 3,
        backend: PathTraceBackend::Cpu,
        denoise: false,
    };

    scene.data.render.shutter_frames = 0.0;
    let static_out = render_path_traced(&scene, &view, pt_opts).expect("static");
    assert_eq!(static_out.motion_time_samples, 1);

    scene.data.render.shutter_frames = 3.0;
    scene.data.render.motion_samples = 8;
    let blurred_out = render_path_traced(&scene, &view, pt_opts).expect("motion blur");
    assert_eq!(blurred_out.effective_samples, 16);
    assert_eq!(blurred_out.motion_time_samples, 8);

    // Live timeline and undo history must be untouched!
    assert_eq!(scene.data.animation.current_frame, 5.0);
    assert_eq!(scene.summary().undo_depth, undo_before);
    assert_eq!(scene.find_object(&bar).unwrap().location, loc_before);

    let (_, _, rgb_static) = decode_rgb(&static_out.png);
    let (_, _, rgb_blur) = decode_rgb(&blurred_out.png);
    assert!(
        mae(&rgb_static, &rgb_blur) > 0.004,
        "motion blur mae={}",
        mae(&rgb_static, &rgb_blur)
    );
}

#[test]
fn phase5_volumetric_fog_transmittance_god_rays_and_combined_scene() {
    // 1. Verify Henyey-Greenstein phase normalization
    let g = 0.65f32;
    let steps = 1000;
    let mut integral = 0.0f64;
    for i in 0..steps {
        let cos_t = -1.0 + 2.0 * (i as f32 + 0.5) / steps as f32;
        let p = meteor::renderer::henyey_greenstein_phase(cos_t, g);
        integral += (p as f64) * 2.0 * std::f64::consts::PI * (2.0 / steps as f64);
    }
    assert!(
        (integral - 1.0).abs() < 1e-3,
        "HG phase integral={integral}"
    );

    // 2. Zero extinction matches clear air bit-for-bit, positive extinction attenuates and creates shafts
    let mut scene = Scene::new();
    // Slatted occluder in front of directional sun light
    scene.add_primitive(
        Some("Slat"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 1.5, 1.0],
        [0.0; 3],
        [0.4, 0.2, 2.0],
    );
    scene.data.render.lighting = true;
    scene.add_light(
        Some("Sun"),
        LightKind::Sun,
        [0.0, 0.0, 5.0],
        [-35.0, 0.0, 0.0],
        [1.0, 0.95, 0.85],
        6.0,
    );
    scene.data.render.hdr_environment = Some(HdrEnvironment {
        zenith_color: [0.0; 3],
        horizon_color: [0.0; 3],
        ground_color: [0.0; 3],
        sun_color: [0.0; 3],
        intensity: 0.0,
        ..HdrEnvironment::default()
    });
    scene.data.render.camera = Some(Camera {
        eye: [0.0, -4.0, 0.5],
        target: [0.0, 1.5, 0.5],
        ortho_height: None,
        fov_deg: 45.0,
        optics: None,
    });
    let view = RenderOptions {
        width: 128,
        height: 128,
        view: CameraView::Camera,
        shading: ShadingMode::Solid,
        ..RenderOptions::default()
    };
    let pt_opts = PathTraceOptions {
        samples: 8,
        max_bounces: 2,
        seed: 5,
        backend: PathTraceBackend::Cpu,
        denoise: false,
    };

    let clear = render_path_traced(&scene, &view, pt_opts).expect("clear air");
    let (_, _, rgb_clear) = decode_rgb(&clear.png);

    scene.data.render.fog = Some(VolumetricFog {
        enabled: true,
        extinction: 0.0,
        ..VolumetricFog::default()
    });
    let zero_fog = render_path_traced(&scene, &view, pt_opts).expect("zero fog");
    let (_, _, rgb_zero) = decode_rgb(&zero_fog.png);
    assert_eq!(rgb_clear, rgb_zero, "zero extinction must match clear air");

    // Enable homogeneous volumetric fog -> sun shafts brighten the dark air
    scene.data.render.fog = Some(VolumetricFog {
        enabled: true,
        extinction: 0.15,
        albedo: [0.95, 0.95, 0.98],
        anisotropy: 0.6,
        max_distance: 15.0,
        heterogeneous: false,
        step_size: 0.5,
        max_steps: 48,
        ..VolumetricFog::default()
    });
    let foggy = render_path_traced(&scene, &view, pt_opts).expect("volumetric fog");
    let (_, _, rgb_foggy) = decode_rgb(&foggy.png);
    assert!(
        mean_luma(&rgb_foggy) > mean_luma(&rgb_clear) + 0.01,
        "fog luma={} clear luma={}",
        mean_luma(&rgb_foggy),
        mean_luma(&rgb_clear)
    );

    // Heterogeneous fog + step budget reporting
    scene.data.render.fog = Some(VolumetricFog {
        enabled: true,
        extinction: 0.2,
        albedo: [0.95, 0.95, 0.98],
        anisotropy: 0.5,
        max_distance: 20.0,
        heterogeneous: true,
        noise_scale: 0.8,
        noise_octaves: 3,
        noise_contrast: 0.7,
        noise_seed: 9,
        step_size: 0.25,
        max_steps: 16, // intentionally smaller than 20.0 / 0.25 = 80
    });
    let hetero = render_path_traced(&scene, &view, pt_opts).expect("heterogeneous fog");
    assert!(
        hetero.fog_step_limited,
        "must report fog_step_limited when max_steps caps step_size"
    );
}

#[test]
fn combined_scene_chipped_paint_motion_blur_dof_and_volumetric_fog() {
    let mut scene = Scene::new();
    scene.data.render.lighting = true;
    scene.add_light(
        Some("Sun"),
        LightKind::Sun,
        [0.0, 0.0, 6.0],
        [-30.0, 0.0, 0.0],
        [1.0, 0.92, 0.8],
        6.0,
    );
    // Slatted occluder for god-rays
    scene.add_primitive(
        Some("Slat"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 2.5, 1.5],
        [0.0; 3],
        [0.5, 0.2, 2.5],
    );
    // Moving subject with chipped paint shader graph
    let subject = scene.add_primitive(
        Some("Subject"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 0.0, 0.0],
        [0.0; 3],
        [0.8, 0.8, 0.8],
    );
    let mut mat = Material {
        name: "ChippedPaint".into(),
        ..Material::default()
    };
    mat.graph = Some(MaterialGraph {
        nodes: vec![
            ShaderNode {
                id: "geom".into(),
                kind: ShaderNodeKind::Geometry,
            },
            ShaderNode {
                id: "noise".into(),
                kind: ShaderNodeKind::Noise {
                    scale: 4.0,
                    octaves: 3,
                    roughness: 0.5,
                    seed: 7,
                },
            },
            ShaderNode {
                id: "ramp".into(),
                kind: ShaderNodeKind::ColorRamp {
                    interpolation: RampInterpolation::Linear,
                    stops: vec![
                        ColorRampStop {
                            position: 0.35,
                            color: [0.8, 0.15, 0.1],
                            alpha: 0.0,
                        },
                        ColorRampStop {
                            position: 0.65,
                            color: [0.85, 0.85, 0.9],
                            alpha: 1.0,
                        },
                    ],
                },
            },
            ShaderNode {
                id: "out".into(),
                kind: ShaderNodeKind::SurfaceOutput,
            },
        ],
        links: vec![
            ShaderLink {
                from_node: "geom".into(),
                from_socket: "position".into(),
                to_node: "noise".into(),
                to_socket: "vector".into(),
            },
            ShaderLink {
                from_node: "noise".into(),
                from_socket: "fac".into(),
                to_node: "ramp".into(),
                to_socket: "fac".into(),
            },
            ShaderLink {
                from_node: "ramp".into(),
                from_socket: "color".into(),
                to_node: "out".into(),
                to_socket: "base_color".into(),
            },
            ShaderLink {
                from_node: "ramp".into(),
                from_socket: "alpha".into(),
                to_node: "out".into(),
                to_socket: "metallic".into(),
            },
        ],
    });
    scene.data.materials.insert("ChippedPaint".into(), mat);
    scene.find_object_mut(&subject).unwrap().materials = vec!["ChippedPaint".into()];

    scene.data.animation.frame_start = 1.0;
    scene.data.animation.frame_end = 10.0;
    scene.data.animation.current_frame = 5.0;
    scene
        .insert_keyframe(
            AnimationTarget::ObjectLocation {
                object: subject.clone(),
            },
            1.0,
            vec![-1.5, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    scene
        .insert_keyframe(
            AnimationTarget::ObjectLocation {
                object: subject.clone(),
            },
            10.0,
            vec![1.5, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    scene.set_frame(5.0);

    scene.data.render.shutter_frames = 2.0;
    scene.data.render.motion_samples = 4;
    scene.data.render.fog = Some(VolumetricFog {
        enabled: true,
        extinction: 0.08,
        albedo: [0.95, 0.95, 0.98],
        anisotropy: 0.55,
        max_distance: 15.0,
        heterogeneous: false,
        step_size: 0.6,
        max_steps: 32,
        ..VolumetricFog::default()
    });
    scene.data.render.camera = Some(Camera {
        eye: [0.0, -4.5, 0.5],
        target: [0.0, 0.0, 0.0],
        ortho_height: None,
        fov_deg: 45.0,
        optics: Some(CameraOptics {
            focus_distance: 4.5,
            f_stop: Some(0.5),
            sensor_height_mm: 24.0,
        }),
    });

    let view = RenderOptions {
        width: 128,
        height: 128,
        view: CameraView::Camera,
        shading: ShadingMode::Solid,
        ..RenderOptions::default()
    };
    let pt_opts = PathTraceOptions {
        samples: 8,
        max_bounces: 3,
        seed: 19,
        backend: PathTraceBackend::Cpu,
        denoise: false,
    };
    let combined = render_path_traced(&scene, &view, pt_opts).expect("combined render");
    assert_eq!(combined.effective_samples, 8);
    assert_eq!(combined.motion_time_samples, 4);
    let (_, _, rgb_combined) = decode_rgb(&combined.png);
    assert!(mean_luma(&rgb_combined) > 0.01);
}

#[test]
fn regression_fog_attenuates_direct_surface_lighting() {
    let mut scene = Scene::new();
    scene.data.render.lighting = true;
    scene.add_primitive(
        Some("Floor"),
        &PrimitiveSpec::Plane { size: 6.0 },
        [0.0, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    scene.add_light(
        Some("Sun"),
        LightKind::Sun,
        [0.0, 0.0, 5.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        4.0,
    );
    scene.data.render.hdr_environment = Some(HdrEnvironment {
        zenith_color: [0.0; 3],
        horizon_color: [0.0; 3],
        ground_color: [0.0; 3],
        sun_color: [0.0; 3],
        intensity: 0.0,
        ..HdrEnvironment::default()
    });
    scene.data.render.camera = Some(Camera {
        eye: [0.0, -3.0, 2.0],
        target: [0.0, 0.0, 0.0],
        ortho_height: None,
        fov_deg: 45.0,
        optics: None,
    });
    let view = RenderOptions {
        width: 128,
        height: 128,
        view: CameraView::Camera,
        shading: ShadingMode::Solid,
        ..RenderOptions::default()
    };
    let pt = PathTraceOptions {
        samples: 8,
        max_bounces: 2,
        seed: 2,
        backend: PathTraceBackend::Cpu,
        denoise: false,
    };
    let clear = render_path_traced(&scene, &view, pt).expect("clear");
    let (_, _, rgb_clear) = decode_rgb(&clear.png);

    // Zero-albedo absorbing fog must attenuate BOTH camera ray and direct-light shadow ray
    scene.data.render.fog = Some(VolumetricFog {
        enabled: true,
        extinction: 0.25,
        albedo: [0.0, 0.0, 0.0],
        anisotropy: 0.0,
        max_distance: 10.0,
        heterogeneous: false,
        ..VolumetricFog::default()
    });
    let dense = render_path_traced(&scene, &view, pt).expect("dense fog");
    let (_, _, rgb_dense) = decode_rgb(&dense.png);
    assert!(
        mean_luma(&rgb_dense) < mean_luma(&rgb_clear) * 0.45,
        "direct surface lighting must be attenuated by fog (clear={}, dense={})",
        mean_luma(&rgb_clear),
        mean_luma(&rgb_dense)
    );
}

#[test]
fn regression_sparse_emissive_led_and_glb_orm_resolution_and_color_factor() {
    // 1. Single lit pixel in 32x32 black texture must not vanish from light distribution
    let mut rgba = vec![0u8; 32 * 32 * 4];
    for px in rgba.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    let led = (32 + 1) * 4;
    rgba[led] = 255;
    rgba[led + 1] = 255;
    rgba[led + 2] = 255;
    let mat = Material {
        name: "SparseLed".into(),
        emissive_map: Some(ProceduralTexture::Image {
            width: 32,
            height: 32,
            rgba: rgba.into(),
        }),
        ..Material::default()
    };
    assert!(
        mat.estimated_emissive_luminance() > 0.0,
        "single lit pixel must produce positive emissive weight"
    );

    // 2. ORM baking picks maximum resolution (4x4 over 2x2) and GLB preserves base-color RGB multiplier
    let tex_2x2 = ProceduralTexture::Image {
        width: 2,
        height: 2,
        rgba: vec![200u8; 2 * 2 * 4].into(),
    };
    let tex_4x4 = ProceduralTexture::Image {
        width: 4,
        height: 4,
        rgba: vec![128u8; 4 * 4 * 4].into(),
    };
    let mut m = Material {
        name: "MultiRes".into(),
        texture: Some(tex_2x2.clone()),
        ao_map: Some(tex_2x2),
        roughness_map: Some(tex_4x4),
        ..Material::default()
    };
    m.set_slot_config(
        TextureSlot::Color,
        TextureSlotConfig {
            color_multiplier: Some([0.5, 0.25, 0.75]),
            ..TextureSlotConfig::default()
        },
    );
    let orm_png = m.bake_orm_png(256).expect("orm png");
    let (w, h, _) = decode_rgb(&orm_png);
    assert_eq!((w, h), (4, 4), "ORM bake must use max image resolution");

    let mut s = Scene::new();
    let cube = s.add_primitive(
        Some("C"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    s.data.materials.insert("MultiRes".into(), m);
    s.find_object_mut(&cube).unwrap().materials = vec!["MultiRes".into()];
    let glb = export_glb_bytes(&s).expect("export glb");
    let mut re = Scene::new();
    import_glb_into_scene(&mut re, &glb).expect("import glb");
    let imp = re
        .data
        .materials
        .values()
        .find(|m| m.name.starts_with("MultiRes"))
        .unwrap();
    let cm = imp
        .slot_config(TextureSlot::Color)
        .color_multiplier
        .expect("preserved baseColorFactor RGB");
    assert!(
        (cm[0] - 0.5).abs() < 1e-3 && (cm[1] - 0.25).abs() < 1e-3 && (cm[2] - 0.75).abs() < 1e-3
    );
}

#[test]
fn regression_rasterizer_graph_uses_local_object_coordinates() {
    let build = |offset_x: f32| {
        let mut scene = Scene::new();
        let cube = scene.add_primitive(
            Some("Obj"),
            &PrimitiveSpec::Cube { size: 1.0 },
            [offset_x, 0.0, 0.0],
            [0.0; 3],
            [1.0; 3],
        );
        let mut mat = Material {
            name: "LocalPos".into(),
            ..Material::default()
        };
        mat.graph = Some(MaterialGraph {
            nodes: vec![
                ShaderNode {
                    id: "g".into(),
                    kind: ShaderNodeKind::Geometry,
                },
                ShaderNode {
                    id: "n".into(),
                    kind: ShaderNodeKind::Noise {
                        scale: 5.0,
                        octaves: 3,
                        roughness: 0.5,
                        seed: 13,
                    },
                },
                ShaderNode {
                    id: "r".into(),
                    kind: ShaderNodeKind::ColorRamp {
                        interpolation: RampInterpolation::Linear,
                        stops: vec![
                            ColorRampStop {
                                position: 0.2,
                                color: [0.1, 0.2, 0.8],
                                alpha: 1.0,
                            },
                            ColorRampStop {
                                position: 0.8,
                                color: [0.9, 0.3, 0.1],
                                alpha: 1.0,
                            },
                        ],
                    },
                },
                ShaderNode {
                    id: "out".into(),
                    kind: ShaderNodeKind::SurfaceOutput,
                },
            ],
            links: vec![
                ShaderLink {
                    from_node: "g".into(),
                    from_socket: "position".into(),
                    to_node: "n".into(),
                    to_socket: "vector".into(),
                },
                ShaderLink {
                    from_node: "n".into(),
                    from_socket: "fac".into(),
                    to_node: "r".into(),
                    to_socket: "fac".into(),
                },
                ShaderLink {
                    from_node: "r".into(),
                    from_socket: "color".into(),
                    to_node: "out".into(),
                    to_socket: "base_color".into(),
                },
            ],
        });
        scene.data.materials.insert("LocalPos".into(), mat);
        scene.find_object_mut(&cube).unwrap().materials = vec!["LocalPos".into()];
        scene.data.render.camera = Some(Camera {
            eye: [offset_x, -3.0, 0.5],
            target: [offset_x, 0.0, 0.0],
            ortho_height: None,
            fov_deg: 45.0,
            optics: None,
        });
        let view = RenderOptions {
            width: 128,
            height: 128,
            view: CameraView::Camera,
            shading: ShadingMode::Solid,
            show_grid: false,
            show_axes: false,
            show_selection: false,
            ..RenderOptions::default()
        };
        let png = meteor::renderer::render_scene_png(&scene, &view);
        decode_rgb(&png).2
    };
    let a = build(0.0);
    let b = build(7.5);
    assert!(
        mae(&a, &b) < 1e-4,
        "local object-space shader pattern must not shift when object translates (mae={})",
        mae(&a, &b)
    );
}
