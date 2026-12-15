use super::*;
impl Armature {
    /// Evaluates posed bone matrices in armature space, applying FK hierarchy,
    /// rotation constraints (CopyRotation, LimitRotation, TrackTo), and iterative CCD IK.
    pub fn evaluate_pose_matrices(&self) -> HashMap<String, Mat4> {
        let rest = self.evaluate_rest_matrices();
        let order = self.topological_order();
        let mut pose: HashMap<String, Mat4> = HashMap::with_capacity(self.bones.len());
        let mut effective_rot: HashMap<String, [f32; 3]> = HashMap::with_capacity(self.bones.len());

        // Pass 1: FK propagation + CopyRotation / LimitRotation / TrackTo
        for &idx in &order {
            let bone = &self.bones[idx];
            let mut rot = bone.pose_rotation_deg;
            for c in &bone.constraints {
                match c {
                    BoneConstraint::CopyRotation {
                        target_bone,
                        influence,
                        enabled: true,
                    } => {
                        let inf = influence.clamp(0.0, 1.0);
                        let src = effective_rot
                            .get(target_bone)
                            .copied()
                            .or_else(|| self.find_bone(target_bone).map(|b| b.pose_rotation_deg))
                            .unwrap_or([0.0, 0.0, 0.0]);
                        for k in 0..3 {
                            rot[k] = rot[k] * (1.0 - inf) + src[k] * inf;
                        }
                    }
                    BoneConstraint::LimitRotation {
                        min_deg,
                        max_deg,
                        enabled: true,
                    } => {
                        for k in 0..3 {
                            rot[k] = rot[k].clamp(min_deg[k], max_deg[k]);
                        }
                    }
                    _ => {}
                }
            }
            effective_rot.insert(bone.name.clone(), rot);

            let rest_m = rest[&bone.name];
            let (parent_rest_inv, parent_pose) = match &bone.parent {
                Some(p) => {
                    let pr = rest.get(p).copied().unwrap_or(Mat4::IDENTITY);
                    let pp = pose.get(p).copied().unwrap_or(Mat4::IDENTITY);
                    (pr.inverse().unwrap_or(Mat4::IDENTITY), pp)
                }
                None => (Mat4::IDENTITY, Mat4::IDENTITY),
            };
            let local_rest = parent_rest_inv * rest_m;
            let mut world_m = parent_pose * local_rest * bone.local_pose_matrix(Some(rot));

            // Optional TrackTo constraint: orient local +Y toward target
            for c in &bone.constraints {
                if let BoneConstraint::TrackTo {
                    target,
                    influence,
                    enabled: true,
                } = c
                {
                    let inf = influence.clamp(0.0, 1.0);
                    let origin = world_m.transform_point(Vec3::ZERO);
                    let cur_y = world_m.transform_vector(Vec3::Y).normalized_or(Vec3::Y);
                    let desired = (Vec3::from_array(*target) - origin).normalized_or(cur_y);
                    let delta = rotation_between_vectors(cur_y, desired, inf);
                    let pivot = Mat4::translation(origin);
                    let inv_pivot = Mat4::translation(-origin);
                    world_m = pivot * delta * inv_pivot * world_m;
                }
            }

            pose.insert(bone.name.clone(), world_m);
        }

        // Pass 2: Iterative CCD Inverse Kinematics for any enabled IK constraints
        for &idx in &order {
            let end_bone = &self.bones[idx];
            for c in &end_bone.constraints {
                let BoneConstraint::Ik {
                    target,
                    chain_length,
                    iterations,
                    pole_target,
                    enabled: true,
                } = c
                else {
                    continue;
                };
                let chain_len = (*chain_length).clamp(1, 32);
                let iters = (*iterations).clamp(1, 128);
                let target_pos = Vec3::from_array(*target);

                // Collect bone chain from end effector up to root of chain
                let mut chain: Vec<String> = Vec::with_capacity(chain_len);
                let mut cur_name = Some(end_bone.name.clone());
                while let Some(cname) = cur_name {
                    chain.push(cname.clone());
                    if chain.len() >= chain_len {
                        break;
                    }
                    cur_name = self.find_bone(&cname).and_then(|b| b.parent.clone());
                }
                if chain.is_empty() {
                    continue;
                }
                // Precompute descendants of each bone in the chain (for propagation)
                let end_len = end_bone.length();

                for _ in 0..iters {
                    let end_mat = pose[&chain[0]];
                    let eff_pos = end_mat.transform_point(Vec3::new(0.0, end_len, 0.0));
                    if (target_pos - eff_pos).length() < 1e-4 {
                        break;
                    }
                    for bone_name in &chain {
                        let b_mat = pose[bone_name];
                        let joint_pos = b_mat.transform_point(Vec3::ZERO);
                        let cur_eff = pose[&chain[0]].transform_point(Vec3::new(0.0, end_len, 0.0));
                        let to_eff = (cur_eff - joint_pos).normalized_or(Vec3::Y);
                        let to_tgt = (target_pos - joint_pos).normalized_or(to_eff);
                        let rot_m = rotation_between_vectors(to_eff, to_tgt, 1.0);
                        let pivot_xf =
                            Mat4::translation(joint_pos) * rot_m * Mat4::translation(-joint_pos);

                        // Apply pivot_xf to `bone_name` and all of its descendants in `pose`
                        for &cand_idx in &order {
                            let cand = &self.bones[cand_idx];
                            if cand.name == *bone_name || self.is_descendant(&cand.name, bone_name)
                            {
                                if let Some(m) = pose.get_mut(&cand.name) {
                                    *m = pivot_xf * *m;
                                }
                            }
                        }
                    }
                }

                // Optional pole target twist for 2+ bone chain
                if let (Some(pole), true) = (pole_target, chain.len() >= 2) {
                    let root_name = chain.last().unwrap();
                    let mid_name = &chain[chain.len() - 2];
                    let root_pos = pose[root_name].transform_point(Vec3::ZERO);
                    let mid_pos = pose[mid_name].transform_point(Vec3::ZERO);
                    let eff_pos = pose[&chain[0]].transform_point(Vec3::new(0.0, end_len, 0.0));
                    let axis = (eff_pos - root_pos).normalized_or(Vec3::Z);
                    let cur_bend = (mid_pos - root_pos) - axis * (mid_pos - root_pos).dot(axis);
                    let pole_vec = Vec3::from_array(*pole) - root_pos;
                    let tgt_bend = pole_vec - axis * pole_vec.dot(axis);
                    if cur_bend.length() > 1e-4 && tgt_bend.length() > 1e-4 {
                        let twist = rotation_between_vectors(
                            cur_bend.normalized(),
                            tgt_bend.normalized(),
                            1.0,
                        );
                        let pivot_xf =
                            Mat4::translation(root_pos) * twist * Mat4::translation(-root_pos);
                        for &cand_idx in &order {
                            let cand = &self.bones[cand_idx];
                            if cand.name == *root_name || self.is_descendant(&cand.name, root_name)
                            {
                                if let Some(m) = pose.get_mut(&cand.name) {
                                    *m = pivot_xf * *m;
                                }
                            }
                        }
                    }
                }
            }
        }

        pose
    }

    fn is_descendant(&self, candidate: &str, ancestor: &str) -> bool {
        let mut cur = self.find_bone(candidate).and_then(|b| b.parent.as_deref());
        let mut guard = 0;
        while let Some(p) = cur {
            if p == ancestor {
                return true;
            }
            guard += 1;
            if guard > self.bones.len() + 1 {
                break;
            }
            cur = self.find_bone(p).and_then(|b| b.parent.as_deref());
        }
        false
    }
}
