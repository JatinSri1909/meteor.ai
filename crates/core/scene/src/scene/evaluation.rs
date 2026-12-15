use super::*;
impl Scene {
    pub(super) fn evaluate_uncached(&self, name: &str) -> Option<BMesh> {
        let obj = self.find_object(name)?;
        let base_mesh: BMesh = match &obj.data {
            ObjectData::Mesh { mesh } => mesh.clone(),
            ObjectData::Curve { curve } => curve.to_bmesh().ok()?,
            ObjectData::Text { text } => text.to_bmesh().ok()?,
            ObjectData::Instance { source } => {
                if !matches!(
                    self.find_object(source)?.data,
                    ObjectData::Mesh { .. } | ObjectData::Curve { .. } | ObjectData::Text { .. }
                ) {
                    return None;
                }
                self.evaluated_mesh(source)?
            }
            _ => return None,
        };
        let mut mesh = base_mesh;
        apply_shape_keys(&mut mesh);
        if obj.modifiers.is_empty() {
            return Some(mesh);
        }
        let my_world = self.object_world_matrix(name);
        let my_world_inv = my_world.inverse().unwrap_or(Mat4::IDENTITY);
        for m in &obj.modifiers {
            if !m.is_enabled() {
                continue;
            }
            if let Modifier::Armature {
                armature: arm_name, ..
            } = m
            {
                if let Some(arm_obj) = self.find_object(arm_name) {
                    if let ObjectData::Armature { armature } = &arm_obj.data {
                        let arm_world = self.object_world_matrix(arm_name);
                        apply_armature_skinning(&mut mesh, &my_world, armature, &arm_world);
                    }
                }
            } else {
                mesh = evaluate_modifiers(&mesh, std::slice::from_ref(m), |target_name| {
                    let target_obj = self.find_object(target_name)?;
                    let t_base: BMesh = match &target_obj.data {
                        ObjectData::Mesh { mesh: t_mesh } => t_mesh.clone(),
                        ObjectData::Curve { curve } => curve.to_bmesh().ok()?,
                        ObjectData::Text { text } => text.to_bmesh().ok()?,
                        _ => return None,
                    };
                    let mut eval_t = evaluate_modifiers(&t_base, &target_obj.modifiers, |_| None);
                    let rel_xf = my_world_inv * self.object_world_matrix(target_name);
                    eval_t.transform_all(&rel_xf);
                    Some(eval_t)
                });
            }
        }
        Some(mesh)
    }
}
