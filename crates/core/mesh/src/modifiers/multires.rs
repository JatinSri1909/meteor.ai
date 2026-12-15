use super::*;
// ============================================================================
// Multiresolution Subdivision & Tangent-Space Detail Helpers
// ============================================================================

/// Computes a deterministic local orthonormal tangent frame `(T, B, N)` for every
/// vertex of `bm` (in `bm.vert_ids()` order).
pub fn compute_vertex_frames(bm: &BMesh) -> Vec<(Vec3, Vec3, Vec3)> {
    let vids = bm.vert_ids();
    let mut frames = Vec::with_capacity(vids.len());
    for vid in vids {
        let Some(v) = bm.vert(vid) else {
            frames.push((Vec3::X, Vec3::Y, Vec3::Z));
            continue;
        };
        let n = v.normal.normalized_or(Vec3::Z);
        let mut tangent = Vec3::ZERO;
        for &eid in &v.edges {
            if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                if let Some(nb) = bm.vert(ov) {
                    let diff = nb.pos - v.pos;
                    let proj = diff - n * diff.dot(n);
                    if proj.length_sq() > 1e-10 {
                        tangent = proj.normalized();
                        break;
                    }
                }
            }
        }
        if tangent.length_sq() < 1e-8 {
            let fallback = if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
            tangent = fallback.cross(n).normalized_or(Vec3::X);
        }
        let bitangent = n.cross(tangent).normalized_or(Vec3::Y);
        frames.push((tangent, bitangent, n));
    }
    frames
}

/// Evaluates a `Multires` modifier up to `sculpt_level.min(levels).min(4)`, applying
/// stored per-level tangent-space displacements at each level `1..=target_level`.
pub fn evaluate_multires(
    base: &BMesh,
    levels: u8,
    sculpt_level: u8,
    smooth: bool,
    displacements: &HashMap<u8, Vec<[f32; 3]>>,
) -> BMesh {
    let target_level = sculpt_level.min(levels).min(4);
    let mut mesh = base.clone();
    mesh.rebuild_caches();
    mesh.recompute_normals();
    for lv in 1..=target_level {
        mesh = apply_catmull_clark(&mesh, smooth);
        mesh.recompute_normals();
        if let Some(deltas) = displacements.get(&lv) {
            let vids = mesh.vert_ids();
            if deltas.len() == vids.len() {
                let frames = compute_vertex_frames(&mesh);
                for ((vid, &d), &(t, b, n)) in
                    vids.into_iter().zip(deltas.iter()).zip(frames.iter())
                {
                    if let Some(v) = mesh.vert_mut(vid) {
                        v.pos += t * d[0] + b * d[1] + n * d[2];
                    }
                }
                mesh.recompute_normals();
            }
        }
    }
    mesh
}
