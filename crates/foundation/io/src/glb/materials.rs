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

        let mut used_tex_transform = false;
        let tex_info = |tex_idx: usize,
                        cfg: assets::material::TextureSlotConfig,
                        used_tt: &mut bool|
         -> serde_json::Value {
            let mut info = json!({ "index": tex_idx });
            let has_scale =
                (cfg.uv_scale[0] - 1.0).abs() > 1e-6 || (cfg.uv_scale[1] - 1.0).abs() > 1e-6;
            let has_offset = cfg.uv_offset[0].abs() > 1e-6 || cfg.uv_offset[1].abs() > 1e-6;
            if has_scale || has_offset {
                *used_tt = true;
                let gltf_oy = 1.0 - cfg.uv_scale[1] - cfg.uv_offset[1];
                info["extensions"] = json!({
                    "KHR_texture_transform": {
                        "scale": cfg.uv_scale,
                        "offset": [cfg.uv_offset[0], gltf_oy]
                    }
                });
            }
            info
        };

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
                let color_cfg = m.slot_config(assets::material::TextureSlot::Color);
                pbr["baseColorTexture"] = tex_info(tex_idx, color_cfg, &mut used_tex_transform);
                let cm = color_cfg.color_multiplier.unwrap_or([1.0, 1.0, 1.0]);
                let mult = color_cfg.multiplier.unwrap_or(1.0);
                pbr["baseColorFactor"] =
                    json!([cm[0] * mult, cm[1] * mult, cm[2] * mult, m.base_color[3]]);
            }
            let orm_idx = m.bake_orm_png(256).map(|orm_png| {
                push_png_texture(
                    &orm_png,
                    &mut self.bin,
                    &mut self.buffer_views,
                    &mut self.gltf_images,
                    &mut self.gltf_textures,
                )
            });
            if let Some(tex_idx) = orm_idx {
                if m.roughness_map.is_some() || m.metallic_map.is_some() {
                    pbr["metallicRoughnessTexture"] = json!({ "index": tex_idx });
                    pbr["roughnessFactor"] = json!(1.0);
                    pbr["metallicFactor"] = json!(1.0);
                }
            }
            let mut mat_obj = json!({
                "name": m.name,
                "pbrMetallicRoughness": pbr,
                "doubleSided": m.is_transparent()
            });
            if let Some(tex_idx) = orm_idx {
                if m.ao_map.is_some() {
                    mat_obj["occlusionTexture"] = json!({
                        "index": tex_idx,
                        "strength": 1.0
                    });
                }
            }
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
            if let Some(em_png) = m.bake_emissive_png(256) {
                let tex_idx = push_png_texture(
                    &em_png,
                    &mut self.bin,
                    &mut self.buffer_views,
                    &mut self.gltf_images,
                    &mut self.gltf_textures,
                );
                mat_obj["emissiveTexture"] = json!({ "index": tex_idx });
                mat_obj["emissiveFactor"] = json!([1.0, 1.0, 1.0]);
            } else if m.emissive[0] > 0.0 || m.emissive[1] > 0.0 || m.emissive[2] > 0.0 {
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
        if used_tex_transform
            && !self
                .extensions_used
                .iter()
                .any(|s| s == "KHR_texture_transform")
        {
            self.extensions_used
                .push("KHR_texture_transform".to_string());
        }
    }
}
