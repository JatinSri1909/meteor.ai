use super::*;
impl Writer {
    pub(super) fn animation_tracks(&mut self, scene: &Scene) {
        let basis = Mat4::rotation_x(-std::f32::consts::FRAC_PI_2);
        let basis_inv = basis.transpose();
        let fps = scene.data.animation.fps.max(1.0);
        let min_frame = scene
            .data
            .animation
            .tracks
            .iter()
            .flat_map(|t| t.keyframes.iter().map(|k| k.frame))
            .fold(f32::INFINITY, f32::min);
        let time_origin_frame = if min_frame.is_finite() && min_frame < 0.0 {
            min_frame
        } else {
            0.0
        };
        let frame_to_time = |f: f32| -> f32 { ((f - time_origin_frame) / fps).max(0.0) };
        let vec3_or = |v: &[f32], def: [f32; 3]| -> [f32; 3] {
            [
                v.first().copied().unwrap_or(def[0]),
                v.get(1).copied().unwrap_or(def[1]),
                v.get(2).copied().unwrap_or(def[2]),
            ]
        };
        let build_sample_frames = |keyframes: &[animation::Keyframe], is_step: bool| -> Vec<f32> {
            let mut frames = Vec::new();
            for i in 0..keyframes.len() {
                let f0 = keyframes[i].frame;
                frames.push(f0);
                if i + 1 < keyframes.len() {
                    let f1 = keyframes[i + 1].frame;
                    if f1 > f0 + 1e-4 {
                        match keyframes[i].interpolation {
                            InterpolationMode::Bezier => {
                                for s in 1..4 {
                                    frames.push(f0 + (f1 - f0) * (s as f32 / 4.0));
                                }
                            }
                            InterpolationMode::Constant if !is_step => {
                                // Insert a hold sample right before the next keyframe so mixed
                                // Constant + Linear/Bezier tracks preserve the step hold in LINEAR.
                                let eps = ((f1 - f0) * 1e-3).clamp(1e-4, 1e-2);
                                if f1 - eps > f0 + 1e-4 {
                                    frames.push(f1 - eps);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            frames.sort_by(f32::total_cmp);
            frames.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
            frames
        };

        // Group ShapeKeyValue tracks per object and Bone tracks per armature
        let mut shape_key_tracks_by_obj: BTreeMap<String, Vec<&animation::AnimationTrack>> =
            BTreeMap::new();
        let mut bone_tracks_by_armature: BTreeMap<String, Vec<&animation::AnimationTrack>> =
            BTreeMap::new();

        for track in &scene.data.animation.tracks {
            if track.keyframes.is_empty() {
                continue;
            }
            match &track.target {
                AnimationTarget::ShapeKeyValue { object, .. } => {
                    shape_key_tracks_by_obj
                        .entry(object.clone())
                        .or_default()
                        .push(track);
                    continue;
                }
                AnimationTarget::BoneLocation { armature, .. }
                | AnimationTarget::BoneRotation { armature, .. }
                | AnimationTarget::BoneScale { armature, .. } => {
                    bone_tracks_by_armature
                        .entry(armature.clone())
                        .or_default()
                        .push(track);
                    continue;
                }
                _ => {}
            }

            // Object TRS track
            let is_step = track
                .keyframes
                .iter()
                .all(|k| k.interpolation == InterpolationMode::Constant);
            let sample_frames = build_sample_frames(&track.keyframes, is_step);
            let times: Vec<f32> = sample_frames.iter().map(|&f| frame_to_time(f)).collect();
            let t_min = times.first().copied().unwrap_or(0.0);
            let t_max = times.last().copied().unwrap_or(0.0);
            let interp = if is_step { "STEP" } else { "LINEAR" };

            let obj_bases = |object: &str| -> (Mat4, Mat4, bool) {
                let obj = scene.find_object(object);
                let is_cam_or_light = obj.is_some_and(|o| {
                    matches!(o.data, ObjectData::Camera { .. } | ObjectData::Light { .. })
                });
                let parent_is_cam_or_light = obj
                    .and_then(|o| o.parent.as_deref())
                    .and_then(|p| scene.find_object(p))
                    .is_some_and(|p| {
                        matches!(p.data, ObjectData::Camera { .. } | ObjectData::Light { .. })
                    });
                let left = if parent_is_cam_or_light {
                    Mat4::IDENTITY
                } else {
                    basis
                };
                let right = if is_cam_or_light {
                    Mat4::IDENTITY
                } else {
                    basis_inv
                };
                (left, right, is_cam_or_light)
            };

            match &track.target {
                AnimationTarget::ObjectLocation { object } => {
                    let Some(&node_idx) = self.object_node_map.get(object) else {
                        continue;
                    };
                    let (left_mat, _, _) = obj_bases(object);
                    let mut out_vals = Vec::with_capacity(sample_frames.len() * 3);
                    for &f in &sample_frames {
                        let v = track.evaluate(f).unwrap_or_default();
                        let loc = vec3_or(&v, [0.0, 0.0, 0.0]);
                        out_vals.extend_from_slice(
                            &left_mat.transform_point(Vec3::from_array(loc)).to_array(),
                        );
                    }
                    let in_acc = push_f32_accessor(
                        &times,
                        "SCALAR",
                        Some((&[t_min], &[t_max])),
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    let out_acc = push_f32_accessor(
                        &out_vals,
                        "VEC3",
                        None,
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    let s_idx = self.anim_samplers.len();
                    self.anim_samplers.push(
                        json!({ "input": in_acc, "output": out_acc, "interpolation": interp }),
                    );
                    self.anim_channels.push(json!({
                        "sampler": s_idx,
                        "target": { "node": node_idx, "path": "translation" }
                    }));
                }
                AnimationTarget::ObjectRotation { object } => {
                    let Some(&node_idx) = self.object_node_map.get(object) else {
                        continue;
                    };
                    let (left_mat, right_mat, _) = obj_bases(object);
                    let mut out_vals = Vec::with_capacity(sample_frames.len() * 4);
                    let mut prev_q: Option<[f32; 4]> = None;
                    for &f in &sample_frames {
                        let v = track.evaluate(f).unwrap_or_default();
                        let r = vec3_or(&v, [0.0, 0.0, 0.0]);
                        let r_zup = Mat4::from_euler_xyz_deg(Vec3::new(r[0], r[1], r[2]));
                        let r_yup = left_mat * r_zup * right_mat;
                        let mut q = mat4_to_quat(&r_yup);
                        if let Some(pq) = prev_q {
                            if pq[0] * q[0] + pq[1] * q[1] + pq[2] * q[2] + pq[3] * q[3] < 0.0 {
                                q = [-q[0], -q[1], -q[2], -q[3]];
                            }
                        }
                        prev_q = Some(q);
                        out_vals.extend_from_slice(&q);
                    }
                    let in_acc = push_f32_accessor(
                        &times,
                        "SCALAR",
                        Some((&[t_min], &[t_max])),
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    let out_acc = push_f32_accessor(
                        &out_vals,
                        "VEC4",
                        None,
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    let s_idx = self.anim_samplers.len();
                    self.anim_samplers.push(
                        json!({ "input": in_acc, "output": out_acc, "interpolation": interp }),
                    );
                    self.anim_channels.push(json!({
                        "sampler": s_idx,
                        "target": { "node": node_idx, "path": "rotation" }
                    }));
                }
                AnimationTarget::ObjectScale { object } => {
                    let Some(&node_idx) = self.object_node_map.get(object) else {
                        continue;
                    };
                    let (_, _, is_cam_or_light) = obj_bases(object);
                    let mut out_vals = Vec::with_capacity(sample_frames.len() * 3);
                    for &f in &sample_frames {
                        let v = track.evaluate(f).unwrap_or_default();
                        let s = vec3_or(&v, [1.0, 1.0, 1.0]);
                        if is_cam_or_light {
                            out_vals.extend_from_slice(&s);
                        } else {
                            out_vals.extend_from_slice(&[s[0], s[2], s[1]]);
                        }
                    }
                    let in_acc = push_f32_accessor(
                        &times,
                        "SCALAR",
                        Some((&[t_min], &[t_max])),
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    let out_acc = push_f32_accessor(
                        &out_vals,
                        "VEC3",
                        None,
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    let s_idx = self.anim_samplers.len();
                    self.anim_samplers.push(
                        json!({ "input": in_acc, "output": out_acc, "interpolation": interp }),
                    );
                    self.anim_channels.push(json!({
                        "sampler": s_idx,
                        "target": { "node": node_idx, "path": "scale" }
                    }));
                }
                _ => {}
            }
        }

        // Export evaluated bone animations (honoring LimitRotation, CopyRotation, TrackTo, and IK constraints)
        for (arm_name, tracks) in bone_tracks_by_armature {
            let Some(ObjectData::Armature { armature: orig_arm }) =
                scene.find_object(&arm_name).map(|o| &o.data)
            else {
                continue;
            };
            let is_step = tracks.iter().all(|tr| {
                tr.keyframes
                    .iter()
                    .all(|k| k.interpolation == InterpolationMode::Constant)
            });
            let mut sample_frames: Vec<f32> = Vec::new();
            for tr in &tracks {
                sample_frames.extend(build_sample_frames(&tr.keyframes, is_step));
            }
            sample_frames.sort_by(f32::total_cmp);
            sample_frames.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
            if sample_frames.is_empty() {
                continue;
            }
            let order = orig_arm.topological_order();
            let n_bones = order.len();
            let eval_arm_at = |f: f32| -> Vec<([f32; 3], [f32; 4], [f32; 3])> {
                let mut arm_eval = orig_arm.clone();
                for tr in &tracks {
                    let Some(val) = tr.evaluate(f) else {
                        continue;
                    };
                    match &tr.target {
                        AnimationTarget::BoneLocation { bone, .. } => {
                            if let Some(b) = arm_eval.find_bone_mut(bone) {
                                b.pose_location = vec3_or(&val, b.pose_location);
                            }
                        }
                        AnimationTarget::BoneRotation { bone, .. } => {
                            if let Some(b) = arm_eval.find_bone_mut(bone) {
                                b.pose_rotation_deg = vec3_or(&val, b.pose_rotation_deg);
                            }
                        }
                        AnimationTarget::BoneScale { bone, .. } => {
                            if let Some(b) = arm_eval.find_bone_mut(bone) {
                                b.pose_scale = vec3_or(&val, b.pose_scale);
                            }
                        }
                        _ => {}
                    }
                }
                let pose_mats = arm_eval.evaluate_pose_matrices();
                let mut out = Vec::with_capacity(n_bones);
                for &bidx in &order {
                    let bone = &orig_arm.bones[bidx];
                    let pose_m = pose_mats.get(&bone.name).copied().unwrap_or(Mat4::IDENTITY);
                    let parent_pose_inv = bone
                        .parent
                        .as_deref()
                        .and_then(|p| pose_mats.get(p))
                        .and_then(|m| m.inverse())
                        .unwrap_or(Mat4::IDENTITY);
                    let local_pose_zup = parent_pose_inv * pose_m;
                    let local_yup = basis * local_pose_zup * basis_inv;
                    out.push(decompose_trs(&local_yup));
                }
                out
            };

            let has_constraints = orig_arm.bones.iter().any(|b| {
                b.constraints.iter().any(|c| match c {
                    animation::rigging::BoneConstraint::CopyRotation { enabled, .. }
                    | animation::rigging::BoneConstraint::LimitRotation { enabled, .. }
                    | animation::rigging::BoneConstraint::TrackTo { enabled, .. }
                    | animation::rigging::BoneConstraint::Ik { enabled, .. } => *enabled,
                })
            });
            if has_constraints && !is_step && sample_frames.len() >= 2 {
                fn refine_constrained_span(
                    f0: f32,
                    p0: &[([f32; 3], [f32; 4], [f32; 3])],
                    f1: f32,
                    p1: &[([f32; 3], [f32; 4], [f32; 3])],
                    depth: u8,
                    eval_fn: &dyn Fn(f32) -> Vec<([f32; 3], [f32; 4], [f32; 3])>,
                    out_frames: &mut Vec<f32>,
                ) {
                    if depth >= 6 || f1 - f0 <= 0.05 {
                        return;
                    }
                    let mid = 0.5 * (f0 + f1);
                    let pm = eval_fn(mid);
                    let mut needs_split = depth < 2;
                    if !needs_split {
                        for slot in 0..p0.len() {
                            let (t0, q0, s0) = p0[slot];
                            let (t1, q1, s1) = p1[slot];
                            let (tm, qm, sm) = pm[slot];
                            for k in 0..3 {
                                if (0.5 * (t0[k] + t1[k]) - tm[k]).abs() > 1e-3
                                    || (0.5 * (s0[k] + s1[k]) - sm[k]).abs() > 1e-3
                                {
                                    needs_split = true;
                                    break;
                                }
                            }
                            if needs_split {
                                break;
                            }
                            let dot01 =
                                q0[0] * q1[0] + q0[1] * q1[1] + q0[2] * q1[2] + q0[3] * q1[3];
                            let sign = if dot01 < 0.0 { -1.0 } else { 1.0 };
                            let qh = [
                                q0[0] + sign * q1[0],
                                q0[1] + sign * q1[1],
                                q0[2] + sign * q1[2],
                                q0[3] + sign * q1[3],
                            ];
                            let qh_len =
                                (qh[0] * qh[0] + qh[1] * qh[1] + qh[2] * qh[2] + qh[3] * qh[3])
                                    .sqrt()
                                    .max(1e-8);
                            let dot_m =
                                ((qh[0] * qm[0] + qh[1] * qm[1] + qh[2] * qm[2] + qh[3] * qm[3])
                                    / qh_len)
                                    .abs()
                                    .min(1.0);
                            let ang_err = 2.0 * dot_m.acos();
                            if ang_err > 0.004 {
                                needs_split = true;
                                break;
                            }
                        }
                    }
                    if needs_split {
                        out_frames.push(mid);
                        refine_constrained_span(f0, p0, mid, &pm, depth + 1, eval_fn, out_frames);
                        refine_constrained_span(mid, &pm, f1, p1, depth + 1, eval_fn, out_frames);
                    }
                }

                let base_frames = sample_frames.clone();
                let mut refined = sample_frames.clone();
                for win in base_frames.windows(2) {
                    let (f0, f1) = (win[0], win[1]);
                    if f1 - f0 <= 0.05 {
                        continue;
                    }
                    // Skip adaptive refinement inside Constant segments (which already hold up to f1 - eps)
                    let all_const_seg = tracks.iter().all(|tr| {
                        if tr.keyframes.len() < 2 || f0 < tr.keyframes[0].frame {
                            return true;
                        }
                        let mut seg_interp = tr.keyframes.last().unwrap().interpolation;
                        for i in 0..tr.keyframes.len() - 1 {
                            if f0 >= tr.keyframes[i].frame && f0 < tr.keyframes[i + 1].frame {
                                seg_interp = tr.keyframes[i].interpolation;
                                break;
                            }
                        }
                        seg_interp == InterpolationMode::Constant
                    });
                    if all_const_seg {
                        continue;
                    }
                    let p0 = eval_arm_at(f0);
                    let p1 = eval_arm_at(f1);
                    refine_constrained_span(f0, &p0, f1, &p1, 0, &eval_arm_at, &mut refined);
                }
                refined.sort_by(f32::total_cmp);
                refined.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
                sample_frames = refined;
            }

            let times: Vec<f32> = sample_frames.iter().map(|&f| frame_to_time(f)).collect();
            let t_min = times.first().copied().unwrap_or(0.0);
            let t_max = times.last().copied().unwrap_or(0.0);
            let interp = if is_step { "STEP" } else { "LINEAR" };

            let mut bone_t_samples: Vec<Vec<f32>> =
                vec![Vec::with_capacity(sample_frames.len() * 3); n_bones];
            let mut bone_q_samples: Vec<Vec<f32>> =
                vec![Vec::with_capacity(sample_frames.len() * 4); n_bones];
            let mut bone_s_samples: Vec<Vec<f32>> =
                vec![Vec::with_capacity(sample_frames.len() * 3); n_bones];
            let mut prev_quats: Vec<Option<[f32; 4]>> = vec![None; n_bones];

            for &f in &sample_frames {
                let evaluated = eval_arm_at(f);
                for (slot, (jt, mut jq, js)) in evaluated.into_iter().enumerate() {
                    if let Some(pq) = prev_quats[slot] {
                        if pq[0] * jq[0] + pq[1] * jq[1] + pq[2] * jq[2] + pq[3] * jq[3] < 0.0 {
                            jq = [-jq[0], -jq[1], -jq[2], -jq[3]];
                        }
                    }
                    prev_quats[slot] = Some(jq);
                    bone_t_samples[slot].extend_from_slice(&jt);
                    bone_q_samples[slot].extend_from_slice(&jq);
                    bone_s_samples[slot].extend_from_slice(&js);
                }
            }

            let in_acc = push_f32_accessor(
                &times,
                "SCALAR",
                Some((&[t_min], &[t_max])),
                None,
                &mut self.bin,
                &mut self.buffer_views,
                &mut self.accessors,
            );
            let varies = |buf: &[f32], stride: usize| -> bool {
                if buf.len() <= stride {
                    return false;
                }
                let first = &buf[..stride];
                buf.chunks_exact(stride)
                    .any(|c| (0..stride).any(|k| (c[k] - first[k]).abs() > 1e-4))
            };

            for (slot, &bidx) in order.iter().enumerate() {
                let bone_name = &orig_arm.bones[bidx].name;
                let Some(&node_idx) = self
                    .joint_node_map
                    .get(&(arm_name.clone(), bone_name.clone()))
                else {
                    continue;
                };
                let has_loc = tracks
                .iter()
                .any(|t| matches!(&t.target, AnimationTarget::BoneLocation { bone, .. } if bone == bone_name));
                let has_rot = tracks
                .iter()
                .any(|t| matches!(&t.target, AnimationTarget::BoneRotation { bone, .. } if bone == bone_name));
                let has_scl = tracks
                .iter()
                .any(|t| matches!(&t.target, AnimationTarget::BoneScale { bone, .. } if bone == bone_name));

                if has_loc || varies(&bone_t_samples[slot], 3) {
                    let out_acc = push_f32_accessor(
                        &bone_t_samples[slot],
                        "VEC3",
                        None,
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    let s_idx = self.anim_samplers.len();
                    self.anim_samplers.push(
                        json!({ "input": in_acc, "output": out_acc, "interpolation": interp }),
                    );
                    self.anim_channels.push(json!({
                        "sampler": s_idx,
                        "target": { "node": node_idx, "path": "translation" }
                    }));
                }
                if has_rot || varies(&bone_q_samples[slot], 4) {
                    let out_acc = push_f32_accessor(
                        &bone_q_samples[slot],
                        "VEC4",
                        None,
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    let s_idx = self.anim_samplers.len();
                    self.anim_samplers.push(
                        json!({ "input": in_acc, "output": out_acc, "interpolation": interp }),
                    );
                    self.anim_channels.push(json!({
                        "sampler": s_idx,
                        "target": { "node": node_idx, "path": "rotation" }
                    }));
                }
                if has_scl || varies(&bone_s_samples[slot], 3) {
                    let out_acc = push_f32_accessor(
                        &bone_s_samples[slot],
                        "VEC3",
                        None,
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    let s_idx = self.anim_samplers.len();
                    self.anim_samplers.push(
                        json!({ "input": in_acc, "output": out_acc, "interpolation": interp }),
                    );
                    self.anim_channels.push(json!({
                        "sampler": s_idx,
                        "target": { "node": node_idx, "path": "scale" }
                    }));
                }
            }
        }

        // Export combined morph target weight channels
        for (obj_name, tracks) in shape_key_tracks_by_obj {
            let Some(&node_idx) = self.object_node_map.get(&obj_name) else {
                continue;
            };
            let Some(ObjectData::Mesh { mesh }) = scene.find_object(&obj_name).map(|o| &o.data)
            else {
                continue;
            };
            if mesh.shape_keys.is_empty() {
                continue;
            }
            let all_constant = tracks.iter().all(|tr| {
                tr.keyframes
                    .iter()
                    .all(|k| k.interpolation == InterpolationMode::Constant)
            });
            let mut frames: Vec<f32> = Vec::new();
            for tr in &tracks {
                frames.extend(build_sample_frames(&tr.keyframes, all_constant));
            }
            frames.sort_by(f32::total_cmp);
            frames.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
            if frames.is_empty() {
                continue;
            }
            let times: Vec<f32> = frames.iter().map(|&f| frame_to_time(f)).collect();
            let t_min = times.first().copied().unwrap_or(0.0);
            let t_max = times.last().copied().unwrap_or(0.0);
            let mut weights_out = Vec::with_capacity(frames.len() * mesh.shape_keys.len());
            for &f in &frames {
                for sk in &mesh.shape_keys {
                    let val = tracks
                    .iter()
                    .find(|t| matches!(&t.target, AnimationTarget::ShapeKeyValue { shape_key, .. } if shape_key == &sk.name))
                    .and_then(|t| t.evaluate(f))
                    .and_then(|v| v.first().copied())
                    .unwrap_or(sk.value);
                    weights_out.push(val.clamp(sk.min, sk.max));
                }
            }
            let in_acc = push_f32_accessor(
                &times,
                "SCALAR",
                Some((&[t_min], &[t_max])),
                None,
                &mut self.bin,
                &mut self.buffer_views,
                &mut self.accessors,
            );
            let out_acc = push_f32_accessor(
                &weights_out,
                "SCALAR",
                None,
                None,
                &mut self.bin,
                &mut self.buffer_views,
                &mut self.accessors,
            );
            let s_idx = self.anim_samplers.len();
            let morph_interp = if all_constant { "STEP" } else { "LINEAR" };
            self.anim_samplers
                .push(json!({ "input": in_acc, "output": out_acc, "interpolation": morph_interp }));
            self.anim_channels.push(json!({
                "sampler": s_idx,
                "target": { "node": node_idx, "path": "weights" }
            }));
        }
    }
}
