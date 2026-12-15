use math::Vec3;
use mesh::bmesh::BMesh;
pub use mesh::modifiers::*;
use std::collections::HashMap;
/// Evaluates `Multires` up to `target_level` (`1..=4`) returning:
/// - `sculpted_mesh`: mesh with `target_level`'s existing displacement applied (ready to sculpt)
/// - `ref_positions`: vertex positions at `target_level` BEFORE `target_level`'s displacement
/// - `ref_frames`: local `(T, B, N)` frames at `target_level` BEFORE `target_level`'s displacement
pub fn evaluate_multires_sculpt_target(
    base: &BMesh,
    levels: u8,
    sculpt_level: u8,
    smooth: bool,
    displacements: &HashMap<u8, Vec<[f32; 3]>>,
) -> (BMesh, Vec<Vec3>, Vec<(Vec3, Vec3, Vec3)>) {
    let target_level = sculpt_level.min(levels).min(4);
    let mut mesh = base.clone();
    mesh.rebuild_caches();
    mesh.recompute_normals();
    if target_level == 0 {
        let ref_positions: Vec<Vec3> = mesh
            .vert_ids()
            .into_iter()
            .map(|vid| mesh.vert(vid).unwrap().pos)
            .collect();
        let ref_frames = compute_vertex_frames(&mesh);
        return (mesh, ref_positions, ref_frames);
    }

    // Evaluate all levels strictly below target_level with their displacements
    for lv in 1..target_level {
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

    // Subdivide to target_level and capture the un-displaced reference surface
    mesh = apply_catmull_clark(&mesh, smooth);
    mesh.recompute_normals();
    let vids = mesh.vert_ids();
    let ref_positions: Vec<Vec3> = vids
        .iter()
        .map(|&vid| mesh.vert(vid).unwrap().pos)
        .collect();
    let ref_frames = compute_vertex_frames(&mesh);

    // Apply existing displacement at target_level
    if let Some(deltas) = displacements.get(&target_level) {
        if deltas.len() == vids.len() {
            for ((vid, &d), &(t, b, n)) in
                vids.into_iter().zip(deltas.iter()).zip(ref_frames.iter())
            {
                if let Some(v) = mesh.vert_mut(vid) {
                    v.pos += t * d[0] + b * d[1] + n * d[2];
                }
            }
            mesh.recompute_normals();
        }
    }
    (mesh, ref_positions, ref_frames)
}

/// Projects sculpted vertex positions back into the level's local `(T, B, N)` tangent frames.
pub fn encode_multires_displacements(
    sculpted: &BMesh,
    ref_positions: &[Vec3],
    ref_frames: &[(Vec3, Vec3, Vec3)],
) -> Vec<[f32; 3]> {
    let vids = sculpted.vert_ids();
    let mut out = Vec::with_capacity(vids.len());
    for ((vid, &ref_p), &(t, b, n)) in vids
        .into_iter()
        .zip(ref_positions.iter())
        .zip(ref_frames.iter())
    {
        let p = sculpted.vert(vid).map(|v| v.pos).unwrap_or(ref_p);
        let d = p - ref_p;
        out.push([d.dot(t), d.dot(b), d.dot(n)]);
    }
    out
}

/// Conforms the level-0 base cage to the current sculpted Multires surface (`apply_base`)
/// and rebases the `target_level` displacements so the high-resolution surface is preserved.
pub fn multires_apply_base(
    base: &mut BMesh,
    levels: u8,
    sculpt_level: u8,
    smooth: bool,
    displacements: &mut HashMap<u8, Vec<[f32; 3]>>,
) {
    let target_level = sculpt_level.min(levels).min(4);
    if target_level == 0 {
        return;
    }
    // 1. Evaluate current sculpted surface at target_level
    let sculpted = evaluate_multires(base, levels, target_level, smooth, displacements);
    let sculpted_vids = sculpted.vert_ids();

    // 2. Evaluate un-displaced limit surface and trace base vertex indices across Catmull-Clark steps
    let base_vids = base.vert_ids();
    let mut tracked_idx: Vec<usize> = (0..base_vids.len()).collect();
    let mut limit_mesh = base.clone();
    limit_mesh.rebuild_caches();
    for _ in 1..=target_level {
        let nf = limit_mesh.face_ids().len();
        let ne = limit_mesh.edge_ids().len();
        let offset = nf + ne;
        for idx in &mut tracked_idx {
            *idx += offset;
        }
        limit_mesh = apply_catmull_clark(&limit_mesh, smooth);
    }
    let limit_vids = limit_mesh.vert_ids();

    // 3. Shift base cage vertices by the sculpted delta at their corresponding high-res vertex
    for (i, &bvid) in base_vids.iter().enumerate() {
        let hi = tracked_idx[i];
        if hi < sculpted_vids.len() && hi < limit_vids.len() {
            let sp = sculpted.vert(sculpted_vids[hi]).unwrap().pos;
            let lp = limit_mesh.vert(limit_vids[hi]).unwrap().pos;
            let delta = sp - lp;
            if let Some(bv) = base.vert_mut(bvid) {
                bv.pos += delta;
            }
        }
    }
    base.recompute_normals();

    // 4. Clear intermediate displacements <= target_level and re-encode target_level against updated base
    for lv in 1..=target_level {
        displacements.remove(&lv);
    }
    let (_, new_ref_pos, new_ref_frames) =
        evaluate_multires_sculpt_target(base, levels, target_level, smooth, displacements);
    if new_ref_pos.len() == sculpted_vids.len() {
        let rebased = encode_multires_displacements(&sculpted, &new_ref_pos, &new_ref_frames);
        displacements.insert(target_level, rebased);
    }
}
