use super::*;
pub(super) fn falloff_weight(d: f32, radius: f32, kind: FalloffType) -> f32 {
    if radius <= 1e-8 || d >= radius {
        return 0.0;
    }
    let t = 1.0 - (d / radius).clamp(0.0, 1.0);
    match kind {
        FalloffType::Smooth => 3.0 * t * t - 2.0 * t * t * t,
        FalloffType::Sphere => (1.0 - (1.0 - t) * (1.0 - t)).max(0.0).sqrt(),
        FalloffType::Root => t.sqrt(),
        FalloffType::Linear => t,
        FalloffType::Sharp => t * t,
        FalloffType::Constant => 1.0,
    }
}

pub fn transform_selection(
    bm: &mut BMesh,
    translate: [f32; 3],
    rotate_deg: [f32; 3],
    scale: [f32; 3],
    pivot_mode: PivotMode,
    cursor_local: Vec3,
    proportional: Option<ProportionalEdit>,
) -> Result<SelectionSummary, String> {
    let selected_verts: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
        .collect();
    if selected_verts.is_empty() {
        return Err("No vertices selected for transform".into());
    }

    let t_vec = Vec3::from_array(translate);
    let r_mat = Mat4::from_euler_xyz_deg(Vec3::from_array(rotate_deg));
    let s_vec = Vec3::from_array(scale);

    if pivot_mode == PivotMode::IndividualOrigins && proportional.is_none() {
        let sel_set: HashSet<VertId> = selected_verts.iter().copied().collect();
        let mut visited = HashSet::new();
        for &start in &selected_verts {
            if !visited.insert(start) {
                continue;
            }
            let mut island = vec![start];
            let mut queue = std::collections::VecDeque::new();
            queue.push_back(start);
            while let Some(v) = queue.pop_front() {
                if let Some(bmv) = bm.vert(v) {
                    for &eid in &bmv.edges {
                        if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(v)) {
                            if sel_set.contains(&ov) && visited.insert(ov) {
                                island.push(ov);
                                queue.push_back(ov);
                            }
                        }
                    }
                }
            }
            let pivot: Vec3 = island
                .iter()
                .map(|&v| bm.vert(v).unwrap().pos)
                .fold(Vec3::ZERO, |a, b| a + b)
                / (island.len() as f32);
            let local_xf =
                Mat4::translation(pivot) * r_mat * Mat4::scale(s_vec) * Mat4::translation(-pivot);
            for vid in island {
                let old_pos = bm.vert(vid).unwrap().pos;
                bm.vert_mut(vid).unwrap().pos = local_xf.transform_point(old_pos) + t_vec;
            }
        }
        bm.recompute_normals();
        return Ok(summarize_selection(bm));
    }

    let pivot = match pivot_mode {
        PivotMode::Median | PivotMode::IndividualOrigins => {
            let sum: Vec3 = selected_verts
                .iter()
                .map(|&v| bm.vert(v).unwrap().pos)
                .fold(Vec3::ZERO, |a, b| a + b);
            sum / (selected_verts.len() as f32)
        }
        PivotMode::Origin => Vec3::ZERO,
        PivotMode::Cursor => cursor_local,
        PivotMode::Custom { point } => Vec3::from_array(point),
    };

    let local_xf =
        Mat4::translation(pivot) * r_mat * Mat4::scale(s_vec) * Mat4::translation(-pivot);

    if let Some(prop) = proportional {
        let sel_set: HashSet<VertId> = selected_verts.iter().copied().collect();
        let sel_positions: Vec<Vec3> = selected_verts
            .iter()
            .map(|&v| bm.vert(v).unwrap().pos)
            .collect();

        for vid in bm.vert_ids() {
            let old_pos = bm.vert(vid).unwrap().pos;
            let w = if sel_set.contains(&vid) {
                1.0
            } else {
                let min_d = sel_positions
                    .iter()
                    .map(|&sp| sp.distance(old_pos))
                    .reduce(f32::min)
                    .unwrap_or(f32::INFINITY);
                falloff_weight(min_d, prop.radius, prop.falloff)
            };
            if w > 0.0 {
                let target_pos = local_xf.transform_point(old_pos) + t_vec;
                bm.vert_mut(vid).unwrap().pos = old_pos.lerp(target_pos, w);
            }
        }
    } else {
        for vid in selected_verts {
            let old_pos = bm.vert(vid).unwrap().pos;
            bm.vert_mut(vid).unwrap().pos = local_xf.transform_point(old_pos) + t_vec;
        }
    }

    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

pub fn smooth_vertices(bm: &mut BMesh, iterations: usize, factor: f32) -> SelectionSummary {
    let sel: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
        .collect();
    let targets = if sel.is_empty() { bm.vert_ids() } else { sel };

    for _ in 0..iterations.max(1) {
        let mut new_positions = Vec::with_capacity(targets.len());
        for &vid in &targets {
            let v = bm.vert(vid).unwrap();
            let mut sum = Vec3::ZERO;
            let mut count = 0usize;
            for &eid in &v.edges {
                if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                    if let Some(op) = bm.vert(ov) {
                        sum += op.pos;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                let avg = sum / (count as f32);
                new_positions.push((vid, v.pos.lerp(avg, factor.clamp(0.0, 1.0))));
            }
        }
        for (vid, np) in new_positions {
            if let Some(v) = bm.vert_mut(vid) {
                v.pos = np;
            }
        }
    }
    bm.recompute_normals();
    summarize_selection(bm)
}

pub fn to_sphere(
    bm: &mut BMesh,
    factor: f32,
    radius: Option<f32>,
) -> Result<SelectionSummary, String> {
    let sel: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
        .collect();
    if sel.is_empty() {
        return Err("No vertices selected for to_sphere".into());
    }
    let center = sel
        .iter()
        .map(|&v| bm.vert(v).unwrap().pos)
        .fold(Vec3::ZERO, |a, b| a + b)
        / (sel.len() as f32);
    let avg_r = radius.unwrap_or_else(|| {
        sel.iter()
            .map(|&v| bm.vert(v).unwrap().pos.distance(center))
            .sum::<f32>()
            / (sel.len() as f32)
    });
    let t = factor.clamp(0.0, 1.0);
    for vid in sel {
        let p = bm.vert(vid).unwrap().pos;
        let dir = (p - center).normalized_or(Vec3::Z);
        let sphere_p = center + dir * avg_r;
        bm.vert_mut(vid).unwrap().pos = p.lerp(sphere_p, t);
    }
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

pub fn flatten(bm: &mut BMesh, axis: Axis) -> Result<SelectionSummary, String> {
    let sel: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
        .collect();
    if sel.is_empty() {
        return Err("No vertices selected for flatten".into());
    }
    let avg = sel
        .iter()
        .map(|&v| bm.vert(v).unwrap().pos.get(axis))
        .sum::<f32>()
        / (sel.len() as f32);
    for vid in sel {
        bm.vert_mut(vid).unwrap().pos.set(axis, avg);
    }
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}
