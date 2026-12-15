mod motion;
use assets::material::{AlphaMode, Material, ProceduralTexture};
use gltf::{buffer, image as gltf_image, mesh::Mode};
use math::{Vec2, Vec3};
use mesh::bmesh::BMesh;
use scene::{ObjectData, Scene, SceneObject};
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
    if gltf.cameras().next().is_some() {
        warnings.push("GLB cameras were omitted.".into());
    }

    let mut stage = Scene::new();
    // Seed names only. The import is committed after every node and image validates.
    stage.data.objects = scene.data.objects.clone();
    stage.data.materials = scene.data.materials.clone();
    stage.data.animation = scene.data.animation.clone();
    let first = stage.data.objects.len();
    let mut importer = Importer {
        scene: &mut stage,
        bin,
        materials: HashMap::new(),
        images: HashMap::new(),
        warnings: &mut warnings,
        node_names: HashMap::new(),
        skin_names: HashMap::new(),
    };
    let root = gltf
        .default_scene()
        .or_else(|| gltf.scenes().next())
        .ok_or("GLB has no scene")?;
    for node in root.nodes() {
        importer.node(node, None, 0)?;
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

struct Importer<'a> {
    scene: &'a mut Scene,
    bin: &'a [u8],
    materials: HashMap<usize, String>,
    images: HashMap<usize, ProceduralTexture>,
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
        depth: usize,
    ) -> Result<(), String> {
        if depth > 256 {
            return Err("GLB node hierarchy exceeds 256 levels".into());
        }
        let fallback = format!("GLB Node {}", node.index());
        let name = self.scene.unique_name(node.name().unwrap_or(&fallback));
        self.node_names.insert(node.index(), name.clone());
        let (location, quaternion, [sx, sy, sz]) = node.transform().decomposed();
        let rotation_deg = motion::rotation(quaternion);
        let mut slots = Vec::new();
        let mut data = ObjectData::Empty;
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
                    let uvs = [a, b, c].map(|i| {
                        coords
                            .get(i)
                            .map_or(Vec2::ZERO, |[u, v]| Vec2::new(*u, 1.0 - v))
                    });
                    mesh.add_face_with_uvs(&ids, &uvs, slot, true)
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
                data = ObjectData::Mesh { mesh };
            }
        }
        self.scene.data.objects.push(SceneObject {
            name: name.clone(),
            data,
            parent,
            location: z_up(location),
            rotation_deg,
            scale: [sx, sz, sy],
            visible: true,
            modifiers: Vec::new(),
            materials: slots,
        });
        for child in node.children() {
            self.node(child, Some(name.clone()), depth + 1)?;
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
        let pbr = source.pbr_metallic_roughness();
        let texture = pbr
            .base_color_texture()
            .map(|t| self.image(t.texture().source()))
            .transpose()?;
        let normal = source.normal_texture();
        let normal_map = normal
            .as_ref()
            .map(|t| self.image(t.texture().source()))
            .transpose()?;
        let alpha_mode = match source.alpha_mode() {
            gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
            gltf::material::AlphaMode::Blend => AlphaMode::Blend,
            gltf::material::AlphaMode::Mask => AlphaMode::Mask {
                cutoff: source.alpha_cutoff().unwrap_or(0.5),
            },
        };
        self.scene.data.materials.insert(
            name.clone(),
            Material {
                name: name.clone(),
                base_color: pbr.base_color_factor(),
                metallic: pbr.metallic_factor(),
                roughness: pbr.roughness_factor(),
                emissive: source.emissive_factor(),
                texture,
                normal_map,
                alpha_mode,
                normal_strength: normal.map_or(1.0, |t| t.scale()),
                ..Material::default()
            },
        );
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
