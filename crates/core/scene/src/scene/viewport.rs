use super::*;
impl Scene {
    pub fn summary(&self) -> SceneSummary {
        let mut objects = Vec::with_capacity(self.data.objects.len());
        for obj in &self.data.objects {
            let (kind, base_stats, eval_aabb) = match &obj.data {
                ObjectData::Mesh { mesh } => {
                    let wm = self.object_world_matrix(&obj.name);
                    let eval = self.evaluated_mesh(&obj.name);
                    let world_aabb = eval.map(|em| {
                        let mut b = Aabb::empty();
                        for v in em.verts.iter().flatten() {
                            b.expand_point(wm.transform_point(v.pos));
                        }
                        b
                    });
                    ("mesh".to_string(), Some(mesh.stats()), world_aabb)
                }
                ObjectData::Curve { .. }
                | ObjectData::Text { .. }
                | ObjectData::Instance { .. } => {
                    let wm = self.object_world_matrix(&obj.name);
                    let eval = self.evaluated_mesh(&obj.name);
                    let base_stats = eval.as_ref().map(|em| em.stats());
                    let world_aabb = eval.map(|em| {
                        let mut b = Aabb::empty();
                        for v in em.verts.iter().flatten() {
                            b.expand_point(wm.transform_point(v.pos));
                        }
                        b
                    });
                    let kind_str = match obj.data {
                        ObjectData::Instance { .. } => "instance",
                        ObjectData::Text { .. } => "text",
                        _ => "curve",
                    };
                    (kind_str.to_string(), base_stats, world_aabb)
                }
                ObjectData::Light { .. } => ("light".to_string(), None, None),
                ObjectData::Camera { .. } => ("camera".to_string(), None, None),
                ObjectData::Armature { .. } => ("armature".to_string(), None, None),
                ObjectData::Empty => ("empty".to_string(), None, None),
            };
            objects.push(ObjectSummary {
                name: obj.name.clone(),
                kind,
                parent: obj.parent.clone(),
                location: obj.location,
                rotation_deg: obj.rotation_deg,
                scale: obj.scale,
                visible: obj.visible,
                modifiers: obj.modifiers.iter().map(|m| m.name().to_string()).collect(),
                materials: obj.materials.clone(),
                base_stats,
                evaluated_aabb_world: eval_aabb,
            });
        }
        SceneSummary {
            mode: self.data.mode,
            active_object: self.data.active_object.clone(),
            active_camera: self.data.active_camera.clone(),
            selected_objects: self.data.selected_objects.clone(),
            cursor_location: self.data.cursor_location,
            object_count: self.data.objects.len(),
            undo_depth: self.undo_stack.len(),
            redo_depth: self.redo_stack.len(),
            checkpoints: self.checkpoints.keys().cloned().collect(),
            objects,
        }
    }

    pub fn to_viewport_payload(&self) -> ViewportScenePayload {
        let mut objs = Vec::with_capacity(self.data.objects.len());
        for obj in &self.data.objects {
            let is_active = self.data.active_object.as_deref() == Some(obj.name.as_str());
            let is_selected =
                is_active || self.data.selected_objects.iter().any(|s| s == &obj.name);
            let is_edit_target = self.data.mode == InteractionMode::Edit && is_active;
            let world_matrix = self.object_world_matrix(&obj.name).cols;
            let instance_source = match &obj.data {
                ObjectData::Instance { source } if obj.modifiers.is_empty() => Some(source.clone()),
                _ => None,
            };
            let (kind, render_mesh) = match &obj.data {
                ObjectData::Instance { .. } if instance_source.is_some() => {
                    ("instance".into(), None)
                }
                ObjectData::Mesh { .. } => {
                    let rm = self.render_mesh(&obj.name);
                    ("mesh".to_string(), rm)
                }
                ObjectData::Curve { .. }
                | ObjectData::Text { .. }
                | ObjectData::Instance { .. } => {
                    let rm = self.render_mesh(&obj.name);
                    let kind_str = match obj.data {
                        ObjectData::Instance { .. } => "instance",
                        ObjectData::Text { .. } => "text",
                        _ => "curve",
                    };
                    (kind_str.to_string(), rm)
                }
                ObjectData::Light { .. } => ("light".to_string(), None),
                ObjectData::Camera { .. } => ("camera".to_string(), None),
                ObjectData::Armature { .. } => ("armature".to_string(), None),
                ObjectData::Empty => ("empty".to_string(), None),
            };
            let mats = obj
                .materials
                .iter()
                .map(|mn| {
                    let mut material = self.data.materials.get(mn).cloned().unwrap_or_default();
                    // Embedded images are serialized once in the scene material table.
                    for slot in [
                        &mut material.texture,
                        &mut material.normal_map,
                        &mut material.bump_map,
                        &mut material.roughness_map,
                        &mut material.metallic_map,
                        &mut material.emissive_map,
                        &mut material.ao_map,
                    ] {
                        if matches!(slot, Some(ProceduralTexture::Image { .. })) {
                            *slot = None;
                        }
                    }
                    material
                })
                .collect();
            let light = match &obj.data {
                ObjectData::Light {
                    light_kind,
                    color,
                    energy,
                    size,
                    size_y,
                } => Some(ViewportLightPayload {
                    light_kind: *light_kind,
                    color: *color,
                    energy: *energy,
                    size: *size,
                    size_y: *size_y,
                }),
                _ => None,
            };
            let camera = match &obj.data {
                ObjectData::Camera {
                    fov_deg,
                    ortho_height,
                    near,
                    far,
                    target,
                    optics,
                } => Some(ViewportCameraPayload {
                    fov_deg: *fov_deg,
                    ortho_height: *ortho_height,
                    near: *near,
                    far: *far,
                    target: *target,
                    optics: *optics,
                }),
                _ => None,
            };
            objs.push(ViewportObjectPayload {
                source_primitive: match &obj.data {
                    ObjectData::Mesh { mesh } => mesh.source_primitive,
                    _ => None,
                },
                parent: obj.parent.clone(),
                instance_source,
                name: obj.name.clone(),
                kind,
                visible: obj.visible,
                is_active,
                is_selected,
                is_edit_target,
                world_matrix,
                render_mesh,
                mesh_rev: None,
                materials: mats,
                modifiers: obj.modifiers.clone(),
                location: obj.location,
                rotation_deg: obj.rotation_deg,
                scale: obj.scale,
                light,
                camera,
                armature: match &obj.data {
                    ObjectData::Armature { armature } => Some(armature.evaluated_bones()),
                    _ => None,
                },
                shape_keys: match &obj.data {
                    ObjectData::Mesh { mesh } => mesh
                        .shape_keys
                        .iter()
                        .map(|sk| ViewportShapeKeyPayload {
                            name: sk.name.clone(),
                            value: sk.value,
                            min: sk.min,
                            max: sk.max,
                        })
                        .collect(),
                    _ => Vec::new(),
                },
            });
        }
        let mut render_payload = self.data.render.clone();
        if let Some(env) = &mut render_payload.hdr_environment {
            // Downsample large HDR equirectangular maps for lightweight WebSocket preview while preserving colors
            if let Some(img) = &env.equirectangular {
                if img.width > 128 || img.height > 64 {
                    let tw = 128u32;
                    let th = 64u32;
                    let mut rgb = Vec::with_capacity((tw * th * 3) as usize);
                    for ty in 0..th {
                        let v = (ty as f32 + 0.5) / th as f32;
                        let sy =
                            ((v * (img.height as f32 - 1.0)).round() as u32).min(img.height - 1);
                        for tx in 0..tw {
                            let u = (tx as f32 + 0.5) / tw as f32;
                            let sx =
                                ((u * (img.width as f32 - 1.0)).round() as u32).min(img.width - 1);
                            let idx = ((sy * img.width + sx) * 3) as usize;
                            rgb.push(img.rgb[idx]);
                            rgb.push(img.rgb[idx + 1]);
                            rgb.push(img.rgb[idx + 2]);
                        }
                    }
                    env.equirectangular = Some(assets::hdr::HdrImage {
                        width: tw,
                        height: th,
                        rgb: rgb.into(),
                    });
                }
            }
        }
        ViewportScenePayload {
            mode: self.data.mode,
            active_object: self.data.active_object.clone(),
            selected_objects: self.data.selected_objects.clone(),
            active_camera: self.data.active_camera.clone(),
            cursor_location: self.data.cursor_location,
            objects: objs,
            materials: self.data.materials.clone(),
            render: render_payload,
            animation: self.data.animation.clone(),
            undo_depth: self.undo_stack.len(),
            redo_depth: self.redo_stack.len(),
            history_labels: self.undo_stack.iter().map(|h| h.label.clone()).collect(),
        }
    }
}
