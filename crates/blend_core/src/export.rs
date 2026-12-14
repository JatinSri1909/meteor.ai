use crate::bmesh::{BMesh, VertId};
use crate::math::{Vec2, Vec3};
use crate::scene::{ObjectData, Scene, SceneObject};
use serde_json::json;
use std::collections::HashMap;

/// Converts Blender Z-up `(x, y, z)` to glTF Y-up `(x, z, -y)`.
#[inline]
fn zup_to_yup(p: [f32; 3]) -> [f32; 3] {
    [p[0], p[2], -p[1]]
}

pub fn export_glb_bytes(scene: &Scene) -> Result<Vec<u8>, String> {
    let mut bin: Vec<u8> = Vec::new();
    let mut buffer_views = Vec::new();
    let mut accessors = Vec::new();
    let mut meshes = Vec::new();
    let mut nodes = Vec::new();
    let mut scene_nodes = Vec::new();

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
            let img_offset = bin.len();
            bin.extend_from_slice(&png_bytes);
            let img_len = png_bytes.len();
            while !bin.len().is_multiple_of(4) {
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
            pbr["baseColorTexture"] = json!({ "index": tex_idx });
            // When baseColorTexture is present, baseColorFactor multiplies it; set factor to [1,1,1,alpha]
            pbr["baseColorFactor"] = json!([1.0, 1.0, 1.0, m.base_color[3]]);
        }
        let mut mat_obj = json!({
            "name": m.name,
            "pbrMetallicRoughness": pbr,
            "doubleSided": false
        });
        if m.emissive[0] > 0.0 || m.emissive[1] > 0.0 || m.emissive[2] > 0.0 {
            mat_obj["emissiveFactor"] = json!(m.emissive);
        }
        gltf_materials.push(mat_obj);
    }

    // Keep shared geometry in local space and convert node transforms to Y-up.
    let mut shared = HashMap::new();
    let basis = crate::math::Mat4::rotation_x(-std::f32::consts::FRAC_PI_2);
    for obj in &scene.data.objects {
        if !obj.visible {
            continue;
        }
        let source = match &obj.data {
            ObjectData::Instance {source} if obj.modifiers.is_empty() => source,
            _ => &obj.name,
        };
        let key = (source, &obj.materials);
        let transform = basis * scene.object_world_matrix(&obj.name) * basis.transpose();
        let matrix: Vec<f32> = transform.cols.into_iter().flatten().collect();
        if let Some(&mesh) = shared.get(&key) {
            scene_nodes.push(nodes.len());
            nodes.push(json!({"name": obj.name, "mesh":mesh, "matrix":matrix}));
            continue;
        }
        let Some(eval_bm) = scene.evaluated_mesh(&obj.name) else {
            continue;
        };
        let rm = eval_bm.to_render_mesh();
        if rm.indices.is_empty() {
            continue;
        }
        let world_mat = crate::math::Mat4::IDENTITY;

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

        // Write shared vertex attributes transformed to world Y-up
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

            primitives.push(json!({
                "attributes": {
                    "POSITION": pos_acc,
                    "NORMAL": norm_acc,
                    "TEXCOORD_0": uv_acc
                },
                "indices": idx_acc,
                "material": gltf_mat_idx
            }));
        }

        let mesh_idx = meshes.len();
        shared.insert(key,mesh_idx);
        meshes.push(json!({
            "name": obj.name,
            "primitives": primitives
        }));
        let node_idx = nodes.len();
        nodes.push(json!({
            "name": obj.name,
            "mesh": mesh_idx,
            "matrix": matrix
        }));
        scene_nodes.push(node_idx);
    }

    while !bin.len().is_multiple_of(4) {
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
