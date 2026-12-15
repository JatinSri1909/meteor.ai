use super::*;
pub fn apply_catmull_clark(src: &BMesh, smooth_faces: bool) -> BMesh {
    let mut out = BMesh::new();

    // 1. Face points
    let mut face_pts: HashMap<FaceId, Vec3> = HashMap::new();
    let mut face_verts_out: HashMap<FaceId, VertId> = HashMap::new();
    let mut face_uvs_center: HashMap<FaceId, Vec2> = HashMap::new();
    for fid in src.face_ids() {
        let fv = src.face_verts(fid);
        let fuv = src.face_uvs(fid);
        let pts: Vec<Vec3> = fv.iter().map(|&v| src.vert(v).unwrap().pos).collect();
        let fp = polygon_centroid(&pts);
        face_pts.insert(fid, fp);
        face_verts_out.insert(fid, out.add_vert(fp));
        let cuv = fuv.iter().fold(Vec2::ZERO, |a, b| a + *b) * (1.0 / fv.len().max(1) as f32);
        face_uvs_center.insert(fid, cuv);
    }

    // 2. Edge points
    let mut edge_pts: HashMap<EdgeId, Vec3> = HashMap::new();
    let mut edge_verts_out: HashMap<EdgeId, VertId> = HashMap::new();
    for eid in src.edge_ids() {
        let e = src.edge(eid).unwrap();
        let p1 = src.vert(e.v1).unwrap().pos;
        let p2 = src.vert(e.v2).unwrap().pos;
        let adj = src.edge_faces(eid);
        let ep = if adj.len() == 2 && e.crease < 0.99 {
            let fp1 = face_pts[&adj[0]];
            let fp2 = face_pts[&adj[1]];
            let smooth_ep = (p1 + p2 + fp1 + fp2) * 0.25;
            let sharp_ep = (p1 + p2) * 0.5;
            smooth_ep.lerp(sharp_ep, e.crease.clamp(0.0, 1.0))
        } else {
            (p1 + p2) * 0.5
        };
        edge_pts.insert(eid, ep);
        edge_verts_out.insert(eid, out.add_vert(ep));
    }

    // 3. Updated original vertices
    let mut vert_out: HashMap<VertId, VertId> = HashMap::new();
    for vid in src.vert_ids() {
        let v = src.vert(vid).unwrap();
        let p = v.pos;
        let boundary_nbrs: Vec<VertId> = v
            .edges
            .iter()
            .filter_map(|&eid| {
                if src.edge_faces(eid).len() <= 1 {
                    src.edge(eid).and_then(|e| e.other_vert(vid))
                } else {
                    None
                }
            })
            .collect();

        let new_p = if !boundary_nbrs.is_empty() {
            if boundary_nbrs.len() == 2 {
                let p_a = src.vert(boundary_nbrs[0]).unwrap().pos;
                let p_b = src.vert(boundary_nbrs[1]).unwrap().pos;
                (p_a + p * 6.0 + p_b) / 8.0
            } else {
                p
            }
        } else {
            let inc_faces = src.vert_faces(vid);
            let n = inc_faces.len();
            if n < 3 {
                p
            } else {
                let f_avg = inc_faces
                    .iter()
                    .map(|fid| face_pts[fid])
                    .fold(Vec3::ZERO, |a, b| a + b)
                    / (n as f32);
                let mut r_sum = Vec3::ZERO;
                let mut r_cnt = 0usize;
                for &eid in &v.edges {
                    if let Some(e) = src.edge(eid) {
                        r_sum += (src.vert(e.v1).unwrap().pos + src.vert(e.v2).unwrap().pos) * 0.5;
                        r_cnt += 1;
                    }
                }
                let r_avg = if r_cnt > 0 { r_sum / (r_cnt as f32) } else { p };
                (f_avg + r_avg * 2.0 + p * ((n as f32) - 3.0)) / (n as f32)
            }
        };
        vert_out.insert(vid, out.add_vert(new_p));
    }

    // 4. Create `k` quads per original face
    for fid in src.face_ids() {
        let f = src.face(fid).unwrap();
        let fv = src.face_verts(fid);
        let fe = src.face_edges(fid);
        let fuv = src.face_uvs(fid);
        let k = fv.len();
        let f_center = face_verts_out[&fid];
        let f_cuv = face_uvs_center[&fid];

        for i in 0..k {
            let v_curr = vert_out[&fv[i]];
            let e_next = edge_verts_out[&fe[i]];
            let e_prev = edge_verts_out[&fe[(i + k - 1) % k]];
            let uv_curr = fuv[i];
            let uv_next = (fuv[i] + fuv[(i + 1) % k]) * 0.5;
            let uv_prev = (fuv[(i + k - 1) % k] + fuv[i]) * 0.5;
            let _ = out.add_face_with_uvs(
                &[v_curr, e_next, f_center, e_prev],
                &[uv_curr, uv_next, f_cuv, uv_prev],
                f.material_index,
                smooth_faces || f.smooth,
            );
        }
    }

    out.recompute_normals();
    out
}
