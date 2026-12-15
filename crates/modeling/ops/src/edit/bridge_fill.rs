use super::*;
/// Bridges two selected disconnected edge loops with quad faces.
pub fn bridge_edge_loops(
    bm: &mut BMesh,
    segments: usize,
    twist: i32,
) -> Result<SelectionSummary, String> {
    // If two disconnected faces (or face islands) are selected in Face mode,
    // automatically open them and bridge their boundary loops!
    let sel_faces: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&fid| bm.face(fid).map(|f| f.select).unwrap_or(false))
        .collect();
    if sel_faces.len() >= 2 {
        let sel_face_set: HashSet<FaceId> = sel_faces.iter().copied().collect();
        // Group selected faces into connected islands (sharing an edge)
        let mut visited_f = HashSet::new();
        let mut islands: Vec<Vec<FaceId>> = Vec::new();
        for &sf in &sel_faces {
            if !visited_f.insert(sf) {
                continue;
            }
            let mut island = vec![sf];
            let mut q = std::collections::VecDeque::new();
            q.push_back(sf);
            while let Some(cf) = q.pop_front() {
                for eid in bm.face_edges(cf) {
                    for nf in bm.edge_faces(eid) {
                        if sel_face_set.contains(&nf) && visited_f.insert(nf) {
                            island.push(nf);
                            q.push_back(nf);
                        }
                    }
                }
            }
            islands.push(island);
        }

        if islands.len() == 2 {
            let mut boundary_edges = Vec::new();
            for island in &islands {
                let iset: HashSet<FaceId> = island.iter().copied().collect();
                for &fid in island {
                    for eid in bm.face_edges(fid) {
                        let adj_in_island = bm
                            .edge_faces(eid)
                            .into_iter()
                            .filter(|nf| iset.contains(nf))
                            .count();
                        if adj_in_island == 1 {
                            boundary_edges.push(eid);
                        }
                    }
                }
            }
            for fid in sel_faces {
                bm.remove_face(fid, false);
            }
            clear_selection(bm);
            for eid in boundary_edges {
                if let Some(e) = bm.edge_mut(eid) {
                    e.select = true;
                }
            }
            bm.select_mode = SelectMode::Edge;
        }
    }

    let sel_edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();
    if sel_edges.len() < 6 {
        return Err("Select two edge loops (>= 3 edges each) to bridge".into());
    }

    // Partition selected edges into connected components
    let mut adj: HashMap<VertId, Vec<VertId>> = HashMap::new();
    for &eid in &sel_edges {
        let e = bm.edge(eid).unwrap();
        adj.entry(e.v1).or_default().push(e.v2);
        adj.entry(e.v2).or_default().push(e.v1);
    }

    let mut visited = HashSet::new();
    let mut loops: Vec<Vec<VertId>> = Vec::new();
    for &start in adj.keys() {
        if visited.contains(&start) {
            continue;
        }
        let mut ordered = Vec::new();
        let mut curr = start;
        let mut prev = None;
        loop {
            if !visited.insert(curr) {
                break;
            }
            ordered.push(curr);
            let next_opt = adj.get(&curr).and_then(|nbrs| {
                nbrs.iter()
                    .copied()
                    .find(|&n| Some(n) != prev && !visited.contains(&n))
            });
            match next_opt {
                Some(n) => {
                    prev = Some(curr);
                    curr = n;
                }
                None => break,
            }
        }
        if ordered.len() >= 3 {
            loops.push(ordered);
        }
    }

    if loops.len() != 2 {
        return Err(format!(
            "Expected exactly 2 selected edge loops to bridge, found {}",
            loops.len()
        ));
    }

    let loop_a = &loops[0];
    let mut loop_b = loops[1].clone();
    if loop_a.len() != loop_b.len() {
        return Err(format!(
            "Bridge requires equal vertex count on both loops ({} vs {})",
            loop_a.len(),
            loop_b.len()
        ));
    }
    let n = loop_a.len();

    // Align winding of loop_b to match loop_a (relative to axis between centroids)
    let ca = polygon_centroid(
        &loop_a
            .iter()
            .map(|&v| bm.vert(v).unwrap().pos)
            .collect::<Vec<_>>(),
    );
    let cb = polygon_centroid(
        &loop_b
            .iter()
            .map(|&v| bm.vert(v).unwrap().pos)
            .collect::<Vec<_>>(),
    );
    let axis = (cb - ca).normalized_or(Vec3::Z);

    let na = polygon_normal_newell(
        &loop_a
            .iter()
            .map(|&v| bm.vert(v).unwrap().pos)
            .collect::<Vec<_>>(),
    );
    let nb = polygon_normal_newell(
        &loop_b
            .iter()
            .map(|&v| bm.vert(v).unwrap().pos)
            .collect::<Vec<_>>(),
    );
    if na.dot(axis) * nb.dot(axis) < 0.0 {
        loop_b.reverse();
    }

    // Rotate loop_b to minimize sum of edge lengths to loop_a
    let mut best_shift = 0usize;
    let mut best_dist = f32::INFINITY;
    for shift in 0..n {
        let d: f32 = (0..n)
            .map(|i| {
                bm.vert(loop_a[i])
                    .unwrap()
                    .pos
                    .distance_sq(bm.vert(loop_b[(i + shift) % n]).unwrap().pos)
            })
            .sum();
        if d < best_dist {
            best_dist = d;
            best_shift = shift;
        }
    }
    let total_shift = (best_shift as isize + twist as isize).rem_euclid(n as isize) as usize;
    loop_b.rotate_left(total_shift);

    // Check outward winding against centroid
    let segs = segments.clamp(1, 32);
    let mut rings: Vec<Vec<VertId>> = Vec::with_capacity(segs + 1);
    rings.push(loop_a.clone());
    for s in 1..segs {
        let t = s as f32 / segs as f32;
        let ring: Vec<VertId> = (0..n)
            .map(|i| {
                let pa = bm.vert(loop_a[i]).unwrap().pos;
                let pb = bm.vert(loop_b[i]).unwrap().pos;
                bm.add_vert(pa.lerp(pb, t))
            })
            .collect();
        rings.push(ring);
    }
    rings.push(loop_b);

    // Determine if bridge quads should be [r0[i], r0[i+1], r1[i+1], r1[i]] or reversed so normal faces outward from bridge axis
    let mid_center = (ca + cb) * 0.5;
    let p00 = bm.vert(rings[0][0]).unwrap().pos;
    let p01 = bm.vert(rings[0][1 % n]).unwrap().pos;
    let p10 = bm.vert(rings[1][0]).unwrap().pos;
    let test_norm = (p01 - p00).cross(p10 - p00);
    let outward = p00 - mid_center;
    let flip_quad = test_norm.dot(outward) < 0.0;

    clear_selection(bm);
    for s in 0..segs {
        for i in 0..n {
            let j = (i + 1) % n;
            let quad = if flip_quad {
                [rings[s][j], rings[s][i], rings[s + 1][i], rings[s + 1][j]]
            } else {
                [rings[s][i], rings[s][j], rings[s + 1][j], rings[s + 1][i]]
            };
            if let Ok(nf) = bm.add_face(&quad) {
                if let Some(f) = bm.face_mut(nf) {
                    f.select = true;
                }
            }
        }
    }

    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

/// Fills selected boundary edges or selected vertices into a new face (`F` key).
pub fn make_face(bm: &mut BMesh) -> Result<SelectionSummary, String> {
    let sel_edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();

    let ordered_verts = if sel_edges.len() >= 3 {
        let mut adj: HashMap<VertId, Vec<VertId>> = HashMap::new();
        for &eid in &sel_edges {
            let e = bm.edge(eid).unwrap();
            adj.entry(e.v1).or_default().push(e.v2);
            adj.entry(e.v2).or_default().push(e.v1);
        }
        let start = *adj.keys().min().unwrap();
        let mut out = Vec::new();
        let mut visited = HashSet::new();
        let mut curr = start;
        let mut prev = None;
        loop {
            if !visited.insert(curr) {
                break;
            }
            out.push(curr);
            let next_opt = adj.get(&curr).and_then(|nbrs| {
                nbrs.iter()
                    .copied()
                    .find(|&n| Some(n) != prev && !visited.contains(&n))
            });
            match next_opt {
                Some(n) => {
                    prev = Some(curr);
                    curr = n;
                }
                None => break,
            }
        }
        out
    } else {
        // Order selected vertices cyclically around their centroid
        let sel_v: Vec<VertId> = bm
            .vert_ids()
            .into_iter()
            .filter(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false))
            .collect();
        if sel_v.len() < 3 {
            return Err("Select at least 3 vertices or edges to make_face".into());
        }
        let pts: Vec<Vec3> = sel_v.iter().map(|&v| bm.vert(v).unwrap().pos).collect();
        let center = polygon_centroid(&pts);
        let normal = polygon_normal_newell(&pts);
        let (u, v) = math::orthonormal_basis(normal);
        let mut with_angle: Vec<(VertId, f32)> = sel_v
            .into_iter()
            .map(|vid| {
                let d = bm.vert(vid).unwrap().pos - center;
                (vid, d.dot(v).atan2(d.dot(u)))
            })
            .collect();
        with_angle.sort_by(|a, b| a.1.total_cmp(&b.1));
        with_angle.into_iter().map(|x| x.0).collect()
    };

    if ordered_verts.len() < 3 {
        return Err("Selected elements do not form a valid polygon".into());
    }

    let fid = bm.add_face(&ordered_verts)?;
    clear_selection(bm);
    if let Some(f) = bm.face_mut(fid) {
        f.select = true;
    }
    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

// ============================================================================
// Structured Grid Fill (Coons Patch Quad Grid)
// ============================================================================

/// Fills a selected closed boundary loop (even vertex count >= 4) with a smooth Coons-patch quad grid.
pub fn grid_fill(
    bm: &mut BMesh,
    span: Option<usize>,
    offset: usize,
) -> Result<SelectionSummary, String> {
    let sel_edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();
    if sel_edges.len() < 4 {
        return Err("Grid fill requires a closed loop of at least 4 selected edges".into());
    }

    let loops = trace_closed_edge_loops(bm, &sel_edges);
    let mut vloop = loops
        .into_iter()
        .max_by_key(|l| l.len())
        .ok_or("Selected edges do not form a closed loop for grid_fill")?;

    let n = vloop.len();
    if n < 4 || n % 2 != 0 {
        return Err(format!(
            "Grid fill requires an even closed loop of >= 4 vertices (got {})",
            n
        ));
    }

    let rot = offset % n;
    vloop.rotate_left(rot);

    let half = n / 2;
    let cols = match span {
        Some(s) if s >= 1 && s < half => s,
        Some(s) => {
            return Err(format!(
                "Invalid span {} for loop of {} vertices (must be 1..{})",
                s, n, half
            ))
        }
        None => (half / 2).max(1),
    };
    let rows = half - cols;

    // Boundary chains:
    // bottom: 0..=cols
    // right:  cols..=(cols + rows)
    // top:    (cols + rows)..=(2*cols + rows), reversed so index 0..=cols matches left->right
    // left:   (2*cols + rows)..n + [0], reversed so index 0..=rows matches bottom->top
    let mut grid: Vec<Vec<VertId>> = vec![vec![VertId(0); cols + 1]; rows + 1];
    for i in 0..=cols {
        grid[0][i] = vloop[i];
        grid[rows][cols - i] = vloop[(cols + rows + i) % n];
    }
    for j in 0..=rows {
        grid[j][cols] = vloop[(cols + j) % n];
        grid[rows - j][0] = vloop[(2 * cols + rows + j) % n];
    }

    let p00 = bm.vert(grid[0][0]).unwrap().pos;
    let p10 = bm.vert(grid[0][cols]).unwrap().pos;
    let p01 = bm.vert(grid[rows][0]).unwrap().pos;
    let p11 = bm.vert(grid[rows][cols]).unwrap().pos;

    // Coons patch bilinear interpolation for interior vertices
    for j in 1..rows {
        let v = j as f32 / rows as f32;
        let left_p = bm.vert(grid[j][0]).unwrap().pos;
        let right_p = bm.vert(grid[j][cols]).unwrap().pos;
        for i in 1..cols {
            let u = i as f32 / cols as f32;
            let bot_p = bm.vert(grid[0][i]).unwrap().pos;
            let top_p = bm.vert(grid[rows][i]).unwrap().pos;
            let bilinear = p00 * ((1.0 - u) * (1.0 - v))
                + p10 * (u * (1.0 - v))
                + p01 * ((1.0 - u) * v)
                + p11 * (u * v);
            let coons = bot_p * (1.0 - v) + top_p * v + left_p * (1.0 - u) + right_p * u - bilinear;
            grid[j][i] = bm.add_vert(coons);
        }
    }

    // Check desired winding against an existing adjacent face on the boundary edge (vloop[0] -> vloop[1])
    let mut flip_grid = false;
    if let Some(eid) = bm.find_edge(vloop[0], vloop[1]) {
        if let Some(&adj_fid) = bm.edge_faces(eid).first() {
            let adj_verts = bm.face_verts(adj_fid);
            for k in 0..adj_verts.len() {
                if adj_verts[k] == vloop[0] && adj_verts[(k + 1) % adj_verts.len()] == vloop[1] {
                    // Existing face traverses vloop[0]->vloop[1]; our new face must traverse opposite!
                    flip_grid = true;
                    break;
                }
            }
        }
    }

    clear_selection(bm);
    for j in 0..rows {
        for i in 0..cols {
            let quad = if flip_grid {
                [
                    grid[j][i],
                    grid[j + 1][i],
                    grid[j + 1][i + 1],
                    grid[j][i + 1],
                ]
            } else {
                [
                    grid[j][i],
                    grid[j][i + 1],
                    grid[j + 1][i + 1],
                    grid[j + 1][i],
                ]
            };
            if let Ok(nf) = bm.add_face(&quad) {
                if let Some(f) = bm.face_mut(nf) {
                    f.select = true;
                }
            }
        }
    }

    bm.select_mode = SelectMode::Face;
    bm.recompute_normals();
    flush_selection(bm);
    Ok(summarize_selection(bm))
}

pub(super) fn trace_closed_edge_loops(bm: &BMesh, edges: &[EdgeId]) -> Vec<Vec<VertId>> {
    let mut adj: HashMap<VertId, Vec<(VertId, EdgeId)>> = HashMap::new();
    for &eid in edges {
        let Some(e) = bm.edge(eid) else { continue };
        adj.entry(e.v1).or_default().push((e.v2, eid));
        adj.entry(e.v2).or_default().push((e.v1, eid));
    }
    let mut used_edges = HashSet::new();
    let mut loops = Vec::new();

    for &start_eid in edges {
        if used_edges.contains(&start_eid) {
            continue;
        }
        let Some(se) = bm.edge(start_eid) else {
            continue;
        };
        let start_v = se.v1;
        let mut cur_v = se.v2;
        used_edges.insert(start_eid);
        let mut chain = vec![start_v];

        while cur_v != start_v {
            chain.push(cur_v);
            let next = adj.get(&cur_v).and_then(|nbs| {
                nbs.iter()
                    .find(|(_, eid)| !used_edges.contains(eid))
                    .copied()
            });
            match next {
                Some((nv, neid)) => {
                    used_edges.insert(neid);
                    cur_v = nv;
                }
                None => break,
            }
        }
        if cur_v == start_v && chain.len() >= 3 {
            loops.push(chain);
        }
    }
    loops
}
