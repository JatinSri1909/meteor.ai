use super::*;
impl Scene {
    // ========================================================================
    // Rigging, Skinning, Shape Keys & Timeline Animation
    // ========================================================================

    pub fn add_armature(
        &mut self,
        name: Option<&str>,
        bones: Vec<Bone>,
        location: [f32; 3],
        rotation_deg: [f32; 3],
        scale: [f32; 3],
    ) -> Result<String, String> {
        let mut arm = Armature::default();
        if bones.is_empty() {
            arm.add_bone(Bone::new("Root", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], None))?;
        } else {
            for b in bones {
                arm.add_bone(b)?;
            }
        }
        let final_name = self.unique_name(name.unwrap_or("Armature"));
        self.push_undo(format!("add_armature:{}", final_name));
        self.data.objects.push(SceneObject {
            name: final_name.clone(),
            data: ObjectData::Armature { armature: arm },
            parent: None,
            location,
            rotation_deg,
            scale,
            visible: true,
            modifiers: Vec::new(),
            materials: Vec::new(),
            geometry_graph: None,
        });
        self.data.active_object = Some(final_name.clone());
        Ok(final_name)
    }

    pub fn add_bone_to_armature(&mut self, armature_name: &str, bone: Bone) -> Result<(), String> {
        // Validate before pushing undo
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            let mut test = armature.clone();
            test.add_bone(bone.clone())?;
        }
        self.push_undo(format!("add_bone:{}:{}", armature_name, bone.name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            armature.add_bone(bone)?;
        }
        Ok(())
    }

    pub fn remove_bone_from_armature(
        &mut self,
        armature_name: &str,
        bone_name: &str,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            if armature.find_bone(bone_name).is_none() {
                return Err(format!("Bone '{}' not found", bone_name));
            }
        }
        self.push_undo(format!("remove_bone:{}:{}", armature_name, bone_name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            armature.remove_bone(bone_name)?;
        }
        Ok(())
    }

    pub fn reparent_bone_in_armature(
        &mut self,
        armature_name: &str,
        bone_name: &str,
        new_parent: Option<String>,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            let mut test = armature.clone();
            test.reparent_bone(bone_name, new_parent.clone())?;
        }
        self.push_undo(format!("reparent_bone:{}:{}", armature_name, bone_name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            armature.reparent_bone(bone_name, new_parent)?;
        }
        Ok(())
    }

    pub fn pose_bone(
        &mut self,
        armature_name: &str,
        bone_name: &str,
        location: Option<[f32; 3]>,
        rotation_deg: Option<[f32; 3]>,
        scale: Option<[f32; 3]>,
        reset: bool,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            if armature.find_bone(bone_name).is_none() {
                return Err(format!(
                    "Bone '{}' not found in '{}'",
                    bone_name, armature_name
                ));
            }
        }
        self.push_undo(format!("pose_bone:{}:{}", armature_name, bone_name));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            if let Some(b) = armature.find_bone_mut(bone_name) {
                if reset {
                    b.pose_location = [0.0, 0.0, 0.0];
                    b.pose_rotation_deg = [0.0, 0.0, 0.0];
                    b.pose_scale = [1.0, 1.0, 1.0];
                }
                if let Some(l) = location {
                    b.pose_location = l;
                }
                if let Some(r) = rotation_deg {
                    b.pose_rotation_deg = r;
                }
                if let Some(s) = scale {
                    b.pose_scale = s;
                }
            }
        }
        Ok(())
    }

    pub fn set_bone_constraint(
        &mut self,
        armature_name: &str,
        bone_name: &str,
        constraint: BoneConstraint,
        replace_same_kind: bool,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            if armature.find_bone(bone_name).is_none() {
                return Err(format!(
                    "Bone '{}' not found in '{}'",
                    bone_name, armature_name
                ));
            }
        }
        self.push_undo(format!(
            "set_bone_constraint:{}:{}",
            armature_name, bone_name
        ));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            if let Some(b) = armature.find_bone_mut(bone_name) {
                if replace_same_kind {
                    let disc = std::mem::discriminant(&constraint);
                    b.constraints.retain(|c| std::mem::discriminant(c) != disc);
                }
                b.constraints.push(constraint);
            }
        }
        Ok(())
    }

    pub fn clear_bone_constraints(
        &mut self,
        armature_name: &str,
        bone_name: &str,
    ) -> Result<(), String> {
        {
            let obj = self
                .find_object(armature_name)
                .ok_or_else(|| format!("Armature '{}' not found", armature_name))?;
            let ObjectData::Armature { armature } = &obj.data else {
                return Err(format!("Object '{}' is not an armature", armature_name));
            };
            if armature.find_bone(bone_name).is_none() {
                return Err(format!(
                    "Bone '{}' not found in '{}'",
                    bone_name, armature_name
                ));
            }
        }
        self.push_undo(format!(
            "clear_bone_constraints:{}:{}",
            armature_name, bone_name
        ));
        if let Some(ObjectData::Armature { armature }) =
            self.find_object_mut(armature_name).map(|o| &mut o.data)
        {
            if let Some(b) = armature.find_bone_mut(bone_name) {
                b.constraints.clear();
            }
        }
        Ok(())
    }

    pub fn skin_mesh_auto_weights(
        &mut self,
        mesh_name: &str,
        armature_name: &str,
        max_influences: usize,
        falloff_power: f32,
        add_modifier: bool,
    ) -> Result<usize, String> {
        let arm_clone = match self.find_object(armature_name) {
            Some(o) => match &o.data {
                ObjectData::Armature { armature } => armature.clone(),
                _ => return Err(format!("Object '{}' is not an armature", armature_name)),
            },
            None => return Err(format!("Armature '{}' not found", armature_name)),
        };
        match self.find_object(mesh_name) {
            Some(o) if matches!(o.data, ObjectData::Mesh { .. }) => {}
            Some(_) => return Err(format!("Object '{}' is not a mesh", mesh_name)),
            None => return Err(format!("Mesh '{}' not found", mesh_name)),
        }
        let mesh_world = self.object_world_matrix(mesh_name);
        let arm_world = self.object_world_matrix(armature_name);
        self.push_undo(format!("skin_mesh:{}:{}", mesh_name, armature_name));
        let obj = self.find_object_mut(mesh_name).unwrap();
        let weighted = if let ObjectData::Mesh { mesh } = &mut obj.data {
            auto_weight_mesh(
                mesh,
                &mesh_world,
                &arm_clone,
                &arm_world,
                max_influences,
                falloff_power,
            )
        } else {
            0
        };
        if add_modifier {
            let has_mod = obj.modifiers.iter().any(
                |m| matches!(m, Modifier::Armature { armature, .. } if armature == armature_name),
            );
            if !has_mod {
                obj.modifiers.push(Modifier::Armature {
                    armature: armature_name.to_string(),
                    enabled: true,
                });
            }
        }
        Ok(weighted)
    }

    pub fn set_vertex_weights(
        &mut self,
        mesh_name: &str,
        bone_name: &str,
        vert_indices: &[u32],
        weight: f32,
        normalize: bool,
    ) -> Result<usize, String> {
        match self.find_object(mesh_name) {
            Some(o) if matches!(o.data, ObjectData::Mesh { .. }) => {}
            Some(_) => return Err(format!("Object '{}' is not a mesh", mesh_name)),
            None => return Err(format!("Mesh '{}' not found", mesh_name)),
        }
        self.push_undo(format!("set_vertex_weights:{}:{}", mesh_name, bone_name));
        let mut updated = 0usize;
        if let Some(ObjectData::Mesh { mesh }) =
            self.find_object_mut(mesh_name).map(|o| &mut o.data)
        {
            let w = weight.clamp(0.0, 1.0);
            for &vi in vert_indices {
                if let Some(Some(v)) = mesh.verts.get_mut(vi as usize) {
                    if w <= 1e-6 {
                        v.weights.remove(bone_name);
                    } else {
                        v.weights.insert(bone_name.to_string(), w);
                    }
                    if normalize {
                        let sum: f32 = v.weights.values().sum();
                        if sum > 1e-6 {
                            for val in v.weights.values_mut() {
                                *val /= sum;
                            }
                        }
                    }
                    updated += 1;
                }
            }
        }
        Ok(updated)
    }

    pub fn add_shape_key(
        &mut self,
        mesh_name: &str,
        key_name: &str,
        deltas: std::collections::BTreeMap<u32, [f32; 3]>,
        value: f32,
    ) -> Result<(), String> {
        if key_name.trim().is_empty() {
            return Err("Shape key name cannot be empty".into());
        }
        match self.find_object(mesh_name) {
            Some(o) if matches!(o.data, ObjectData::Mesh { .. }) => {}
            Some(_) => return Err(format!("Object '{}' is not a mesh", mesh_name)),
            None => return Err(format!("Mesh '{}' not found", mesh_name)),
        }
        self.push_undo(format!("add_shape_key:{}:{}", mesh_name, key_name));
        if let Some(ObjectData::Mesh { mesh }) =
            self.find_object_mut(mesh_name).map(|o| &mut o.data)
        {
            if let Some(existing) = mesh.shape_keys.iter_mut().find(|sk| sk.name == key_name) {
                existing.deltas = deltas;
                existing.value = value.clamp(existing.min, existing.max);
            } else {
                let mut sk = ShapeKey::new(key_name);
                sk.deltas = deltas;
                sk.value = value.clamp(sk.min, sk.max);
                mesh.shape_keys.push(sk);
            }
        }
        Ok(())
    }

    pub fn set_shape_key_value(
        &mut self,
        mesh_name: &str,
        key_name: &str,
        value: f32,
    ) -> Result<f32, String> {
        let obj = self
            .find_object(mesh_name)
            .ok_or_else(|| format!("Mesh '{}' not found", mesh_name))?;
        let ObjectData::Mesh { mesh } = &obj.data else {
            return Err(format!("Object '{}' is not a mesh", mesh_name));
        };
        if !mesh.shape_keys.iter().any(|sk| sk.name == key_name) {
            return Err(format!(
                "Shape key '{}' not found on '{}'",
                key_name, mesh_name
            ));
        }
        self.push_undo(format!("set_shape_key:{}:{}", mesh_name, key_name));
        let mut clamped = value;
        if let Some(ObjectData::Mesh { mesh }) =
            self.find_object_mut(mesh_name).map(|o| &mut o.data)
        {
            if let Some(sk) = mesh.shape_keys.iter_mut().find(|sk| sk.name == key_name) {
                clamped = value.clamp(sk.min, sk.max);
                sk.value = clamped;
            }
        }
        Ok(clamped)
    }

    pub fn remove_shape_key(&mut self, mesh_name: &str, key_name: &str) -> Result<(), String> {
        let obj = self
            .find_object(mesh_name)
            .ok_or_else(|| format!("Mesh '{}' not found", mesh_name))?;
        let ObjectData::Mesh { mesh } = &obj.data else {
            return Err(format!("Object '{}' is not a mesh", mesh_name));
        };
        if !mesh.shape_keys.iter().any(|sk| sk.name == key_name) {
            return Err(format!(
                "Shape key '{}' not found on '{}'",
                key_name, mesh_name
            ));
        }
        self.push_undo(format!("remove_shape_key:{}:{}", mesh_name, key_name));
        if let Some(ObjectData::Mesh { mesh }) =
            self.find_object_mut(mesh_name).map(|o| &mut o.data)
        {
            mesh.shape_keys.retain(|sk| sk.name != key_name);
        }
        Ok(())
    }

    pub fn insert_keyframe(
        &mut self,
        target: AnimationTarget,
        frame: f32,
        value: Vec<f32>,
        interpolation: InterpolationMode,
    ) -> Result<(), String> {
        if !frame.is_finite() {
            return Err("Keyframe frame must be a finite number".into());
        }
        if value.is_empty() || value.iter().any(|v| !v.is_finite()) {
            return Err("Keyframe value must be non-empty and finite".into());
        }
        let expected_len = match &target {
            AnimationTarget::ObjectLocation { .. }
            | AnimationTarget::ObjectRotation { .. }
            | AnimationTarget::ObjectScale { .. }
            | AnimationTarget::BoneLocation { .. }
            | AnimationTarget::BoneRotation { .. }
            | AnimationTarget::BoneScale { .. } => 3,
            AnimationTarget::ShapeKeyValue { .. } => 1,
        };
        if value.len() != expected_len {
            return Err(format!(
                "Keyframe target {:?} requires {} value(s), got {}",
                target,
                expected_len,
                value.len()
            ));
        }
        self.push_undo(format!("insert_keyframe:{:.2}", frame));
        self.data
            .animation
            .insert_keyframe(target, frame, value, interpolation);
        Ok(())
    }

    pub fn delete_keyframe(&mut self, target: &AnimationTarget, frame: f32) -> bool {
        let exists = self.data.animation.tracks.iter().any(|t| {
            &t.target == target && t.keyframes.iter().any(|k| (k.frame - frame).abs() < 1e-3)
        });
        if !exists {
            return false;
        }
        self.push_undo(format!("delete_keyframe:{:.2}", frame));
        self.data.animation.delete_keyframe(target, frame)
    }

    /// Moves the timeline to `frame` and evaluates all animation tracks onto objects, bones, and shape keys.
    pub fn set_frame(&mut self, frame: f32) {
        self.data.animation.current_frame = frame;
        let tracks = self.data.animation.tracks.clone();
        for track in &tracks {
            let Some(val) = track.evaluate(frame) else {
                continue;
            };
            match &track.target {
                AnimationTarget::ObjectLocation { object } if val.len() >= 3 => {
                    if let Some(obj) = self.find_object_mut(object) {
                        obj.location = [val[0], val[1], val[2]];
                    }
                }
                AnimationTarget::ObjectRotation { object } if val.len() >= 3 => {
                    if let Some(obj) = self.find_object_mut(object) {
                        obj.rotation_deg = [val[0], val[1], val[2]];
                    }
                }
                AnimationTarget::ObjectScale { object } if val.len() >= 3 => {
                    if let Some(obj) = self.find_object_mut(object) {
                        obj.scale = [val[0], val[1], val[2]];
                    }
                }
                AnimationTarget::BoneLocation { armature, bone } if val.len() >= 3 => {
                    if let Some(ObjectData::Armature { armature: arm }) =
                        self.find_object_mut(armature).map(|o| &mut o.data)
                    {
                        if let Some(b) = arm.find_bone_mut(bone) {
                            b.pose_location = [val[0], val[1], val[2]];
                        }
                    }
                }
                AnimationTarget::BoneRotation { armature, bone } if val.len() >= 3 => {
                    if let Some(ObjectData::Armature { armature: arm }) =
                        self.find_object_mut(armature).map(|o| &mut o.data)
                    {
                        if let Some(b) = arm.find_bone_mut(bone) {
                            b.pose_rotation_deg = [val[0], val[1], val[2]];
                        }
                    }
                }
                AnimationTarget::BoneScale { armature, bone } if val.len() >= 3 => {
                    if let Some(ObjectData::Armature { armature: arm }) =
                        self.find_object_mut(armature).map(|o| &mut o.data)
                    {
                        if let Some(b) = arm.find_bone_mut(bone) {
                            b.pose_scale = [val[0], val[1], val[2]];
                        }
                    }
                }
                AnimationTarget::ShapeKeyValue { object, shape_key } if !val.is_empty() => {
                    if let Some(ObjectData::Mesh { mesh }) =
                        self.find_object_mut(object).map(|o| &mut o.data)
                    {
                        if let Some(sk) = mesh.shape_keys.iter_mut().find(|s| &s.name == shape_key)
                        {
                            sk.value = val[0].clamp(sk.min, sk.max);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Evaluates the scene at an arbitrary fractional frame on an isolated snapshot
    /// without mutating the live timeline or writing history.
    pub fn snapshot_at_frame(&self, frame: f32) -> Scene {
        let mut snap = Scene::new();
        snap.data = self.data.clone();
        snap.disable_history();
        let lo = snap.data.animation.frame_start;
        let hi = snap.data.animation.frame_end;
        let clamped = if hi >= lo { frame.clamp(lo, hi) } else { frame };
        snap.set_frame(clamped);
        snap
    }
}
