use super::*;
pub fn project_uvs(
    mesh: &mut BMesh,
    mode: &str,
    scale: f32,
    offset: [f32; 2],
) -> Result<(), String> {
    if !matches!(mode, "xy" | "xz" | "yz" | "box" | "cylindrical") {
        return Err("Expected xy, xz, yz, box or cylindrical".into());
    }
    let b = mesh.aabb();
    let size = b.size();
    for id in mesh.face_ids() {
        let face = mesh.face(id).unwrap().clone();
        let n = face.normal;
        let axis = if mode != "box" {
            mode
        } else if n.z.abs() >= n.x.abs().max(n.y.abs()) {
            "xy"
        } else if n.x.abs() > n.y.abs() {
            "yz"
        } else {
            "xz"
        };
        let mut coords = Vec::new();
        for &lid in &face.loops {
            let p = mesh.vert(mesh.loop_data(lid).unwrap().vert).unwrap().pos;
            let d = p - b.min;
            let x = d.x / size.x.max(1e-8);
            let y = d.y / size.y.max(1e-8);
            let z = d.z / size.z.max(1e-8);
            let q = p - b.center();
            coords.push(match axis {
                "xy" => [x, y],
                "xz" => [x, z],
                "yz" => [y, z],
                _ => [0.5 + q.y.atan2(q.x) / std::f32::consts::TAU, z],
            });
        }
        let seam = axis == "cylindrical"
            && coords.iter().any(|p| p[0] < 0.25)
            && coords.iter().any(|p| p[0] > 0.75);
        for (id, [mut u, v]) in face.loops.into_iter().zip(coords) {
            if seam && u < 0.5 {
                u += 1.;
            }
            {
                let lp = mesh.loop_mut(id).unwrap();
                lp.uv = Vec2::new(u * scale + offset[0], v * scale + offset[1]);
                lp.has_uv = true;
            }
        }
    }
    Ok(())
}

/// Auto box-projection UV unwrap for selected (or all) faces so textured materials map cleanly.
pub fn box_project_uvs(bm: &mut BMesh, scale: f32) {
    let any_sel = bm
        .face_ids()
        .iter()
        .any(|&f| bm.face(f).map(|x| x.select).unwrap_or(false));
    for fid in bm.face_ids() {
        let f = bm.face(fid).unwrap().clone();
        if any_sel && !f.select {
            continue;
        }
        let n = f.normal;
        let ax = n.x.abs();
        let ay = n.y.abs();
        let az = n.z.abs();
        for lid in f.loops {
            let lp = bm.loop_data(lid).unwrap().clone();
            let p = bm.vert(lp.vert).unwrap().pos * scale;
            let uv = if az >= ax && az >= ay {
                Vec2::new(p.x, p.y)
            } else if ay >= ax && ay >= az {
                Vec2::new(p.x, p.z)
            } else {
                Vec2::new(p.y, p.z)
            };
            {
                let lp = bm.loop_mut(lid).unwrap();
                lp.uv = uv;
                lp.has_uv = true;
            }
        }
    }
}

// ============================================================================
// Seam Marking & LSCM Seam-Based UV Unwrapping + Island Packing
// ============================================================================

/// Marks or clears UV seam flags on all currently selected edges.
pub fn mark_seam(bm: &mut BMesh, clear: bool) -> usize {
    let mut count = 0;
    for eid in bm.edge_ids() {
        if let Some(e) = bm.edge_mut(eid) {
            if e.select {
                e.seam = !clear;
                count += 1;
            }
        }
    }
    count
}

/// UV parameterization solver method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UvUnwrapMethod {
    /// Least Squares Conformal Maps (default).
    Lscm,
    /// Angle-Based Flattening (ABF++) with flat-angle optimization before conformal reconstruction.
    Abf,
}

/// Diagnostics report for UV layout quality and overlaps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UvOverlapReport {
    pub total_tris: usize,
    pub flipped_tris: usize,
    pub degenerate_tris: usize,
    pub out_of_bounds_tris: usize,
    pub overlapping_pairs: usize,
    pub overlapping_faces: Vec<usize>,
}

/// Optimize 3D triangle corner angles into flat 2D angles via iterative Angle-Based Flattening
/// (triangle sum = pi, interior vertex sum = 2*pi, wheel log-sine balance) and rebuild canonical
/// per-triangle 2D local frames preserving each triangle's 3D area.
pub(super) fn solve_abf_local_triangles(
    nv: usize,
    tris_local: &[([usize; 3], [Vec2; 3], f32)],
) -> Vec<([usize; 3], [Vec2; 3], f32)> {
    let nt = tris_local.len();
    if nt == 0 || nv < 3 {
        return tris_local.to_vec();
    }
    let pi = std::f32::consts::PI;
    let two_pi = 2.0 * pi;
    let min_ang = 0.03f32;
    let max_ang = pi - 2.0 * min_ang;

    // 1. Initial 3D corner angles per triangle
    let mut beta: Vec<[f32; 3]> = Vec::with_capacity(nt);
    for (_, q, _) in tris_local {
        let mut a = [pi / 3.0; 3];
        for k in 0..3 {
            let p_curr = q[k];
            let p_next = q[(k + 1) % 3];
            let p_prev = q[(k + 2) % 3];
            let du = p_next - p_curr;
            let dv = p_prev - p_curr;
            let lu = (du.x * du.x + du.y * du.y).sqrt().max(1e-8);
            let lv = (dv.x * dv.x + dv.y * dv.y).sqrt().max(1e-8);
            let cos_t = ((du.x * dv.x + du.y * dv.y) / (lu * lv)).clamp(-1.0, 1.0);
            a[k] = cos_t.acos().clamp(min_ang, max_ang);
        }
        let s = a[0] + a[1] + a[2];
        if s > 1e-6 {
            let scale = pi / s;
            for v in &mut a {
                *v = (*v * scale).clamp(min_ang, max_ang);
            }
        }
        beta.push(a);
    }
    let mut alpha = beta.clone();

    // 2. Identify interior vertices (every incident edge shared by 2 triangles)
    let mut edge_count: HashMap<(usize, usize), usize> = HashMap::new();
    let mut vert_corners: Vec<Vec<(usize, usize)>> = vec![Vec::new(); nv];
    for (ti, (idx, _, _)) in tris_local.iter().enumerate() {
        for k in 0..3 {
            vert_corners[idx[k]].push((ti, k));
            let u = idx[k];
            let v = idx[(k + 1) % 3];
            let key = if u < v { (u, v) } else { (v, u) };
            *edge_count.entry(key).or_insert(0) += 1;
        }
    }
    let mut is_interior = vec![true; nv];
    for (&(u, v), &cnt) in &edge_count {
        if cnt != 2 {
            is_interior[u] = false;
            is_interior[v] = false;
        }
    }
    let interior_verts: Vec<usize> = (0..nv)
        .filter(|&v| is_interior[v] && vert_corners[v].len() >= 3)
        .collect();

    // 3. Alternating projection for ABF constraints
    for _ in 0..32 {
        // (a) Interior vertex angle-sum = 2*pi
        for &v in &interior_verts {
            let corners = &vert_corners[v];
            let sum_a: f32 = corners.iter().map(|&(ti, k)| alpha[ti][k]).sum();
            let sum_w: f32 = corners
                .iter()
                .map(|&(ti, k)| (beta[ti][k] * beta[ti][k]).max(1e-4))
                .sum();
            let err = two_pi - sum_a;
            if sum_w > 1e-6 && err.abs() > 1e-5 {
                for &(ti, k) in corners {
                    let w = (beta[ti][k] * beta[ti][k]).max(1e-4);
                    alpha[ti][k] = (alpha[ti][k] + err * (w / sum_w)).clamp(min_ang, max_ang);
                }
            }
        }

        // (b) Wheel log-sine compatibility at interior vertices
        for &v in &interior_verts {
            let corners = &vert_corners[v];
            let mut log_sum = 0.0f32;
            let mut grad_sq = 0.0f32;
            for &(ti, k) in corners {
                let left = alpha[ti][(k + 1) % 3].clamp(min_ang, max_ang);
                let right = alpha[ti][(k + 2) % 3].clamp(min_ang, max_ang);
                log_sum += left.sin().max(1e-4).ln() - right.sin().max(1e-4).ln();
                let cot_l = left.cos() / left.sin().max(1e-4);
                let cot_r = right.cos() / right.sin().max(1e-4);
                grad_sq += cot_l * cot_l + cot_r * cot_r;
            }
            if grad_sq > 1e-6 && log_sum.abs() > 1e-5 {
                let step = 0.35 * log_sum / grad_sq;
                for &(ti, k) in corners {
                    let li = (k + 1) % 3;
                    let ri = (k + 2) % 3;
                    let left = alpha[ti][li].clamp(min_ang, max_ang);
                    let right = alpha[ti][ri].clamp(min_ang, max_ang);
                    let cot_l = left.cos() / left.sin().max(1e-4);
                    let cot_r = right.cos() / right.sin().max(1e-4);
                    alpha[ti][li] = (alpha[ti][li] - step * cot_l).clamp(min_ang, max_ang);
                    alpha[ti][ri] = (alpha[ti][ri] + step * cot_r).clamp(min_ang, max_ang);
                }
            }
        }

        // (c) Triangle angle-sum = pi
        for ti in 0..nt {
            let sum_a = alpha[ti][0] + alpha[ti][1] + alpha[ti][2];
            let err = pi - sum_a;
            if err.abs() > 1e-5 {
                let w0 = (beta[ti][0] * beta[ti][0]).max(1e-4);
                let w1 = (beta[ti][1] * beta[ti][1]).max(1e-4);
                let w2 = (beta[ti][2] * beta[ti][2]).max(1e-4);
                let sw = w0 + w1 + w2;
                alpha[ti][0] = (alpha[ti][0] + err * (w0 / sw)).clamp(min_ang, max_ang);
                alpha[ti][1] = (alpha[ti][1] + err * (w1 / sw)).clamp(min_ang, max_ang);
                alpha[ti][2] = (alpha[ti][2] + err * (w2 / sw)).clamp(min_ang, max_ang);
            }
        }
    }

    // 4. Reconstruct canonical 2D local triangles from optimized ABF angles, scaled to 3D area
    let mut out = Vec::with_capacity(nt);
    for (ti, &(idx, _, area_3d)) in tris_local.iter().enumerate() {
        let a0 = alpha[ti][0];
        let a1 = alpha[ti][1];
        let a2 = (pi - a0 - a1).clamp(min_ang, max_ang);
        let sin_a2 = a2.sin().max(1e-4);
        let len_02 = a1.sin().max(1e-4) / sin_a2;
        let q0 = Vec2::ZERO;
        let q1 = Vec2::new(1.0, 0.0);
        let q2 = Vec2::new(len_02 * a0.cos(), len_02 * a0.sin());
        let unit_area = 0.5 * (q1.x * q2.y - q1.y * q2.x).abs().max(1e-6);
        let scale = (area_3d.max(1e-6) / unit_area).sqrt();
        out.push((idx, [q0, q1 * scale, q2 * scale], area_3d));
    }
    out
}

/// Unwraps mesh faces into UV islands split along `BMEdge.seam` using LSCM conformal flattening
/// and packs all islands into `[margin, 1 - margin]^2`.
pub fn unwrap_uvs(bm: &mut BMesh, margin: f32, only_selected: bool) -> Result<usize, String> {
    unwrap_uvs_with_options(bm, margin, UvUnwrapMethod::Lscm, only_selected)
}

pub fn unwrap_uvs_with_options(
    bm: &mut BMesh,
    margin: f32,
    method: UvUnwrapMethod,
    only_selected: bool,
) -> Result<usize, String> {
    let target_faces: Vec<FaceId> = bm
        .face_ids()
        .into_iter()
        .filter(|&fid| !only_selected || bm.face(fid).map(|f| f.select).unwrap_or(false))
        .collect();
    if target_faces.is_empty() {
        return Err("No faces available for UV unwrapping".into());
    }
    let target_set: HashSet<FaceId> = target_faces.iter().copied().collect();

    // 1. Partition target faces into islands separated by seam edges
    let mut visited = HashSet::new();
    let mut islands: Vec<Vec<FaceId>> = Vec::new();
    for &seed in &target_faces {
        if visited.contains(&seed) {
            continue;
        }
        let mut queue = std::collections::VecDeque::new();
        let mut island = Vec::new();
        visited.insert(seed);
        queue.push_back(seed);
        while let Some(fid) = queue.pop_front() {
            island.push(fid);
            for eid in bm.face_edges(fid) {
                let Some(e) = bm.edge(eid) else { continue };
                if e.seam {
                    continue;
                }
                for adj in bm.edge_faces(eid) {
                    if target_set.contains(&adj) && visited.insert(adj) {
                        queue.push_back(adj);
                    }
                }
            }
        }
        islands.push(island);
    }

    // 2. Flatten each island with LSCM conformal mapping
    struct PackedIsland {
        faces: Vec<FaceId>,
        uvs: HashMap<mesh::bmesh::LoopId, Vec2>,
        min_uv: Vec2,
        size: Vec2,
    }

    let mut solved_islands: Vec<PackedIsland> = Vec::with_capacity(islands.len());
    for island_faces in islands {
        let mut island_verts: Vec<VertId> = Vec::new();
        // A cut can open a cylinder without disconnecting the face island.
        // Share UV unknowns only across unmarked edges in each vertex fan.
        let mut corner_index = HashMap::new();
        let mut neighbors: HashMap<_, Vec<_>> = HashMap::new();
        let mut edge_corners = HashMap::new();
        for &fid in &island_faces {
            let loops = &bm.face(fid).unwrap().loops;
            for (i, &lid) in loops.iter().enumerate() {
                let edge = bm.loop_data(lid).unwrap().edge;
                if bm.edge(edge).unwrap().seam {
                    continue;
                }
                for end in [lid, loops[(i + 1) % loops.len()]] {
                    let vertex = bm.loop_data(end).unwrap().vert;
                    if let Some(other) = edge_corners.insert((edge, vertex), end) {
                        neighbors.entry(end).or_default().push(other);
                        neighbors.entry(other).or_default().push(end);
                    }
                }
            }
        }
        let mut avg_n = Vec3::ZERO;
        let mut tris_local: Vec<([usize; 3], [Vec2; 3], f32)> = Vec::new();
        let mut area_3d = 0.0f32;

        for &fid in &island_faces {
            let fverts = bm.face_verts(fid);
            if fverts.len() < 3 {
                continue;
            }
            let loops = &bm.face(fid).unwrap().loops;
            for &lid in loops {
                if corner_index.contains_key(&lid) {
                    continue;
                }
                let index = island_verts.len();
                island_verts.push(bm.loop_data(lid).unwrap().vert);
                let mut pending = vec![lid];
                while let Some(corner) = pending.pop() {
                    if corner_index.insert(corner, index).is_none() {
                        if let Some(adjacent) = neighbors.get(&corner) {
                            pending.extend(adjacent);
                        }
                    }
                }
            }
            let pts: Vec<Vec3> = fverts.iter().map(|&v| bm.vert(v).unwrap().pos).collect();
            let fn_vec = polygon_normal_newell(&pts);
            avg_n += fn_vec;
            for tri in ear_clip_triangulate(&pts, fn_vec) {
                let p0 = pts[tri[0]];
                let p1 = pts[tri[1]];
                let p2 = pts[tri[2]];
                let e1 = p1 - p0;
                let e2 = p2 - p0;
                let cross = e1.cross(e2);
                let area = 0.5 * cross.length();
                if area < 1e-8 {
                    continue;
                }
                area_3d += area;
                let x_ax = e1.normalized();
                let n_ax = cross.normalized();
                let y_ax = n_ax.cross(x_ax).normalized();
                let q0 = Vec2::ZERO;
                let q1 = Vec2::new(e1.length(), 0.0);
                let q2 = Vec2::new(e2.dot(x_ax), e2.dot(y_ax));
                let [l0, l1, l2] = tri.map(|i| corner_index[&loops[i]]);
                tris_local.push(([l0, l1, l2], [q0, q1, q2], area));
            }
        }

        let nv = island_verts.len();
        if nv < 2 {
            continue;
        }

        // Build initial planar tangent projection
        let n_avg = avg_n.normalized_or(Vec3::Z);
        let ref_up = if n_avg.z.abs() < 0.9 {
            Vec3::Z
        } else {
            Vec3::X
        };
        let t_u = ref_up.cross(n_avg).normalized_or(Vec3::X);
        let t_v = n_avg.cross(t_u).normalized_or(Vec3::Y);

        let mut uv: Vec<Vec2> = island_verts
            .iter()
            .map(|&vid| {
                let p = bm.vert(vid).unwrap().pos;
                Vec2::new(p.dot(t_u), p.dot(t_v))
            })
            .collect();

        // Pin the two vertices furthest apart along t_u
        let (mut pin_a, mut pin_b) = (0usize, 1usize);
        let (mut min_u, mut max_u) = (f32::INFINITY, f32::NEG_INFINITY);
        for (idx, p2) in uv.iter().enumerate() {
            if p2.x < min_u {
                min_u = p2.x;
                pin_a = idx;
            }
            if p2.x > max_u {
                max_u = p2.x;
                pin_b = idx;
            }
        }
        if pin_a == pin_b {
            pin_b = (pin_a + 1) % nv;
        }
        let span_dist = bm
            .vert(island_verts[pin_a])
            .unwrap()
            .pos
            .distance(bm.vert(island_verts[pin_b]).unwrap().pos)
            .max(1e-4);
        uv[pin_a] = Vec2::ZERO;
        uv[pin_b] = Vec2::new(span_dist, 0.0);

        // When ABF is selected, optimize flat 2D angles before conformal UV reconstruction
        let solved_tris_local = match method {
            UvUnwrapMethod::Lscm => tris_local,
            UvUnwrapMethod::Abf => solve_abf_local_triangles(nv, &tris_local),
        };
        let tris_local = solved_tris_local;

        // Iterative LSCM / ABF++ Gauss-Seidel relaxation on conformal energy
        if nv > 2 && !tris_local.is_empty() {
            // Precompute per-triangle complex gradient coefficients (dx, dy)
            struct TriCoeff {
                idx: [usize; 3],
                dx: [f32; 3],
                dy: [f32; 3],
                w: f32,
            }
            let mut coeffs = Vec::with_capacity(tris_local.len());
            let mut vert_tris: Vec<Vec<usize>> = vec![Vec::new(); nv];
            for (idx, q, area) in &tris_local {
                let d2 = 2.0 * area;
                let dx = [q[1].y - q[2].y, q[2].y - q[0].y, q[0].y - q[1].y];
                let dy = [q[2].x - q[1].x, q[0].x - q[2].x, q[1].x - q[0].x];
                let ci = coeffs.len();
                coeffs.push(TriCoeff {
                    idx: *idx,
                    dx,
                    dy,
                    w: 1.0 / d2.max(1e-6),
                });
                for &v_i in idx {
                    vert_tris[v_i].push(ci);
                }
            }

            let iters = (nv * 2).clamp(24, 90);
            for _ in 0..iters {
                for vi in 0..nv {
                    if vi == pin_a || vi == pin_b {
                        continue;
                    }
                    let mut diag = 0.0f32;
                    let mut rhs_u = 0.0f32;
                    let mut rhs_v = 0.0f32;
                    for &ci in &vert_tris[vi] {
                        let tc = &coeffs[ci];
                        let k = if tc.idx[0] == vi {
                            0
                        } else if tc.idx[1] == vi {
                            1
                        } else {
                            2
                        };
                        let ak = tc.dx[k];
                        let bk = tc.dy[k];
                        let w = tc.w;
                        diag += w * (ak * ak + bk * bk);
                        for j in 0..3 {
                            if j == k {
                                continue;
                            }
                            let vj = tc.idx[j];
                            let aj = tc.dx[j];
                            let bj = tc.dy[j];
                            let uj = uv[vj].x;
                            let vj_y = uv[vj].y;
                            // Minimize |(dx*u - dy*v)|^2 + |(dy*u + dx*v)|^2
                            rhs_u -= w * ((ak * aj + bk * bj) * uj + (bk * aj - ak * bj) * vj_y);
                            rhs_v -= w * ((ak * bj - bk * aj) * uj + (ak * aj + bk * bj) * vj_y);
                        }
                    }
                    if diag > 1e-8 {
                        uv[vi] = Vec2::new(rhs_u / diag, rhs_v / diag);
                    }
                }
            }
        }

        // Normalize island scale to match true 3D surface area
        let mut area_2d = 0.0f32;
        for (idx, _, _) in &tris_local {
            let a = uv[idx[0]];
            let b = uv[idx[1]];
            let c = uv[idx[2]];
            area_2d += 0.5 * ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs();
        }
        let scale_factor = if area_2d > 1e-8 && area_3d > 1e-8 {
            (area_3d / area_2d).sqrt()
        } else {
            1.0
        };

        let mut min_uv = Vec2::new(f32::INFINITY, f32::INFINITY);
        let mut max_uv = Vec2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut uv_map = HashMap::with_capacity(corner_index.len());
        for (lid, i) in corner_index {
            let p = uv[i] * scale_factor;
            min_uv.x = min_uv.x.min(p.x);
            min_uv.y = min_uv.y.min(p.y);
            max_uv.x = max_uv.x.max(p.x);
            max_uv.y = max_uv.y.max(p.y);
            uv_map.insert(lid, p);
        }
        let size = Vec2::new(
            (max_uv.x - min_uv.x).max(1e-4),
            (max_uv.y - min_uv.y).max(1e-4),
        );
        solved_islands.push(PackedIsland {
            faces: island_faces,
            uvs: uv_map,
            min_uv,
            size,
        });
    }

    // 3. Shelf-pack all islands into [margin, 1 - margin]^2
    let pad = margin.clamp(0.0, 0.1);
    solved_islands.sort_by(|a, b| b.size.y.total_cmp(&a.size.y));

    let total_area: f32 = solved_islands.iter().map(|i| i.size.x * i.size.y).sum();
    let max_w: f32 = solved_islands.iter().map(|i| i.size.x).fold(0.0, f32::max);
    let target_row_w = (total_area.sqrt() * 1.15).max(max_w).max(1e-4);
    let gap = target_row_w * (pad * 1.5).max(0.01);

    let mut placements: Vec<Vec2> = Vec::with_capacity(solved_islands.len());
    let mut cur_x = 0.0f32;
    let mut cur_y = 0.0f32;
    let mut row_h = 0.0f32;
    let mut used_w = 0.0f32;

    for isl in &solved_islands {
        if cur_x > 0.0 && cur_x + isl.size.x > target_row_w {
            cur_x = 0.0;
            cur_y += row_h + gap;
            row_h = 0.0;
        }
        placements.push(Vec2::new(cur_x, cur_y));
        cur_x += isl.size.x + gap;
        used_w = used_w.max(cur_x);
        row_h = row_h.max(isl.size.y);
    }
    let used_h = (cur_y + row_h).max(1e-4);
    let pack_dim = used_w.max(used_h).max(1e-4);
    let usable = (1.0 - 2.0 * pad).max(0.1);

    let island_count = solved_islands.len();
    for (isl, origin) in solved_islands.into_iter().zip(placements) {
        for fid in isl.faces {
            let Some(face) = bm.face(fid).cloned() else {
                continue;
            };
            for lid in face.loops {
                if let Some(lp) = bm.loop_mut(lid) {
                    if let Some(&raw_uv) = isl.uvs.get(&lid) {
                        let local = raw_uv - isl.min_uv;
                        let packed = Vec2::new(
                            pad + ((origin.x + local.x) / pack_dim) * usable,
                            pad + ((origin.y + local.y) / pack_dim) * usable,
                        );
                        lp.uv = packed;
                        lp.has_uv = true;
                    }
                }
            }
        }
    }

    Ok(island_count)
}

/// Strict-interior 2D triangle-triangle overlap test via Separating Axis Theorem (SAT).
/// Touching along a shared edge or vertex is not counted as an overlap.
pub(super) fn tris_overlap_2d_strict(a: [Vec2; 3], b: [Vec2; 3], eps: f32) -> bool {
    let edges = [
        a[1] - a[0],
        a[2] - a[1],
        a[0] - a[2],
        b[1] - b[0],
        b[2] - b[1],
        b[0] - b[2],
    ];
    for e in edges {
        let len = (e.x * e.x + e.y * e.y).sqrt();
        if len < 1e-8 {
            continue;
        }
        let axis = Vec2::new(-e.y / len, e.x / len);
        let mut min_a = f32::INFINITY;
        let mut max_a = f32::NEG_INFINITY;
        for p in a {
            let d = p.x * axis.x + p.y * axis.y;
            min_a = min_a.min(d);
            max_a = max_a.max(d);
        }
        let mut min_b = f32::INFINITY;
        let mut max_b = f32::NEG_INFINITY;
        for p in b {
            let d = p.x * axis.x + p.y * axis.y;
            min_b = min_b.min(d);
            max_b = max_b.max(d);
        }
        if max_a <= min_b + eps || max_b <= min_a + eps {
            return false;
        }
    }
    true
}

/// Diagnoses UV layout issues: flipped triangles, degenerate UV triangles, out-of-bounds
/// coordinates outside `[0, 1]^2`, and overlapping UV triangle pairs.
pub fn diagnose_uv_overlaps(bm: &BMesh, only_selected: bool) -> UvOverlapReport {
    struct UvTri {
        fid: FaceId,
        uvs: [Vec2; 3],
        min: Vec2,
        max: Vec2,
    }

    let mut tris: Vec<UvTri> = Vec::new();
    let mut total_tris = 0usize;
    let mut flipped_tris = 0usize;
    let mut degenerate_tris = 0usize;
    let mut out_of_bounds_tris = 0usize;

    for fid in bm.face_ids() {
        let Some(face) = bm.face(fid) else { continue };
        if only_selected && !face.select {
            continue;
        }
        let fverts = bm.face_verts(fid);
        if fverts.len() < 3 || face.loops.len() != fverts.len() {
            continue;
        }
        let pts: Vec<Vec3> = fverts
            .iter()
            .filter_map(|&v| bm.vert(v).map(|bv| bv.pos))
            .collect();
        if pts.len() != fverts.len() {
            continue;
        }
        let uvs_poly: Vec<Vec2> = face
            .loops
            .iter()
            .map(|&lid| bm.loop_data(lid).map(|l| l.uv).unwrap_or(Vec2::ZERO))
            .collect();
        let fn_vec = polygon_normal_newell(&pts);
        for tri in ear_clip_triangulate(&pts, fn_vec) {
            let u0 = uvs_poly[tri[0]];
            let u1 = uvs_poly[tri[1]];
            let u2 = uvs_poly[tri[2]];
            total_tris += 1;

            let oob = [u0, u1, u2]
                .iter()
                .any(|p| p.x < -1e-4 || p.x > 1.0 + 1e-4 || p.y < -1e-4 || p.y > 1.0 + 1e-4);
            if oob {
                out_of_bounds_tris += 1;
            }

            let signed_area: f32 =
                0.5 * ((u1.x - u0.x) * (u2.y - u0.y) - (u1.y - u0.y) * (u2.x - u0.x));
            if signed_area.abs() < 1e-8 {
                degenerate_tris += 1;
                continue;
            }
            if signed_area < 0.0 {
                flipped_tris += 1;
            }

            let min = Vec2::new(u0.x.min(u1.x).min(u2.x), u0.y.min(u1.y).min(u2.y));
            let max = Vec2::new(u0.x.max(u1.x).max(u2.x), u0.y.max(u1.y).max(u2.y));
            tris.push(UvTri {
                fid,
                uvs: [u0, u1, u2],
                min,
                max,
            });
        }
    }

    let eps = 1e-5f32;
    let mut overlapping_pairs = 0usize;
    let mut overlapping_face_set: HashSet<usize> = HashSet::new();
    tris.sort_unstable_by(|a, b| a.min.x.total_cmp(&b.min.x));
    for i in 0..tris.len() {
        let a = &tris[i];
        for b in &tris[(i + 1)..] {
            if a.max.x <= b.min.x + eps {
                break;
            }
            if a.max.y <= b.min.y + eps || b.max.y <= a.min.y + eps {
                continue;
            }
            if tris_overlap_2d_strict(a.uvs, b.uvs, eps) {
                overlapping_pairs += 1;
                overlapping_face_set.insert(a.fid.0 as usize);
                overlapping_face_set.insert(b.fid.0 as usize);
            }
        }
    }
    let mut overlapping_faces: Vec<usize> = overlapping_face_set.into_iter().collect();
    overlapping_faces.sort_unstable();

    UvOverlapReport {
        total_tris,
        flipped_tris,
        degenerate_tris,
        out_of_bounds_tris,
        overlapping_pairs,
        overlapping_faces,
    }
}
