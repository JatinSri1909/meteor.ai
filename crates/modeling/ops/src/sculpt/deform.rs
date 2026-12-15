use super::*;
/// Projects vertices of `bm` onto the closest surface points of `target_bm` + `offset`.
pub fn shrinkwrap_to_mesh(
    bm: &mut BMesh,
    target_bm: &BMesh,
    target_to_local: &Mat4,
    offset: f32,
    only_selected: bool,
) -> Result<usize, String> {
    let mut tris: Vec<([Vec3; 3], Vec3)> = Vec::new();
    for fid in target_bm.face_ids() {
        let f = target_bm.face(fid).unwrap();
        let pts: Vec<Vec3> = target_bm
            .face_verts(fid)
            .into_iter()
            .map(|v| target_to_local.transform_point(target_bm.vert(v).unwrap().pos))
            .collect();
        if pts.len() < 3 {
            continue;
        }
        let fn_local = target_to_local.transform_normal(f.normal);
        for tri in ear_clip_triangulate(&pts, fn_local) {
            let a = pts[tri[0]];
            let b = pts[tri[1]];
            let c = pts[tri[2]];
            let n = (b - a).cross(c - a).normalized_or(fn_local);
            tris.push(([a, b, c], n));
        }
    }
    if tris.is_empty() {
        return Err("Target object has no faces for shrinkwrap".into());
    }

    let mut count = 0;
    let any_sel = only_selected
        && bm
            .vert_ids()
            .iter()
            .any(|&v| bm.vert(v).map(|x| x.select).unwrap_or(false));

    for vid in bm.vert_ids() {
        let v = bm.vert(vid).unwrap();
        if any_sel && !v.select {
            continue;
        }
        let p = v.pos;
        let mut best_d2 = f32::INFINITY;
        let mut best_pt = p;
        let mut best_n = v.normal;

        for (tri, n) in &tris {
            let cp = closest_point_on_triangle(p, tri[0], tri[1], tri[2]);
            let d2 = cp.distance_sq(p);
            if d2 < best_d2 {
                best_d2 = d2;
                best_pt = cp;
                best_n = *n;
            }
        }
        bm.vert_mut(vid).unwrap().pos = best_pt + best_n * offset;
        count += 1;
    }
    bm.recompute_normals();
    Ok(count)
}

/// Symmetrizes mesh vertices across local X=0 (or blends -X/+X).
pub fn symmetrize_x(bm: &mut BMesh, positive_to_negative: bool) -> usize {
    let mut moved = 0;
    let positions: HashMap<VertId, Vec3> = bm
        .vert_ids()
        .into_iter()
        .map(|v| (v, bm.vert(v).unwrap().pos))
        .collect();

    for (&vid, &p) in &positions {
        if (positive_to_negative && p.x < -1e-4) || (!positive_to_negative && p.x > 1e-4) {
            let target = Vec3::new(-p.x, p.y, p.z);
            if let Some((_, best_p)) = positions
                .iter()
                .filter(|(&ovid, &op)| {
                    ovid != vid
                        && ((positive_to_negative && op.x > 1e-4)
                            || (!positive_to_negative && op.x < -1e-4))
                })
                .min_by(|a, b| a.1.distance_sq(target).total_cmp(&b.1.distance_sq(target)))
            {
                let mirrored = Vec3::new(-best_p.x, best_p.y, best_p.z);
                bm.vert_mut(vid).unwrap().pos = mirrored;
                moved += 1;
            }
        }
    }
    bm.recompute_normals();
    moved
}

pub(super) fn closest_point_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return a + ab * v;
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return a + ac * w;
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return b + (c - b) * w;
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}
