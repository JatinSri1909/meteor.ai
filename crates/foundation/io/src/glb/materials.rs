use super::*;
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

impl Writer {
    pub(super) fn materials(&mut self, scene: &Scene) {
        // Collect materials into indexed list
        let mut mat_names: Vec<String> = scene.data.materials.keys().cloned().collect();
        mat_names.sort();

        for (idx, mname) in mat_names.iter().enumerate() {
            self.mat_index_map.insert(mname.clone(), idx);
            let m = &scene.data.materials[mname];
            let mut pbr = json!({
                "baseColorFactor": m.base_color,
                "metallicFactor": m.metallic,
                "roughnessFactor": m.roughness
            });
            if let Some(png_bytes) = m.bake_texture_png(256) {
                let tex_idx = push_png_texture(
                    &png_bytes,
                    &mut self.bin,
                    &mut self.buffer_views,
                    &mut self.gltf_images,
                    &mut self.gltf_textures,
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
                    &mut self.bin,
                    &mut self.buffer_views,
                    &mut self.gltf_images,
                    &mut self.gltf_textures,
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
                if !self
                    .extensions_used
                    .iter()
                    .any(|s| s == "KHR_materials_transmission")
                {
                    self.extensions_used
                        .push("KHR_materials_transmission".to_string());
                }
            }
            if m.transmission > 0.0 || (m.ior - 1.5).abs() > 1e-4 {
                mat_exts.insert("KHR_materials_ior".to_string(), json!({ "ior": m.ior }));
                if !self
                    .extensions_used
                    .iter()
                    .any(|s| s == "KHR_materials_ior")
                {
                    self.extensions_used.push("KHR_materials_ior".to_string());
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
            self.gltf_materials.push(mat_obj);
        }
    }
}
