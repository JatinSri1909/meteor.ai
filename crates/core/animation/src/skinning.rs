use super::*;
// ============================================================================
// Vertex Weighting & Linear Blend Skinning
// ============================================================================

pub(super) fn point_to_segment_distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 1e-8 {
        return (p - a).length();
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = a + ab * t;
    (p - proj).length()
}

/// Automatically computes normalized per-vertex bone weights based on inverse distance
/// to each bone's rest-pose `[head, tail]` segment.
pub fn auto_weight_mesh(
    mesh: &mut BMesh,
    mesh_world: &Mat4,
    armature: &Armature,
    armature_world: &Mat4,
    max_influences: usize,
    falloff_power: f32,
) -> usize {
    if armature.bones.is_empty() {
        return 0;
    }
    let arm_inv = armature_world.inverse().unwrap_or(Mat4::IDENTITY);
    let mesh_to_arm = arm_inv * *mesh_world;
    let max_inf = max_influences.clamp(1, 8);
    let power = falloff_power.clamp(1.0, 8.0);
    let mut weighted_verts = 0usize;

    for v in mesh.verts.iter_mut().flatten() {
        let p_arm = mesh_to_arm.transform_point(v.pos);
        let mut scores: Vec<(&str, f32)> = Vec::with_capacity(armature.bones.len());
        for b in &armature.bones {
            let d = point_to_segment_distance(
                p_arm,
                Vec3::from_array(b.head),
                Vec3::from_array(b.tail),
            );
            let w = 1.0 / (d + 0.02).powf(power);
            scores.push((b.name.as_str(), w));
        }
        scores.sort_by(|a, b| b.1.total_cmp(&a.1));
        scores.truncate(max_inf);
        let sum: f32 = scores.iter().map(|(_, w)| *w).sum();
        v.weights.clear();
        if sum > 1e-8 {
            for (bname, w) in scores {
                let nw = w / sum;
                if nw > 1e-4 {
                    v.weights.insert(bname.to_string(), nw);
                }
            }
            weighted_verts += 1;
        }
    }
    weighted_verts
}

/// Applies Linear Blend Skinning (LBS) to `mesh` in its local space using `armature`.
pub fn apply_armature_skinning(
    mesh: &mut BMesh,
    mesh_world: &Mat4,
    armature: &Armature,
    armature_world: &Mat4,
) {
    if armature.bones.is_empty() {
        return;
    }
    let skin_mats = armature.skinning_matrices();
    let arm_inv = armature_world.inverse().unwrap_or(Mat4::IDENTITY);
    let mesh_inv = mesh_world.inverse().unwrap_or(Mat4::IDENTITY);
    let mesh_to_arm = if armature.imported_inverse_binds.is_empty() {
        arm_inv * *mesh_world
    } else {
        Mat4::IDENTITY
    };
    let arm_to_mesh = mesh_inv * *armature_world;

    let mut changed = false;
    for v in mesh.verts.iter_mut().flatten() {
        if v.weights.is_empty() {
            continue;
        }
        let p_arm = mesh_to_arm.transform_point(v.pos);
        let mut acc = Vec3::ZERO;
        let mut w_sum = 0.0f32;
        for (bname, &w) in &v.weights {
            if w <= 1e-6 {
                continue;
            }
            if let Some(skin_m) = skin_mats.get(bname) {
                acc += skin_m.transform_point(p_arm) * w;
                w_sum += w;
            }
        }
        if w_sum > 1e-6 {
            let blended = acc * (1.0 / w_sum);
            v.pos = arm_to_mesh.transform_point(blended);
            changed = true;
        }
    }
    if changed {
        mesh.recompute_normals();
    }
}
