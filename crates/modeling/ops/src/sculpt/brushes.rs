use super::*;
pub(super) fn apply_grab_dab(
    bm: &mut BMesh,
    center: Vec3,
    delta: Vec3,
    radius: f32,
    symmetry_x: bool,
) -> usize {
    let mut count = 0;
    for vid in bm.vert_ids() {
        let v = bm.vert(vid).unwrap();
        let unmasked = 1.0 - v.mask.clamp(0.0, 1.0);
        if unmasked <= 1e-4 {
            continue;
        }
        let pos = v.pos;
        let d = pos.distance(center);
        let w = smooth_falloff(d, radius) * unmasked;
        if w > 0.0 {
            let mut np = pos + delta * w;
            if symmetry_x && pos.x.abs() < 1e-4 {
                np.x = 0.0;
            }
            bm.vert_mut(vid).unwrap().pos = np;
            count += 1;
        }
    }
    count
}

pub(super) fn apply_surface_dab(
    bm: &mut BMesh,
    brush: SculptBrush,
    dab: Vec3,
    radius: f32,
    strength: f32,
    symmetry_x: bool,
) -> usize {
    let r2 = radius * radius;
    let mut affected: Vec<(VertId, f32, Vec3, Vec3)> = Vec::new();
    let mut avg_norm = Vec3::ZERO;
    let mut avg_pos = Vec3::ZERO;
    let mut w_sum = 0.0f32;

    for vid in bm.vert_ids() {
        let v = bm.vert(vid).unwrap();
        let d2 = v.pos.distance_sq(dab);
        if d2 < r2 {
            let base_w = smooth_falloff(d2.sqrt(), radius);
            let w = if brush == SculptBrush::Mask {
                base_w
            } else {
                base_w * (1.0 - v.mask.clamp(0.0, 1.0))
            };
            if w > 1e-5 {
                affected.push((vid, w, v.pos, v.normal));
                avg_norm += v.normal * w;
                avg_pos += v.pos * w;
                w_sum += w;
            }
        }
    }

    if affected.is_empty() || w_sum <= 1e-7 {
        return 0;
    }
    let plane_norm = avg_norm.normalized_or(Vec3::Z);
    let plane_pt = avg_pos / w_sum;

    match brush {
        SculptBrush::Mask => {
            for &(vid, w, _, _) in &affected {
                if let Some(v) = bm.vert_mut(vid) {
                    v.mask = (v.mask + w * strength).clamp(0.0, 1.0);
                }
            }
        }
        SculptBrush::Smooth => {
            let mut updates = Vec::with_capacity(affected.len());
            for &(vid, w, pos, _) in &affected {
                let v = bm.vert(vid).unwrap();
                let mut sum = Vec3::ZERO;
                let mut cnt = 0usize;
                for &eid in &v.edges {
                    if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                        sum += bm.vert(ov).unwrap().pos;
                        cnt += 1;
                    }
                }
                if cnt > 0 {
                    let avg = sum / (cnt as f32);
                    let t = (w * strength.abs()).clamp(0.0, 0.85);
                    let mut np = pos.lerp(avg, t);
                    if symmetry_x && pos.x.abs() < 1e-4 {
                        np.x = 0.0;
                    }
                    updates.push((vid, np));
                }
            }
            for (vid, np) in updates {
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Draw => {
            let disp = plane_norm * (radius * 0.48 * strength);
            for &(vid, w, pos, _) in &affected {
                let mut np = pos + disp * w;
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Clay => {
            let target_pt = plane_pt + plane_norm * (radius * 0.32 * strength);
            for &(vid, w, pos, _) in &affected {
                let dist_to_plane = (pos - target_pt).dot(plane_norm);
                let flat_pos = pos - plane_norm * dist_to_plane;
                let t = (w * strength.abs() * 0.75).clamp(0.0, 0.92);
                let mut np = pos.lerp(flat_pos, t);
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Crease => {
            for &(vid, w, pos, norm) in &affected {
                // Pinch toward dab center + push inward along normal
                let to_center = dab - pos;
                let tangent_pull = to_center - plane_norm * to_center.dot(plane_norm);
                let pinch = tangent_pull * (w * 0.42 * strength.abs());
                let carve = norm * (-radius * 0.45 * strength * w * w);
                let mut np = pos + pinch + carve;
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Inflate => {
            for &(vid, w, pos, norm) in &affected {
                let mut np = pos + norm * (radius * 0.25 * strength * w);
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Flatten => {
            for &(vid, w, pos, _) in &affected {
                let dist = (pos - plane_pt).dot(plane_norm);
                let projected = pos - plane_norm * dist;
                let t = (w * strength.abs()).clamp(0.0, 0.95);
                let mut np = pos.lerp(projected, t);
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Pinch => {
            for &(vid, w, pos, _) in &affected {
                let to_center = dab - pos;
                let tangent_pull = to_center - plane_norm * to_center.dot(plane_norm);
                let mut np = pos + tangent_pull * (w * 0.4 * strength).clamp(-0.6, 0.6);
                if symmetry_x && pos.x.abs() < 1e-4 {
                    np.x = 0.0;
                }
                bm.vert_mut(vid).unwrap().pos = np;
            }
        }
        SculptBrush::Grab | SculptBrush::SnakeHook => {}
    }

    affected.len()
}
