use super::*;
impl Writer {
    pub(super) fn scene_nodes(&mut self, scene: &Scene) {
        let basis = Mat4::rotation_x(-std::f32::consts::FRAC_PI_2);
        let basis_inv = basis.transpose();
        // Track which objects have animation tracks so we emit TRS instead of `matrix`
        let mut animated_objects: HashSet<String> = HashSet::new();
        for tr in &scene.data.animation.tracks {
            match &tr.target {
                AnimationTarget::ObjectLocation { object }
                | AnimationTarget::ObjectRotation { object }
                | AnimationTarget::ObjectScale { object }
                | AnimationTarget::ShapeKeyValue { object, .. } => {
                    animated_objects.insert(object.clone());
                }
                _ => {}
            }
        }

        // Pass 2: Export Cameras, Lights, and Meshes (with optional Skinning + Morph Targets)
        let mut shared = HashMap::new();
        for obj in &scene.data.objects {
            if !scene.is_object_visible(&obj.name) {
                continue;
            }

            match &obj.data {
                ObjectData::Armature { .. } => continue,
                ObjectData::Empty => {
                    let world_yup = basis * scene.object_world_matrix(&obj.name) * basis_inv;
                    let (t, q, s) = decompose_trs(&world_yup);
                    let node = self.nodes.len();
                    self.nodes.push(
                        json!({"name": obj.name, "translation": t, "rotation": q, "scale": s}),
                    );
                    self.object_node_map.insert(obj.name.clone(), node);
                    self.node_glb_world.insert(obj.name.clone(), world_yup);
                    self.scene_nodes.push(node);
                    continue;
                }
                ObjectData::Camera {
                    fov_deg,
                    ortho_height,
                    near,
                    far,
                    target,
                    ..
                } => {
                    let cam_idx = self.gltf_cameras.len();
                    let znear = near.max(0.001);
                    let zfar = far.max(znear + 1.0);
                    if let Some(h) = ortho_height {
                        self.gltf_cameras.push(json!({
                            "name": obj.name,
                            "type": "orthographic",
                            "orthographic": {
                                "xmag": h * 0.5,
                                "ymag": h * 0.5,
                                "znear": znear,
                                "zfar": zfar
                            }
                        }));
                    } else {
                        self.gltf_cameras.push(json!({
                            "name": obj.name,
                            "type": "perspective",
                            "perspective": {
                                "yfov": fov_deg.to_radians(),
                                "znear": znear,
                                "zfar": zfar
                            }
                        }));
                    }
                    let world_zup = if let Some(t) = target {
                        let wm = scene.object_world_matrix(&obj.name);
                        let eye = wm.transform_point(Vec3::ZERO);
                        let aim = Vec3::from_array(*t);
                        let dir = (aim - eye).normalized_or(Vec3::new(0.0, 1.0, 0.0));
                        let up = if dir.z.abs() > 0.999 {
                            Vec3::Y
                        } else {
                            Vec3::Z
                        };
                        Mat4::look_at_rh(eye, aim, up).inverse().unwrap_or(wm)
                    } else {
                        scene.object_world_matrix(&obj.name)
                    };
                    let transform = basis * world_zup;
                    let node_idx = self.nodes.len();
                    if animated_objects.contains(&obj.name) {
                        let (t, q, s) = decompose_trs(&transform);
                        self.nodes.push(json!({
                            "name": obj.name,
                            "camera": cam_idx,
                            "translation": t,
                            "rotation": q,
                            "scale": s
                        }));
                    } else {
                        let matrix: Vec<f32> = transform.cols.into_iter().flatten().collect();
                        self.nodes.push(json!({
                            "name": obj.name,
                            "camera": cam_idx,
                            "matrix": matrix
                        }));
                    }
                    self.scene_nodes.push(node_idx);
                    self.object_node_map.insert(obj.name.clone(), node_idx);
                    self.node_glb_world.insert(obj.name.clone(), transform);
                    continue;
                }
                ObjectData::Light {
                    light_kind,
                    color,
                    energy,
                    size,
                    size_y,
                } => {
                    if !self
                        .extensions_used
                        .iter()
                        .any(|s| s == "KHR_lights_punctual")
                    {
                        self.extensions_used.push("KHR_lights_punctual".to_string());
                    }
                    let light_idx = self.gltf_lights.len();
                    let light_json = match light_kind {
                        LightKind::Sun => json!({
                            "name": obj.name,
                            "type": "directional",
                            "color": color,
                            "intensity": energy
                        }),
                        LightKind::Point => json!({
                            "name": obj.name,
                            "type": "point",
                            "color": color,
                            "intensity": energy
                        }),
                        LightKind::Area => json!({
                            "name": obj.name,
                            "type": "point",
                            "color": color,
                            "intensity": energy,
                            "extras": {
                                "meteor_light_kind": "area",
                                "size": size,
                                "size_y": size_y.unwrap_or(*size)
                            }
                        }),
                    };
                    self.gltf_lights.push(light_json);
                    let transform = basis * scene.object_world_matrix(&obj.name);
                    let matrix: Vec<f32> = transform.cols.into_iter().flatten().collect();
                    let node_idx = self.nodes.len();
                    self.nodes.push(json!({
                        "name": obj.name,
                        "matrix": matrix,
                        "extensions": {
                            "KHR_lights_punctual": { "light": light_idx }
                        }
                    }));
                    self.scene_nodes.push(node_idx);
                    self.object_node_map.insert(obj.name.clone(), node_idx);
                    self.node_glb_world.insert(obj.name.clone(), transform);
                    continue;
                }
                _ => {}
            }

            // Check if this mesh is bound to an exported armature skin
            let bound_armature: Option<String> = obj.modifiers.iter().find_map(|m| match m {
                Modifier::Armature {
                    armature,
                    enabled: true,
                } if self.armature_infos.contains_key(armature) => Some(armature.clone()),
                _ => None,
            });
            let has_shape_keys =
                matches!(&obj.data, ObjectData::Mesh { mesh } if !mesh.shape_keys.is_empty());

            let source = match &obj.data {
                ObjectData::Instance { source } if obj.modifiers.is_empty() => source,
                _ => &obj.name,
            };
            let key = (source, &obj.materials);
            let transform = basis * scene.object_world_matrix(&obj.name) * basis_inv;
            if bound_armature.is_none() && !has_shape_keys {
                if let Some(&mesh) = shared.get(&key) {
                    let node_idx = self.nodes.len();
                    self.scene_nodes.push(node_idx);
                    if animated_objects.contains(&obj.name) {
                        let (t, q, s) = decompose_trs(&transform);
                        self.nodes.push(json!({"name": obj.name, "mesh": mesh, "translation": t, "rotation": q, "scale": s}));
                    } else {
                        let matrix: Vec<f32> = transform.cols.into_iter().flatten().collect();
                        self.nodes
                            .push(json!({"name": obj.name, "mesh": mesh, "matrix": matrix}));
                    }
                    self.object_node_map.insert(obj.name.clone(), node_idx);
                    self.node_glb_world.insert(obj.name.clone(), transform);
                    continue;
                }
            }

            // For skinned or morph-target self.meshes, export rest-pose base geometry so glTF applies skin/targets dynamically
            let rest_pose = (bound_armature.is_some() || has_shape_keys)
                && matches!(&obj.data, ObjectData::Mesh { .. });
            let eval_bm = if rest_pose {
                let ObjectData::Mesh { mesh } = &obj.data else {
                    unreachable!()
                };
                mesh.clone()
            } else {
                let Some(m) = scene.evaluated_mesh(&obj.name) else {
                    continue;
                };
                m
            };

            let rm = if rest_pose {
                std::sync::Arc::new(eval_bm.to_render_mesh())
            } else {
                scene.render_mesh(&obj.name).unwrap()
            };
            if rm.indices.is_empty() {
                continue;
            }
            let world_mat = Mat4::IDENTITY;

            // Group triangles by material_index
            let mut by_mat: HashMap<usize, Vec<u32>> = HashMap::new();
            let tri_count = rm.indices.len() / 3;
            for t in 0..tri_count {
                let mi = rm.material_indices.get(t).copied().unwrap_or(0);
                let list = by_mat.entry(mi).or_default();
                list.push(rm.indices[t * 3]);
                list.push(rm.indices[t * 3 + 1]);
                list.push(rm.indices[t * 3 + 2]);
            }

            // Write shared vertex attributes
            let mut pos_min = [f32::INFINITY; 3];
            let mut pos_max = [f32::NEG_INFINITY; 3];
            let pos_offset = self.bin.len();
            for &p in &rm.positions {
                let wp = world_mat.transform_point(Vec3::from_array(p)).to_array();
                let gp = zup_to_yup(wp);
                for k in 0..3 {
                    pos_min[k] = pos_min[k].min(gp[k]);
                    pos_max[k] = pos_max[k].max(gp[k]);
                    self.bin.extend_from_slice(&gp[k].to_le_bytes());
                }
            }
            let pos_len = self.bin.len() - pos_offset;
            let pos_bv = self.buffer_views.len();
            self.buffer_views.push(json!({
                "buffer": 0,
                "byteOffset": pos_offset,
                "byteLength": pos_len,
                "target": 34962
            }));
            let pos_acc = self.accessors.len();
            self.accessors.push(json!({
                "bufferView": pos_bv,
                "componentType": 5126,
                "count": rm.positions.len(),
                "type": "VEC3",
                "min": pos_min,
                "max": pos_max
            }));

            let norm_offset = self.bin.len();
            for &n in &rm.normals {
                let wn = world_mat.transform_normal(Vec3::from_array(n)).to_array();
                let gn = zup_to_yup(wn);
                for val in gn {
                    self.bin.extend_from_slice(&val.to_le_bytes());
                }
            }
            let norm_len = self.bin.len() - norm_offset;
            let norm_bv = self.buffer_views.len();
            self.buffer_views.push(json!({
                "buffer": 0,
                "byteOffset": norm_offset,
                "byteLength": norm_len,
                "target": 34962
            }));
            let norm_acc = self.accessors.len();
            self.accessors.push(json!({
                "bufferView": norm_bv,
                "componentType": 5126,
                "count": rm.normals.len(),
                "type": "VEC3"
            }));

            let uv_offset = self.bin.len();
            for &uv in &rm.uvs {
                self.bin.extend_from_slice(&uv[0].to_le_bytes());
                self.bin.extend_from_slice(&(1.0 - uv[1]).to_le_bytes());
            }
            let uv_len = self.bin.len() - uv_offset;
            let uv_bv = self.buffer_views.len();
            self.buffer_views.push(json!({
                "buffer": 0,
                "byteOffset": uv_offset,
                "byteLength": uv_len,
                "target": 34962
            }));
            let uv_acc = self.accessors.len();
            self.accessors.push(json!({
                "bufferView": uv_bv,
                "componentType": 5126,
                "count": rm.uvs.len(),
                "type": "VEC2"
            }));

            // Optional skinning attributes: JOINTS_0 (VEC4 u16) + WEIGHTS_0 (VEC4 f32)
            let skin_attrs: Option<(usize, usize)> = if let Some(ref arm_name) = bound_armature {
                while self.bin.len() % 4 != 0 {
                    self.bin.push(0);
                }
                let j_offset = self.bin.len();
                let mut weights_buf: Vec<f32> = Vec::with_capacity(rm.positions.len() * 4);
                for vi in 0..rm.positions.len() {
                    let vid_raw = rm.source_vert_ids.get(vi).copied().unwrap_or(0);
                    let mut pairs: Vec<(u16, f32)> = Vec::new();
                    if let Some(Some(v)) = eval_bm.verts.get(vid_raw as usize) {
                        for (bname, &w) in &v.weights {
                            if w > 1e-6 {
                                if let Some(&slot) =
                                    self.joint_skin_slot.get(&(arm_name.clone(), bname.clone()))
                                {
                                    pairs.push((slot, w));
                                }
                            }
                        }
                    }
                    pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
                    pairs.truncate(4);
                    let sum: f32 = pairs.iter().map(|(_, w)| *w).sum();
                    let mut j4 = [0u16; 4];
                    let mut w4 = [0.0f32; 4];
                    if sum > 1e-6 {
                        for (k, (slot, w)) in pairs.into_iter().enumerate() {
                            j4[k] = slot;
                            w4[k] = w / sum;
                        }
                    } else {
                        w4[0] = 1.0;
                    }
                    for j in j4 {
                        self.bin.extend_from_slice(&j.to_le_bytes());
                    }
                    weights_buf.extend_from_slice(&w4);
                }
                let j_len = self.bin.len() - j_offset;
                while self.bin.len() % 4 != 0 {
                    self.bin.push(0);
                }
                let j_bv = self.buffer_views.len();
                self.buffer_views.push(json!({
                    "buffer": 0,
                    "byteOffset": j_offset,
                    "byteLength": j_len,
                    "target": 34962
                }));
                let j_acc = self.accessors.len();
                self.accessors.push(json!({
                    "bufferView": j_bv,
                    "componentType": 5123,
                    "count": rm.positions.len(),
                    "type": "VEC4"
                }));
                let w_acc = push_f32_accessor(
                    &weights_buf,
                    "VEC4",
                    None,
                    Some(34962),
                    &mut self.bin,
                    &mut self.buffer_views,
                    &mut self.accessors,
                );
                Some((j_acc, w_acc))
            } else {
                None
            };

            // Optional Morph Targets from Shape Keys
            let mut morph_targets: Vec<serde_json::Value> = Vec::new();
            let mut morph_weights: Vec<f32> = Vec::new();
            if !eval_bm.shape_keys.is_empty() {
                for sk in &eval_bm.shape_keys {
                    let mut d_min = [f32::INFINITY; 3];
                    let mut d_max = [f32::NEG_INFINITY; 3];
                    let mut deltas_flat = Vec::with_capacity(rm.positions.len() * 3);
                    for vi in 0..rm.positions.len() {
                        let vid_raw = rm.source_vert_ids.get(vi).copied().unwrap_or(0);
                        let d_zup = sk.deltas.get(&vid_raw).copied().unwrap_or([0.0, 0.0, 0.0]);
                        let d_yup = zup_to_yup(d_zup);
                        for k in 0..3 {
                            d_min[k] = d_min[k].min(d_yup[k]);
                            d_max[k] = d_max[k].max(d_yup[k]);
                        }
                        deltas_flat.extend_from_slice(&d_yup);
                    }
                    let t_acc = push_f32_accessor(
                        &deltas_flat,
                        "VEC3",
                        Some((&d_min, &d_max)),
                        Some(34962),
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    morph_targets.push(json!({ "POSITION": t_acc }));
                    morph_weights.push(sk.value.clamp(sk.min, sk.max));
                }
            }

            let mut primitives = Vec::new();
            let mut mat_keys: Vec<usize> = by_mat.keys().copied().collect();
            mat_keys.sort();
            for slot_idx in mat_keys {
                let idx_list = &by_mat[&slot_idx];
                let idx_offset = self.bin.len();
                for &i in idx_list {
                    self.bin.extend_from_slice(&i.to_le_bytes());
                }
                let idx_len = self.bin.len() - idx_offset;
                let idx_bv = self.buffer_views.len();
                self.buffer_views.push(json!({
                    "buffer": 0,
                    "byteOffset": idx_offset,
                    "byteLength": idx_len,
                    "target": 34963
                }));
                let idx_acc = self.accessors.len();
                self.accessors.push(json!({
                    "bufferView": idx_bv,
                    "componentType": 5125,
                    "count": idx_list.len(),
                    "type": "SCALAR"
                }));

                let obj_mats = scene.evaluated_materials(&obj.name);
                let mat_name = obj_mats
                    .get(slot_idx)
                    .map(|s| s.as_str())
                    .unwrap_or("DefaultMat");
                let gltf_mat_idx = self.mat_index_map.get(mat_name).copied().unwrap_or(0);

                let mut attrs = json!({
                    "POSITION": pos_acc,
                    "NORMAL": norm_acc,
                    "TEXCOORD_0": uv_acc
                });
                if let Some((j_acc, w_acc)) = skin_attrs {
                    attrs["JOINTS_0"] = json!(j_acc);
                    attrs["WEIGHTS_0"] = json!(w_acc);
                }
                let mut prim = json!({
                    "attributes": attrs,
                    "indices": idx_acc,
                    "material": gltf_mat_idx
                });
                if !morph_targets.is_empty() {
                    prim["targets"] = json!(morph_targets);
                }
                primitives.push(prim);
            }

            let mesh_idx = self.meshes.len();
            if bound_armature.is_none() && !has_shape_keys {
                shared.insert(key, mesh_idx);
            }
            let mut mesh_json = json!({
                "name": obj.name,
                "primitives": primitives
            });
            if !morph_weights.is_empty() {
                mesh_json["weights"] = json!(morph_weights);
                mesh_json["extras"] = json!({
                    "targetNames": eval_bm.shape_keys.iter().map(|sk| sk.name.as_str()).collect::<Vec<_>>()
                });
            }
            self.meshes.push(mesh_json);

            let node_idx = self.nodes.len();
            let mut node_json = if bound_armature.is_some() {
                // Per glTF 2.0 spec, the mesh node's transform is ignored for skinned self.meshes;
                // relative mesh-to-armature placement is baked into inverseBindMatrices.
                json!({
                    "name": obj.name,
                    "mesh": mesh_idx
                })
            } else if animated_objects.contains(&obj.name) {
                let (t, q, s) = decompose_trs(&transform);
                json!({
                    "name": obj.name,
                    "mesh": mesh_idx,
                    "translation": t,
                    "rotation": q,
                    "scale": s
                })
            } else {
                let matrix: Vec<f32> = transform.cols.into_iter().flatten().collect();
                json!({
                    "name": obj.name,
                    "mesh": mesh_idx,
                    "matrix": matrix
                })
            };
            if let Some(ref arm_name) = bound_armature {
                if let Some(arm_info) = self.armature_infos.get(arm_name) {
                    let mesh_world = scene.object_world_matrix(&obj.name);
                    let rel_xf =
                        arm_info.arm_world.inverse().unwrap_or(Mat4::IDENTITY) * mesh_world;
                    let mut key_bits = [0u32; 16];
                    for c in 0..4 {
                        for r in 0..4 {
                            let v = if rel_xf.cols[c][r] == 0.0 {
                                0.0
                            } else {
                                rel_xf.cols[c][r]
                            };
                            key_bits[c * 4 + r] = v.to_bits();
                        }
                    }
                    let skin_idx = if let Some(&cached) =
                        self.skin_cache.get(&(arm_name.clone(), key_bits))
                    {
                        cached
                    } else {
                        let mut ibm_floats = Vec::with_capacity(arm_info.rest_inv_mats.len() * 16);
                        for rest_inv in &arm_info.rest_inv_mats {
                            let inv_bind_zup = if arm_info.imported_bind_space {
                                *rest_inv
                            } else {
                                *rest_inv * rel_xf
                            };
                            let inv_bind_yup = basis * inv_bind_zup * basis_inv;
                            for col in inv_bind_yup.cols {
                                ibm_floats.extend_from_slice(&col);
                            }
                        }
                        let ibm_acc = push_f32_accessor(
                            &ibm_floats,
                            "MAT4",
                            None,
                            None,
                            &mut self.bin,
                            &mut self.buffer_views,
                            &mut self.accessors,
                        );
                        let idx = self.gltf_skins.len();
                        self.gltf_skins.push(json!({
                            "name": arm_name,
                            "inverseBindMatrices": ibm_acc,
                            "joints": arm_info.joint_nodes,
                            "skeleton": arm_info.arm_root_idx
                        }));
                        self.skin_cache.insert((arm_name.clone(), key_bits), idx);
                        idx
                    };
                    node_json["skin"] = json!(skin_idx);
                }
            }
            self.nodes.push(node_json);
            self.scene_nodes.push(node_idx);
            self.object_node_map.insert(obj.name.clone(), node_idx);
            self.node_glb_world.insert(obj.name.clone(), transform);
        }

        // Export live procedural generated_instances using shared glTF source meshes and per-instance transforms.
        let mut proc_shared: HashMap<String, usize> = HashMap::new();
        for obj in &scene.data.objects {
            if !scene.is_object_visible(&obj.name) {
                continue;
            }
            let insts = scene.generated_instances(&obj.name);
            if insts.is_empty() {
                continue;
            }
            let host_world = scene.object_world_matrix(&obj.name);
            for (idx, inst) in insts.iter().enumerate() {
                let Some(src_obj) = scene.find_object(&inst.source) else {
                    continue;
                };
                let src_mats = scene.evaluated_materials(&inst.source);
                let mesh_idx = if src_mats == src_obj.materials
                    && shared.contains_key(&(&src_obj.name, &src_obj.materials))
                {
                    shared[&(&src_obj.name, &src_obj.materials)]
                } else if let Some(&m) = proc_shared.get(&inst.source) {
                    m
                } else {
                    let Some(rm) = scene.render_mesh(&inst.source) else {
                        continue;
                    };
                    if rm.indices.is_empty() {
                        continue;
                    }
                    let Some(m) =
                        self.export_static_mesh_for_instances(scene, &rm, &src_mats, &src_obj.name)
                    else {
                        continue;
                    };
                    proc_shared.insert(inst.source.clone(), m);
                    m
                };
                let world_m = host_world * inst.matrix();
                let glb_m = basis * world_m * basis_inv;
                let matrix: Vec<f32> = glb_m.cols.into_iter().flatten().collect();
                let node_idx = self.nodes.len();
                self.scene_nodes.push(node_idx);
                self.nodes.push(json!({
                    "name": format!("{}_inst_{:04}", obj.name, idx + 1),
                    "mesh": mesh_idx,
                    "matrix": matrix
                }));
            }
        }

        for object in &scene.data.objects {
            let Some(parent_name) = object.parent.as_deref() else {
                continue;
            };
            let Some(&parent) = self.object_node_map.get(parent_name) else {
                continue;
            };
            let Some(&child) = self.object_node_map.get(&object.name) else {
                continue;
            };
            let Some(parent_glb_world) = self.node_glb_world.get(parent_name).copied() else {
                continue;
            };
            let Some(child_glb_world) = self.node_glb_world.get(&object.name).copied() else {
                continue;
            };
            let Some(parent_inv) = parent_glb_world.inverse() else {
                // Keep child at scene root with its exact world transform if parent is singular.
                continue;
            };
            let local_glb = parent_inv * child_glb_world;
            let node = self.nodes[child].as_object_mut().unwrap();
            if node.contains_key("matrix") {
                node.insert(
                    "matrix".into(),
                    json!(local_glb.cols.into_iter().flatten().collect::<Vec<_>>()),
                );
            } else {
                let (t, q, s) = decompose_trs(&local_glb);
                node.insert("translation".into(), json!(t));
                node.insert("rotation".into(), json!(q));
                node.insert("scale".into(), json!(s));
            }
            self.nodes[parent]
                .as_object_mut()
                .unwrap()
                .entry("children")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap()
                .push(json!(child));
            self.scene_nodes.retain(|&node| node != child);
        }

        // Ensure unreferenced armatures still emit their rest skin
        for arm_name in &self.armature_order {
            let has_skin = self.skin_cache.keys().any(|(n, _)| n == arm_name);
            if !has_skin {
                if let Some(arm_info) = self.armature_infos.get(arm_name) {
                    let mut ibm_floats = Vec::with_capacity(arm_info.rest_inv_mats.len() * 16);
                    for rest_inv in &arm_info.rest_inv_mats {
                        let inv_bind_yup = basis * *rest_inv * basis_inv;
                        for col in inv_bind_yup.cols {
                            ibm_floats.extend_from_slice(&col);
                        }
                    }
                    let ibm_acc = push_f32_accessor(
                        &ibm_floats,
                        "MAT4",
                        None,
                        None,
                        &mut self.bin,
                        &mut self.buffer_views,
                        &mut self.accessors,
                    );
                    self.gltf_skins.push(json!({
                        "name": arm_name,
                        "inverseBindMatrices": ibm_acc,
                        "joints": arm_info.joint_nodes,
                        "skeleton": arm_info.arm_root_idx
                    }));
                }
            }
        }
    }

    fn export_static_mesh_for_instances(
        &mut self,
        scene: &Scene,
        rm: &mesh::bmesh::RenderMesh,
        materials: &[String],
        name: &str,
    ) -> Option<usize> {
        let mut by_mat: HashMap<usize, Vec<u32>> = HashMap::new();
        let tri_count = rm.indices.len() / 3;
        for t in 0..tri_count {
            let mi = rm.material_indices.get(t).copied().unwrap_or(0);
            let list = by_mat.entry(mi).or_default();
            list.push(rm.indices[t * 3]);
            list.push(rm.indices[t * 3 + 1]);
            list.push(rm.indices[t * 3 + 2]);
        }
        if by_mat.is_empty() {
            return None;
        }
        let mut pos_min = [f32::INFINITY; 3];
        let mut pos_max = [f32::NEG_INFINITY; 3];
        let pos_offset = self.bin.len();
        for &p in &rm.positions {
            let gp = zup_to_yup(p);
            for k in 0..3 {
                pos_min[k] = pos_min[k].min(gp[k]);
                pos_max[k] = pos_max[k].max(gp[k]);
                self.bin.extend_from_slice(&gp[k].to_le_bytes());
            }
        }
        let pos_len = self.bin.len() - pos_offset;
        let pos_bv = self.buffer_views.len();
        self.buffer_views.push(json!({
            "buffer": 0, "byteOffset": pos_offset, "byteLength": pos_len, "target": 34962
        }));
        let pos_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": pos_bv, "componentType": 5126, "count": rm.positions.len(),
            "type": "VEC3", "min": pos_min, "max": pos_max
        }));

        let norm_offset = self.bin.len();
        for &n in &rm.normals {
            let gn = zup_to_yup(n);
            let len = (gn[0] * gn[0] + gn[1] * gn[1] + gn[2] * gn[2])
                .sqrt()
                .max(1e-8);
            for c in gn {
                self.bin.extend_from_slice(&(c / len).to_le_bytes());
            }
        }
        let norm_len = self.bin.len() - norm_offset;
        let norm_bv = self.buffer_views.len();
        self.buffer_views.push(json!({
            "buffer": 0, "byteOffset": norm_offset, "byteLength": norm_len, "target": 34962
        }));
        let norm_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": norm_bv, "componentType": 5126, "count": rm.normals.len(), "type": "VEC3"
        }));

        let has_uvs = !rm.uvs.is_empty() && rm.uvs.len() == rm.positions.len();
        let uv_acc = if has_uvs {
            let uv_offset = self.bin.len();
            for &[u, v] in &rm.uvs {
                self.bin.extend_from_slice(&u.to_le_bytes());
                self.bin.extend_from_slice(&(1.0 - v).to_le_bytes());
            }
            let uv_len = self.bin.len() - uv_offset;
            let uv_bv = self.buffer_views.len();
            self.buffer_views.push(json!({
                "buffer": 0, "byteOffset": uv_offset, "byteLength": uv_len, "target": 34962
            }));
            let acc = self.accessors.len();
            self.accessors.push(json!({
                "bufferView": uv_bv, "componentType": 5126, "count": rm.uvs.len(), "type": "VEC2"
            }));
            Some(acc)
        } else {
            None
        };

        let mut primitives = Vec::new();
        let mut mat_keys: Vec<usize> = by_mat.keys().copied().collect();
        mat_keys.sort_unstable();
        for mi in mat_keys {
            let indices = &by_mat[&mi];
            let idx_offset = self.bin.len();
            for &i in indices {
                self.bin.extend_from_slice(&i.to_le_bytes());
            }
            let idx_len = self.bin.len() - idx_offset;
            let idx_bv = self.buffer_views.len();
            self.buffer_views.push(json!({
                "buffer": 0, "byteOffset": idx_offset, "byteLength": idx_len, "target": 34963
            }));
            let idx_acc = self.accessors.len();
            self.accessors.push(json!({
                "bufferView": idx_bv, "componentType": 5125, "count": indices.len(), "type": "SCALAR"
            }));
            let mat_name = materials
                .get(mi)
                .map(String::as_str)
                .unwrap_or("DefaultMat");
            let gltf_mat = self.mat_index_map.get(mat_name).copied().unwrap_or(0);
            let _ = scene;
            let mut attrs = json!({ "POSITION": pos_acc, "NORMAL": norm_acc });
            if let Some(u) = uv_acc {
                attrs["TEXCOORD_0"] = json!(u);
            }
            primitives.push(json!({
                "attributes": attrs,
                "indices": idx_acc,
                "material": gltf_mat
            }));
        }
        let mesh_idx = self.meshes.len();
        self.meshes
            .push(json!({ "name": name, "primitives": primitives }));
        Some(mesh_idx)
    }
}
