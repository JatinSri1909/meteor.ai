use super::*;
use animation::rigging::{Armature, Bone};
use animation::{AnimationClip, AnimationTarget, InterpolationMode};
use gltf::animation::{util::ReadOutputs, Interpolation, Property};
use math::Mat4;
use mesh::{bmesh::VertId, modifiers::Modifier, shape_keys::ShapeKey};
use std::collections::{BTreeSet, HashSet};

fn quat_to_mat4([x, y, z, w]: [f32; 4]) -> Mat4 {
    let xx = x * x;
    let yy = y * y;
    let zz = z * z;
    let xy = x * y;
    let xz = x * z;
    let yz = y * z;
    let wx = w * x;
    let wy = w * y;
    let wz = w * z;
    Mat4::from_cols(
        [1.0 - 2.0 * (yy + zz), 2.0 * (xy + wz), 2.0 * (xz - wy), 0.0],
        [2.0 * (xy - wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz + wx), 0.0],
        [2.0 * (xz + wy), 2.0 * (yz - wx), 1.0 - 2.0 * (xx + yy), 0.0],
        [0.0, 0.0, 0.0, 1.0],
    )
}

pub(super) fn rotation([x, y, z, w]: [f32; 4]) -> [f32; 3] {
    let [x, y, z, w] = [x, -z, y, w];
    let sine = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0);
    let (rx, rz) = if sine.abs() < 0.999999 {
        (
            2.0_f32
                .mul_add(w * x, 2.0 * y * z)
                .atan2(1.0 - 2.0 * (x * x + y * y)),
            (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z)),
        )
    } else {
        (
            0.0,
            (2.0 * (w * z - x * y)).atan2(1.0 - 2.0 * (x * x + z * z)),
        )
    };
    [rx.to_degrees(), sine.asin().to_degrees(), rz.to_degrees()]
}

pub(super) fn read_deformation(
    node: &gltf::Node<'_>,
    primitive: &gltf::Primitive<'_>,
    bin: &[u8],
    vertices: &[VertId],
    mesh: &mut BMesh,
) -> Result<(), String> {
    let reader = primitive.reader(|_| Some(bin));
    if let Some(skin) = node.skin() {
        let names: Vec<_> = skin.joints().map(joint_name).collect();
        for attribute in primitive.attributes() {
            let (gltf::Semantic::Joints(set), _) = attribute else {
                continue;
            };
            let joints = reader
                .read_joints(set)
                .ok_or("Invalid GLB joint indices")?
                .into_u16();
            let weights = reader
                .read_weights(set)
                .ok_or("Missing GLB joint weights")?
                .into_f32();
            if joints.len() != vertices.len() || weights.len() != vertices.len() {
                return Err("GLB skin influence count differs from vertex count".into());
            }
            for ((joints, weights), id) in joints.zip(weights).zip(vertices) {
                let vertex = mesh.vert_mut(*id).unwrap();
                for (joint, weight) in joints.into_iter().zip(weights) {
                    if !weight.is_finite() || weight < 0.0 {
                        return Err("Invalid GLB skin weight".into());
                    }
                    if weight > 0.0 {
                        let name = names
                            .get(joint as usize)
                            .ok_or("GLB joint index is out of range")?;
                        *vertex.weights.entry(name.clone()).or_default() += weight;
                    }
                }
            }
        }
        for &id in vertices {
            let weights = &mut mesh.vert_mut(id).unwrap().weights;
            let sum: f32 = weights.values().sum();
            if sum > 0.0 {
                for value in weights.values_mut() {
                    *value /= sum;
                }
            }
        }
    }
    let source = node.mesh().unwrap();
    let defaults = node.weights().or_else(|| source.weights()).unwrap_or(&[]);
    for (index, (positions, _, _)) in reader.read_morph_targets().enumerate() {
        if mesh.shape_keys.len() <= index {
            let mut key = ShapeKey::new(format!("Morph {}", index + 1));
            key.value = defaults.get(index).copied().unwrap_or(0.0);
            key.min = key.min.min(key.value);
            key.max = key.max.max(key.value);
            mesh.shape_keys.push(key);
        }
        if let Some(positions) = positions {
            if positions.len() != vertices.len() {
                return Err("Invalid GLB morph target size".into());
            }
            for (id, delta) in vertices.iter().zip(positions) {
                mesh.shape_keys[index].deltas.insert(id.0, z_up(delta));
            }
        }
    }
    Ok(())
}

fn joint_name(node: gltf::Node<'_>) -> String {
    format!("{} [{}]", node.name().unwrap_or("Joint"), node.index())
}

impl Importer<'_> {
    pub(super) fn motion(&mut self, gltf: &gltf::Gltf) -> Result<(), String> {
        let nodes: Vec<_> = gltf.nodes().collect();
        let parents: HashMap<_, _> = nodes
            .iter()
            .flat_map(|node| {
                node.children()
                    .map(move |child| (child.index(), node.index()))
            })
            .collect();
        let mut bone_targets: HashMap<usize, Vec<(String, String)>> = HashMap::new();
        for skin in gltf.skins() {
            if !nodes.iter().any(|node| {
                self.node_names.contains_key(&node.index())
                    && node
                        .skin()
                        .is_some_and(|bound| bound.index() == skin.index())
            }) {
                continue;
            }
            let joints: Vec<_> = skin.joints().collect();
            let bind_matrices: Vec<_> = skin
                .reader(|_| Some(self.bin))
                .read_inverse_bind_matrices()
                .map(|values| values.collect())
                .unwrap_or_else(|| vec![Mat4::IDENTITY.cols; joints.len()]);
            if bind_matrices.len() != joints.len() {
                return Err("GLB inverse bind count differs from joint count".into());
            }
            let basis = Mat4::rotation_x(std::f32::consts::FRAC_PI_2);
            let skel_idx = skin.skeleton().map(|s| s.index());
            let joint_set: HashSet<usize> = joints.iter().map(|j| j.index()).collect();
            let skel_empty_name = skel_idx
                .filter(|idx| !joint_set.contains(idx))
                .and_then(|idx| self.node_names.get(&idx))
                .filter(|n| {
                    self.scene
                        .find_object(n)
                        .is_some_and(|o| matches!(o.data, ObjectData::Empty))
                })
                .cloned();
            let name = skel_empty_name.clone().unwrap_or_else(|| {
                self.scene
                    .unique_name(skin.name().unwrap_or("GLB Armature"))
            });
            let mut members = BTreeSet::new();
            for joint in &joints {
                let mut next = Some(joint.index());
                while let Some(index) = next {
                    if skel_idx == Some(index) && !joint_set.contains(&index) {
                        break;
                    }
                    if !members.insert(index) {
                        break;
                    }
                    next = parents.get(&index).copied();
                }
            }
            let mut armature = Armature::new(
                members
                    .iter()
                    .map(|&index| {
                        let node = nodes[index].clone();
                        let bone_name = joint_name(node.clone());
                        let mut bone = Bone::new(
                            &bone_name,
                            [0.0; 3],
                            [0.0, 0.1, 0.0],
                            parents
                                .get(&index)
                                .filter(|parent| members.contains(parent))
                                .map(|&parent| joint_name(nodes[parent].clone())),
                        );
                        let (translation, quaternion, [x, y, z]) = node.transform().decomposed();
                        bone.pose_location = z_up(translation);
                        bone.pose_rotation_deg = rotation(quaternion);
                        bone.pose_scale = [x, z, y];
                        bone_targets
                            .entry(index)
                            .or_default()
                            .push((name.clone(), bone_name));
                        bone
                    })
                    .collect(),
            );
            for (joint, cols) in joints.into_iter().zip(bind_matrices) {
                if !cols.iter().flatten().all(|value| value.is_finite()) {
                    return Err("Invalid GLB inverse bind matrix".into());
                }
                let matrix = Mat4::from_cols(cols[0], cols[1], cols[2], cols[3]);
                armature
                    .imported_inverse_binds
                    .insert(joint_name(joint), (basis * matrix * basis.transpose()).cols);
            }
            if let Some(skel_name) = skel_empty_name {
                if let Some(existing) = self.scene.find_object_mut(&skel_name) {
                    existing.data = ObjectData::Armature { armature };
                    self.skin_names.insert(skin.index(), skel_name);
                    continue;
                }
            }
            self.scene.data.objects.push(SceneObject {
                name: name.clone(),
                parent: None,
                location: [0.0; 3],
                rotation_deg: [0.0; 3],
                scale: [1.0; 3],
                visible: true,
                materials: vec![],
                modifiers: vec![],
                data: ObjectData::Armature { armature },
                geometry_graph: None,
            });
            self.skin_names.insert(skin.index(), name);
        }
        for node in &nodes {
            if let (Some(name), Some(skin)) = (self.node_names.get(&node.index()), node.skin()) {
                if let Some(armature) = self.skin_names.get(&skin.index()) {
                    let object = self.scene.find_object_mut(name).unwrap();
                    if matches!(object.data, ObjectData::Mesh { .. }) {
                        object.modifiers.push(Modifier::Armature {
                            armature: armature.clone(),
                            enabled: true,
                        });
                    }
                }
            }
        }
        self.animations(gltf, &nodes, &bone_targets)?;
        let bounds: Vec<_> = self
            .scene
            .data
            .animation
            .tracks
            .iter()
            .filter_map(|track| {
                let AnimationTarget::ShapeKeyValue { object, shape_key } = &track.target else {
                    return None;
                };
                let (min, max) =
                    track
                        .keyframes
                        .iter()
                        .fold((0.0_f32, 1.0_f32), |(min, max), frame| {
                            let value = frame.value.first().copied().unwrap_or(0.0);
                            (min.min(value), max.max(value))
                        });
                Some((object.clone(), shape_key.clone(), min, max))
            })
            .collect();
        for (object, name, min, max) in bounds {
            if let Some(SceneObject {
                data: ObjectData::Mesh { mesh },
                ..
            }) = self.scene.find_object_mut(&object)
            {
                if let Some(key) = mesh.shape_keys.iter_mut().find(|key| key.name == name) {
                    key.min = key.min.min(min);
                    key.max = key.max.max(max);
                }
            }
        }
        Ok(())
    }

    fn animations(
        &mut self,
        gltf: &gltf::Gltf,
        nodes: &[gltf::Node<'_>],
        bones: &HashMap<usize, Vec<(String, String)>>,
    ) -> Result<(), String> {
        let all: HashSet<_> = gltf
            .animations()
            .flat_map(|animation| {
                animation.channels().map(|channel| {
                    (
                        channel.target().node().index(),
                        channel.target().property() as u8,
                    )
                })
            })
            .collect();
        let obj_meta: HashMap<String, (bool, Option<String>)> = self
            .scene
            .data
            .objects
            .iter()
            .map(|o| {
                (
                    o.name.clone(),
                    (
                        matches!(o.data, ObjectData::Camera { .. } | ObjectData::Light { .. }),
                        o.parent.clone(),
                    ),
                )
            })
            .collect();
        let timeline = &mut self.scene.data.animation;
        let mut start = if timeline.tracks.is_empty() {
            1.0
        } else {
            timeline.frame_end.ceil() + 2.0
        };
        for animation in gltf.animations() {
            let mut streams = HashMap::new();
            let mut duration = 0.0_f32;
            for channel in animation.channels() {
                let reader = channel.reader(|_| Some(self.bin));
                let target = channel.target();
                let node = target.node();
                if !self.node_names.contains_key(&node.index())
                    && !bones.contains_key(&node.index())
                {
                    continue;
                }
                let times: Vec<_> = reader
                    .read_inputs()
                    .ok_or("Invalid GLB animation timestamps")?
                    .collect();
                if times.is_empty()
                    || times.iter().any(|t| !t.is_finite() || *t < 0.0)
                    || times.windows(2).any(|pair| pair[1] <= pair[0])
                {
                    return Err("GLB animation timestamps must increase".into());
                }
                let mut width = 3;
                let values: Vec<f32> = match reader
                    .read_outputs()
                    .ok_or("Missing GLB animation output")?
                {
                    ReadOutputs::Translations(values) | ReadOutputs::Scales(values) => {
                        values.flatten().collect()
                    }
                    ReadOutputs::Rotations(values) => {
                        width = 4;
                        values.into_f32().flatten().collect()
                    }
                    ReadOutputs::MorphTargetWeights(values) => {
                        width = node
                            .mesh()
                            .and_then(|mesh| mesh.primitives().next())
                            .map_or(0, |p| p.morph_targets().count());
                        values.into_f32().collect()
                    }
                };
                let interpolation = channel.sampler().interpolation();
                let blocks = if interpolation == Interpolation::CubicSpline {
                    3
                } else {
                    1
                };
                if width == 0
                    || values.len() != width * blocks * times.len()
                    || values.iter().any(|v| !v.is_finite())
                {
                    return Err("Invalid GLB animation output size or value".into());
                }
                duration = duration.max(*times.last().unwrap());
                streams.insert(
                    (node.index(), target.property() as u8),
                    Stream {
                        times,
                        values,
                        width,
                        interpolation,
                    },
                );
            }
            let end = start + duration * timeline.fps;
            if !end.is_finite() || duration > 3600.0 {
                return Err("GLB animation exceeds supported duration".into());
            }
            for &(index, property) in &all {
                let node = &nodes[index];
                let (location, quaternion, scale) = node.transform().decomposed();
                let property = [
                    Property::Translation,
                    Property::Rotation,
                    Property::Scale,
                    Property::MorphTargetWeights,
                ]
                .into_iter()
                .find(|kind| *kind as u8 == property)
                .unwrap();
                let stream = streams.get(&(index, property as u8));
                let width = stream.map(|sample| sample.width).unwrap_or_else(|| {
                    node.mesh()
                        .and_then(|mesh| mesh.primitives().next())
                        .map_or(0, |p| p.morph_targets().count())
                });
                let defaults = match property {
                    Property::Translation => location.to_vec(),
                    Property::Rotation => quaternion.to_vec(),
                    Property::Scale => scale.to_vec(),
                    Property::MorphTargetWeights => {
                        let mut weights = node
                            .weights()
                            .map(<[f32]>::to_vec)
                            .or_else(|| node.mesh().and_then(|m| m.weights().map(<[f32]>::to_vec)))
                            .unwrap_or_default();
                        weights.resize(width, 0.0);
                        weights
                    }
                };
                let mut targets: Vec<_> = self
                    .node_names
                    .get(&index)
                    .into_iter()
                    .flat_map(|name| match property {
                        Property::Translation => vec![AnimationTarget::ObjectLocation {
                            object: name.clone(),
                        }],
                        Property::Rotation => vec![AnimationTarget::ObjectRotation {
                            object: name.clone(),
                        }],
                        Property::Scale => vec![AnimationTarget::ObjectScale {
                            object: name.clone(),
                        }],
                        Property::MorphTargetWeights => (1..=width)
                            .map(|i| AnimationTarget::ShapeKeyValue {
                                object: name.clone(),
                                shape_key: format!("Morph {i}"),
                            })
                            .collect(),
                    })
                    .collect();
                if let Some(bindings) = bones.get(&index) {
                    targets.extend(bindings.iter().filter_map(|(armature, bone)| {
                        Some(match property {
                            Property::Translation => AnimationTarget::BoneLocation {
                                armature: armature.clone(),
                                bone: bone.clone(),
                            },
                            Property::Rotation => AnimationTarget::BoneRotation {
                                armature: armature.clone(),
                                bone: bone.clone(),
                            },
                            Property::Scale => AnimationTarget::BoneScale {
                                armature: armature.clone(),
                                bone: bone.clone(),
                            },
                            Property::MorphTargetWeights => return None,
                        })
                    }));
                }
                let is_rotation = property == Property::Rotation;
                let mut previous_angles: Option<Vec<f32>> = None;
                let points = stream
                    .map(|sample| sample.points(is_rotation))
                    .unwrap_or_default();
                let mut samples = vec![0.0];
                samples.extend(points.into_iter().filter(|&t| t > 0.0 && t < duration));
                if duration > 0.0 {
                    samples.push(duration);
                }
                let yup_to_zup = Mat4::rotation_x(std::f32::consts::FRAC_PI_2);
                let yup_to_zup_inv = yup_to_zup.transpose();
                let imported_meta = self.node_names.get(&index).and_then(|n| obj_meta.get(n));
                let is_cam_or_light = imported_meta.is_some_and(|(cl, _)| *cl);
                let parent_is_cam_or_light = imported_meta
                    .and_then(|(_, p)| p.as_ref())
                    .and_then(|p| obj_meta.get(p))
                    .is_some_and(|(cl, _)| *cl);
                let left_zup = if parent_is_cam_or_light {
                    Mat4::IDENTITY
                } else {
                    yup_to_zup
                };
                let right_zup = if is_cam_or_light {
                    Mat4::IDENTITY
                } else {
                    yup_to_zup_inv
                };

                for time in samples {
                    let source = stream
                        .map(|sample| sample.value(time, is_rotation))
                        .unwrap_or_else(|| defaults.clone());
                    let mut value = match property {
                        Property::Translation => left_zup
                            .transform_point(Vec3::new(source[0], source[1], source[2]))
                            .to_array()
                            .to_vec(),
                        Property::Rotation => {
                            let r_zup = left_zup
                                * quat_to_mat4([source[0], source[1], source[2], source[3]])
                                * right_zup;
                            r_zup
                                .try_decompose_trs(1e-2)
                                .map(|(_, rot, _)| rot.to_array().to_vec())
                                .unwrap_or_else(|_| {
                                    rotation([source[0], source[1], source[2], source[3]]).to_vec()
                                })
                        }
                        Property::Scale => {
                            if is_cam_or_light {
                                vec![source[0], source[1], source[2]]
                            } else {
                                vec![source[0], source[2], source[1]]
                            }
                        }
                        Property::MorphTargetWeights => source,
                    };
                    if is_rotation {
                        if let Some(previous) = &previous_angles {
                            for (angle, previous) in value.iter_mut().zip(previous) {
                                *angle = previous + (*angle - previous + 180.0).rem_euclid(360.0)
                                    - 180.0;
                            }
                        }
                        previous_angles = Some(value.clone());
                    }
                    let interpolation = if time == duration
                        || stream.is_none_or(|s| s.interpolation == Interpolation::Step)
                    {
                        InterpolationMode::Constant
                    } else {
                        InterpolationMode::Linear
                    };
                    for (i, target) in targets.iter().enumerate() {
                        let values = if property == Property::MorphTargetWeights {
                            vec![value[i]]
                        } else {
                            value.clone()
                        };
                        let track = timeline
                            .tracks
                            .iter()
                            .position(|track| track.target == *target)
                            .unwrap_or_else(|| {
                                timeline.tracks.push(animation::AnimationTrack {
                                    target: target.clone(),
                                    keyframes: vec![],
                                });
                                timeline.tracks.len() - 1
                            });
                        let track = &mut timeline.tracks[track];
                        track.keyframes.push(animation::Keyframe {
                            frame: start + time * timeline.fps,
                            value: values,
                            interpolation,
                        });
                    }
                }
            }
            if !streams.is_empty() {
                timeline.clips.push(AnimationClip {
                    name: animation
                        .name()
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("Clip {}", animation.index() + 1)),
                    start,
                    end,
                });
                timeline.frame_end = if timeline.clips.len() == 1 && start == 1.0 {
                    end
                } else {
                    timeline.frame_end.max(end)
                };
                start = end.ceil() + 2.0;
            }
        }
        Ok(())
    }
}

struct Stream {
    times: Vec<f32>,
    values: Vec<f32>,
    width: usize,
    interpolation: Interpolation,
}

impl Stream {
    fn points(&self, rotation: bool) -> Vec<f32> {
        let mut points = Vec::new();
        for pair in self.times.windows(2) {
            points.push(pair[0]);
            if self.interpolation == Interpolation::CubicSpline
                || rotation && self.interpolation == Interpolation::Linear
            {
                let segments = ((pair[1] - pair[0]) * 120.0).ceil() as usize;
                for step in 1..segments {
                    points.push(pair[0] + (pair[1] - pair[0]) * step as f32 / segments as f32);
                }
            }
        }
        points.push(*self.times.last().unwrap());
        points
    }

    fn value(&self, time: f32, rotation: bool) -> Vec<f32> {
        let count = self.times.len();
        let a = self.times.partition_point(|&t| t <= time).saturating_sub(1);
        let b = (a + 1).min(count - 1);
        let cubic = self.interpolation == Interpolation::CubicSpline;
        let key = |index: usize, slot: usize| {
            let start = (if cubic { index * 3 + slot } else { index }) * self.width;
            &self.values[start..start + self.width]
        };
        let from = key(a, 1);
        let to = key(b, 1);
        let span = self.times[b] - self.times[a];
        if span <= 0.0 || self.interpolation == Interpolation::Step {
            return from.to_vec();
        }
        let t = ((time - self.times[a]) / span).clamp(0.0, 1.0);
        let mut result: Vec<_> = if cubic {
            let (t2, t3) = (t * t, t * t * t);
            (0..self.width)
                .map(|i| {
                    (2.0 * t3 - 3.0 * t2 + 1.0) * from[i]
                        + (t3 - 2.0 * t2 + t) * span * key(a, 2)[i]
                        + (-2.0 * t3 + 3.0 * t2) * to[i]
                        + (t3 - t2) * span * key(b, 0)[i]
                })
                .collect()
        } else if rotation {
            let dot: f32 = from.iter().zip(to).map(|(a, b)| a * b).sum();
            let angle = dot.abs().clamp(0.0, 1.0).acos();
            let (a, b) = if angle < 0.001 {
                (1.0 - t, t)
            } else {
                (
                    ((1.0 - t) * angle).sin() / angle.sin(),
                    (t * angle).sin() / angle.sin(),
                )
            };
            from.iter()
                .zip(to)
                .map(|(x, y)| a * x + b * y * if dot < 0.0 { -1.0 } else { 1.0 })
                .collect()
        } else {
            from.iter().zip(to).map(|(a, b)| a + (b - a) * t).collect()
        };
        if rotation {
            let norm = result.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 0.0 {
                for value in &mut result {
                    *value /= norm;
                }
            }
        }
        result
    }
}
