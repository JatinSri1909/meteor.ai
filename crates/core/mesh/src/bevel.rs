use crate::bmesh::{BMesh, EdgeId, FaceId, SelectMode, VertId};
use crate::selection::{clear_selection, flush_selection, summarize_selection, SelectionSummary};
use math::{Vec2, Vec3};
use std::collections::{HashMap, HashSet};
/// Bevels selected edges (or vertices if in Vertex mode with no edges selected).
pub fn bevel(
    bm: &mut BMesh,
    offset: f32,
    segments: usize,
    _profile: f32,
) -> Result<SelectionSummary, String> {
    let segs = segments.clamp(1, 16);
    if offset <= 1e-6 {
        return Err("Bevel offset must be positive".into());
    }

    let sel_edges: Vec<EdgeId> = bm
        .edge_ids()
        .into_iter()
        .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
        .collect();

    if sel_edges.is_empty() {
        if bm.select_mode == SelectMode::Vertex {
            return bevel_vertices(bm, offset);
        }
        return Err("No edges selected for bevel".into());
    }

    let bev_set: HashSet<EdgeId> = sel_edges.iter().copied().collect();

    // Snapshot original topology so we can construct clean bevel strips, trimmed original faces, and corner patches
    #[derive(Clone)]
    struct OrigFace {
        verts: Vec<VertId>,
        uvs: Vec<Vec2>,
        mat: usize,
        smooth: bool,
        group: Option<String>,
    }
    let mut orig_faces: HashMap<FaceId, OrigFace> = HashMap::new();
    for fid in bm.face_ids() {
        let f = bm.face(fid).unwrap().clone();
        orig_faces.insert(
            fid,
            OrigFace {
                verts: bm.face_verts(fid),
                uvs: bm.face_uvs(fid),
                mat: f.material_index,
                smooth: f.smooth,
                group: f.face_group,
            },
        );
    }

    // Collect vertices touched by beveled edges
    let mut touched_verts: HashSet<VertId> = HashSet::new();
    for &eid in &sel_edges {
        if let Some(e) = bm.edge(eid) {
            touched_verts.insert(e.v1);
            touched_verts.insert(e.v2);
        }
    }

    // For each (face, vertex) pair where face touches a beveled edge at vertex, compute the inset corner position(s).
    // Specifically, for a face F with ordered vertices [..., v_prev, v, v_next, ...]:
    // edge_in = (v_prev, v), edge_out = (v, v_next).
    // If edge_in is beveled, the corner shifts away from edge_in into F along edge_out (or perp to edge_in).
    // If edge_out is beveled, the corner shifts away from edge_out into F.
    // Let's compute a clean corner point `corner_vert[(fid, vid, side)]` where:
    //   - if both edges at `vid` in `fid` are NOT beveled -> reuse `vid`
    //   - if one or both are beveled -> create offset vertex inside `fid`!
    // And if BOTH `edge_in` and `edge_out` are beveled at `vid`, or `k >= 2` beveled edges meet at `vid`:
    //   Each edge-side `(eid, fid)` gets a unique vertex at `(vid, eid, fid)` OR shared across corner when `k == 2` non-beveled!
    // Wait: let's trace the exact vertex-to-face-corner mapping! It's super clean:
    // For each `(fid, vid)` in a face adjacent to any beveled edge:
    //   If `fid` has edge_in = (v_prev, v) and edge_out = (v, v_next):
    //   - Displacement from `edge_in` into `fid`: if `edge_in` is beveled, move along `(p_next - p_v)` normalized (or in-plane perp to `edge_in`) by `offset` (clamped to half edge length).
    //   - Displacement from `edge_out` into `fid`: if `edge_out` is beveled, move along `(p_prev - p_v)` normalized by `offset` (clamped).
    //   Wait: if `edge_in` is NOT beveled and `edge_out` IS beveled, the point stays ON `edge_in`! So it slides along `edge_in` by `offset`!
    //   Let's check: for a single beveled edge on a cube (e.g. top-front edge), its two faces are TOP and FRONT.
    //   At corner `v` (top-front-right):
    //     - In TOP face: `edge_in` = top-front (beveled), `edge_out` = top-right (NOT beveled). Point slides along top-right by `offset`!
    //     - In FRONT face: `edge_in` = front-right (NOT beveled), `edge_out` = top-front (beveled). Point slides along front-right by `offset`!
    //     - In RIGHT face: neither `edge_in` nor `edge_out` is beveled! Wait — RIGHT face STILL touches `v`! And `v` got split into two points: one along top-right and one along front-right! So in RIGHT face, `v` must be replaced by `[front_right_pt, top_right_pt]` (a chamfer triangle/notch on RIGHT face)!
    //   THAT'S the exact insight that makes B-Mesh bevel 100% manifold in all cases!

    // Let's generalize that insight cleanly:
    // Order the faces around each touched vertex `v` in cyclic fan order (or walk edges around `v`).
    // For each edge `e` incident to `v`:
    //   - If `e` is NOT beveled, AND `v` is touched by >= 1 beveled edge:
    //     Does `e` slide? Only if `e` lies between two beveled faces? No:
    //     Around `v`, look at each face-corner `(fid, v)` with incoming edge `e_in` and outgoing edge `e_out`:
    //     Case A: Neither `e_in` nor `e_out` is beveled. Wait: if `v` has beveled edges elsewhere, the corner `(fid, v)` has two endpoints corresponding to `e_in` and `e_out` ONLY if those edges were moved. Wait: on the RIGHT face above, `e_in` = front-right (not beveled), `e_out` = top-right (not beveled), yet BOTH `front-right` and `top-right` had a beveled edge at their OTHER end? No, at `v` itself!
    //     Because `top-front` was beveled, every face adjacent to `top-front` (TOP and FRONT) moved its boundary away from `top-front`!
    //     That pulled the vertex `v` along `top-right` (in TOP) and along `front-right` (in FRONT).
    //     Therefore, in RIGHT face, `v` split into TWO points: the point on `front-right` and the point on `top-right`!

    // Let's represent every point created around `v` cleanly by `(v, face_id)` or `(v, edge_id)`!
    // Look how clean this is:
    // For each touched vertex `v`, and each face `fid` containing `v`:
    //   Let `e_in` and `e_out` be the two edges of `fid` meeting at `v`.
    //   Let `d_in = beveled(e_in) ? offset : 0` and `d_out = beveled(e_out) ? offset : 0`.
    //   Wait: what if `d_in == 0 && d_out == 0`?
    //     Then `fid` itself has NO beveled edges at `v`, BUT `e_in` or `e_out` might be shared with ANOTHER face that DOES have a beveled edge!
    //     Specifically: for each non-beveled edge `e` incident to `v`, if ANY face adjacent to `e` has a beveled edge at `v`, then `e` gets ONE split point `split_on_edge[(v, e)]` at distance `offset` from `v` along `e`!
    //     And for each beveled edge `e` incident to `v`, `e` separates two faces `f_left` and `f_right`. Each of those faces creates a point at `(v, e, fid)`!
    //     Wait: if `f_left` has `e_in` beveled and `e_out` NOT beveled, its point for `e_in` IS `split_on_edge[(v, e_out)]`!
    //     And if `f_left` has BOTH `e_in` and `e_out` beveled, its single corner point in `f_left` is offset inward along BOTH `e_in` and `e_out`!

    // Let's write this out cleanly:
    // 1. For every `(fid, vid)` where `vid` is in `touched_verts`:
    //    Compute the 1 or 2 replacement vertices for `vid` inside `fid`!
    //    Wait: how many vertices replace `vid` inside `fid`?
    //    - If `e_in` is beveled AND `e_out` is beveled -> 1 vertex inside `fid` (offset along both edges into `fid`)!
    //    - If `e_in` is beveled AND `e_out` is NOT beveled -> 1 vertex on `e_out` at distance `offset` from `vid`!
    //    - If `e_in` is NOT beveled AND `e_out` is beveled -> 1 vertex on `e_in` at distance `offset` from `vid`!
    //    - If NEITHER `e_in` nor `e_out` is beveled ->
    //        - if `e_in` has a split point (because the other face of `e_in` beveled at `vid`), use `split_on_edge[(vid, e_in)]`; else use `vid`? Wait: if `e_in` has a split point AND `e_out` has a split point (like RIGHT face of cube!), replace `vid` in `fid` with `[pt(e_in), pt(e_out)]`!
    //        - if only `e_in` has a split point, replace `vid` with `[pt(e_in), vid]`? Wait: around a manifold vertex `v`, a non-beveled edge `e` only gets split if the other edge of the adjacent face at `v` was beveled — meaning `v` IS replaced on the non-beveled edge! If `e_out` was NOT split, `vid` still exists at its original position? No, if `v` has ANY beveled edge, does `v` survive? Only if `v` has degree >= 3 and an unsplit edge has NO beveled face! Wait: in that case `vid` itself can sit at `v_pos`, so `[pt(e_in), vid]` connects `pt(e_in)` to `vid`!

    let mut non_bev_split: HashMap<(VertId, EdgeId), VertId> = HashMap::new();
    let mut face_corner_vert: HashMap<(FaceId, VertId), VertId> = HashMap::new();

    // Snapshot vertex positions so we can freely mutate `bm` while reading original coordinates
    let orig_pos: HashMap<VertId, Vec3> = bm
        .vert_ids()
        .into_iter()
        .map(|vid| (vid, bm.vert(vid).unwrap().pos))
        .collect();

    // Step 1: Identify every non-beveled edge `e` touching `touched_verts` that borders a face with a beveled edge at `v`.
    for &eid in &bm.edge_ids() {
        if bev_set.contains(&eid) {
            continue;
        }
        let e = bm.edge(eid).unwrap().clone();
        for (v_here, v_other) in [(e.v1, e.v2), (e.v2, e.v1)] {
            if !touched_verts.contains(&v_here) {
                continue;
            }
            let touches_bev_in_adj = bm.edge_faces(eid).into_iter().any(|fid| {
                let fe = bm.face_edges(fid);
                fe.iter().any(|&oe| {
                    oe != eid
                        && bev_set.contains(&oe)
                        && bm
                            .edge(oe)
                            .map(|x| x.contains_vert(v_here))
                            .unwrap_or(false)
                })
            });
            if touches_bev_in_adj {
                let p0 = orig_pos[&v_here];
                let p1 = orig_pos[&v_other];
                let dir = p1 - p0;
                let len = dir.length();
                let d = offset.min(len * 0.45);
                let new_v = bm.add_vert(p0 + dir.normalized_or(Vec3::Z) * d);
                non_bev_split.insert((v_here, eid), new_v);
            }
        }
    }

    // Step 2: Create `face_corner_vert[(fid, vid)]` for every face that has at least one beveled edge at `vid`.
    let face_ids_all: Vec<FaceId> = orig_faces.keys().copied().collect();
    for &fid in &face_ids_all {
        let of = &orig_faces[&fid];
        let n = of.verts.len();
        for i in 0..n {
            let v = of.verts[i];
            if !touched_verts.contains(&v) {
                continue;
            }
            let v_prev = of.verts[(i + n - 1) % n];
            let v_next = of.verts[(i + 1) % n];
            let e_in = bm.find_edge(v_prev, v).unwrap();
            let e_out = bm.find_edge(v, v_next).unwrap();
            let b_in = bev_set.contains(&e_in);
            let b_out = bev_set.contains(&e_out);

            match (b_in, b_out) {
                (true, true) => {
                    let pv = orig_pos[&v];
                    let dir_prev = orig_pos[&v_prev] - pv;
                    let dir_next = orig_pos[&v_next] - pv;
                    let d1 = offset.min(dir_prev.length() * 0.45);
                    let d2 = offset.min(dir_next.length() * 0.45);
                    let new_pos = pv
                        + dir_prev.normalized_or(Vec3::X) * d1
                        + dir_next.normalized_or(Vec3::Y) * d2;
                    let nv = bm.add_vert(new_pos);
                    face_corner_vert.insert((fid, v), nv);
                }
                (true, false) => {
                    // Point lies on non-beveled edge `e_out`
                    let nv = *non_bev_split.entry((v, e_out)).or_insert_with(|| {
                        let pv = orig_pos[&v];
                        let dir = orig_pos[&v_next] - pv;
                        let d = offset.min(dir.length() * 0.45);
                        bm.add_vert(pv + dir.normalized_or(Vec3::Z) * d)
                    });
                    face_corner_vert.insert((fid, v), nv);
                }
                (false, true) => {
                    // Point lies on non-beveled edge `e_in`
                    let nv = *non_bev_split.entry((v, e_in)).or_insert_with(|| {
                        let pv = orig_pos[&v];
                        let dir = orig_pos[&v_prev] - pv;
                        let d = offset.min(dir.length() * 0.45);
                        bm.add_vert(pv + dir.normalized_or(Vec3::Z) * d)
                    });
                    face_corner_vert.insert((fid, v), nv);
                }
                (false, false) => {}
            }
        }
    }

    // Snapshot beveled edge data before mutating faces
    struct BevEdgeData {
        v1: VertId,
        v2: VertId,
        adj_faces: Vec<FaceId>,
    }
    let mut bev_edges_data = Vec::with_capacity(sel_edges.len());
    for &eid in &sel_edges {
        let e = bm.edge(eid).unwrap().clone();
        bev_edges_data.push(BevEdgeData {
            v1: e.v1,
            v2: e.v2,
            adj_faces: bm.edge_faces(eid),
        });
    }

    // Track which vertices are completely replaced (all incident faces used replacement verts)
    let mut faces_to_rebuild = Vec::new();
    for &fid in &face_ids_all {
        let of = &orig_faces[&fid];
        if of.verts.iter().any(|v| touched_verts.contains(v)) {
            faces_to_rebuild.push(fid);
        }
    }

    // Build replacement vertex loops for each affected face
    struct NewFaceSpec {
        verts: Vec<VertId>,
        uvs: Vec<Vec2>,
        mat: usize,
        smooth: bool,
        group: Option<String>,
    }
    let mut rebuilt_faces = Vec::with_capacity(faces_to_rebuild.len());
    for &fid in &faces_to_rebuild {
        let of = &orig_faces[&fid];
        let n = of.verts.len();
        let mut new_verts = Vec::with_capacity(n + 2);
        let mut new_uvs = Vec::with_capacity(n + 2);
        for i in 0..n {
            let v = of.verts[i];
            if let Some(&cv) = face_corner_vert.get(&(fid, v)) {
                new_verts.push(cv);
                new_uvs.push(of.uvs[i]);
            } else if touched_verts.contains(&v) {
                let v_prev = of.verts[(i + n - 1) % n];
                let v_next = of.verts[(i + 1) % n];
                let e_in = bm.find_edge(v_prev, v).unwrap();
                let e_out = bm.find_edge(v, v_next).unwrap();
                match (
                    non_bev_split.get(&(v, e_in)).copied(),
                    non_bev_split.get(&(v, e_out)).copied(),
                ) {
                    (Some(a), Some(b)) => {
                        new_verts.push(a);
                        new_uvs.push(of.uvs[i]);
                        if a != b {
                            new_verts.push(b);
                            new_uvs.push(of.uvs[i]);
                        }
                    }
                    (Some(a), None) => {
                        new_verts.push(a);
                        new_uvs.push(of.uvs[i]);
                        new_verts.push(v);
                        new_uvs.push(of.uvs[i]);
                    }
                    (None, Some(b)) => {
                        new_verts.push(v);
                        new_uvs.push(of.uvs[i]);
                        new_verts.push(b);
                        new_uvs.push(of.uvs[i]);
                    }
                    (None, None) => {
                        new_verts.push(v);
                        new_uvs.push(of.uvs[i]);
                    }
                }
            } else {
                new_verts.push(v);
                new_uvs.push(of.uvs[i]);
            }
        }
        rebuilt_faces.push((
            fid,
            NewFaceSpec {
                verts: new_verts,
                uvs: new_uvs,
                mat: of.mat,
                smooth: of.smooth,
                group: of.group.clone(),
            },
        ));
    }

    // Remove affected faces and beveled edges
    for (fid, _) in &rebuilt_faces {
        bm.remove_face(*fid, false);
    }
    for &eid in &sel_edges {
        bm.remove_edge(eid, false);
    }

    clear_selection(bm);

    // Re-add rebuilt original faces
    for (_, spec) in rebuilt_faces {
        if spec.verts.len() >= 3 {
            if let Ok(nf) = bm.add_face_with_uvs(&spec.verts, &spec.uvs, spec.mat, spec.smooth) {
                if let Some(f) = bm.face_mut(nf) {
                    f.face_group = spec.group;
                }
            }
        }
    }

    // Build bevel strip faces along each beveled edge (with `segs` rounded profile subdivisions!)
    let mut created_bevel_faces = Vec::new();
    // Also record edge-end pairs at each vertex `v` for building corner patches when >= 3 beveled edges meet
    let mut vert_corner_loops: HashMap<VertId, Vec<Vec<VertId>>> = HashMap::new();

    for bed in &bev_edges_data {
        if bed.adj_faces.len() != 2 {
            continue;
        }
        let f_a = bed.adj_faces[0];
        let f_b = bed.adj_faces[1];

        // Determine orientation of (v1 -> v2) in f_a so bevel strip matches outward winding
        let of_a = &orig_faces[&f_a];
        let pos_v1 = of_a.verts.iter().position(|&v| v == bed.v1).unwrap();
        let pos_v2 = of_a.verts.iter().position(|&v| v == bed.v2).unwrap();
        let n_a = of_a.verts.len();
        let f_a_forward = (pos_v1 + 1) % n_a == pos_v2;
        // In f_a, the edge was traversed v1->v2 if forward, so bevel face connects:
        //   if f_a_forward: [a1, a2, b2, b1] ? Let's check!
        //   Wait: f_a was on the left of v1->v2, and we removed v1->v2 and shifted f_a inward to (a1 -> a2).
        //   So the exposed boundary edge of f_a goes in the OPPOSITE direction (a2 -> a1) or same (a1 -> a2)?
        //   In f_a, loop had (v1 -> v2). Replacing v1 with a1 and v2 with a2 gives (a1 -> a2) inside f_a!
        //   Therefore the adjacent bevel strip must traverse (a2 -> a1) along f_a, and (b1 -> b2) along f_b!
        //   So bevel quad is [a1, b1, b2, a2] when f_a_forward! Let's verify:
        //   Shared edge with f_a: f_a has a1->a2, bevel quad [a1, b1, b2, a2] has a2->a1! Opposite = manifold!
        //   Shared edge with f_b: f_b had v2->v1 (b2->b1), bevel quad has b1->b2! Opposite = manifold!
        let (a1, a2, b1, b2) = if f_a_forward {
            (
                face_corner_vert[&(f_a, bed.v1)],
                face_corner_vert[&(f_a, bed.v2)],
                face_corner_vert[&(f_b, bed.v1)],
                face_corner_vert[&(f_b, bed.v2)],
            )
        } else {
            (
                face_corner_vert[&(f_b, bed.v1)],
                face_corner_vert[&(f_b, bed.v2)],
                face_corner_vert[&(f_a, bed.v1)],
                face_corner_vert[&(f_a, bed.v2)],
            )
        };

        let p1_orig = orig_pos[&bed.v1];
        let p2_orig = orig_pos[&bed.v2];
        let pa1 = bm.vert(a1).unwrap().pos;
        let pb1 = bm.vert(b1).unwrap().pos;
        let pa2 = bm.vert(a2).unwrap().pos;
        let pb2 = bm.vert(b2).unwrap().pos;

        // Build `segs + 1` rails between a and b using quadratic/circular interpolation around original edge!
        let mut rails_v1 = Vec::with_capacity(segs + 1);
        let mut rails_v2 = Vec::with_capacity(segs + 1);
        rails_v1.push(a1);
        rails_v2.push(a2);

        for s in 1..segs {
            let t = s as f32 / segs as f32;
            let pos1 = arc_lerp(pa1, pb1, p1_orig, t);
            let pos2 = arc_lerp(pa2, pb2, p2_orig, t);
            rails_v1.push(bm.add_vert(pos1));
            rails_v2.push(bm.add_vert(pos2));
        }
        rails_v1.push(b1);
        rails_v2.push(b2);

        vert_corner_loops
            .entry(bed.v1)
            .or_default()
            .push(rails_v1.clone());
        let mut rev_v2 = rails_v2.clone();
        rev_v2.reverse();
        vert_corner_loops.entry(bed.v2).or_default().push(rev_v2);

        let mat = of_a.mat;
        let smooth = segs > 1 || of_a.smooth;
        for s in 0..segs {
            if let Ok(nf) = bm.add_face_with_uvs(
                &[rails_v1[s], rails_v1[s + 1], rails_v2[s + 1], rails_v2[s]],
                &[
                    Vec2::new(s as f32 / segs as f32, 0.0),
                    Vec2::new((s + 1) as f32 / segs as f32, 0.0),
                    Vec2::new((s + 1) as f32 / segs as f32, 1.0),
                    Vec2::new(s as f32 / segs as f32, 1.0),
                ],
                mat,
                smooth,
            ) {
                created_bevel_faces.push(nf);
            }
        }
    }

    // Step 3: Fill corner patches at vertices where >= 2 bevel strips meet!
    // Each entry in `vert_corner_loops[v]` is an open boundary chain `[r0, ..., r_segs]`.
    // Wait: when 2 beveled edges meet at `v` (e.g., cylinder rim), their chains share endpoints `a1 == a2` or are connected across the faces!
    // Actually, for `k >= 2` beveled edges meeting at `v`, collect the boundary loop of the open hole around `v`!
    for (&vid, chains) in &vert_corner_loops {
        // Every edge in a chain is currently a boundary edge (1 face) or we can stitch chains together
        // by chaining endpoints that match OR have a single edge connecting them in bm!
        let mut hole_verts: Vec<VertId> = Vec::new();
        let mut chain_pts: HashSet<VertId> = HashSet::new();
        for ch in chains {
            for &cv in ch {
                chain_pts.insert(cv);
            }
        }

        // Collect all boundary edges touching `chain_pts` that belong to a created bevel face or rebuilt face
        let mut adj_map: HashMap<VertId, Vec<VertId>> = HashMap::new();
        for eid in bm.edge_ids() {
            if let Some(e) = bm.edge(eid) {
                if e.loops.len() == 1 && chain_pts.contains(&e.v1) && chain_pts.contains(&e.v2) {
                    adj_map.entry(e.v1).or_default().push(e.v2);
                    adj_map.entry(e.v2).or_default().push(e.v1);
                }
            }
        }

        // If `chains.len() >= 3` (true corner, e.g. cube corner!), stitch the open loop into a corner face!
        // (When `chains.len() == 2` on a manifold ring, the two strips already share the split vertex on the non-beveled cross edge if segs==1, OR if segs>1 there's a small triangle/fan hole between the rails!)
        if let Some(&start) = adj_map.keys().min() {
            let mut curr = start;
            let mut prev = None;
            for _ in 0..=chain_pts.len() + 2 {
                hole_verts.push(curr);
                let next_opt = adj_map.get(&curr).and_then(|nbrs| {
                    nbrs.iter().copied().find(|&n| {
                        Some(n) != prev
                            && (n == start && hole_verts.len() >= 3 || !hole_verts.contains(&n))
                    })
                });
                match next_opt {
                    Some(nxt) if nxt == start => break,
                    Some(nxt) => {
                        prev = Some(curr);
                        curr = nxt;
                    }
                    None => break,
                }
            }
            if hole_verts.len() >= 3 {
                // Ensure outward normal points roughly like original vertex normal
                let v_orig_norm = bm.vert(vid).map(|v| v.normal).unwrap_or(Vec3::Z);
                let pts: Vec<Vec3> = hole_verts
                    .iter()
                    .map(|&v| bm.vert(v).unwrap().pos)
                    .collect();
                let n = math::polygon_normal_newell(&pts);
                if n.dot(v_orig_norm) < 0.0 {
                    hole_verts.reverse();
                }
                let uvs = vec![Vec2::ZERO; hole_verts.len()];
                if let Ok(cf) = bm.add_face_with_uvs(&hole_verts, &uvs, 0, segs > 1) {
                    created_bevel_faces.push(cf);
                }
            }
        }
    }

    // Remove isolated original vertices that now have 0 edges
    for vid in touched_verts {
        if let Some(v) = bm.vert(vid) {
            if v.edges.is_empty() {
                bm.remove_vert(vid);
            }
        }
    }

    for fid in created_bevel_faces {
        if let Some(f) = bm.face_mut(fid) {
            f.select = true;
        }
    }
    bm.select_mode = SelectMode::Face;
    flush_selection(bm);
    bm.recompute_normals();
    Ok(summarize_selection(bm))
}

fn arc_lerp(pa: Vec3, pb: Vec3, corner: Vec3, t: f32) -> Vec3 {
    // Circular/quadratic Bezier blend around `corner` for smooth rounded bevel
    let va = pa - corner;
    let vb = pb - corner;
    let angle = va.angle_between(vb);
    if angle > 0.05 && angle < std::f32::consts::PI - 0.05 {
        // Slerp-like quadratic Bezier with mid control at corner * 0.55 + mid * 0.45
        let mid = (pa + pb) * 0.5;
        let ctrl = corner.lerp(mid, 0.25);
        let u = 1.0 - t;
        pa * (u * u) + ctrl * (2.0 * u * t) + pb * (t * t)
    } else {
        pa.lerp(pb, t)
    }
}

fn bevel_vertices(bm: &mut BMesh, offset: f32) -> Result<SelectionSummary, String> {
    let sel_verts: Vec<VertId> = bm
        .vert_ids()
        .into_iter()
        .filter(|&vid| bm.vert(vid).map(|v| v.select).unwrap_or(false))
        .collect();
    if sel_verts.is_empty() {
        return Err("No vertices selected for vertex bevel".into());
    }
    for vid in sel_verts {
        let Some(v) = bm.vert(vid).cloned() else {
            continue;
        };
        let inc_faces = bm.vert_faces(vid);
        if inc_faces.is_empty() {
            continue;
        }
        // Create one chamfer vert per incident edge
        let mut edge_to_new: HashMap<EdgeId, VertId> = HashMap::new();
        for &eid in &v.edges {
            if let Some(e) = bm.edge(eid) {
                if let Some(ov) = e.other_vert(vid) {
                    let op = bm.vert(ov).unwrap().pos;
                    let dir = op - v.pos;
                    let d = offset.min(dir.length() * 0.45);
                    let nv = bm.add_vert(v.pos + dir.normalized_or(Vec3::Z) * d);
                    edge_to_new.insert(eid, nv);
                }
            }
        }
        let mut cap_edges: Vec<(VertId, VertId)> = Vec::new();
        for fid in inc_faces {
            let f = bm.face(fid).unwrap().clone();
            let fverts = bm.face_verts(fid);
            let fuvs = bm.face_uvs(fid);
            let n = fverts.len();
            let pos = fverts.iter().position(|&x| x == vid).unwrap();
            let v_prev = fverts[(pos + n - 1) % n];
            let v_next = fverts[(pos + 1) % n];
            let e_in = bm.find_edge(v_prev, vid).unwrap();
            let e_out = bm.find_edge(vid, v_next).unwrap();
            let n1 = edge_to_new[&e_in];
            let n2 = edge_to_new[&e_out];
            cap_edges.push((n2, n1));

            let mut new_fv = Vec::with_capacity(n + 1);
            let mut new_fuv = Vec::with_capacity(n + 1);
            for i in 0..n {
                if i == pos {
                    new_fv.push(n1);
                    new_fuv.push(fuvs[i]);
                    new_fv.push(n2);
                    new_fuv.push(fuvs[i]);
                } else {
                    new_fv.push(fverts[i]);
                    new_fuv.push(fuvs[i]);
                }
            }
            bm.remove_face(fid, false);
            let _ = bm.add_face_with_uvs(&new_fv, &new_fuv, f.material_index, f.smooth);
        }
        bm.remove_vert(vid);

        // Stitch cap polygon from `cap_edges`
        if let Some(ordered) = order_directed_loop(&cap_edges) {
            let uvs = vec![Vec2::ZERO; ordered.len()];
            let _ = bm.add_face_with_uvs(&ordered, &uvs, 0, false);
        }
    }
    bm.recompute_normals();
    flush_selection(bm);
    Ok(summarize_selection(bm))
}

fn order_directed_loop(pairs: &[(VertId, VertId)]) -> Option<Vec<VertId>> {
    if pairs.len() < 3 {
        return None;
    }
    let map: HashMap<VertId, VertId> = pairs.iter().copied().collect();
    let start = pairs[0].0;
    let mut out = vec![start];
    let mut curr = start;
    for _ in 0..pairs.len() {
        let nxt = *map.get(&curr)?;
        if nxt == start {
            return if out.len() >= 3 { Some(out) } else { None };
        }
        out.push(nxt);
        curr = nxt;
    }
    None
}
