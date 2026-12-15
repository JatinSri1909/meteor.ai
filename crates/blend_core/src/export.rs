use crate::animation::{AnimationTarget, InterpolationMode};
use crate::bmesh::{BMesh, VertId};
use crate::material::AlphaMode;
use crate::math::{Mat4, Vec2, Vec3};
use crate::modifiers::Modifier;
use crate::rigging::{decompose_trs, mat4_to_quat};
use crate::scene::{LightKind, ObjectData, Scene, SceneObject};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Converts Blender Z-up `(x, y, z)` to glTF Y-up `(x, z, -y)`.
#[inline]
fn zup_to_yup(p: [f32; 3]) -> [f32; 3] {
    [p[0], p[2], -p[1]]
}

fn push_png_texture(
    png_bytes: &[u8],
    bin: &mut Vec<u8>,
    buffer_views: &mut Vec<serde_json::Value>,
    gltf_images: &mut Vec<serde_json::Value>,
    gltf_textures: &mut Vec<serde_json::Value>,
) -> usize {
    let img_offset = bin.len();
    bin.extend_from_slice(png_bytes);
    let img_len = png_bytes.len();
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let bv_idx = buffer_views.len();
    buffer_views.push(json!({
        "buffer": 0,
        "byteOffset": img_offset,
        "byteLength": img_len
    }));
    let img_idx = gltf_images.len();
    gltf_images.push(json!({
        "bufferView": bv_idx,
        "mimeType": "image/png"
    }));
    let tex_idx = gltf_textures.len();
    gltf_textures.push(json!({
        "sampler": 0,
        "source": img_idx
    }));
    tex_idx
}

fn push_f32_accessor(
    values: &[f32],
    acc_type: &str,
    min_max: Option<(&[f32], &[f32])>,
    target: Option<u32>,
    bin: &mut Vec<u8>,
    buffer_views: &mut Vec<serde_json::Value>,
    accessors: &mut Vec<serde_json::Value>,
) -> usize {
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let offset = bin.len();
    for &v in values {
        bin.extend_from_slice(&v.to_le_bytes());
    }
    let byte_len = bin.len() - offset;
    let mut bv = json!({
        "buffer": 0,
        "byteOffset": offset,
        "byteLength": byte_len
    });
    if let Some(t) = target {
        bv["target"] = json!(t);
    }
    let bv_idx = buffer_views.len();
    buffer_views.push(bv);
    let comps = match acc_type {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => 1,
    };
    let mut acc = json!({
        "bufferView": bv_idx,
        "componentType": 5126,
        "count": values.len() / comps,
        "type": acc_type
    });
    if let Some((mn, mx)) = min_max {
        acc["min"] = json!(mn);
        acc["max"] = json!(mx);
    }
    let acc_idx = accessors.len();
    accessors.push(acc);
    acc_idx
}

pub fn export_glb_bytes(scene: &Scene) -> Result<Vec<u8>, String> {
    let mut bin: Vec<u8> = Vec::new();
    let mut buffer_views = Vec::new();
    let mut accessors = Vec::new();
    let mut meshes = Vec::new();
    let mut nodes = Vec::new();
    let mut scene_nodes = Vec::new();
    let mut gltf_cameras = Vec::new();
    let mut gltf_lights = Vec::new();
    let mut gltf_skins = Vec::new();
    let mut extensions_used: Vec<String> = Vec::new();

    // Collect materials into indexed list
    let mut mat_names: Vec<String> = scene.data.materials.keys().cloned().collect();
    mat_names.sort();
    let mut mat_index_map: HashMap<String, usize> = HashMap::new();
    let mut gltf_materials = Vec::new();
    let mut gltf_images = Vec::new();
    let mut gltf_textures = Vec::new();
    let gltf_samplers = vec![json!({
        "magFilter": 9729,
        "minFilter": 9987,
        "wrapS": 10497,
        "wrapT": 10497
    })];

    for (idx, mname) in mat_names.iter().enumerate() {
        mat_index_map.insert(mname.clone(), idx);
        let m = &scene.data.materials[mname];
        let mut pbr = json!({
            "baseColorFactor": m.base_color,
            "metallicFactor": m.metallic,
            "roughnessFactor": m.roughness
        });
        if let Some(png_bytes) = m.bake_texture_png(256) {
            let tex_idx = push_png_texture(
                &png_bytes,
                &mut bin,
                &mut buffer_views,
                &mut gltf_images,
                &mut gltf_textures,
            );
            pbr["baseColorTexture"] = json!({ "index": tex_idx });
            pbr["baseColorFactor"] = json!([1.0, 1.0, 1.0, m.base_color[3]]);
        }
        let mut mat_obj = json!({
            "name": m.name,
            "pbrMetallicRoughness": pbr,
            "doubleSided": m.is_transparent()
        });
        if let Some(normal_png) = m.bake_normal_png(256) {
            let tex_idx = push_png_texture(
                &normal_png,
                &mut bin,
                &mut buffer_views,
                &mut gltf_images,
                &mut gltf_textures,
            );
            let scale = if m.normal_map.is_some() {
                m.normal_strength
            } else {
                1.0
            };
            mat_obj["normalTexture"] = json!({
                "index": tex_idx,
                "scale": scale
            });
        }
        match m.alpha_mode {
            AlphaMode::Opaque => {
                if m.base_color[3] < 0.999 {
                    mat_obj["alphaMode"] = json!("BLEND");
                }
            }
            AlphaMode::Blend => {
                mat_obj["alphaMode"] = json!("BLEND");
            }
            AlphaMode::Mask { cutoff } => {
                mat_obj["alphaMode"] = json!("MASK");
                mat_obj["alphaCutoff"] = json!(cutoff);
            }
        }
        if m.emissive[0] > 0.0 || m.emissive[1] > 0.0 || m.emissive[2] > 0.0 {
            mat_obj["emissiveFactor"] = json!(m.emissive);
        }

        let mut mat_exts = serde_json::Map::new();
        if m.transmission > 0.0 {
            mat_exts.insert(
                "KHR_materials_transmission".to_string(),
                json!({ "transmissionFactor": m.transmission }),
            );
            if !extensions_used.iter().any(|s| s == "KHR_materials_transmission") {
                extensions_used.push("KHR_materials_transmission".to_string());
            }
        }
        if m.transmission > 0.0 || (m.ior - 1.5).abs() > 1e-4 {
            mat_exts.insert("KHR_materials_ior".to_string(), json!({ "ior": m.ior }));
            if !extensions_used.iter().any(|s| s == "KHR_materials_ior") {
                extensions_used.push("KHR_materials_ior".to_string());
            }
        }
        if !mat_exts.is_empty() {
            mat_obj["extensions"] = serde_json::Value::Object(mat_exts);
        }
        if m.subsurface > 0.0 {
            mat_obj["extras"] = json!({
                "meteor_subsurface": {
                    "subsurface": m.subsurface,
                    "color": m.subsurface_color
                }
            });
        }
        gltf_materials.push(mat_obj);
    }

    let basis = Mat4::rotation_x(-std::f32::consts::FRAC_PI_2);
    let basis_inv = basis.transpose();

    struct ExportedArmatureInfo {
        arm_root_idx: usize,
        arm_world: Mat4,
        joint_nodes: Vec<usize>,
        rest_inv_mats: Vec<Mat4>,
    }

    // Track exported nodes for animation channel binding
    let mut object_node_map: HashMap<String, usize> = HashMap::new();
    let mut armature_infos: HashMap<String, ExportedArmatureInfo> = HashMap::new();
    let mut armature_order: Vec<String> = Vec::new();
    let mut skin_cache: HashMap<(String, [u32; 16]), usize> = HashMap::new();
    let mut joint_node_map: HashMap<(String, String), usize> = HashMap::new();
    let mut joint_skin_slot: HashMap<(String, String), u16> = HashMap::new();
    let mut bone_local_rest_zup: HashMap<(String, String), Mat4> = HashMap::new();

    // Pass 1: Export Armatures (joint node hierarchies including evaluated IK/constraints)
    for obj in &scene.data.objects {
        if !obj.visible {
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
        let arm_root_idx = nodes.len();
        nodes.push(json!({
            "name": obj.name,
            "translation": at,
            "rotation": aq,
            "scale": ascl,
            "children": []
        }));
        scene_nodes.push(arm_root_idx);
        object_node_map.insert(obj.name.clone(), arm_root_idx);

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
            bone_local_rest_zup.insert((obj.name.clone(), bone.name.clone()), local_rest);

            let parent_pose_inv = bone
                .parent
                .as_deref()
                .and_then(|p| pose_mats.get(p))
                .and_then(|m| m.inverse())
                .unwrap_or(Mat4::IDENTITY);
            let local_pose_zup = parent_pose_inv * pose_m;
            let local_yup = basis * local_pose_zup * basis_inv;
            let (jt, jq, js) = decompose_trs(&local_yup);

            let jnode_idx = nodes.len();
            nodes.push(json!({
                "name": bone.name,
                "translation": jt,
                "rotation": jq,
                "scale": js
            }));

            let parent_node_idx = bone
                .parent
                .as_ref()
                .and_then(|p| joint_node_map.get(&(obj.name.clone(), p.clone())).copied())
                .unwrap_or(arm_root_idx);
            if let Some(ch) = nodes[parent_node_idx]
                .as_object_mut()
                .unwrap()
                .entry("children")
                .or_insert_with(|| json!([]))
                .as_array_mut()
            {
                ch.push(json!(jnode_idx));
            }

            joint_node_map.insert((obj.name.clone(), bone.name.clone()), jnode_idx);
            joint_skin_slot.insert((obj.name.clone(), bone.name.clone()), slot as u16);
            joint_nodes.push(jnode_idx);
            rest_inv_mats.push(rest_m.inverse().unwrap_or(Mat4::IDENTITY));
        }

        armature_infos.insert(
            obj.name.clone(),
            ExportedArmatureInfo {
                arm_root_idx,
                arm_world,
                joint_nodes,
                rest_inv_mats,
            },
        );
        armature_order.push(obj.name.clone());
    }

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
        if !obj.visible {
            continue;
        }

        match &obj.data {
            ObjectData::Armature { .. } => continue,
            ObjectData::Camera {
                fov_deg,
                ortho_height,
                near,
                far,
                target,
            } => {
                let cam_idx = gltf_cameras.len();
                let znear = near.max(0.001);
                let zfar = far.max(znear + 1.0);
                if let Some(h) = ortho_height {
                    gltf_cameras.push(json!({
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
                    gltf_cameras.push(json!({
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
                    let up = if dir.z.abs() > 0.999 { Vec3::Y } else { Vec3::Z };
                    Mat4::look_at_rh(eye, aim, up).inverse().unwrap_or(wm)
                } else {
                    scene.object_world_matrix(&obj.name)
                };
                let transform = basis * world_zup;
                let node_idx = nodes.len();
                if animated_objects.contains(&obj.name) {
                    let (t, q, s) = decompose_trs(&transform);
                    nodes.push(json!({
                        "name": obj.name,
                        "camera": cam_idx,
                        "translation": t,
                        "rotation": q,
                        "scale": s
                    }));
                } else {
                    let matrix: Vec<f32> = transform.cols.into_iter().flatten().collect();
                    nodes.push(json!({
                        "name": obj.name,
                        "camera": cam_idx,
                        "matrix": matrix
                    }));
                }
                scene_nodes.push(node_idx);
                object_node_map.insert(obj.name.clone(), node_idx);
                continue;
            }
            ObjectData::Light {
                light_kind,
                color,
                energy,
                size,
                size_y,
            } => {
                if !extensions_used.iter().any(|s| s == "KHR_lights_punctual") {
                    extensions_used.push("KHR_lights_punctual".to_string());
                }
                let light_idx = gltf_lights.len();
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
                gltf_lights.push(light_json);
                let transform = basis * scene.object_world_matrix(&obj.name);
                let matrix: Vec<f32> = transform.cols.into_iter().flatten().collect();
                let node_idx = nodes.len();
                nodes.push(json!({
                    "name": obj.name,
                    "matrix": matrix,
                    "extensions": {
                        "KHR_lights_punctual": { "light": light_idx }
                    }
                }));
                scene_nodes.push(node_idx);
                object_node_map.insert(obj.name.clone(), node_idx);
                continue;
            }
            _ => {}
        }

        // Check if this mesh is bound to an exported armature skin
        let bound_armature: Option<String> = obj.modifiers.iter().find_map(|m| match m {
            Modifier::Armature {
                armature,
                enabled: true,
            } if armature_infos.contains_key(armature) => Some(armature.clone()),
            _ => None,
        });
        let has_shape_keys = matches!(&obj.data, ObjectData::Mesh { mesh } if !mesh.shape_keys.is_empty());

        let source = match &obj.data {
            ObjectData::Instance { source } if obj.modifiers.is_empty() => source,
            _ => &obj.name,
        };
        let key = (source, &obj.materials);
        let transform = basis * scene.object_world_matrix(&obj.name) * basis_inv;
        if bound_armature.is_none() && !has_shape_keys {
            if let Some(&mesh) = shared.get(&key) {
                let node_idx = nodes.len();
                scene_nodes.push(node_idx);
                if animated_objects.contains(&obj.name) {
                    let (t, q, s) = decompose_trs(&transform);
                    nodes.push(json!({"name": obj.name, "mesh": mesh, "translation": t, "rotation": q, "scale": s}));
                } else {
                    let matrix: Vec<f32> = transform.cols.into_iter().flatten().collect();
                    nodes.push(json!({"name": obj.name, "mesh": mesh, "matrix": matrix}));
                }
                object_node_map.insert(obj.name.clone(), node_idx);
                continue;
            }
        }

        // For skinned or morph-target meshes, export rest-pose base geometry so glTF applies skin/targets dynamically
        let eval_bm = if (bound_armature.is_some() || has_shape_keys)
            && matches!(&obj.data, ObjectData::Mesh { .. })
        {
            let ObjectData::Mesh { mesh } = &obj.data else {
                unreachable!()
            };
            let mut m = mesh.clone();
            m.rebuild_caches();
            m
        } else {
            let Some(m) = scene.evaluated_mesh(&obj.name) else {
                continue;
            };
            m
        };

        let rm = eval_bm.to_render_mesh();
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
        let pos_offset = bin.len();
        for &p in &rm.positions {
            let wp = world_mat.transform_point(Vec3::from_array(p)).to_array();
            let gp = zup_to_yup(wp);
            for k in 0..3 {
                pos_min[k] = pos_min[k].min(gp[k]);
                pos_max[k] = pos_max[k].max(gp[k]);
                bin.extend_from_slice(&gp[k].to_le_bytes());
            }
        }
        let pos_len = bin.len() - pos_offset;
        let pos_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": pos_offset,
            "byteLength": pos_len,
            "target": 34962
        }));
        let pos_acc = accessors.len();
        accessors.push(json!({
            "bufferView": pos_bv,
            "componentType": 5126,
            "count": rm.positions.len(),
            "type": "VEC3",
            "min": pos_min,
            "max": pos_max
        }));

        let norm_offset = bin.len();
        for &n in &rm.normals {
            let wn = world_mat.transform_normal(Vec3::from_array(n)).to_array();
            let gn = zup_to_yup(wn);
            for val in gn {
                bin.extend_from_slice(&val.to_le_bytes());
            }
        }
        let norm_len = bin.len() - norm_offset;
        let norm_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": norm_offset,
            "byteLength": norm_len,
            "target": 34962
        }));
        let norm_acc = accessors.len();
        accessors.push(json!({
            "bufferView": norm_bv,
            "componentType": 5126,
            "count": rm.normals.len(),
            "type": "VEC3"
        }));

        let uv_offset = bin.len();
        for &uv in &rm.uvs {
            bin.extend_from_slice(&uv[0].to_le_bytes());
            bin.extend_from_slice(&(1.0 - uv[1]).to_le_bytes());
        }
        let uv_len = bin.len() - uv_offset;
        let uv_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": uv_offset,
            "byteLength": uv_len,
            "target": 34962
        }));
        let uv_acc = accessors.len();
        accessors.push(json!({
            "bufferView": uv_bv,
            "componentType": 5126,
            "count": rm.uvs.len(),
            "type": "VEC2"
        }));

        // Optional skinning attributes: JOINTS_0 (VEC4 u16) + WEIGHTS_0 (VEC4 f32)
        let skin_attrs: Option<(usize, usize)> = if let Some(ref arm_name) = bound_armature {
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            let j_offset = bin.len();
            let mut weights_buf: Vec<f32> = Vec::with_capacity(rm.positions.len() * 4);
            for vi in 0..rm.positions.len() {
                let vid_raw = rm.source_vert_ids.get(vi).copied().unwrap_or(0);
                let mut pairs: Vec<(u16, f32)> = Vec::new();
                if let Some(Some(v)) = eval_bm.verts.get(vid_raw as usize) {
                    for (bname, &w) in &v.weights {
                        if w > 1e-6 {
                            if let Some(&slot) =
                                joint_skin_slot.get(&(arm_name.clone(), bname.clone()))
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
                    bin.extend_from_slice(&j.to_le_bytes());
                }
                weights_buf.extend_from_slice(&w4);
            }
            let j_len = bin.len() - j_offset;
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            let j_bv = buffer_views.len();
            buffer_views.push(json!({
                "buffer": 0,
                "byteOffset": j_offset,
                "byteLength": j_len,
                "target": 34962
            }));
            let j_acc = accessors.len();
            accessors.push(json!({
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
                &mut bin,
                &mut buffer_views,
                &mut accessors,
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
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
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
            let idx_offset = bin.len();
            for &i in idx_list {
                bin.extend_from_slice(&i.to_le_bytes());
            }
            let idx_len = bin.len() - idx_offset;
            let idx_bv = buffer_views.len();
            buffer_views.push(json!({
                "buffer": 0,
                "byteOffset": idx_offset,
                "byteLength": idx_len,
                "target": 34963
            }));
            let idx_acc = accessors.len();
            accessors.push(json!({
                "bufferView": idx_bv,
                "componentType": 5125,
                "count": idx_list.len(),
                "type": "SCALAR"
            }));

            let mat_name = obj
                .materials
                .get(slot_idx)
                .map(|s| s.as_str())
                .unwrap_or("DefaultMat");
            let gltf_mat_idx = mat_index_map.get(mat_name).copied().unwrap_or(0);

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

        let mesh_idx = meshes.len();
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
        meshes.push(mesh_json);

        let node_idx = nodes.len();
        let mut node_json = if bound_armature.is_some() {
            // Per glTF 2.0 spec, the mesh node's transform is ignored for skinned meshes;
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
            if let Some(arm_info) = armature_infos.get(arm_name) {
                let mesh_world = scene.object_world_matrix(&obj.name);
                let rel_xf = arm_info.arm_world.inverse().unwrap_or(Mat4::IDENTITY) * mesh_world;
                let mut key_bits = [0u32; 16];
                for c in 0..4 {
                    for r in 0..4 {
                        let v = if rel_xf.cols[c][r] == 0.0 { 0.0 } else { rel_xf.cols[c][r] };
                        key_bits[c * 4 + r] = v.to_bits();
                    }
                }
                let skin_idx = if let Some(&cached) = skin_cache.get(&(arm_name.clone(), key_bits)) {
                    cached
                } else {
                    let mut ibm_floats = Vec::with_capacity(arm_info.rest_inv_mats.len() * 16);
                    for rest_inv in &arm_info.rest_inv_mats {
                        let inv_bind_zup = *rest_inv * rel_xf;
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
                        &mut bin,
                        &mut buffer_views,
                        &mut accessors,
                    );
                    let idx = gltf_skins.len();
                    gltf_skins.push(json!({
                        "name": arm_name,
                        "inverseBindMatrices": ibm_acc,
                        "joints": arm_info.joint_nodes,
                        "skeleton": arm_info.arm_root_idx
                    }));
                    skin_cache.insert((arm_name.clone(), key_bits), idx);
                    idx
                };
                node_json["skin"] = json!(skin_idx);
            }
        }
        nodes.push(node_json);
        scene_nodes.push(node_idx);
        object_node_map.insert(obj.name.clone(), node_idx);
    }

    // Ensure unreferenced armatures still emit their rest skin
    for arm_name in &armature_order {
        let has_skin = skin_cache.keys().any(|(n, _)| n == arm_name);
        if !has_skin {
            if let Some(arm_info) = armature_infos.get(arm_name) {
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
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                gltf_skins.push(json!({
                    "name": arm_name,
                    "inverseBindMatrices": ibm_acc,
                    "joints": arm_info.joint_nodes,
                    "skeleton": arm_info.arm_root_idx
                }));
            }
        }
    }

    // Pass 3: Export Timeline Animations (glTF 2.0 animations[])
    let mut anim_channels: Vec<serde_json::Value> = Vec::new();
    let mut anim_samplers: Vec<serde_json::Value> = Vec::new();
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
    let build_sample_frames = |keyframes: &[crate::animation::Keyframe], is_step: bool| -> Vec<f32> {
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
    let mut shape_key_tracks_by_obj: BTreeMap<String, Vec<&crate::animation::AnimationTrack>> =
        BTreeMap::new();
    let mut bone_tracks_by_armature: BTreeMap<String, Vec<&crate::animation::AnimationTrack>> =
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

        match &track.target {
            AnimationTarget::ObjectLocation { object } => {
                let Some(&node_idx) = object_node_map.get(object) else {
                    continue;
                };
                let mut out_vals = Vec::with_capacity(sample_frames.len() * 3);
                for &f in &sample_frames {
                    let v = track.evaluate(f).unwrap_or_default();
                    out_vals.extend_from_slice(&zup_to_yup(vec3_or(&v, [0.0, 0.0, 0.0])));
                }
                let in_acc = push_f32_accessor(
                    &times,
                    "SCALAR",
                    Some((&[t_min], &[t_max])),
                    None,
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                let out_acc = push_f32_accessor(
                    &out_vals,
                    "VEC3",
                    None,
                    None,
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                let s_idx = anim_samplers.len();
                anim_samplers.push(json!({ "input": in_acc, "output": out_acc, "interpolation": interp }));
                anim_channels.push(json!({
                    "sampler": s_idx,
                    "target": { "node": node_idx, "path": "translation" }
                }));
            }
            AnimationTarget::ObjectRotation { object } => {
                let Some(&node_idx) = object_node_map.get(object) else {
                    continue;
                };
                let mut out_vals = Vec::with_capacity(sample_frames.len() * 4);
                let mut prev_q: Option<[f32; 4]> = None;
                for &f in &sample_frames {
                    let v = track.evaluate(f).unwrap_or_default();
                    let r = vec3_or(&v, [0.0, 0.0, 0.0]);
                    let r_zup = Mat4::from_euler_xyz_deg(Vec3::new(r[0], r[1], r[2]));
                    let r_yup = basis * r_zup * basis_inv;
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
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                let out_acc = push_f32_accessor(
                    &out_vals,
                    "VEC4",
                    None,
                    None,
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                let s_idx = anim_samplers.len();
                anim_samplers.push(json!({ "input": in_acc, "output": out_acc, "interpolation": interp }));
                anim_channels.push(json!({
                    "sampler": s_idx,
                    "target": { "node": node_idx, "path": "rotation" }
                }));
            }
            AnimationTarget::ObjectScale { object } => {
                let Some(&node_idx) = object_node_map.get(object) else {
                    continue;
                };
                let mut out_vals = Vec::with_capacity(sample_frames.len() * 3);
                for &f in &sample_frames {
                    let v = track.evaluate(f).unwrap_or_default();
                    let s = vec3_or(&v, [1.0, 1.0, 1.0]);
                    out_vals.extend_from_slice(&[s[0], s[2], s[1]]);
                }
                let in_acc = push_f32_accessor(
                    &times,
                    "SCALAR",
                    Some((&[t_min], &[t_max])),
                    None,
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                let out_acc = push_f32_accessor(
                    &out_vals,
                    "VEC3",
                    None,
                    None,
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                let s_idx = anim_samplers.len();
                anim_samplers.push(json!({ "input": in_acc, "output": out_acc, "interpolation": interp }));
                anim_channels.push(json!({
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
                crate::rigging::BoneConstraint::CopyRotation { enabled, .. }
                | crate::rigging::BoneConstraint::LimitRotation { enabled, .. }
                | crate::rigging::BoneConstraint::TrackTo { enabled, .. }
                | crate::rigging::BoneConstraint::Ik { enabled, .. } => *enabled,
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
                        let dot01 = q0[0] * q1[0] + q0[1] * q1[1] + q0[2] * q1[2] + q0[3] * q1[3];
                        let sign = if dot01 < 0.0 { -1.0 } else { 1.0 };
                        let qh = [
                            q0[0] + sign * q1[0],
                            q0[1] + sign * q1[1],
                            q0[2] + sign * q1[2],
                            q0[3] + sign * q1[3],
                        ];
                        let qh_len = (qh[0] * qh[0] + qh[1] * qh[1] + qh[2] * qh[2] + qh[3] * qh[3])
                            .sqrt()
                            .max(1e-8);
                        let dot_m = ((qh[0] * qm[0] + qh[1] * qm[1] + qh[2] * qm[2] + qh[3] * qm[3])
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

        let mut bone_t_samples: Vec<Vec<f32>> = vec![Vec::with_capacity(sample_frames.len() * 3); n_bones];
        let mut bone_q_samples: Vec<Vec<f32>> = vec![Vec::with_capacity(sample_frames.len() * 4); n_bones];
        let mut bone_s_samples: Vec<Vec<f32>> = vec![Vec::with_capacity(sample_frames.len() * 3); n_bones];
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
            &mut bin,
            &mut buffer_views,
            &mut accessors,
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
            let Some(&node_idx) = joint_node_map.get(&(arm_name.clone(), bone_name.clone())) else {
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
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                let s_idx = anim_samplers.len();
                anim_samplers.push(json!({ "input": in_acc, "output": out_acc, "interpolation": interp }));
                anim_channels.push(json!({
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
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                let s_idx = anim_samplers.len();
                anim_samplers.push(json!({ "input": in_acc, "output": out_acc, "interpolation": interp }));
                anim_channels.push(json!({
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
                    &mut bin,
                    &mut buffer_views,
                    &mut accessors,
                );
                let s_idx = anim_samplers.len();
                anim_samplers.push(json!({ "input": in_acc, "output": out_acc, "interpolation": interp }));
                anim_channels.push(json!({
                    "sampler": s_idx,
                    "target": { "node": node_idx, "path": "scale" }
                }));
            }
        }
    }

    // Export combined morph target weight channels
    for (obj_name, tracks) in shape_key_tracks_by_obj {
        let Some(&node_idx) = object_node_map.get(&obj_name) else {
            continue;
        };
        let Some(ObjectData::Mesh { mesh }) = scene.find_object(&obj_name).map(|o| &o.data) else {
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
            &mut bin,
            &mut buffer_views,
            &mut accessors,
        );
        let out_acc = push_f32_accessor(
            &weights_out,
            "SCALAR",
            None,
            None,
            &mut bin,
            &mut buffer_views,
            &mut accessors,
        );
        let s_idx = anim_samplers.len();
        let morph_interp = if all_constant { "STEP" } else { "LINEAR" };
        anim_samplers.push(json!({ "input": in_acc, "output": out_acc, "interpolation": morph_interp }));
        anim_channels.push(json!({
            "sampler": s_idx,
            "target": { "node": node_idx, "path": "weights" }
        }));
    }

    while bin.len() % 4 != 0 {
        bin.push(0);
    }

    let mut gltf_json = json!({
        "asset": {
            "version": "2.0",
            "generator": "ai-native-blender"
        },
        "scene": 0,
        "scenes": [{ "nodes": scene_nodes }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": gltf_materials,
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": buffer_views,
        "accessors": accessors
    });
    if !gltf_textures.is_empty() {
        gltf_json["images"] = json!(gltf_images);
        gltf_json["textures"] = json!(gltf_textures);
        gltf_json["samplers"] = json!(gltf_samplers);
    }
    if !gltf_cameras.is_empty() {
        gltf_json["cameras"] = json!(gltf_cameras);
    }
    if !gltf_skins.is_empty() {
        gltf_json["skins"] = json!(gltf_skins);
    }
    if !anim_channels.is_empty() {
        gltf_json["animations"] = json!([{
            "name": "SceneAnimation",
            "channels": anim_channels,
            "samplers": anim_samplers
        }]);
    }
    if !gltf_lights.is_empty() {
        gltf_json["extensions"] = json!({
            "KHR_lights_punctual": {
                "lights": gltf_lights
            }
        });
    }
    if !extensions_used.is_empty() {
        extensions_used.sort();
        extensions_used.dedup();
        gltf_json["extensionsUsed"] = json!(extensions_used);
    }

    let mut json_bytes = serde_json::to_vec(&gltf_json).map_err(|e| e.to_string())?;
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total_len);
    // GLB Header
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    // JSON Chunk
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    // BIN Chunk
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E4942u32.to_le_bytes());
    out.extend_from_slice(&bin);
    Ok(out)
}

pub fn export_obj_string(scene: &Scene) -> String {
    let mut out = String::from("# Exported by ai-native-blender\n");
    let mut v_offset = 1usize;
    let mut vt_offset = 1usize;
    let mut vn_offset = 1usize;

    for obj in &scene.data.objects {
        if !obj.visible {
            continue;
        }
        let Some(eval_bm) = scene.evaluated_mesh(&obj.name) else {
            continue;
        };
        let world_mat = scene.object_world_matrix(&obj.name);
        out.push_str(&format!("o {}\n", obj.name));

        let mut vert_map: HashMap<VertId, usize> = HashMap::new();
        for vid in eval_bm.vert_ids() {
            let p = world_mat.transform_point(eval_bm.vert(vid).unwrap().pos);
            out.push_str(&format!("v {:.6} {:.6} {:.6}\n", p.x, p.y, p.z));
            vert_map.insert(vid, v_offset);
            v_offset += 1;
        }

        for fid in eval_bm.face_ids() {
            let f = eval_bm.face(fid).unwrap();
            let fv = eval_bm.face_verts(fid);
            let fuv = eval_bm.face_uvs(fid);
            let fn_w = world_mat.transform_normal(f.normal);

            for uv in &fuv {
                out.push_str(&format!("vt {:.6} {:.6}\n", uv.x, uv.y));
            }
            if f.smooth {
                for &vid in &fv {
                    let vn = world_mat.transform_normal(eval_bm.vert(vid).unwrap().normal);
                    out.push_str(&format!("vn {:.6} {:.6} {:.6}\n", vn.x, vn.y, vn.z));
                }
            } else {
                out.push_str(&format!("vn {:.6} {:.6} {:.6}\n", fn_w.x, fn_w.y, fn_w.z));
            }

            out.push('f');
            for (i, &vid) in fv.iter().enumerate() {
                let vi = vert_map[&vid];
                let vti = vt_offset + i;
                let vni = if f.smooth { vn_offset + i } else { vn_offset };
                out.push_str(&format!(" {}/{}/{}", vi, vti, vni));
            }
            out.push('\n');
            vt_offset += fv.len();
            vn_offset += if f.smooth { fv.len() } else { 1 };
        }
    }
    out
}

pub fn import_obj_into_scene(
    scene: &mut Scene,
    obj_text: &str,
    default_name: &str,
) -> Result<Vec<String>, String> {
    scene.push_undo("import_obj");
    let mut positions: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<Vec2> = Vec::new();
    let mut current_name = default_name.to_string();
    let mut current_bm = BMesh::new();
    let mut v_remap: HashMap<usize, VertId> = HashMap::new();
    let mut created = Vec::new();

    let flush_obj = |scene: &mut Scene,
                     name: &str,
                     bm: &mut BMesh,
                     remap: &mut HashMap<usize, VertId>,
                     created: &mut Vec<String>| {
        if !bm.face_ids().is_empty() || !bm.vert_ids().is_empty() {
            bm.recompute_normals();
            let uname = scene.unique_name(name);
            scene.data.objects.push(SceneObject {
                name: uname.clone(),
                data: ObjectData::Mesh {
                    mesh: std::mem::take(bm),
                },
                parent: None,
                location: [0.0, 0.0, 0.0],
                rotation_deg: [0.0, 0.0, 0.0],
                scale: [1.0, 1.0, 1.0],
                visible: true,
                modifiers: Vec::new(),
                materials: vec!["DefaultMat".to_string()],
            });
            remap.clear();
            created.push(uname);
        }
    };

    for raw_line in obj_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else { continue };
        match tag {
            "o" | "g" => {
                if !current_bm.face_ids().is_empty() {
                    flush_obj(
                        scene,
                        &current_name,
                        &mut current_bm,
                        &mut v_remap,
                        &mut created,
                    );
                }
                if let Some(n) = parts.next() {
                    current_name = n.to_string();
                }
            }
            "v" => {
                let coords: Vec<f32> = parts.filter_map(|s| s.parse::<f32>().ok()).collect();
                if coords.len() >= 3 {
                    positions.push(Vec3::new(coords[0], coords[1], coords[2]));
                }
            }
            "vt" => {
                let coords: Vec<f32> = parts.filter_map(|s| s.parse::<f32>().ok()).collect();
                if coords.len() >= 2 {
                    uvs.push(Vec2::new(coords[0], coords[1]));
                }
            }
            "f" => {
                let mut f_verts = Vec::new();
                let mut f_uvs = Vec::new();
                for tok in parts {
                    let comps: Vec<&str> = tok.split('/').collect();
                    if let Ok(vi_raw) = comps[0].parse::<isize>() {
                        let vi = if vi_raw > 0 {
                            (vi_raw - 1) as usize
                        } else {
                            (positions.len() as isize + vi_raw) as usize
                        };
                        if let Some(&pos) = positions.get(vi) {
                            let bmv = *v_remap
                                .entry(vi)
                                .or_insert_with(|| current_bm.add_vert(pos));
                            f_verts.push(bmv);

                            let uv = comps
                                .get(1)
                                .and_then(|s| s.parse::<isize>().ok())
                                .and_then(|ti_raw| {
                                    let ti = if ti_raw > 0 {
                                        (ti_raw - 1) as usize
                                    } else {
                                        (uvs.len() as isize + ti_raw) as usize
                                    };
                                    uvs.get(ti).copied()
                                })
                                .unwrap_or(Vec2::ZERO);
                            f_uvs.push(uv);
                        }
                    }
                }
                if f_verts.len() >= 3 {
                    let _ = current_bm.add_face_with_uvs(&f_verts, &f_uvs, 0, false);
                }
            }
            _ => {}
        }
    }

    flush_obj(
        scene,
        &current_name,
        &mut current_bm,
        &mut v_remap,
        &mut created,
    );
    if let Some(last) = created.last() {
        scene.data.active_object = Some(last.clone());
    }
    Ok(created)
}
