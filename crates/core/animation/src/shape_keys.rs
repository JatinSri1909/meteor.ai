use super::*;
// ============================================================================
// Shape Keys / Blendshapes
// ============================================================================

pub fn apply_shape_keys(mesh: &mut BMesh) {
    if mesh.shape_keys.is_empty() {
        return;
    }
    let mut changed = false;
    let data = &mut **mesh;
    for sk in &data.shape_keys {
        let w = sk.value.clamp(sk.min, sk.max);
        if w.abs() <= 1e-6 {
            continue;
        }
        for (&vid_raw, &delta) in &sk.deltas {
            if let Some(Some(v)) = data.verts.get_mut(vid_raw as usize) {
                v.pos.x += delta[0] * w;
                v.pos.y += delta[1] * w;
                v.pos.z += delta[2] * w;
                changed = true;
            }
        }
    }
    if changed {
        mesh.recompute_normals();
    }
}
