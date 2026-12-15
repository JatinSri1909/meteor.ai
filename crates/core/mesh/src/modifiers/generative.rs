use super::*;
pub(super) fn apply_mirror(src: &BMesh, axis: Axis, merge_thresh: f32, bisect: bool) -> BMesh {
    let mut out = BMesh::new();
    let mut orig_map: HashMap<VertId, VertId> = HashMap::new();
    let mut mirror_map: HashMap<VertId, VertId> = HashMap::new();

    for vid in src.vert_ids() {
        let mut p = src.vert(vid).unwrap().pos;
        if bisect && p.get(axis) < 0.0 {
            p.set(axis, 0.0);
        }
        let ov = out.add_vert(p);
        orig_map.insert(vid, ov);

        if p.get(axis).abs() <= merge_thresh {
            let mut mp = p;
            mp.set(axis, 0.0);
            out.vert_mut(ov).unwrap().pos = mp;
            mirror_map.insert(vid, ov);
        } else {
            let mut mp = p;
            mp.set(axis, -p.get(axis));
            let mv = out.add_vert(mp);
            mirror_map.insert(vid, mv);
        }
    }

    for fid in src.face_ids() {
        let f = src.face(fid).unwrap();
        let fv = src.face_verts(fid);
        let fuv = src.face_uvs(fid);

        let orig_v: Vec<VertId> = fv.iter().map(|v| orig_map[v]).collect();
        let _ = out.add_face_with_uvs(&orig_v, &fuv, f.material_index, f.smooth);

        // Mirrored face has reversed winding so normal points outward!
        let mut mir_v: Vec<VertId> = fv.iter().map(|v| mirror_map[v]).collect();
        mir_v.reverse();
        let mut mir_uv = fuv.clone();
        mir_uv.reverse();
        // Skip degenerate if all verts collapsed to plane
        let distinct: HashSet<VertId> = mir_v.iter().copied().collect();
        if distinct.len() >= 3 {
            let _ = out.add_face_with_uvs(&mir_v, &mir_uv, f.material_index, f.smooth);
        }
    }
    out.recompute_normals();
    out
}

pub(super) fn apply_solidify(src: &BMesh, thickness: f32, offset: f32, fill_rim: bool) -> BMesh {
    let mut out = BMesh::new();
    let mut outer_map = HashMap::new();
    let mut inner_map = HashMap::new();

    let d_outer = thickness * (offset + 1.0) * 0.5;
    let d_inner = thickness * (offset - 1.0) * 0.5;

    for vid in src.vert_ids() {
        let v = src.vert(vid).unwrap();
        let p_out = v.pos + v.normal * d_outer;
        let p_in = v.pos + v.normal * d_inner;
        outer_map.insert(vid, out.add_vert(p_out));
        inner_map.insert(vid, out.add_vert(p_in));
    }

    for fid in src.face_ids() {
        let f = src.face(fid).unwrap();
        let fv = src.face_verts(fid);
        let fuv = src.face_uvs(fid);
        let ov: Vec<VertId> = fv.iter().map(|v| outer_map[v]).collect();
        let _ = out.add_face_with_uvs(&ov, &fuv, f.material_index, f.smooth);

        let mut iv: Vec<VertId> = fv.iter().map(|v| inner_map[v]).collect();
        iv.reverse();
        let mut iuv = fuv.clone();
        iuv.reverse();
        let _ = out.add_face_with_uvs(&iv, &iuv, f.material_index, f.smooth);
    }

    if fill_rim {
        for eid in src.edge_ids() {
            let adj = src.edge_faces(eid);
            if adj.len() == 1 {
                let fid = adj[0];
                let fv = src.face_verts(fid);
                let fe = src.face_edges(eid_face_fix(fid));
                let _ = fe;
                let e = src.edge(eid).unwrap();
                // Find directed edge (va -> vb) in `fid`
                let n = fv.len();
                for i in 0..n {
                    let a = fv[i];
                    let b = fv[(i + 1) % n];
                    if (a == e.v1 && b == e.v2) || (a == e.v2 && b == e.v1) {
                        let mat = src.face(fid).unwrap().material_index;
                        let _ = out.add_face_with_uvs(
                            &[outer_map[&b], outer_map[&a], inner_map[&a], inner_map[&b]],
                            &[Vec2::ZERO; 4],
                            mat,
                            false,
                        );
                        break;
                    }
                }
            }
        }
    }

    out.recompute_normals();
    out
}

pub(super) fn eid_face_fix(fid: FaceId) -> FaceId {
    fid
}

pub(super) fn apply_array(
    src: &BMesh,
    count: usize,
    rel_offset: Vec3,
    const_offset: Vec3,
    radial_angle_deg: f32,
    radial_axis: Option<Axis>,
) -> BMesh {
    let n = count.clamp(1, 64);
    let mut out = BMesh::new();
    let size = src.aabb().size();
    let step_offset = rel_offset.comp_mul(size) + const_offset;

    for i in 0..n {
        let mut xf = Mat4::translation(step_offset * (i as f32));
        if let Some(ax) = radial_axis {
            let ang = (radial_angle_deg * (i as f32)).to_radians();
            let rot = match ax {
                Axis::X => Mat4::rotation_x(ang),
                Axis::Y => Mat4::rotation_y(ang),
                Axis::Z => Mat4::rotation_z(ang),
            };
            xf = rot * xf;
        }

        let mut vmap = HashMap::new();
        for vid in src.vert_ids() {
            let p = xf.transform_point(src.vert(vid).unwrap().pos);
            vmap.insert(vid, out.add_vert(p));
        }
        for fid in src.face_ids() {
            let f = src.face(fid).unwrap();
            let fv: Vec<VertId> = src.face_verts(fid).into_iter().map(|v| vmap[&v]).collect();
            let fuv = src.face_uvs(fid);
            let _ = out.add_face_with_uvs(&fv, &fuv, f.material_index, f.smooth);
        }
    }
    out.recompute_normals();
    out
}

pub(super) fn apply_bevel_mod(
    src: &BMesh,
    width: f32,
    segments: usize,
    angle_limit_deg: f32,
) -> BMesh {
    let mut bm = src.clone();
    bm.rebuild_caches();
    clear_selection(&mut bm);
    let cos_thresh = angle_limit_deg.to_radians().cos();
    let mut selected_any = false;
    for eid in bm.edge_ids() {
        let adj = bm.edge_faces(eid);
        if adj.len() == 2 {
            let n1 = bm.face(adj[0]).unwrap().normal;
            let n2 = bm.face(adj[1]).unwrap().normal;
            if n1.dot(n2) < cos_thresh {
                if let Some(e) = bm.edge_mut(eid) {
                    e.select = true;
                    selected_any = true;
                }
            }
        }
    }
    if selected_any {
        let _ = edit_ops::bevel(&mut bm, width, segments, 0.5);
    }
    clear_selection(&mut bm);
    bm
}
