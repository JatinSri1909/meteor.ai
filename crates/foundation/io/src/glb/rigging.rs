use super::*;
impl Writer {
    pub(super) fn rigging(&mut self, scene: &Scene) {
        let basis = Mat4::rotation_x(-std::f32::consts::FRAC_PI_2);
        let basis_inv = basis.transpose();
        // Collect armatures required by any effectively visible skinned object so hiding an
        // armature's parent group does not break skinning on visible meshes outside that group.
        let required_armatures: HashSet<String> = scene
            .data
            .objects
            .iter()
            .filter(|o| scene.is_object_visible(&o.name))
            .flat_map(|o| o.modifiers.iter())
            .filter_map(|m| match m {
                Modifier::Armature {
                    armature,
                    enabled: true,
                } => Some(armature.clone()),
                _ => None,
            })
            .collect();

        // Pass 1: Export Armatures (joint node hierarchies including evaluated IK/constraints)
        for obj in &scene.data.objects {
            if !scene.is_object_visible(&obj.name) && !required_armatures.contains(&obj.name) {
                continue;
            }
            let ObjectData::Armature { armature } = &obj.data else {
                continue;
            };
            if armature.bones.is_empty() {
                continue;
            }
            let arm_world = scene.object_world_matrix(&obj.name);
            let arm_yup = basis * arm_world * basis_inv;
            let (at, aq, ascl) = decompose_trs(&arm_yup);
            let arm_root_idx = self.nodes.len();
            self.nodes.push(json!({
                "name": obj.name,
                "translation": at,
                "rotation": aq,
                "scale": ascl,
                "children": []
            }));
            self.scene_nodes.push(arm_root_idx);
            self.object_node_map.insert(obj.name.clone(), arm_root_idx);
            self.node_glb_world.insert(obj.name.clone(), arm_yup);

            let rest_mats = armature.evaluate_rest_matrices();
            let pose_mats = armature.evaluate_pose_matrices();
            let order = armature.topological_order();
            let mut joint_nodes: Vec<usize> = Vec::with_capacity(order.len());
            let mut rest_inv_mats: Vec<Mat4> = Vec::with_capacity(order.len());

            for (slot, &bidx) in order.iter().enumerate() {
                let bone = &armature.bones[bidx];
                let rest_m = rest_mats[&bone.name];
                let pose_m = pose_mats.get(&bone.name).copied().unwrap_or(rest_m);
                let parent_rest_inv = bone
                    .parent
                    .as_deref()
                    .and_then(|p| rest_mats.get(p))
                    .and_then(|m| m.inverse())
                    .unwrap_or(Mat4::IDENTITY);
                let local_rest = parent_rest_inv * rest_m;
                self.bone_local_rest_zup
                    .insert((obj.name.clone(), bone.name.clone()), local_rest);

                let parent_pose_inv = bone
                    .parent
                    .as_deref()
                    .and_then(|p| pose_mats.get(p))
                    .and_then(|m| m.inverse())
                    .unwrap_or(Mat4::IDENTITY);
                let local_pose_zup = parent_pose_inv * pose_m;
                let local_yup = basis * local_pose_zup * basis_inv;
                let (jt, jq, js) = decompose_trs(&local_yup);

                let jnode_idx = self.nodes.len();
                self.nodes.push(json!({
                    "name": bone.name,
                    "translation": jt,
                    "rotation": jq,
                    "scale": js
                }));

                let parent_node_idx = bone
                    .parent
                    .as_ref()
                    .and_then(|p| {
                        self.joint_node_map
                            .get(&(obj.name.clone(), p.clone()))
                            .copied()
                    })
                    .unwrap_or(arm_root_idx);
                if let Some(ch) = self.nodes[parent_node_idx]
                    .as_object_mut()
                    .unwrap()
                    .entry("children")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                {
                    ch.push(json!(jnode_idx));
                }

                self.joint_node_map
                    .insert((obj.name.clone(), bone.name.clone()), jnode_idx);
                self.joint_skin_slot
                    .insert((obj.name.clone(), bone.name.clone()), slot as u16);
                joint_nodes.push(jnode_idx);
                rest_inv_mats.push(
                    armature
                        .imported_inverse_binds
                        .get(&bone.name)
                        .map(|c| Mat4::from_cols(c[0], c[1], c[2], c[3]))
                        .unwrap_or_else(|| rest_m.inverse().unwrap_or(Mat4::IDENTITY)),
                );
            }

            self.armature_infos.insert(
                obj.name.clone(),
                ExportedArmatureInfo {
                    arm_root_idx,
                    arm_world,
                    joint_nodes,
                    rest_inv_mats,
                    imported_bind_space: !armature.imported_inverse_binds.is_empty(),
                },
            );
            self.armature_order.push(obj.name.clone());
        }
    }
}
