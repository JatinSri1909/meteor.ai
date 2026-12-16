use meteor::primitives::PrimitiveSpec;
use meteor::scene::{ObjectData, Scene};

#[test]
fn test_multiple_cameras_and_glb_camera_light_material_export() {
    use meteor::export::export_glb_bytes;
    use meteor::material::{AlphaMode, Material, ProceduralTexture};
    use meteor::renderer::{render_scene_png, CameraView, RenderOptions, ShadingMode};
    use meteor::scene::LightKind;

    let mut scene = Scene::new();
    scene.add_primitive(
        Some("Hero"),
        &PrimitiveSpec::Cube { size: 1.5 },
        [0.0, 0.0, 0.75],
        [0.0; 3],
        [1.0; 3],
    );

    let mut glass = Material {
        name: "Crystal".into(),
        base_color: [0.7, 0.9, 1.0, 0.55],
        metallic: 0.05,
        roughness: 0.15,
        ..Default::default()
    };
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
        .add_camera(
            Some("CamFront"),
            [0.0, -5.0, 1.0],
            [0.0, 0.0, 0.0],
            Some([0.0, 0.0, 0.75]),
            45.0,
            None,
            0.05,
            100.0,
            true,
        )
        .unwrap();
    let cam_b = scene
        .add_camera(
            Some("CamTopOrtho"),
            [0.0, 0.0, 6.0],
            [0.0, 0.0, 0.0],
            Some([0.0, 0.0, 0.75]),
            45.0,
            Some(4.0),
            0.05,
            100.0,
            false,
        )
        .unwrap();
    assert_eq!(scene.data.active_camera.as_deref(), Some(cam_a.as_str()));

    scene.add_light(
        Some("SunKey"),
        LightKind::Sun,
        [3.0, -3.0, 6.0],
        [40.0, 0.0, 20.0],
        [1.0, 0.98, 0.9],
        3.0,
    );
    scene.add_light_with_size(
        Some("AreaFill"),
        LightKind::Area,
        [-3.0, -2.0, 3.0],
        [0.0, 0.0, 0.0],
        [0.7, 0.85, 1.0],
        2.0,
        1.8,
        Some(1.2),
    );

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
    assert_ne!(
        img_a, img_b,
        "Switching active camera must change rendered image"
    );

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
    assert!(
        crystal["extensions"]["KHR_materials_transmission"]["transmissionFactor"]
            .as_f64()
            .unwrap()
            > 0.7
    );
    assert!(
        (crystal["extensions"]["KHR_materials_ior"]["ior"]
            .as_f64()
            .unwrap()
            - 1.52)
            .abs()
            < 1e-3
    );
}

#[test]
fn test_glb_camera_light_orientation_procedural_alpha_and_shadow_fixes() {
    use meteor::export::export_glb_bytes;
    use meteor::material::{AlphaMode, Material, ProceduralTexture};
    use meteor::math::Vec3;
    use meteor::scene::LightKind;
    use meteor::studio::Light;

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
    scene
        .data
        .materials
        .insert("HalfAlphaNoise".into(), noise_mat);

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
    assert!(
        (cm[12] - 0.0).abs() < 1e-4 && (cm[13] - 0.0).abs() < 1e-4 && (cm[14] - 5.0).abs() < 1e-4,
        "cam pos={:?}",
        &cm[12..15]
    );
    assert!(
        cm[8].abs() < 1e-4 && cm[9].abs() < 1e-4 && (-cm[10] - (-1.0)).abs() < 1e-4,
        "cam fwd={:?}",
        [-cm[8], -cm[9], -cm[10]]
    );
    assert!(
        cm[4].abs() < 1e-4 && (cm[5] - 1.0).abs() < 1e-4 && cm[6].abs() < 1e-4,
        "cam up={:?}",
        &cm[4..7]
    );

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
    cutout_scene.add_primitive(
        Some("Receiver"),
        &PrimitiveSpec::Plane { size: 4.0 },
        [0.0, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    cutout_scene.add_primitive(
        Some("Cutout"),
        &PrimitiveSpec::Plane { size: 2.0 },
        [0.0, 0.0, 1.5],
        [0.0; 3],
        [1.0; 3],
    );
    let cutout_mat = Material {
        name: "InvisibleCutout".into(),
        base_color: [1.0, 1.0, 1.0, 0.0],
        alpha_mode: AlphaMode::Mask { cutoff: 0.5 },
        ..Default::default()
    };
    cutout_scene
        .data
        .materials
        .insert("InvisibleCutout".into(), cutout_mat);
    let slot = cutout_scene
        .assign_material_slot("Cutout", "InvisibleCutout")
        .unwrap();
    if let Some(ObjectData::Mesh { mesh }) =
        cutout_scene.find_object_mut("Cutout").map(|o| &mut o.data)
    {
        for fid in mesh.face_ids() {
            if let Some(f) = mesh.face_mut(fid) {
                f.material_index = slot;
            }
        }
    }
    cutout_scene.add_light(
        Some("TopSun"),
        LightKind::Sun,
        [0.0, 0.0, 5.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        2.0,
    );
    cutout_scene.data.render.lighting = true;
    cutout_scene.data.render.shadows = true;
    let mut cutout_lights = Light::collect(&cutout_scene);
    Light::build_shadows(&mut cutout_lights, &cutout_scene, Vec3::ZERO, 3.0);
    let recv_lit = cutout_lights[0].shade(
        Vec3::ZERO,
        Vec3::Z,
        Vec3::Z,
        Vec3::new(1.0, 1.0, 1.0),
        0.0,
        0.8,
    );
    assert!(
        recv_lit.x > 1.8,
        "Fully alpha-masked cutout must not darken receiver (got {:?})",
        recv_lit
    );

    // 4. Area light with central occluder blocking only the center sample must produce partial occlusion
    let mut area_scene = Scene::new();
    area_scene.add_primitive(
        Some("Floor"),
        &PrimitiveSpec::Plane { size: 6.0 },
        [0.0, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
    area_scene.add_primitive(
        Some("CenterBlocker"),
        &PrimitiveSpec::Cube { size: 0.7 },
        [0.0, 0.0, 1.5],
        [0.0; 3],
        [1.0; 3],
    );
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
    let partial = area_lights[0].shade(
        Vec3::ZERO,
        Vec3::Z,
        Vec3::Z,
        Vec3::new(0.8, 0.8, 0.8),
        0.0,
        0.7,
    );

    let mut unoccluded_scene = Scene::new();
    unoccluded_scene.add_primitive(
        Some("Floor"),
        &PrimitiveSpec::Plane { size: 6.0 },
        [0.0, 0.0, 0.0],
        [0.0; 3],
        [1.0; 3],
    );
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
    let full = unocc_lights[0].shade(
        Vec3::ZERO,
        Vec3::Z,
        Vec3::Z,
        Vec3::new(0.8, 0.8, 0.8),
        0.0,
        0.7,
    );

    assert!(
        partial.x > full.x * 0.45 && partial.x < full.x * 0.95,
        "Area light with center blocker must exhibit partial per-sample occlusion (partial={:?}, full={:?})",
        partial,
        full
    );
}

#[test]
fn test_shape_keys_timeline_interpolation_and_animated_glb_export() {
    use meteor::animation::{AnimationTarget, InterpolationMode};
    use meteor::rigging::Bone;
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
    scene
        .skin_mesh_auto_weights("Box", "Rig", 4, 2.0, true)
        .unwrap();

    // Add a ShapeKey lifting top vertices (+0.5 Z)
    let mut deltas = BTreeMap::new();
    if let meteor::scene::ObjectData::Mesh { mesh } = &scene.find_object("Box").unwrap().data {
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
    assert!(
        (max_z - 1.0).abs() < 1e-3,
        "Expected top z=1.0 with Stretch=1.0, got {max_z}"
    );

    // Keyframe tracks: Constant (ObjectLocation), Linear (BoneRotation), Bezier (ShapeKeyValue)
    let loc_target = AnimationTarget::ObjectLocation {
        object: "Box".into(),
    };
    scene
        .insert_keyframe(
            loc_target.clone(),
            0.0,
            vec![0.0, 0.0, 0.5],
            InterpolationMode::Constant,
        )
        .unwrap();
    scene
        .insert_keyframe(
            loc_target.clone(),
            10.0,
            vec![2.0, 0.0, 0.5],
            InterpolationMode::Constant,
        )
        .unwrap();

    let bone_target = AnimationTarget::BoneRotation {
        armature: "Rig".into(),
        bone: "Tip".into(),
    };
    scene
        .insert_keyframe(
            bone_target.clone(),
            0.0,
            vec![0.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    scene
        .insert_keyframe(
            bone_target.clone(),
            20.0,
            vec![90.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();

    let sk_target = AnimationTarget::ShapeKeyValue {
        object: "Box".into(),
        shape_key: "Stretch".into(),
    };
    scene
        .insert_keyframe(sk_target.clone(), 0.0, vec![0.0], InterpolationMode::Bezier)
        .unwrap();
    scene
        .insert_keyframe(
            sk_target.clone(),
            10.0,
            vec![0.8],
            InterpolationMode::Bezier,
        )
        .unwrap();
    scene
        .insert_keyframe(
            sk_target.clone(),
            20.0,
            vec![0.2],
            InterpolationMode::Bezier,
        )
        .unwrap();

    // Evaluate at frame 5: Constant still 0, Linear bone rot = 22.5, Bezier smoothly between 0 and 0.8
    scene.set_frame(5.0);
    assert!((scene.find_object("Box").unwrap().location[0] - 0.0).abs() < 1e-4);
    if let meteor::scene::ObjectData::Armature { armature } =
        &scene.find_object("Rig").unwrap().data
    {
        let tip = armature.find_bone("Tip").unwrap();
        assert!((tip.pose_rotation_deg[0] - 22.5).abs() < 1e-3);
    }
    if let meteor::scene::ObjectData::Mesh { mesh } = &scene.find_object("Box").unwrap().data {
        let sk_val = mesh.shape_keys[0].value;
        assert!(
            sk_val > 0.1 && sk_val < 0.75,
            "Bezier midpoint should be smooth, got {sk_val}"
        );
    }

    // Evaluate at frame 10: Constant jumps to 2.0, Linear = 45.0, Bezier = 0.8
    scene.set_frame(10.0);
    assert!((scene.find_object("Box").unwrap().location[0] - 2.0).abs() < 1e-4);
    if let meteor::scene::ObjectData::Mesh { mesh } = &scene.find_object("Box").unwrap().data {
        assert!((mesh.shape_keys[0].value - 0.8).abs() < 1e-3);
    }

    // Export animated .glb and inspect JSON chunk
    let glb = meteor::export::export_glb_bytes(&scene).unwrap();
    assert_eq!(&glb[0..4], b"glTF");
    let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    let gltf: serde_json::Value = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();

    let skins = gltf["skins"].as_array().expect("GLB must contain skins[]");
    assert_eq!(skins.len(), 1);
    assert_eq!(skins[0]["joints"].as_array().unwrap().len(), 2);
    assert!(skins[0]["inverseBindMatrices"].is_number());

    let meshes = gltf["meshes"]
        .as_array()
        .expect("GLB must contain meshes[]");
    let prim = &meshes[0]["primitives"][0];
    assert!(
        prim["attributes"]["JOINTS_0"].is_number(),
        "Skinned mesh needs JOINTS_0"
    );
    assert!(
        prim["attributes"]["WEIGHTS_0"].is_number(),
        "Skinned mesh needs WEIGHTS_0"
    );
    assert!(
        prim["targets"].as_array().is_some_and(|t| !t.is_empty()),
        "Mesh with ShapeKey must export morph targets[]"
    );
    assert!(meshes[0]["weights"]
        .as_array()
        .is_some_and(|w| w.len() == 1));

    let anims = gltf["animations"]
        .as_array()
        .expect("GLB must contain animations[]");
    assert_eq!(anims.len(), 1);
    let channels = anims[0]["channels"].as_array().unwrap();
    let paths: Vec<&str> = channels
        .iter()
        .filter_map(|c| c["target"]["path"].as_str())
        .collect();
    assert!(
        paths.contains(&"translation"),
        "Expected translation channel, got {:?}",
        paths
    );
    assert!(
        paths.contains(&"rotation"),
        "Expected rotation channel, got {:?}",
        paths
    );
    assert!(
        paths.contains(&"weights"),
        "Expected morph weights channel, got {:?}",
        paths
    );
}

#[test]
fn test_skinned_mesh_offset_ik_glb_and_constant_interpolation_fixes() {
    use meteor::animation::{AnimationTarget, InterpolationMode};
    use meteor::export::export_glb_bytes;
    use meteor::math::{Mat4, Vec3};
    use meteor::rigging::{Bone, BoneConstraint, ShapeKey};
    use std::collections::BTreeMap;

    // Helper to read f32 accessor from GLB
    let read_f32_accessor = |glb: &[u8], gltf: &serde_json::Value, acc_idx: usize| -> Vec<f32> {
        let json_len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
        let bin_start = 20 + json_len + 8; // skip BIN chunk header (8 bytes)
        let acc = &gltf["accessors"][acc_idx];
        let bv = &gltf["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
        let offset = bv["byteOffset"].as_u64().unwrap() as usize
            + acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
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
            out.push(f32::from_le_bytes([
                glb[p],
                glb[p + 1],
                glb[p + 2],
                glb[p + 3],
            ]));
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
    scene
        .skin_mesh_auto_weights("OffsetBox", &arm_name, 4, 2.0, true)
        .unwrap();

    let glb_before_ik = export_glb_bytes(&scene).unwrap();
    let jl0 = u32::from_le_bytes([
        glb_before_ik[12],
        glb_before_ik[13],
        glb_before_ik[14],
        glb_before_ik[15],
    ]) as usize;
    let gltf0: serde_json::Value = serde_json::from_slice(&glb_before_ik[20..20 + jl0]).unwrap();
    let ibm0 = read_f32_accessor(
        &glb_before_ik,
        &gltf0,
        gltf0["skins"][0]["inverseBindMatrices"].as_u64().unwrap() as usize,
    );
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
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y + w * z),
                2.0 * (x * z - w * y),
                0.0,
            ],
            [
                2.0 * (x * y - w * z),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z + w * x),
                0.0,
            ],
            [
                2.0 * (x * z + w * y),
                2.0 * (y * z - w * x),
                1.0 - 2.0 * (x * x + y * y),
                0.0,
            ],
            [
                jt[0].as_f64().unwrap() as f32,
                jt[1].as_f64().unwrap() as f32,
                jt[2].as_f64().unwrap() as f32,
                1.0,
            ],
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
    let jl1 = u32::from_le_bytes([
        glb_after_ik[12],
        glb_after_ik[13],
        glb_after_ik[14],
        glb_after_ik[15],
    ]) as usize;
    let gltf1: serde_json::Value = serde_json::from_slice(&glb_after_ik[20..20 + jl1]).unwrap();
    let j0_rot_before = gltf0["nodes"][gltf0["skins"][0]["joints"][0].as_u64().unwrap() as usize]
        ["rotation"]
        .clone();
    let j0_rot_after = gltf1["nodes"][gltf1["skins"][0]["joints"][0].as_u64().unwrap() as usize]
        ["rotation"]
        .clone();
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
    anim_scene.add_primitive(
        Some("MorphCube"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    let mut deltas = BTreeMap::new();
    deltas.insert(0, [0.0, 0.0, 0.5]);
    anim_scene
        .add_shape_key("MorphCube", "Lift", deltas, 0.0)
        .unwrap();
    let _ = ShapeKey::new("UnusedCheck");

    let loc_t = AnimationTarget::ObjectLocation {
        object: "MorphCube".into(),
    };
    let sk_t = AnimationTarget::ShapeKeyValue {
        object: "MorphCube".into(),
        shape_key: "Lift".into(),
    };
    anim_scene
        .insert_keyframe(
            loc_t.clone(),
            0.0,
            vec![0.0, 0.0, 0.0],
            InterpolationMode::Constant,
        )
        .unwrap();
    anim_scene
        .insert_keyframe(
            loc_t.clone(),
            12.0,
            vec![5.0, 0.0, 0.0],
            InterpolationMode::Constant,
        )
        .unwrap();
    anim_scene
        .insert_keyframe(
            loc_t,
            24.0,
            vec![9.0, 0.0, 0.0],
            InterpolationMode::Constant,
        )
        .unwrap();

    anim_scene
        .insert_keyframe(sk_t.clone(), 0.0, vec![0.0], InterpolationMode::Constant)
        .unwrap();
    anim_scene
        .insert_keyframe(sk_t.clone(), 12.0, vec![0.7], InterpolationMode::Constant)
        .unwrap();
    anim_scene
        .insert_keyframe(sk_t, 24.0, vec![1.0], InterpolationMode::Constant)
        .unwrap();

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

    let trans_ch = channels
        .iter()
        .find(|c| c["target"]["path"] == "translation")
        .unwrap();
    let trans_samp = &samplers[trans_ch["sampler"].as_u64().unwrap() as usize];
    assert_eq!(trans_samp["interpolation"], "STEP");
    let trans_vals = read_f32_accessor(
        &anim_glb,
        &gltf2,
        trans_samp["output"].as_u64().unwrap() as usize,
    );
    assert!(
        (trans_vals[3] - 5.0).abs() < 1e-4,
        "GLB translation middle key (frame 12) must be 5.0, got {:?}",
        trans_vals
    );

    let weights_ch = channels
        .iter()
        .find(|c| c["target"]["path"] == "weights")
        .unwrap();
    let weights_samp = &samplers[weights_ch["sampler"].as_u64().unwrap() as usize];
    assert_eq!(weights_samp["interpolation"], "STEP");
    let weight_vals = read_f32_accessor(
        &anim_glb,
        &gltf2,
        weights_samp["output"].as_u64().unwrap() as usize,
    );
    assert!(
        (weight_vals[1] - 0.7).abs() < 1e-4,
        "GLB morph weights middle key (frame 12) must be 0.7, got {:?}",
        weight_vals
    );
}

#[test]
fn test_glb_animation_constraints_mixed_interp_and_negative_frames() {
    use meteor::animation::{AnimationTarget, InterpolationMode};
    use meteor::export::export_glb_bytes;
    use meteor::rigging::{Bone, BoneConstraint};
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
            out.push(f32::from_le_bytes([
                glb[p],
                glb[p + 1],
                glb[p + 2],
                glb[p + 3],
            ]));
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
        [
            vals[vals.len() - 3],
            vals[vals.len() - 2],
            vals[vals.len() - 1],
        ]
    };

    // 1. Bone with LimitRotation [0..0] + raw 90-deg keyframe must stay clamped at 0 deg during GLB playback
    let mut scene = Scene::new();
    let arm_name = scene
        .add_armature(
            Some("ConstrainedRig"),
            vec![Bone::new(
                "LockedBone",
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                None,
            )],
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
    scene
        .insert_keyframe(
            brot.clone(),
            0.0,
            vec![0.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    scene
        .insert_keyframe(brot, 24.0, vec![90.0, 0.0, 0.0], InterpolationMode::Linear)
        .unwrap();

    // 2. Mixed Constant -> Linear on both ObjectLocation and ShapeKeyValue
    scene.add_primitive(
        Some("Box"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    let mut deltas = BTreeMap::new();
    deltas.insert(0, [0.0, 0.0, 0.5]);
    scene.add_shape_key("Box", "Morph", deltas, 0.0).unwrap();

    let loc_t = AnimationTarget::ObjectLocation {
        object: "Box".into(),
    };
    scene
        .insert_keyframe(
            loc_t.clone(),
            0.0,
            vec![0.0, 0.0, 0.0],
            InterpolationMode::Constant,
        )
        .unwrap();
    scene
        .insert_keyframe(
            loc_t.clone(),
            12.0,
            vec![4.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    scene
        .insert_keyframe(loc_t, 24.0, vec![8.0, 0.0, 0.0], InterpolationMode::Linear)
        .unwrap();

    let sk_t = AnimationTarget::ShapeKeyValue {
        object: "Box".into(),
        shape_key: "Morph".into(),
    };
    scene
        .insert_keyframe(sk_t.clone(), 0.0, vec![0.0], InterpolationMode::Constant)
        .unwrap();
    scene
        .insert_keyframe(sk_t.clone(), 12.0, vec![0.6], InterpolationMode::Linear)
        .unwrap();
    scene
        .insert_keyframe(sk_t, 24.0, vec![1.0], InterpolationMode::Linear)
        .unwrap();

    let glb = export_glb_bytes(&scene).unwrap();
    let jl = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
    let gltf: serde_json::Value = serde_json::from_slice(&glb[20..20 + jl]).unwrap();
    let samplers = gltf["animations"][0]["samplers"].as_array().unwrap();
    let channels = gltf["animations"][0]["channels"].as_array().unwrap();

    // Verify LimitRotation bone channel holds frame-0 quaternion across the entire clip
    let rot_ch = channels
        .iter()
        .find(|c| c["target"]["path"] == "rotation")
        .unwrap();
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
    let trans_ch = channels
        .iter()
        .find(|c| c["target"]["path"] == "translation")
        .unwrap();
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

    let w_ch = channels
        .iter()
        .find(|c| c["target"]["path"] == "weights")
        .unwrap();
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
    neg_scene.add_primitive(
        Some("NegBox"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0; 3],
        [0.0; 3],
        [1.0; 3],
    );
    let neg_t = AnimationTarget::ObjectLocation {
        object: "NegBox".into(),
    };
    neg_scene
        .insert_keyframe(
            neg_t.clone(),
            -24.0,
            vec![0.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    neg_scene
        .insert_keyframe(
            neg_t.clone(),
            -12.0,
            vec![2.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    neg_scene
        .insert_keyframe(neg_t, 0.0, vec![4.0, 0.0, 0.0], InterpolationMode::Linear)
        .unwrap();
    let neg_glb = export_glb_bytes(&neg_scene).unwrap();
    let jl_neg = u32::from_le_bytes([neg_glb[12], neg_glb[13], neg_glb[14], neg_glb[15]]) as usize;
    let gltf_neg: serde_json::Value = serde_json::from_slice(&neg_glb[20..20 + jl_neg]).unwrap();
    let neg_times = read_f32_accessor(
        &neg_glb,
        &gltf_neg,
        gltf_neg["animations"][0]["samplers"][0]["input"]
            .as_u64()
            .unwrap() as usize,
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
    lim_scene
        .insert_keyframe(
            lim_rot.clone(),
            0.0,
            vec![0.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    lim_scene
        .insert_keyframe(
            lim_rot,
            24.0,
            vec![90.0, 0.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();

    let lim_glb = export_glb_bytes(&lim_scene).unwrap();
    let jl_lim = u32::from_le_bytes([lim_glb[12], lim_glb[13], lim_glb[14], lim_glb[15]]) as usize;
    let gltf_lim: serde_json::Value = serde_json::from_slice(&lim_glb[20..20 + jl_lim]).unwrap();
    let lim_samp = &gltf_lim["animations"][0]["samplers"][0];
    let lim_t = read_f32_accessor(
        &lim_glb,
        &gltf_lim,
        lim_samp["input"].as_u64().unwrap() as usize,
    );
    let lim_q = read_f32_accessor(
        &lim_glb,
        &gltf_lim,
        lim_samp["output"].as_u64().unwrap() as usize,
    );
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
        [
            quats[quats.len() - 4],
            quats[quats.len() - 3],
            quats[quats.len() - 2],
            quats[quats.len() - 1],
        ]
    };
    let q_mid = sample_quat(&lim_t, &lim_q, 0.5);
    let q_end = sample_quat(&lim_t, &lim_q, 1.0);
    let dot_mid_end =
        (q_mid[0] * q_end[0] + q_mid[1] * q_end[1] + q_mid[2] * q_end[2] + q_mid[3] * q_end[3])
            .abs();
    assert!(
        dot_mid_end > 0.9999,
        "At frame 12 (t=0.5s), LimitRotation(45 deg) must already reach the clamped 45-deg end pose (dot={})",
        dot_mid_end
    );
}

#[test]
fn glb_roundtrip_preserves_nested_groups_camera_light_rig_and_hidden_parent_skin() {
    use meteor::animation::rigging::Bone;
    use meteor::export::{export_glb_bytes, import_glb_into_scene};
    use meteor::scene::LightKind;

    let mut scene = Scene::new();
    let outer = scene.add_empty(Some("OuterGroup"), [2.0, 0.0, 0.0]);
    let inner = scene.add_empty(Some("InnerGroup"), [0.0, 3.0, 0.0]);
    scene
        .set_object_parent(&inner, Some(&outer), false)
        .unwrap();

    let box_name = scene.add_primitive(
        Some("GroupedBox"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    scene
        .set_object_parent(&box_name, Some(&inner), false)
        .unwrap();

    let cam_name = scene
        .add_camera(
            Some("GroupedCam"),
            [0.0, -2.0, 1.0],
            [0.0, 0.0, 0.0],
            None,
            50.0,
            None,
            0.1,
            100.0,
            true,
        )
        .unwrap();
    scene
        .set_object_parent(&cam_name, Some(&inner), false)
        .unwrap();

    let light_name = scene.add_light(
        Some("GroupedLight"),
        LightKind::Point,
        [1.0, 0.0, 2.0],
        [0.0, 0.0, 0.0],
        [1.0, 0.9, 0.8],
        5.0,
    );
    scene
        .set_object_parent(&light_name, Some(&inner), false)
        .unwrap();

    // Hidden parent containing an Armature that skins a visible mesh outside the hidden parent
    let hidden_rig_group = scene.add_empty(Some("HiddenRigGroup"), [0.0, 0.0, 0.0]);
    scene.find_object_mut(&hidden_rig_group).unwrap().visible = false;
    let arm_name = scene
        .add_armature(
            Some("HeroRig"),
            vec![Bone::new("Root", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], None)],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
        )
        .unwrap();
    scene
        .set_object_parent(&arm_name, Some(&hidden_rig_group), false)
        .unwrap();

    let skinned_name = scene.add_primitive(
        Some("SkinnedMesh"),
        &PrimitiveSpec::Cube { size: 0.5 },
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    scene
        .skin_mesh_auto_weights(&skinned_name, &arm_name, 4, 0.0, true)
        .unwrap();

    // Export and re-import
    let glb = export_glb_bytes(&scene).unwrap();
    let mut imported = Scene::new();
    import_glb_into_scene(&mut imported, &glb).unwrap();

    assert_eq!(
        imported
            .find_object("InnerGroup")
            .unwrap()
            .parent
            .as_deref(),
        Some("OuterGroup")
    );
    assert_eq!(
        imported
            .find_object("GroupedBox")
            .unwrap()
            .parent
            .as_deref(),
        Some("InnerGroup")
    );
    let cam = imported.find_object("GroupedCam").unwrap();
    assert_eq!(cam.parent.as_deref(), Some("InnerGroup"));
    assert!(matches!(cam.data, ObjectData::Camera { .. }));

    let light = imported.find_object("GroupedLight").unwrap();
    assert_eq!(light.parent.as_deref(), Some("InnerGroup"));
    assert!(matches!(light.data, ObjectData::Light { .. }));

    // World position of GroupedBox = [2, 3, 1]
    let box_wm = imported.object_world_matrix("GroupedBox");
    assert!((box_wm.cols[3][0] - 2.0).abs() < 1e-3);
    assert!((box_wm.cols[3][1] - 3.0).abs() < 1e-3);
    assert!((box_wm.cols[3][2] - 1.0).abs() < 1e-3);

    // HiddenRigGroup was omitted, yet HeroRig + SkinnedMesh skin binding survived!
    assert!(imported.find_object("HiddenRigGroup").is_none());
    let imp_skinned = imported.find_object("SkinnedMesh").unwrap();
    assert!(imp_skinned
        .modifiers
        .iter()
        .any(|m| matches!(m, meteor::modifiers::Modifier::Armature { .. })));
}

#[test]
fn glb_roundtrip_preserves_child_under_camera_and_combined_mesh_camera_node() {
    use meteor::animation::{AnimationTarget, InterpolationMode};
    use meteor::export::{export_glb_bytes, import_glb_into_scene};

    let mut scene = Scene::new();
    let cam = scene
        .add_camera(
            Some("IdentityCam"),
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            None,
            50.0,
            None,
            0.1,
            100.0,
            true,
        )
        .unwrap();
    let child_box = scene.add_primitive(
        Some("CamChildBox"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 2.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    scene
        .set_object_parent(&child_box, Some(&cam), false)
        .unwrap();

    // Animate CamChildBox starting at its static pose [0, 2, 0] -> [1, 2, 0]
    scene
        .insert_keyframe(
            AnimationTarget::ObjectLocation {
                object: "CamChildBox".into(),
            },
            0.0,
            vec![0.0, 2.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();
    scene
        .insert_keyframe(
            AnimationTarget::ObjectLocation {
                object: "CamChildBox".into(),
            },
            24.0,
            vec![1.0, 2.0, 0.0],
            InterpolationMode::Linear,
        )
        .unwrap();

    let glb = export_glb_bytes(&scene).unwrap();
    let mut imported = Scene::new();
    import_glb_into_scene(&mut imported, &glb).unwrap();

    let imp_child = imported.find_object("CamChildBox").unwrap();
    assert_eq!(imp_child.parent.as_deref(), Some("IdentityCam"));
    assert!((imp_child.location[0] - 0.0).abs() < 1e-3);
    assert!((imp_child.location[1] - 2.0).abs() < 1e-3);
    assert!((imp_child.location[2] - 0.0).abs() < 1e-3);

    // Advancing timeline must start at [0, 2, 0] (no jump!) and reach [1, 2, 0] at end
    let clip = imported.data.animation.clips[0].clone();
    imported.set_frame(clip.start);
    let at_start = imported.find_object("CamChildBox").unwrap().location;
    assert!((at_start[0] - 0.0).abs() < 1e-3);
    assert!((at_start[1] - 2.0).abs() < 1e-3);
    assert!((at_start[2] - 0.0).abs() < 1e-3);

    imported.set_frame(clip.end);
    let at_end = imported.find_object("CamChildBox").unwrap().location;
    assert!((at_end[0] - 1.0).abs() < 1e-3);
    assert!((at_end[1] - 2.0).abs() < 1e-3);
    assert!((at_end[2] - 0.0).abs() < 1e-3);

    // Combined glTF node carrying both a mesh and a camera with constant scale [1, 2, 3]
    let mut combo_scene = Scene::new();
    combo_scene.add_primitive(
        Some("ComboMesh"),
        &PrimitiveSpec::Cube { size: 1.0 },
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 2.0, 3.0],
    );
    combo_scene
        .insert_keyframe(
            AnimationTarget::ObjectScale {
                object: "ComboMesh".into(),
            },
            0.0,
            vec![1.0, 2.0, 3.0],
            InterpolationMode::Constant,
        )
        .unwrap();
    combo_scene
        .insert_keyframe(
            AnimationTarget::ObjectScale {
                object: "ComboMesh".into(),
            },
            10.0,
            vec![1.0, 2.0, 3.0],
            InterpolationMode::Constant,
        )
        .unwrap();
    let base_glb = export_glb_bytes(&combo_scene).unwrap();
    let json_len = u32::from_le_bytes(base_glb[12..16].try_into().unwrap()) as usize;
    let mut gltf_json: serde_json::Value =
        serde_json::from_slice(&base_glb[20..20 + json_len]).unwrap();
    gltf_json["cameras"] = serde_json::json!([{ "type": "perspective", "perspective": { "yfov": 0.8, "znear": 0.1 } }]);
    gltf_json["nodes"][0]["camera"] = serde_json::json!(0);
    let mut json_bytes = serde_json::to_vec(&gltf_json).unwrap();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let bin_chunk = &base_glb[20 + json_len..];
    let total_len = 12 + 8 + json_bytes.len() + bin_chunk.len();
    let mut combo_glb = Vec::with_capacity(total_len);
    combo_glb.extend_from_slice(&base_glb[0..8]);
    combo_glb.extend_from_slice(&(total_len as u32).to_le_bytes());
    combo_glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    combo_glb.extend_from_slice(b"JSON");
    combo_glb.extend_from_slice(&json_bytes);
    combo_glb.extend_from_slice(bin_chunk);

    let mut combo_imported = Scene::new();
    import_glb_into_scene(&mut combo_imported, &combo_glb).unwrap();
    assert!(matches!(
        combo_imported.find_object("ComboMesh").unwrap().data,
        ObjectData::Mesh { .. }
    ));
    assert!(matches!(
        combo_imported.find_object("ComboMesh_Camera").unwrap().data,
        ObjectData::Camera { .. }
    ));
    let combo_clip = combo_imported.data.animation.clips[0].clone();
    combo_imported.set_frame(combo_clip.start);
    let sc = combo_imported.find_object("ComboMesh").unwrap().scale;
    assert!((sc[0] - 1.0).abs() < 1e-3);
    assert!((sc[1] - 2.0).abs() < 1e-3);
    assert!((sc[2] - 3.0).abs() < 1e-3);
}
