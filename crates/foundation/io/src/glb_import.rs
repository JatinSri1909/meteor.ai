mod motion;
use assets::material::{
    AlphaMode, Material, ProceduralTexture, TextureChannel, TextureSlot, TextureSlotConfig,
};
use gltf::{buffer, camera::Projection, image as gltf_image, mesh::Mode};
use math::{Mat4, Vec2, Vec3};
use mesh::bmesh::BMesh;
use scene::{LightKind, ObjectData, Scene, SceneObject};
use std::collections::HashMap;

pub fn import_glb_into_scene(
    scene: &mut Scene,
    bytes: &[u8],
) -> Result<(Vec<String>, Vec<String>), String> {
    let gltf = gltf::Gltf::from_slice(bytes).map_err(|e| e.to_string())?;
    let bin = gltf
        .blob
        .as_deref()
        .ok_or("GLB is missing its binary chunk")?;
    for buffer in gltf.buffers() {
        if !matches!(buffer.source(), buffer::Source::Bin) || buffer.length() > bin.len() {
            return Err("GLB must contain all geometry in its binary chunk".into());
        }
    }
    for view in gltf.views() {
        if view.offset().saturating_add(view.length()) > view.buffer().length() {
            return Err("GLB buffer view exceeds its buffer".into());
        }
    }

    let mut warnings = Vec::new();

    let mut stage = Scene::new();
    // Seed names only. The import is committed after every node and image validates.
    stage.data.objects = scene.data.objects.clone();
    stage.data.materials = scene.data.materials.clone();
    stage.data.animation = scene.data.animation.clone();
    let first = stage.data.objects.len();
    let mut lights = Vec::new();
    if let Some(ext) = gltf.document.as_json().extensions.as_ref() {
        if let Some(arr) = ext
            .others
            .get("KHR_lights_punctual")
            .and_then(|v| v.get("lights"))
            .and_then(|v| v.as_array())
        {
            for item in arr {
                let ltype = item.get("type").and_then(|v| v.as_str()).unwrap_or("point");
                let extras = item.get("extras");
                let kind = if ltype == "directional" {
                    LightKind::Sun
                } else if extras
                    .and_then(|e| e.get("meteor_light_kind"))
                    .and_then(|v| v.as_str())
                    == Some("area")
                {
                    LightKind::Area
                } else {
                    LightKind::Point
                };
                let color = item
                    .get("color")
                    .and_then(|v| v.as_array())
                    .and_then(|a| {
                        Some([
                            a.first()?.as_f64()? as f32,
                            a.get(1)?.as_f64()? as f32,
                            a.get(2)?.as_f64()? as f32,
                        ])
                    })
                    .unwrap_or([1.0, 1.0, 1.0]);
                let energy = item
                    .get("intensity")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0) as f32;
                let size = extras
                    .and_then(|e| e.get("size"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0) as f32;
                let size_y = extras
                    .and_then(|e| e.get("size_y"))
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32);
                lights.push(ImportedLight {
                    kind,
                    color,
                    energy,
                    size,
                    size_y,
                });
            }
        }
    }

    let mut importer = Importer {
        scene: &mut stage,
        bin,
        materials: HashMap::new(),
        images: HashMap::new(),
        lights,
        warnings: &mut warnings,
        node_names: HashMap::new(),
        skin_names: HashMap::new(),
    };
    let root = gltf
        .default_scene()
        .or_else(|| gltf.scenes().next())
        .ok_or("GLB has no scene")?;
    for node in root.nodes() {
        importer.node(node, None, Mat4::IDENTITY, 0)?;
    }
    importer.motion(&gltf)?;
    let imported = stage.data.objects.split_off(first);
    if !imported
        .iter()
        .any(|o| matches!(o.data, ObjectData::Mesh { .. }))
    {
        return Err("GLB has no supported triangle meshes".into());
    }
    let names: Vec<_> = imported.iter().map(|o| o.name.clone()).collect();
    let active = imported
        .iter()
        .rev()
        .find(|o| matches!(o.data, ObjectData::Mesh { .. }));
    scene.data.active_object = active.map(|o| o.name.clone());
    scene.data.materials = stage.data.materials;
    scene.data.animation = stage.data.animation;
    scene.data.objects.extend(imported);
    Ok((names, warnings))
}

struct ImportedLight {
    kind: LightKind,
    color: [f32; 3],
    energy: f32,
    size: f32,
    size_y: Option<f32>,
}

struct Importer<'a> {
    scene: &'a mut Scene,
    bin: &'a [u8],
    materials: HashMap<usize, String>,
    images: HashMap<usize, ProceduralTexture>,
    lights: Vec<ImportedLight>,
    warnings: &'a mut Vec<String>,
    node_names: HashMap<usize, String>,
    skin_names: HashMap<usize, String>,
}

fn z_up([x, y, z]: [f32; 3]) -> [f32; 3] {
    [x, -z, y]
}

impl Importer<'_> {
    fn node(
        &mut self,
        node: gltf::Node<'_>,
        parent: Option<String>,
        parent_glb_world: Mat4,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 256 {
            return Err("GLB node hierarchy exceeds 256 levels".into());
        }
        let fallback = format!("GLB Node {}", node.index());
        let name = self.scene.unique_name(node.name().unwrap_or(&fallback));
        self.node_names.insert(node.index(), name.clone());

        let m = node.transform().matrix();
        let m_yup = Mat4::from_cols(m[0], m[1], m[2], m[3]);
        let node_glb_world = parent_glb_world * m_yup;
        let yup_to_zup = Mat4::rotation_x(std::f32::consts::FRAC_PI_2);
        let yup_to_zup_inv = yup_to_zup.transpose();
        let parent_zup_world = parent
            .as_deref()
            .map(|p| self.scene.object_world_matrix(p))
            .unwrap_or(Mat4::IDENTITY);
        let parent_zup_inv = parent_zup_world.inverse().unwrap_or(Mat4::IDENTITY);

        let (location, quaternion, [sx, sy, sz]) = node.transform().decomposed();
        let fallback_loc = z_up(location);
        let fallback_rot = motion::rotation(quaternion);
        let fallback_scale = [sx, sz, sy];

        let mut mesh_data = None;
        let mut slots = Vec::new();
        if let Some(source) = node.mesh() {
            let mut mesh = BMesh::new();
            let mut authored_normals = Vec::new();
            for primitive in source.primitives() {
                if primitive.mode() != Mode::Triangles {
                    if !self
                        .warnings
                        .iter()
                        .any(|w| w == "Non-triangle GLB primitives were omitted.")
                    {
                        self.warnings
                            .push("Non-triangle GLB primitives were omitted.".into());
                    }
                    continue;
                }
                let material = self.material(primitive.material())?;
                let slot = slots
                    .iter()
                    .position(|n| n == &material)
                    .unwrap_or_else(|| {
                        slots.push(material);
                        slots.len() - 1
                    });
                let reader = primitive.reader(|_| Some(self.bin));
                let vertices: Vec<_> = reader
                    .read_positions()
                    .ok_or("Invalid GLB positions")?
                    .map(|p| mesh.add_vert(Vec3::from_array(z_up(p))))
                    .collect();
                motion::read_deformation(&node, &primitive, self.bin, &vertices, &mut mesh)?;
                if let Some(normals) = reader.read_normals() {
                    authored_normals.extend(vertices.iter().copied().zip(normals.map(z_up)));
                }
                let coords: Vec<_> = reader
                    .read_tex_coords(0)
                    .map(|c| c.into_f32().collect())
                    .unwrap_or_default();
                let indices: Vec<_> = reader
                    .read_indices()
                    .map(|i| i.into_u32().collect())
                    .unwrap_or_else(|| (0..vertices.len() as u32).collect());
                if indices.len() % 3 != 0 || indices.iter().any(|&i| i as usize >= vertices.len()) {
                    return Err("Invalid GLB triangle indices".into());
                }
                for triangle in indices.chunks_exact(3) {
                    let [a, b, c] = [
                        triangle[0] as usize,
                        triangle[1] as usize,
                        triangle[2] as usize,
                    ];
                    if a == b || b == c || a == c {
                        continue;
                    }
                    let ids = [vertices[a], vertices[b], vertices[c]];
                    let has_uv = a < coords.len() && b < coords.len() && c < coords.len();
                    let uvs = [a, b, c].map(|i| {
                        coords
                            .get(i)
                            .map_or(Vec2::ZERO, |[u, v]| Vec2::new(*u, 1.0 - v))
                    });
                    mesh.add_face_with_optional_uvs(&ids, has_uv.then_some(&uvs[..]), slot, true)
                        .map_err(|e| format!("Invalid GLB face: {e:?}"))?;
                }
            }
            if !mesh.face_ids().is_empty() {
                mesh.recompute_normals();
                for (id, normal) in authored_normals {
                    if let Some(vertex) = mesh.vert_mut(id) {
                        vertex.normal = Vec3::from_array(normal).normalized_or(vertex.normal);
                    }
                }
                mesh_data = Some(ObjectData::Mesh { mesh });
            }
        }

        let cam_data = node.camera().map(|cam| match cam.projection() {
            Projection::Perspective(p) => ObjectData::Camera {
                fov_deg: p.yfov().to_degrees().clamp(1.1, 178.9),
                ortho_height: None,
                near: p.znear().max(0.001),
                far: p.zfar().unwrap_or(200.0).max(p.znear() + 1.0),
                target: None,
                optics: None,
            },
            Projection::Orthographic(o) => ObjectData::Camera {
                fov_deg: 45.0,
                ortho_height: Some((o.ymag() * 2.0).max(0.01)),
                near: o.znear().max(0.001),
                far: o.zfar().max(o.znear() + 1.0),
                target: None,
                optics: None,
            },
        });

        let light_data = node
            .extensions()
            .and_then(|e| e.get("KHR_lights_punctual"))
            .and_then(|v| v.get("light"))
            .and_then(|v| v.as_u64())
            .and_then(|idx| self.lights.get(idx as usize))
            .map(|light_idx| ObjectData::Light {
                light_kind: light_idx.kind,
                color: light_idx.color,
                energy: light_idx.energy,
                size: light_idx.size.max(0.01),
                size_y: light_idx.size_y.map(|v| v.max(0.01)),
            });

        let std_zup_world = yup_to_zup * node_glb_world * yup_to_zup_inv;
        let cam_zup_world = yup_to_zup * node_glb_world;
        let decompose_local = |zup_world: Mat4, p_inv: Mat4| -> ([f32; 3], [f32; 3], [f32; 3]) {
            (p_inv * zup_world)
                .try_decompose_trs(1e-2)
                .map(|(t, r, s)| (t.to_array(), r.to_array(), s.to_array()))
                .unwrap_or((fallback_loc, fallback_rot, fallback_scale))
        };

        if let Some(mdata) = mesh_data {
            let (mloc, mrot, mscl) = decompose_local(std_zup_world, parent_zup_inv);
            self.scene.data.objects.push(SceneObject {
                name: name.clone(),
                data: mdata,
                parent,
                location: mloc,
                rotation_deg: mrot,
                scale: mscl,
                visible: true,
                modifiers: Vec::new(),
                materials: slots,
                geometry_graph: None,
            });
            let mesh_inv = std_zup_world.inverse().unwrap_or(Mat4::IDENTITY);
            for (suffix, extra_data) in [("Camera", cam_data), ("Light", light_data)] {
                if let Some(edata) = extra_data {
                    let extra_name = self.scene.unique_name(&format!("{name}_{suffix}"));
                    let (eloc, erot, escl) = decompose_local(cam_zup_world, mesh_inv);
                    self.scene.data.objects.push(SceneObject {
                        name: extra_name,
                        data: edata,
                        parent: Some(name.clone()),
                        location: eloc,
                        rotation_deg: erot,
                        scale: escl,
                        visible: true,
                        modifiers: Vec::new(),
                        materials: Vec::new(),
                        geometry_graph: None,
                    });
                }
            }
        } else if let Some(cdata) = cam_data {
            let (cloc, crot, cscl) = decompose_local(cam_zup_world, parent_zup_inv);
            self.scene.data.objects.push(SceneObject {
                name: name.clone(),
                data: cdata,
                parent,
                location: cloc,
                rotation_deg: crot,
                scale: cscl,
                visible: true,
                modifiers: Vec::new(),
                materials: Vec::new(),
                geometry_graph: None,
            });
            if let Some(ldata) = light_data {
                let extra_name = self.scene.unique_name(&format!("{name}_Light"));
                self.scene.data.objects.push(SceneObject {
                    name: extra_name,
                    data: ldata,
                    parent: Some(name.clone()),
                    location: [0.0, 0.0, 0.0],
                    rotation_deg: [0.0, 0.0, 0.0],
                    scale: [1.0, 1.0, 1.0],
                    visible: true,
                    modifiers: Vec::new(),
                    materials: Vec::new(),
                    geometry_graph: None,
                });
            }
        } else if let Some(ldata) = light_data {
            let (lloc, lrot, lscl) = decompose_local(cam_zup_world, parent_zup_inv);
            self.scene.data.objects.push(SceneObject {
                name: name.clone(),
                data: ldata,
                parent,
                location: lloc,
                rotation_deg: lrot,
                scale: lscl,
                visible: true,
                modifiers: Vec::new(),
                materials: Vec::new(),
                geometry_graph: None,
            });
        } else {
            let (eloc, erot, escl) = decompose_local(std_zup_world, parent_zup_inv);
            self.scene.data.objects.push(SceneObject {
                name: name.clone(),
                data: ObjectData::Empty,
                parent,
                location: eloc,
                rotation_deg: erot,
                scale: escl,
                visible: true,
                modifiers: Vec::new(),
                materials: Vec::new(),
                geometry_graph: None,
            });
        }

        for child in node.children() {
            self.node(child, Some(name.clone()), node_glb_world, depth + 1)?;
        }
        Ok(())
    }

    fn material(&mut self, source: gltf::Material<'_>) -> Result<String, String> {
        let Some(index) = source.index() else {
            return Ok("DefaultMat".into());
        };
        if let Some(name) = self.materials.get(&index) {
            return Ok(name.clone());
        }
        let base = source.name().unwrap_or("GLB Material");
        let mut name = base.to_owned();
        let mut suffix = 1;
        while self.scene.data.materials.contains_key(&name) {
            name = format!("{base}.{suffix:03}");
            suffix += 1;
        }
        let parse_tt = |warnings: &mut Vec<String>,
                        exts: Option<&serde_json::Map<String, serde_json::Value>>,
                        tex_coord: u32,
                        slot_label: &str|
         -> TextureSlotConfig {
            let mut cfg = TextureSlotConfig::default();
            if tex_coord != 0 {
                let msg = format!(
                    "GLB material '{name}' {slot_label} uses TEXCOORD_{tex_coord}; falling back to TEXCOORD_0."
                );
                if !warnings.iter().any(|w| w == &msg) {
                    warnings.push(msg);
                }
            }
            if let Some(tt) = exts.and_then(|e| e.get("KHR_texture_transform")) {
                if let Some(arr) = tt.get("scale").and_then(|v| v.as_array()) {
                    if arr.len() == 2 {
                        cfg.uv_scale = [
                            arr[0].as_f64().unwrap_or(1.0) as f32,
                            arr[1].as_f64().unwrap_or(1.0) as f32,
                        ];
                    }
                }
                if let Some(arr) = tt.get("offset").and_then(|v| v.as_array()) {
                    if arr.len() == 2 {
                        let ox = arr[0].as_f64().unwrap_or(0.0) as f32;
                        let oy_gltf = arr[1].as_f64().unwrap_or(0.0) as f32;
                        cfg.uv_offset = [ox, 1.0 - cfg.uv_scale[1] - oy_gltf];
                    }
                }
                if tt
                    .get("rotation")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|r| r.abs() > 1e-6)
                {
                    let msg = format!(
                        "GLB material '{name}' {slot_label} KHR_texture_transform rotation is not supported and was ignored."
                    );
                    if !warnings.iter().any(|w| w == &msg) {
                        warnings.push(msg);
                    }
                }
                if tt
                    .get("texCoord")
                    .and_then(|v| v.as_u64())
                    .is_some_and(|c| c != 0)
                {
                    let msg = format!(
                        "GLB material '{name}' {slot_label} KHR_texture_transform texCoord override was mapped to TEXCOORD_0."
                    );
                    if !warnings.iter().any(|w| w == &msg) {
                        warnings.push(msg);
                    }
                }
            }
            cfg
        };

        let pbr = source.pbr_metallic_roughness();
        let mut mat = Material {
            name: name.clone(),
            base_color: pbr.base_color_factor(),
            metallic: pbr.metallic_factor(),
            roughness: pbr.roughness_factor(),
            emissive: source.emissive_factor(),
            alpha_mode: match source.alpha_mode() {
                gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
                gltf::material::AlphaMode::Blend => AlphaMode::Blend,
                gltf::material::AlphaMode::Mask => AlphaMode::Mask {
                    cutoff: source.alpha_cutoff().unwrap_or(0.5),
                },
            },
            ..Material::default()
        };

        if let Some(t) = pbr.base_color_texture() {
            mat.texture = Some(self.image(t.texture().source())?);
            let mut cfg = parse_tt(
                self.warnings,
                t.extensions(),
                t.tex_coord(),
                "baseColorTexture",
            );
            let f = pbr.base_color_factor();
            if (f[0] - 1.0).abs() > 1e-4 || (f[1] - 1.0).abs() > 1e-4 || (f[2] - 1.0).abs() > 1e-4 {
                cfg.color_multiplier = Some([f[0], f[1], f[2]]);
            }
            mat.set_slot_config(TextureSlot::Color, cfg);
        }
        if let Some(t) = source.normal_texture() {
            mat.normal_map = Some(self.image(t.texture().source())?);
            mat.normal_strength = t.scale();
            let cfg = parse_tt(
                self.warnings,
                t.extensions(),
                t.tex_coord(),
                "normalTexture",
            );
            mat.set_slot_config(TextureSlot::Normal, cfg);
        }
        if let Some(t) = pbr.metallic_roughness_texture() {
            let img = self.image(t.texture().source())?;
            let base_cfg = parse_tt(
                self.warnings,
                t.extensions(),
                t.tex_coord(),
                "metallicRoughnessTexture",
            );
            mat.roughness_map = Some(img.clone());
            let mut r_cfg = base_cfg;
            r_cfg.channel = TextureChannel::G;
            r_cfg.multiplier = Some(pbr.roughness_factor());
            mat.set_slot_config(TextureSlot::Roughness, r_cfg);

            mat.metallic_map = Some(img);
            let mut m_cfg = base_cfg;
            m_cfg.channel = TextureChannel::B;
            m_cfg.multiplier = Some(pbr.metallic_factor());
            mat.set_slot_config(TextureSlot::Metallic, m_cfg);
        }
        if let Some(t) = source.occlusion_texture() {
            mat.ao_map = Some(self.image(t.texture().source())?);
            let mut cfg = parse_tt(
                self.warnings,
                t.extensions(),
                t.tex_coord(),
                "occlusionTexture",
            );
            cfg.channel = TextureChannel::R;
            cfg.multiplier = Some(t.strength());
            mat.set_slot_config(TextureSlot::Ao, cfg);
        }
        if let Some(t) = source.emissive_texture() {
            mat.emissive_map = Some(self.image(t.texture().source())?);
            let mut cfg = parse_tt(
                self.warnings,
                t.extensions(),
                t.tex_coord(),
                "emissiveTexture",
            );
            cfg.color_multiplier = Some(source.emissive_factor());
            mat.set_slot_config(TextureSlot::Emissive, cfg);
        }
        self.scene.data.materials.insert(name.clone(), mat);
        self.materials.insert(index, name.clone());
        Ok(name)
    }

    fn image(&mut self, source: gltf::Image<'_>) -> Result<ProceduralTexture, String> {
        let index = source.index();
        if let Some(image) = self.images.get(&index) {
            return Ok(image.clone());
        }
        let gltf_image::Source::View { view, .. } = source.source() else {
            return Err("GLB textures must be embedded as binary image views".into());
        };
        let bytes = &self.bin[view.offset()..view.offset() + view.length()];
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let image = reader.decode().map_err(|e| e.to_string())?.to_rgba8();
        let texture = ProceduralTexture::Image {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw().into(),
        };
        self.images.insert(index, texture.clone());
        Ok(texture)
    }
}
