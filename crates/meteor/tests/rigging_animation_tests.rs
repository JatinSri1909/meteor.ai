use meteor::math::Vec3;
use meteor::primitives::PrimitiveSpec;
use meteor::scene::Scene;

#[test]
fn test_armature_fk_ik_constraints_and_skinning() {
    use meteor::rigging::{Bone, BoneConstraint};

    let mut scene = Scene::new();
    let bones = vec![
        Bone::new("Upper", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], None),
        Bone::new(
            "Lower",
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 2.0],
            Some("Upper".into()),
        ),
    ];
    scene
        .add_armature(Some("Arm"), bones, [0.0; 3], [0.0; 3], [1.0; 3])
        .unwrap();

    // 1. FK hierarchy: local +Y runs along the bone, so rotating 90 deg around local X swings Lower tail to radius ~2.0 in XY plane
    scene
        .pose_bone("Arm", "Upper", None, Some([90.0, 0.0, 0.0]), None, false)
        .unwrap();
    if let meteor::scene::ObjectData::Armature { armature } =
        &scene.find_object("Arm").unwrap().data
    {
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
    if let meteor::scene::ObjectData::Armature { armature } =
        &scene.find_object("Arm").unwrap().data
    {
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
    if let meteor::scene::ObjectData::Armature { armature } =
        &scene.find_object("Arm").unwrap().data
    {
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
        .pose_bone(
            "Arm",
            "Upper",
            Some([0.0; 3]),
            Some([0.0; 3]),
            Some([1.0; 3]),
            false,
        )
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
    if let meteor::scene::ObjectData::Armature { armature } =
        &scene.find_object("Arm").unwrap().data
    {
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
    let weighted = scene
        .skin_mesh_auto_weights("Limb", "Arm", 4, 2.0, true)
        .unwrap();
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
