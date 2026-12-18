use super::*;
impl Scene {
    pub fn unique_name(&self, base: &str) -> String {
        if self.find_object(base).is_none() {
            return base.to_string();
        }
        for i in 1..10000 {
            let candidate = format!("{}.{:03}", base, i);
            if self.find_object(&candidate).is_none() {
                return candidate;
            }
        }
        format!("{}_{}", base, self.data.objects.len())
    }

    pub fn find_object(&self, name: &str) -> Option<&SceneObject> {
        self.data.objects.get(self.object_index(name)?)
    }

    pub fn find_object_mut(&mut self, name: &str) -> Option<&mut SceneObject> {
        let i = self.object_index(name)?;
        self.data.objects.get_mut(i)
    }

    pub fn add_primitive(
        &mut self,
        name: Option<&str>,
        spec: &PrimitiveSpec,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        scale: [f32; 3],
    ) -> String {
        let default_base = match spec {
            PrimitiveSpec::Cube { .. } => "Cube",
            PrimitiveSpec::Plane { .. } => "Plane",
            PrimitiveSpec::Grid { .. } => "Grid",
            PrimitiveSpec::Circle { .. } => "Circle",
            PrimitiveSpec::Cylinder { .. } => "Cylinder",
            PrimitiveSpec::Cone { .. } => "Cone",
            PrimitiveSpec::UvSphere { .. } => "Sphere",
            PrimitiveSpec::Icosphere { .. } => "Icosphere",
            PrimitiveSpec::Torus { .. } => "Torus",
        };
        let obj_name = self.unique_name(name.unwrap_or(default_base));
        self.push_undo(format!("add_primitive:{}", obj_name));
        let mesh = create_primitive(spec);
        let obj = SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Mesh { mesh },
            parent: None,
            location,
            rotation_deg,
            scale,
            visible: true,
            modifiers: Vec::new(),
            materials: vec!["DefaultMat".to_string()],
            geometry_graph: None,
        };
        self.data.objects.push(obj);
        self.data.active_object = Some(obj_name.clone());
        self.data.selected_objects = vec![obj_name.clone()];
        obj_name
    }

    pub fn add_curve_mesh(
        &mut self,
        name: Option<&str>,
        spec: &CurveSweepSpec,
        location: [f32; 3],
    ) -> Result<String, String> {
        let mesh = build_curve_mesh(spec)?;
        let obj_name = self.unique_name(name.unwrap_or("CurveMesh"));
        self.push_undo(format!("add_curve_mesh:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Mesh { mesh },
            parent: None,
            location,
            rotation_deg: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            visible: true,
            modifiers: Vec::new(),
            materials: vec!["DefaultMat".to_string()],
            geometry_graph: None,
        });
        self.data.active_object = Some(obj_name.clone());
        self.data.selected_objects = vec![obj_name.clone()];
        Ok(obj_name)
    }

    pub fn add_curve(
        &mut self,
        name: Option<&str>,
        curve: CurveObject,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        scale: [f32; 3],
    ) -> Result<String, String> {
        let _ = curve.to_bmesh()?;
        let obj_name = self.unique_name(name.unwrap_or("Curve"));
        self.push_undo(format!("add_curve:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Curve { curve },
            parent: None,
            location,
            rotation_deg,
            scale,
            visible: true,
            modifiers: Vec::new(),
            materials: vec!["DefaultMat".to_string()],
            geometry_graph: None,
        });
        self.data.active_object = Some(obj_name.clone());
        self.data.selected_objects = vec![obj_name.clone()];
        Ok(obj_name)
    }

    pub fn convert_curve_to_mesh(&mut self, name: &str) -> Result<MeshStats, String> {
        let eval = {
            let obj = self
                .find_object(name)
                .ok_or_else(|| format!("Object '{}' not found", name))?;
            let ObjectData::Curve { curve } = &obj.data else {
                return Err(format!("Object '{}' is not a curve", name));
            };
            curve.to_bmesh()?
        };
        self.push_undo(format!("convert_curve_to_mesh:{}", name));
        let stats = eval.stats();
        let obj_mut = self.find_object_mut(name).unwrap();
        obj_mut.data = ObjectData::Mesh { mesh: eval };
        Ok(stats)
    }

    pub fn add_text_object(
        &mut self,
        name: Option<&str>,
        text: TextObject,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        scale: [f32; 3],
    ) -> Result<String, String> {
        let _ = text.to_bmesh()?;
        let obj_name = self.unique_name(name.unwrap_or("Text"));
        self.push_undo(format!("add_text_object:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Text { text },
            parent: None,
            location,
            rotation_deg,
            scale,
            visible: true,
            modifiers: Vec::new(),
            materials: vec!["DefaultMat".to_string()],
            geometry_graph: None,
        });
        self.data.active_object = Some(obj_name.clone());
        self.data.selected_objects = vec![obj_name.clone()];
        Ok(obj_name)
    }

    pub fn convert_text_to_mesh(&mut self, name: &str) -> Result<MeshStats, String> {
        let eval = {
            let obj = self
                .find_object(name)
                .ok_or_else(|| format!("Object '{}' not found", name))?;
            let ObjectData::Text { text } = &obj.data else {
                return Err(format!("Object '{}' is not an editable text object", name));
            };
            text.to_bmesh()?
        };
        self.push_undo(format!("convert_text_to_mesh:{}", name));
        let stats = eval.stats();
        let obj_mut = self.find_object_mut(name).unwrap();
        obj_mut.data = ObjectData::Mesh { mesh: eval };
        Ok(stats)
    }

    pub fn add_empty(&mut self, name: Option<&str>, location: [f32; 3]) -> String {
        let obj_name = self.unique_name(name.unwrap_or("Empty"));
        self.push_undo(format!("add_empty:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Empty,
            parent: None,
            location,
            rotation_deg: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            visible: true,
            modifiers: Vec::new(),
            materials: Vec::new(),
            geometry_graph: None,
        });
        self.data.active_object = Some(obj_name.clone());
        obj_name
    }

    pub fn add_light(
        &mut self,
        name: Option<&str>,
        kind: LightKind,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        color: [f32; 3],
        energy: f32,
    ) -> String {
        self.add_light_with_size(name, kind, location, rotation_deg, color, energy, 1.0, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_light_with_size(
        &mut self,
        name: Option<&str>,
        kind: LightKind,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        color: [f32; 3],
        energy: f32,
        size: f32,
        size_y: Option<f32>,
    ) -> String {
        let obj_name = self.unique_name(name.unwrap_or("Light"));
        self.push_undo(format!("add_light:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Light {
                light_kind: kind,
                color,
                energy,
                size: size.max(0.01),
                size_y: size_y.map(|s| s.max(0.01)),
            },
            parent: None,
            location,
            rotation_deg,
            scale: [1.0, 1.0, 1.0],
            visible: true,
            modifiers: Vec::new(),
            materials: Vec::new(),
            geometry_graph: None,
        });
        obj_name
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_camera(
        &mut self,
        name: Option<&str>,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        target: Option<[f32; 3]>,
        fov_deg: f32,
        ortho_height: Option<f32>,
        near: f32,
        far: f32,
        make_active: bool,
    ) -> Result<String, String> {
        if !(1.0..179.0).contains(&fov_deg) {
            return Err("Camera fov_deg must be in (1, 179)".into());
        }
        if let Some(h) = ortho_height {
            if !h.is_finite() || h <= 0.0 {
                return Err("Camera ortho_height must be > 0".into());
            }
        }
        if !near.is_finite() || !far.is_finite() || near <= 0.0 || far <= near {
            return Err("Camera near/far clipping planes must satisfy 0 < near < far".into());
        }
        if let Some(t) = target {
            let dist = Vec3::from_array(location).distance(Vec3::from_array(t));
            if !dist.is_finite() || dist < 1e-5 {
                return Err("Camera target must differ from camera location".into());
            }
        }
        let obj_name = self.unique_name(name.unwrap_or("Camera"));
        self.push_undo(format!("add_camera:{}", obj_name));
        self.data.objects.push(SceneObject {
            name: obj_name.clone(),
            data: ObjectData::Camera {
                fov_deg,
                ortho_height,
                near,
                far,
                target,
                optics: None,
            },
            parent: None,
            location,
            rotation_deg,
            scale: [1.0, 1.0, 1.0],
            visible: true,
            modifiers: Vec::new(),
            materials: Vec::new(),
            geometry_graph: None,
        });
        if make_active || self.data.active_camera.is_none() {
            self.data.active_camera = Some(obj_name.clone());
        }
        Ok(obj_name)
    }

    pub fn set_active_camera(&mut self, name: Option<&str>) -> Result<Option<String>, String> {
        if let Some(cam_name) = name {
            match self.find_object(cam_name) {
                None => return Err(format!("Camera '{}' not found", cam_name)),
                Some(o) if !matches!(o.data, ObjectData::Camera { .. }) => {
                    return Err(format!("Object '{}' is not a camera", cam_name));
                }
                _ => {}
            }
        }
        self.push_undo("set_active_camera");
        self.data.active_camera = name.map(|s| s.to_string());
        Ok(self.data.active_camera.clone())
    }

    pub fn set_camera_optics(
        &mut self,
        camera_name: &str,
        optics: Option<assets::hdr::CameraOptics>,
    ) -> Result<(), String> {
        let fov_deg = match self.find_object(camera_name) {
            None => return Err(format!("Camera '{}' not found", camera_name)),
            Some(o) => match &o.data {
                ObjectData::Camera { fov_deg, .. } => *fov_deg,
                _ => return Err(format!("Object '{}' is not a camera", camera_name)),
            },
        };
        if let Some(opt) = &optics {
            opt.validate(fov_deg)?;
        }
        self.push_undo(format!("set_camera_optics:{}", camera_name));
        if let Some(obj) = self.find_object_mut(camera_name) {
            if let ObjectData::Camera { optics: dst, .. } = &mut obj.data {
                *dst = optics;
            }
        }
        Ok(())
    }

    pub fn set_mode(&mut self, mode: InteractionMode, target: Option<&str>) -> Result<(), String> {
        if mode == InteractionMode::Edit {
            let name = target
                .map(|s| s.to_string())
                .or_else(|| self.data.active_object.clone())
                .ok_or("No active object to enter Edit mode")?;
            let obj = self
                .find_object(&name)
                .ok_or_else(|| format!("Object '{}' not found", name))?;
            if !matches!(obj.data, ObjectData::Mesh { .. }) {
                return Err(format!("Object '{}' is not a mesh", name));
            }
            self.data.active_object = Some(name);
        }
        self.data.mode = mode;
        Ok(())
    }

    pub fn object_world_matrix(&self, name: &str) -> Mat4 {
        let mut chain = Vec::new();
        let mut curr = Some(name);
        let mut guard = 0;
        while let Some(cname) = curr {
            if guard > 32 {
                break;
            }
            guard += 1;
            if let Some(obj) = self.find_object(cname) {
                chain.push(obj.local_matrix());
                curr = obj.parent.as_deref();
            } else {
                break;
            }
        }
        let mut m = Mat4::IDENTITY;
        for local in chain.into_iter().rev() {
            m = m * local;
        }
        m
    }

    pub fn active_mesh_mut(&mut self) -> Result<(String, &mut BMesh, Mat4), String> {
        let name = self
            .data
            .active_object
            .clone()
            .ok_or("No active object selected")?;
        let world_mat = self.object_world_matrix(&name);
        let obj = self
            .find_object_mut(&name)
            .ok_or_else(|| format!("Active object '{}' not found", name))?;
        match &mut obj.data {
            ObjectData::Mesh { mesh } => Ok((name, mesh, world_mat)),
            _ => Err(format!("Active object '{}' is not a mesh", name)),
        }
    }

    pub(super) fn has_instances(&self, name: &str) -> bool {
        self.data
            .objects
            .iter()
            .any(|obj| matches!(&obj.data, ObjectData::Instance {source} if source == name))
    }

    pub fn delete_object(&mut self, name: &str) -> Result<(), String> {
        let idx = self
            .data
            .objects
            .iter()
            .position(|o| o.name == name)
            .ok_or_else(|| format!("Object '{}' not found", name))?;
        if self.has_instances(name) {
            return Err("Remove linked instances first".into());
        }
        self.push_undo(format!("delete_object:{}", name));
        for members in self.data.collections.values_mut() {
            members.retain(|m| m != name);
        }
        self.data.objects.remove(idx);
        self.evict(name);
        for o in &mut self.data.objects {
            if o.parent.as_deref() == Some(name) {
                o.parent = None;
            }
        }
        self.data.selected_objects.retain(|s| s != name);
        if self.data.active_camera.as_deref() == Some(name) {
            self.data.active_camera = None;
        }
        if self.data.active_object.as_deref() == Some(name) {
            self.data.active_object = self.data.objects.first().map(|o| o.name.clone());
            if self.data.active_object.is_none() {
                self.data.mode = InteractionMode::Object;
            }
        }
        Ok(())
    }

    pub fn duplicate_object(
        &mut self,
        name: &str,
        new_name: Option<&str>,
        offset: [f32; 3],
    ) -> Result<String, String> {
        let src = self
            .find_object(name)
            .cloned()
            .ok_or_else(|| format!("Object '{}' not found", name))?;
        let final_name = self.unique_name(new_name.unwrap_or(&format!("{}_copy", name)));
        self.push_undo(format!("duplicate:{}", final_name));
        let mut dup = src;
        dup.name.clone_from(&final_name);
        dup.location[0] += offset[0];
        dup.location[1] += offset[1];
        dup.location[2] += offset[2];
        self.data.objects.push(dup);
        self.data.active_object = Some(final_name.clone());
        Ok(final_name)
    }

    pub fn apply_transforms(&mut self, name: &str) -> Result<(), String> {
        let obj = self
            .find_object(name)
            .ok_or_else(|| format!("Object '{}' not found", name))?;
        if !matches!(obj.data, ObjectData::Mesh { .. }) {
            return Err("Apply transforms requires an editable mesh".into());
        }
        let m = obj.local_matrix();
        self.push_undo(format!("apply_transforms:{}", name));
        let obj_mut = self.find_object_mut(name).unwrap();
        if let ObjectData::Mesh { mesh } = &mut obj_mut.data {
            mesh.transform_all(&m);
        }
        obj_mut.location = [0.0, 0.0, 0.0];
        obj_mut.rotation_deg = [0.0, 0.0, 0.0];
        obj_mut.scale = [1.0, 1.0, 1.0];
        Ok(())
    }

    pub fn origin_to_geometry(&mut self, name: &str) -> Result<[f32; 3], String> {
        let obj = self
            .find_object(name)
            .ok_or_else(|| format!("Object '{}' not found", name))?;
        let ObjectData::Mesh { mesh } = &obj.data else {
            return Err("Object is not a mesh".into());
        };
        let center_local = mesh.aabb().center();
        self.push_undo(format!("origin_to_geometry:{}", name));
        let obj_mut = self.find_object_mut(name).unwrap();
        let world_delta = obj_mut.local_matrix().transform_vector(center_local);
        if let ObjectData::Mesh { mesh } = &mut obj_mut.data {
            mesh.transform_all(&Mat4::translation(-center_local));
        }
        obj_mut.location[0] += world_delta.x;
        obj_mut.location[1] += world_delta.y;
        obj_mut.location[2] += world_delta.z;
        Ok(obj_mut.location)
    }

    pub fn apply_modifier(&mut self, name: &str, index: usize) -> Result<String, String> {
        let eval = {
            let obj = self
                .find_object(name)
                .ok_or_else(|| format!("Object '{}' not found", name))?;
            if index >= obj.modifiers.len() {
                return Err("Modifier index out of bounds".into());
            }
            let single = vec![obj.modifiers[index].clone()];
            let ObjectData::Mesh { mesh } = &obj.data else {
                return Err("Object is not a mesh".into());
            };
            let my_world_inv = self
                .object_world_matrix(name)
                .inverse()
                .unwrap_or(Mat4::IDENTITY);
            evaluate_modifiers(mesh, &single, |target_name| {
                let target_obj = self.find_object(target_name)?;
                let ObjectData::Mesh { mesh: t_mesh } = &target_obj.data else {
                    return None;
                };
                let mut eval_t = evaluate_modifiers(t_mesh, &target_obj.modifiers, |_| None);
                let rel_xf = my_world_inv * self.object_world_matrix(target_name);
                eval_t.transform_all(&rel_xf);
                Some(eval_t)
            })
        };
        self.push_undo(format!("apply_modifier:{}", name));
        let obj_mut = self.find_object_mut(name).unwrap();
        let mod_name = obj_mut.modifiers.remove(index).name().to_string();
        obj_mut.data = ObjectData::Mesh { mesh: eval };
        Ok(mod_name)
    }

    /// Joins `sources` into `target` (preserving world positions!).
    pub fn join_objects(&mut self, sources: &[String], target: &str) -> Result<(), String> {
        if !matches!(
            self.find_object(target).map(|o| &o.data),
            Some(ObjectData::Mesh { .. })
        ) {
            return Err(format!("Join requires a mesh target '{target}'"));
        }
        if sources
            .iter()
            .any(|name| name != target && self.has_instances(name))
        {
            return Err("Remove linked instances before joining source geometry".into());
        }
        let target_world_inv = self
            .object_world_matrix(target)
            .inverse()
            .unwrap_or(Mat4::IDENTITY);
        self.push_undo(format!("join_into:{}", target));

        let mut merged_meshes = Vec::new();
        for src_name in sources {
            if src_name == target {
                continue;
            }
            if let Some(mut eval) = self.evaluated_mesh(src_name) {
                let xf = target_world_inv * self.object_world_matrix(src_name);
                eval.transform_all(&xf);
                merged_meshes.push((src_name.clone(), eval));
            }
        }

        if let Some(t_obj) = self.find_object_mut(target) {
            if let ObjectData::Mesh { mesh } = &mut t_obj.data {
                for (_, src_m) in &merged_meshes {
                    let mut vmap: HashMap<VertId, VertId> = HashMap::new();
                    for vid in src_m.vert_ids() {
                        let v = src_m.vert(vid).unwrap();
                        vmap.insert(vid, mesh.add_vert(v.pos));
                    }
                    for fid in src_m.face_ids() {
                        let f = src_m.face(fid).unwrap();
                        let fv: Vec<VertId> = src_m
                            .face_verts(fid)
                            .into_iter()
                            .map(|v| vmap[&v])
                            .collect();
                        let fuv = src_m.face_uvs(fid);
                        let _ = mesh.add_face_with_uvs(&fv, &fuv, f.material_index, f.smooth);
                    }
                }
                mesh.recompute_normals();
            }
        }

        let to_remove: HashSet<&str> = merged_meshes.iter().map(|x| x.0.as_str()).collect();
        self.data
            .objects
            .retain(|o| !to_remove.contains(o.name.as_str()));
        for name in &to_remove {
            self.evict(name);
        }
        for members in self.data.collections.values_mut() {
            members.retain(|m| !to_remove.contains(m.as_str()));
        }
        self.data.selected_objects = vec![target.to_string()];
        self.data.active_object = Some(target.to_string());
        Ok(())
    }

    pub fn separate_selected(&mut self, new_name: Option<&str>) -> Result<String, String> {
        let active_name = self.data.active_object.clone().ok_or("No active object")?;
        let base_obj = self
            .find_object(&active_name)
            .cloned()
            .ok_or("Active object missing")?;
        let ObjectData::Mesh { mesh: orig_bm } = &base_obj.data else {
            return Err("Active object is not a mesh".into());
        };
        let sel_faces: Vec<_> = orig_bm
            .face_ids()
            .into_iter()
            .filter(|&fid| orig_bm.face(fid).map(|f| f.select).unwrap_or(false))
            .collect();
        if sel_faces.is_empty() {
            return Err("No faces selected to separate".into());
        }

        let created_name = self.unique_name(new_name.unwrap_or(&format!("{}_part", active_name)));
        self.push_undo(format!("separate:{}", created_name));

        let mut new_bm = BMesh::new();
        let mut vmap = HashMap::new();
        for &fid in &sel_faces {
            let f = orig_bm.face(fid).unwrap();
            let fv = orig_bm.face_verts(fid);
            let fuv = orig_bm.face_uvs(fid);
            let new_fv: Vec<VertId> = fv
                .iter()
                .map(|&v| {
                    *vmap
                        .entry(v)
                        .or_insert_with(|| new_bm.add_vert(orig_bm.vert(v).unwrap().pos))
                })
                .collect();
            let _ = new_bm.add_face_with_uvs(&new_fv, &fuv, f.material_index, f.smooth);
        }
        new_bm.recompute_normals();

        if let Some(ObjectData::Mesh { mesh }) =
            self.find_object_mut(&active_name).map(|o| &mut o.data)
        {
            for fid in sel_faces {
                mesh.remove_face(fid, true);
            }
            mesh.recompute_normals();
        }

        self.data.objects.push(SceneObject {
            name: created_name.clone(),
            data: ObjectData::Mesh { mesh: new_bm },
            parent: base_obj.parent,
            location: base_obj.location,
            rotation_deg: base_obj.rotation_deg,
            scale: base_obj.scale,
            visible: true,
            modifiers: Vec::new(),
            materials: base_obj.materials,
            geometry_graph: None,
        });
        Ok(created_name)
    }

    pub fn set_material(
        &mut self,
        name: &str,
        base_color: Option<[f32; 4]>,
        metallic: Option<f32>,
        roughness: Option<f32>,
        emissive: Option<[f32; 3]>,
    ) {
        self.set_material_with_texture(name, base_color, metallic, roughness, emissive, None);
    }

    pub fn set_material_with_texture(
        &mut self,
        name: &str,
        base_color: Option<[f32; 4]>,
        metallic: Option<f32>,
        roughness: Option<f32>,
        emissive: Option<[f32; 3]>,
        texture: Option<Option<ProceduralTexture>>,
    ) {
        self.push_undo(format!("set_material:{}", name));
        let mat = self
            .data
            .materials
            .entry(name.to_string())
            .or_insert_with(|| Material {
                name: name.to_string(),
                ..Default::default()
            });
        if let Some(c) = base_color {
            mat.base_color = c;
        }
        if let Some(m) = metallic {
            mat.metallic = m.clamp(0.0, 1.0);
        }
        if let Some(r) = roughness {
            mat.roughness = r.clamp(0.0, 1.0);
        }
        if let Some(e) = emissive {
            mat.emissive = e;
        }
        if let Some(t) = texture {
            mat.texture = t;
        }
    }

    pub fn assign_material_slot(
        &mut self,
        obj_name: &str,
        mat_name: &str,
    ) -> Result<usize, String> {
        if !self.data.materials.contains_key(mat_name) {
            return Err(format!("Material '{}' does not exist", mat_name));
        }
        let obj = self
            .find_object_mut(obj_name)
            .ok_or_else(|| format!("Object '{}' not found", obj_name))?;
        if let Some(idx) = obj.materials.iter().position(|m| m == mat_name) {
            Ok(idx)
        } else {
            obj.materials.push(mat_name.to_string());
            Ok(obj.materials.len() - 1)
        }
    }
}
