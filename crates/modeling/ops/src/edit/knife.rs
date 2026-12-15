use super::*;
#[derive(Debug, Clone, Copy)]
pub struct KnifeCutOptions {
    pub world_space: bool,
    pub only_selected: bool,
    /// Optional view direction (ray from camera toward the scene). When `Some`,
    /// the cut plane is formed by `segment_dir x view_dir` and endpoints are ray-projected.
    pub view_dir: Option<[f32; 3]>,
    /// When `true` (default) and `view_dir` is provided, only front-facing, unoccluded faces
    /// visible from the camera are cut. When `false`, cuts through the entire mesh.
    pub occlude_geometry: bool,
}

impl Default for KnifeCutOptions {
    fn default() -> Self {
        Self {
            world_space: true,
            only_selected: false,
            view_dir: None,
            occlude_geometry: true,
        }
    }
}

/// Möller-Trumbore ray-triangle intersection returning signed ray parameter `t`.
pub(super) fn ray_tri_intersect_signed(
    orig: Vec3,
    dir: Vec3,
    v0: Vec3,
    v1: Vec3,
    v2: Vec3,
) -> Option<f32> {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let h = dir.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-7 {
        return None;
    }
    let f = 1.0 / a;
    let s = orig - v0;
    let u = f * s.dot(h);
    if !(-1e-4..=1.0 + 1e-4).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * dir.dot(q);
    if v < -1e-4 || u + v > 1.0 + 1e-4 {
        return None;
    }
    Some(f * e2.dot(q))
}

pub(super) fn point_to_segment_dist(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq < 1e-12 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

pub(super) fn point_in_face_strict(bm: &BMesh, fid: FaceId, pos: Vec3, border_tol: f32) -> bool {
    let fverts = bm.face_verts(fid);
    if fverts.len() < 3 {
        return false;
    }
    let pts: Vec<Vec3> = fverts
        .iter()
        .filter_map(|&v| bm.vert(v).map(|bv| bv.pos))
        .collect();
    if pts.len() < 3 {
        return false;
    }
    for i in 0..pts.len() {
        if pos.distance(pts[i]) <= border_tol {
            return false;
        }
        if point_to_segment_dist(pos, pts[i], pts[(i + 1) % pts.len()]) <= border_tol {
            return false;
        }
    }
    let fn_vec = polygon_normal_newell(&pts);
    if fn_vec.length_sq() < 1e-10 {
        return false;
    }
    let n = fn_vec.normalized();
    // Ensure point lies near the face plane
    if (pos - pts[0]).dot(n).abs() > 0.05 {
        return false;
    }
    // Check inside any ear-clipped triangle of the face
    for tri in ear_clip_triangulate(&pts, n) {
        let a = pts[tri[0]];
        let b = pts[tri[1]];
        let c = pts[tri[2]];
        let c0 = (b - a).cross(pos - a).dot(n);
        let c1 = (c - b).cross(pos - b).dot(n);
        let c2 = (a - c).cross(pos - c).dot(n);
        if c0 >= -1e-4 && c1 >= -1e-4 && c2 >= -1e-4 {
            return true;
        }
    }
    false
}

// Subdivide the containing ear(s), including both sides if the point lies on
// an ear diagonal. Fanning from the point to the whole face can cross a concave boundary.
pub(super) fn insert_interior_face_vertex(
    bm: &mut BMesh,
    fid: FaceId,
    pos: Vec3,
) -> Option<(VertId, Vec<FaceId>)> {
    let face = bm.face(fid)?.clone();
    let verts = bm.face_verts(fid);
    let uvs = bm.face_uvs(fid);
    let points: Vec<_> = verts.iter().map(|&v| bm.vert(v).unwrap().pos).collect();
    let normal = polygon_normal_newell(&points).normalized();
    let mut patches = Vec::new();
    for [a, b, c] in ear_clip_triangulate(&points, normal) {
        let [p, q, r] = [points[a], points[b], points[c]];
        let area = (q - p).cross(r - p).dot(normal);
        if area <= 0.0 {
            return None;
        }
        let w = [
            (q - pos).cross(r - pos).dot(normal) / area,
            (r - pos).cross(p - pos).dot(normal) / area,
            (p - pos).cross(q - pos).dot(normal) / area,
        ];
        if w.iter().all(|&weight| weight >= -1e-6) {
            let uv = uvs[a] * w[0] + uvs[b] * w[1] + uvs[c] * w[2];
            for (a, b, opposite) in [(a, b, w[2]), (b, c, w[0]), (c, a, w[1])] {
                if opposite > 1e-6 {
                    patches.push(([a, b, verts.len()], [uvs[a], uvs[b], uv]));
                }
            }
        } else {
            patches.push(([a, b, c], [uvs[a], uvs[b], uvs[c]]));
        }
    }
    if !patches.iter().any(|(indices, _)| indices[2] == verts.len()) {
        return None;
    }

    bm.remove_face(fid, false);
    let interior = bm.add_vert(pos);
    let mut new_faces = Vec::with_capacity(patches.len());
    for (indices, uvs) in patches {
        let triangle = indices.map(|i| verts.get(i).copied().unwrap_or(interior));
        let fid = bm
            .add_face_with_uvs(&triangle, &uvs, face.material_index, face.smooth)
            .expect("Ear subdivision uses distinct, existing vertices");
        let new_face = bm.face_mut(fid).unwrap();
        new_face.select = face.select;
        new_face.face_group.clone_from(&face.face_group);
        new_faces.push(fid);
    }
    Some((interior, new_faces))
}

struct KnifeDepthSpan {
    face: FaceId,
    along: [f32; 2],
    depth: [f32; 2],
}

impl KnifeDepthSpan {
    fn depth_at(&self, along: f32) -> f32 {
        let t = (along - self.along[0]) / (self.along[1] - self.along[0]);
        self.depth[0] + (self.depth[1] - self.depth[0]) * t
    }
}

// Intersect triangles with the cut plane. In that plane, each span has linear
// depth along the stroke. Visibility can only change at a span end or a depth crossing.
pub(super) fn visible_knife_ranges(
    bm: &BMesh,
    origin: Vec3,
    axis: Vec3,
    view: Vec3,
    length: f32,
    eps: f32,
) -> HashMap<FaceId, Vec<[f32; 2]>> {
    let plane_normal = axis.cross(view);
    let mut spans = Vec::new();
    for face in bm.face_ids() {
        let points: Vec<_> = bm
            .face_verts(face)
            .iter()
            .map(|&v| bm.vert(v).unwrap().pos - origin)
            .collect();
        let normal = polygon_normal_newell(&points);
        for indices in ear_clip_triangulate(&points, normal) {
            let tri = indices.map(|i| points[i]);
            let distance = tri.map(|p| p.dot(plane_normal));
            if distance.iter().all(|d| d.abs() <= eps) {
                continue;
            }
            let mut hits = Vec::with_capacity(3);
            for i in 0..3 {
                let j = (i + 1) % 3;
                if distance[i].abs() <= eps {
                    hits.push(tri[i]);
                } else if (distance[i] < -eps && distance[j] > eps)
                    || (distance[i] > eps && distance[j] < -eps)
                {
                    hits.push(tri[i].lerp(tri[j], distance[i] / (distance[i] - distance[j])));
                }
            }
            hits.sort_unstable_by(|a, b| a.dot(axis).total_cmp(&b.dot(axis)));
            if let (Some(first), Some(last)) = (hits.first(), hits.last()) {
                let along = [first.dot(axis), last.dot(axis)];
                if along[1] - along[0] > eps && along[1] > 0.0 && along[0] < length {
                    spans.push(KnifeDepthSpan {
                        face,
                        along,
                        depth: [first.dot(view), last.dot(view)],
                    });
                }
            }
        }
    }

    spans.sort_unstable_by(|a, b| a.along[0].total_cmp(&b.along[0]));
    let mut breaks = vec![0.0, length];
    for (i, a) in spans.iter().enumerate() {
        breaks.extend(a.along.map(|x| x.clamp(0.0, length)));
        for b in &spans[i + 1..] {
            if b.along[0] >= a.along[1] {
                break;
            }
            let left = b.along[0].max(0.0);
            let right = a.along[1].min(b.along[1]).min(length);
            if right - left <= eps {
                continue;
            }
            let d0 = a.depth_at(left) - b.depth_at(left);
            let d1 = a.depth_at(right) - b.depth_at(right);
            if (d0 < 0.0 && d1 > 0.0) || (d0 > 0.0 && d1 < 0.0) {
                breaks.push(left + (right - left) * (d0 / (d0 - d1)));
            }
        }
    }
    breaks.sort_unstable_by(f32::total_cmp);
    breaks.dedup_by(|a, b| (*a - *b).abs() <= eps);

    let mut ranges: HashMap<FaceId, Vec<[f32; 2]>> = HashMap::new();
    let mut active = Vec::<&KnifeDepthSpan>::new();
    let mut next = 0;
    for interval in breaks.windows(2) {
        let mid = (interval[0] + interval[1]) * 0.5;
        active.retain(|span| span.along[1] >= mid);
        while next < spans.len() && spans[next].along[0] <= mid {
            if spans[next].along[1] >= mid {
                active.push(&spans[next]);
            }
            next += 1;
        }
        if let Some(front) = active.iter().min_by(|a, b| {
            a.depth_at(mid)
                .total_cmp(&b.depth_at(mid))
                .then(a.face.0.cmp(&b.face.0))
        }) {
            let ranges = ranges.entry(front.face).or_default();
            match ranges.last_mut() {
                Some(last) if (last[1] - interval[0]).abs() <= eps => last[1] = interval[1],
                _ => ranges.push([interval[0], interval[1]]),
            }
        }
    }
    ranges
}

/// Freeform knife cut along a 3D polyline, splitting intersected edges and faces locally.
pub fn knife_cut(
    bm: &mut BMesh,
    points: &[[f32; 3]],
    world_mat: &Mat4,
    world_space: bool,
    only_selected: bool,
) -> Result<SelectionSummary, String> {
    knife_cut_with_options(
        bm,
        points,
        world_mat,
        KnifeCutOptions {
            world_space,
            only_selected,
            view_dir: None,
            occlude_geometry: true,
        },
    )
}

/// Robust knife cut supporting view-projected cuts (`view_dir`), occlusion / cut-through control
/// (`occlude_geometry`), and arbitrary interior endpoints on faces.
pub fn knife_cut_with_options(
    bm: &mut BMesh,
    points: &[[f32; 3]],
    world_mat: &Mat4,
    options: KnifeCutOptions,
) -> Result<SelectionSummary, String> {
    if points.len() < 2 {
        return Err("Knife cut requires at least 2 points".into());
    }
    let inv_world = world_mat.inverse().unwrap_or(Mat4::IDENTITY);
    let local_pts: Vec<Vec3> = points
        .iter()
        .map(|&p| {
            let v = Vec3::from_array(p);
            if options.world_space {
                inv_world.transform_point(v)
            } else {
                v
            }
        })
        .collect();

    let local_view_dir: Option<Vec3> = options.view_dir.map(|vd| {
        let v = Vec3::from_array(vd);
        let mapped = if options.world_space {
            inv_world.transform_vector(v)
        } else {
            v
        };
        mapped.normalized_or(Vec3::new(0.0, -1.0, 0.0))
    });

    bm.recompute_normals();
    let eps = 1e-5f32;
    let mut all_cut_edges: HashSet<EdgeId> = HashSet::new();

    for seg in local_pts.windows(2) {
        let a = seg[0];
        let b = seg[1];
        let seg_vec = b - a;
        let seg_len = seg_vec.length();
        if seg_len < 1e-6 {
            continue;
        }
        let seg_dir = seg_vec / seg_len;
        let seg_mid = a.lerp(b, 0.5);
        let search_r = (seg_len * 0.65).max(0.15);

        let mut scoped_faces: HashMap<FaceId, FaceId> = HashMap::new();
        let mut visible_ranges = None;
        let (cut_n, seg_axis, seg_span) = if let Some(vdir) = local_view_dir {
            let seg_perp = seg_vec - vdir * seg_vec.dot(vdir);
            let span = seg_perp.length();
            if span < 1e-6 {
                continue;
            }
            let axis = seg_perp / span;
            let cn = axis.cross(vdir).normalized_or(Vec3::Z);
            if options.occlude_geometry {
                visible_ranges = Some(visible_knife_ranges(bm, a, axis, vdir, span, eps));
            }

            for fid in bm.face_ids() {
                let Some(f) = bm.face(fid) else { continue };
                if options.only_selected && !f.select {
                    continue;
                }
                if let Some(ranges) = &visible_ranges {
                    if f.normal.dot(vdir) >= -1e-4 || !ranges.contains_key(&fid) {
                        continue;
                    }
                }
                scoped_faces.insert(fid, fid);
            }
            (cn, axis, span)
        } else {
            // Legacy local surface-normal heuristic
            let mut avg_norm = Vec3::ZERO;
            for fid in bm.face_ids() {
                let Some(f) = bm.face(fid) else { continue };
                if options.only_selected && !f.select {
                    continue;
                }
                let c = bm.face_centroid(fid);
                if c.distance(seg_mid) <= search_r + seg_len {
                    scoped_faces.insert(fid, fid);
                    let w = 1.0 / (c.distance(seg_mid) + 0.05);
                    avg_norm += f.normal * w;
                }
            }
            let surf_n = avg_norm.normalized_or(Vec3::Z);
            let mut cn = seg_dir.cross(surf_n);
            if cn.length_sq() < 1e-6 {
                cn = seg_dir.cross(Vec3::Z);
                if cn.length_sq() < 1e-6 {
                    cn = seg_dir.cross(Vec3::X);
                }
            }
            (cn.normalized(), seg_dir, seg_len)
        };

        if scoped_faces.is_empty() {
            continue;
        }

        let visible = |root: FaceId, min: f32, max: f32| {
            if let Some(ranges) = &visible_ranges {
                return ranges[&root]
                    .iter()
                    .any(|r| min >= r[0] - eps && max <= r[1] + eps);
            }
            let tolerance = if local_view_dir.is_some() {
                eps
            } else {
                0.05 * seg_span
            };
            min >= -tolerance && max <= seg_span + tolerance
        };

        // Insert stroke and visibility endpoints, then intersect the new internal
        // edges as well as the original boundary with the cut plane.
        let mut endpoints = vec![(0.0, a), (seg_span, b)];
        if let Some(ranges) = &visible_ranges {
            endpoints = scoped_faces
                .keys()
                .flat_map(|fid| ranges[fid].iter().flatten().copied())
                .map(|x| (x, a + seg_axis * x))
                .collect();
            endpoints.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            endpoints.dedup_by(|a, b| (a.0 - b.0).abs() <= eps);
        }

        let mut seg_cut_verts = HashSet::new();
        for (along, endpoint) in endpoints {
            let mut candidates: Vec<_> = scoped_faces
                .iter()
                .map(|(&fid, &root)| (fid, root))
                .collect();
            candidates.sort_unstable_by_key(|(fid, _)| fid.0);
            for (fid, root) in candidates {
                if !visible(root, along, along) {
                    continue;
                }
                let points: Vec<_> = bm
                    .face_verts(fid)
                    .iter()
                    .map(|&v| bm.vert(v).unwrap().pos)
                    .collect();
                let normal = polygon_normal_newell(&points).normalized_or(Vec3::Z);
                let hit = if let Some(view) = local_view_dir {
                    ear_clip_triangulate(&points, normal)
                        .into_iter()
                        .filter_map(|[a, b, c]| {
                            ray_tri_intersect_signed(
                                endpoint, view, points[a], points[b], points[c],
                            )
                        })
                        .min_by(f32::total_cmp)
                        .map(|t| endpoint + view * t)
                } else {
                    let distance = (endpoint - points[0]).dot(normal);
                    (distance.abs() <= search_r * 0.5).then_some(endpoint - normal * distance)
                };
                let Some(hit) = hit else { continue };
                if point_in_face_strict(bm, fid, hit, eps * 2.0) {
                    if let Some((vertex, new_faces)) = insert_interior_face_vertex(bm, fid, hit) {
                        scoped_faces.remove(&fid);
                        seg_cut_verts.insert(vertex);
                        for face in new_faces {
                            scoped_faces.insert(face, root);
                        }
                    }
                }
            }
        }

        let mut scoped_edges: HashMap<EdgeId, Vec<FaceId>> = HashMap::new();
        for (&fid, &root) in &scoped_faces {
            for edge in bm.face_edges(fid) {
                scoped_edges.entry(edge).or_default().push(root);
            }
        }
        let mut scoped_edges: Vec<_> = scoped_edges.into_iter().collect();
        scoped_edges.sort_unstable_by_key(|(edge, _)| edge.0);
        for (eid, roots) in scoped_edges {
            let edge = bm.edge(eid).unwrap();
            let [p1, p2] = [edge.v1, edge.v2].map(|v| bm.vert(v).unwrap().pos);
            let d1 = (p1 - a).dot(cut_n);
            let d2 = (p2 - a).dot(cut_n);
            let x1 = (p1 - a).dot(seg_axis);
            let x2 = (p2 - a).dot(seg_axis);
            let edge_visible = |x| roots.iter().any(|&root| visible(root, x, x));
            if d1.abs() <= eps && edge_visible(x1) {
                seg_cut_verts.insert(edge.v1);
            }
            if d2.abs() <= eps && edge_visible(x2) {
                seg_cut_verts.insert(edge.v2);
            }
            if d1.abs() <= eps && d2.abs() <= eps && (x2 - x1).abs() > eps {
                let boundaries = if let Some(ranges) = &visible_ranges {
                    roots
                        .iter()
                        .flat_map(|root| ranges[root].iter().flatten().copied())
                        .collect()
                } else {
                    vec![0.0, seg_span]
                };
                let mut cuts: Vec<_> = boundaries
                    .into_iter()
                    .map(|x| (x - x1) / (x2 - x1))
                    .filter(|t| *t > eps && *t < 1.0 - eps)
                    .collect();
                cuts.sort_unstable_by(f32::total_cmp);
                cuts.dedup_by(|a, b| (*a - *b).abs() <= eps);
                let mut remaining = eid;
                let mut previous = 0.0;
                let end = edge.v2;
                for t in cuts {
                    let edge = bm.edge(remaining).unwrap();
                    let fraction = (t - previous) / (1.0 - previous);
                    let fraction = if edge.v2 == end {
                        fraction
                    } else {
                        1.0 - fraction
                    };
                    let (v, first, second) = bm.split_edge(remaining, fraction)?;
                    if all_cut_edges.remove(&remaining) {
                        all_cut_edges.extend([first, second]);
                    }
                    remaining = bm.find_edge(v, end).unwrap();
                    previous = t;
                    seg_cut_verts.insert(v);
                }
            } else if (d1 < -eps && d2 > eps) || (d1 > eps && d2 < -eps) {
                let t = d1 / (d1 - d2);
                let hit = p1.lerp(p2, t);
                let along = (hit - a).dot(seg_axis);
                let depth_ok = local_view_dir.is_some()
                    || (hit - a - seg_axis * along).length() <= search_r * 2.5;
                if edge_visible(along) && depth_ok {
                    let (vertex, first, second) = bm.split_edge(eid, t)?;
                    if all_cut_edges.remove(&eid) {
                        all_cut_edges.extend([first, second]);
                    }
                    seg_cut_verts.insert(vertex);
                }
            }
        }

        let mut queue: Vec<_> = scoped_faces.into_iter().collect();
        queue.sort_unstable_by_key(|(fid, _)| fid.0);
        while let Some((fid, root)) = queue.pop() {
            let vertices = bm.face_verts(fid);
            let mut on_cut: Vec<_> = vertices
                .iter()
                .copied()
                .filter(|v| seg_cut_verts.contains(v))
                .map(|v| (v, bm.vert(v).unwrap().pos))
                .collect();
            on_cut.sort_unstable_by(|(_, a_pos), (_, b_pos)| {
                a_pos.dot(seg_axis).total_cmp(&b_pos.dot(seg_axis))
            });
            for pair in on_cut.windows(2) {
                let [(va, pa), (vb, pb)] = [pair[0], pair[1]];
                if !visible(root, (pa - a).dot(seg_axis), (pb - a).dot(seg_axis)) {
                    continue;
                }
                if let Some(edge) = bm
                    .find_edge(va, vb)
                    .filter(|eid| bm.face_edges(fid).contains(eid))
                {
                    all_cut_edges.insert(edge);
                } else if point_in_face_strict(bm, fid, pa.lerp(pb, 0.5), eps * 2.0) {
                    let (first, second, edge) = bm.split_face(fid, va, vb)?;
                    all_cut_edges.insert(edge);
                    queue.extend([(first, root), (second, root)]);
                    break;
                }
            }
        }
    }

    clear_selection(bm);
    for eid in all_cut_edges {
        if let Some(e) = bm.edge_mut(eid) {
            e.select = true;
            let (v1, v2) = (e.v1, e.v2);
            if let Some(bv1) = bm.vert_mut(v1) {
                bv1.select = true;
            }
            if let Some(bv2) = bm.vert_mut(v2) {
                bv2.select = true;
            }
        }
    }
    bm.select_mode = SelectMode::Edge;
    bm.recompute_normals();
    flush_selection(bm);
    Ok(summarize_selection(bm))
}
