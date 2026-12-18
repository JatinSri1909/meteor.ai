use super::*;

impl Scene {
    /// Install a static reference fit as a new mesh without touching the source.
    pub fn accept_reconstruction(
        &mut self,
        base: &str,
        mut mesh: BMesh,
        height: f32,
        texture: Option<ProceduralTexture>,
        mut slots: Vec<String>,
    ) -> Result<String, String> {
        if !height.is_finite() || height <= 0. {
            return Err("Height must be positive".into());
        }
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        for v in mesh.verts.iter().flatten() {
            min = min.min(v.pos.z);
            max = max.max(v.pos.z)
        }
        if max - min <= 1e-6 {
            return Err("Degenerate preview".into());
        }
        for v in mesh.verts.iter_mut().flatten() {
            v.pos.z -= min;
            v.pos = v.pos * (height / (max - min));
            if !v.pos.to_array().iter().all(|p| p.is_finite()) {
                return Err("Invalid mesh dimensions".into());
            }
        }
        mesh.recompute_normals();
        let name = self.unique_name(base);
        let mut mat = format!("{name} projection");
        while self.data.materials.contains_key(&mat) {
            mat.push('_')
        }
        if texture.is_none() && slots.iter().any(|s| !self.data.materials.contains_key(s)) {
            return Err("Source materials are missing. Bake a texture before accepting".into());
        }
        self.push_undo(format!("reconstruct:{name}"));
        if let Some(texture) = texture {
            self.data.materials.insert(
                mat.clone(),
                Material {
                    name: mat.clone(),
                    base_color: [1.; 4],
                    texture: Some(texture),
                    ..Default::default()
                },
            );
            slots = vec![mat];
        } else if slots.is_empty() {
            slots.push("DefaultMat".into())
        }
        self.data.objects.push(SceneObject {
            name: name.clone(),
            data: ObjectData::Mesh { mesh },
            parent: None,
            location: [0.; 3],
            rotation_deg: [0.; 3],
            scale: [1.; 3],
            visible: true,
            modifiers: vec![],
            materials: slots,
            geometry_graph: None,
        });
        self.data.active_object = Some(name.clone());
        self.data.selected_objects = vec![name.clone()];
        self.data.mode = InteractionMode::Object;
        self.rebuild_all_caches();
        Ok(name)
    }
}
