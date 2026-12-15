use super::*;
pub(super) fn apply_flag(cur: bool, hit: bool, action: SelectAction) -> bool {
    match action {
        SelectAction::Set => hit,
        SelectAction::Add => cur || hit,
        SelectAction::Subtract => cur && !hit,
        SelectAction::Toggle => {
            if hit {
                !cur
            } else {
                cur
            }
        }
    }
}

pub fn apply_selection_query(
    bm: &mut BMesh,
    query: &SelectionQuery,
    action: SelectAction,
    object_matrix: &Mat4,
) -> Result<SelectionSummary, String> {
    match query {
        SelectionQuery::All => {
            for v in bm.verts.iter_mut().flatten() {
                v.select = true;
            }
            for e in bm.edges.iter_mut().flatten() {
                e.select = true;
            }
            for f in bm.faces.iter_mut().flatten() {
                f.select = true;
            }
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::None => {
            clear_selection(bm);
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::Invert => {
            match bm.select_mode {
                SelectMode::Vertex => {
                    for v in bm.verts.iter_mut().flatten() {
                        v.select = !v.select;
                    }
                }
                SelectMode::Edge => {
                    for e in bm.edges.iter_mut().flatten() {
                        e.select = !e.select;
                    }
                }
                SelectMode::Face => {
                    for f in bm.faces.iter_mut().flatten() {
                        f.select = !f.select;
                    }
                }
            }
            if matches!(bm.select_mode, SelectMode::Face | SelectMode::Edge) {
                for v in bm.verts.iter_mut().flatten() {
                    v.select = false;
                }
                if bm.select_mode == SelectMode::Face {
                    for e in bm.edges.iter_mut().flatten() {
                        e.select = false;
                    }
                }
            }
            flush_selection(bm);
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::Linked => {
            select_linked(bm);
            flush_selection(bm);
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::More => {
            select_more(bm);
            flush_selection(bm);
            return Ok(summarize_selection(bm));
        }
        SelectionQuery::Less => {
            select_less(bm);
            flush_selection(bm);
            return Ok(summarize_selection(bm));
        }
        _ => {}
    }

    if action == SelectAction::Set {
        clear_selection(bm);
    } else if matches!(bm.select_mode, SelectMode::Face | SelectMode::Edge) {
        // Re-flush cleanly after editing active mode flags
    }

    match query {
        SelectionQuery::ByIds { ids } => {
            let set: HashSet<u32> = ids.iter().copied().collect();
            match bm.select_mode {
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let hit = set.contains(&vid.0);
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    for eid in bm.edge_ids() {
                        let hit = set.contains(&eid.0);
                        let e = bm.edge_mut(eid).unwrap();
                        e.select = apply_flag(e.select, hit, action);
                    }
                }
                SelectMode::Face => {
                    for fid in bm.face_ids() {
                        let hit = set.contains(&fid.0);
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::Box {
            min,
            max,
            world_space,
        } => {
            let b = Aabb {
                min: Vec3::from_array(*min),
                max: Vec3::from_array(*max),
            };
            let xf = |p: Vec3| {
                if *world_space {
                    object_matrix.transform_point(p)
                } else {
                    p
                }
            };
            match bm.select_mode {
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let p = xf(bm.vert(vid).unwrap().pos);
                        let hit = b.contains(p, 1e-5);
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    for eid in bm.edge_ids() {
                        let e = bm.edge(eid).unwrap();
                        let mid =
                            (xf(bm.vert(e.v1).unwrap().pos) + xf(bm.vert(e.v2).unwrap().pos)) * 0.5;
                        let hit = b.contains(mid, 1e-5);
                        let em = bm.edge_mut(eid).unwrap();
                        em.select = apply_flag(em.select, hit, action);
                    }
                }
                SelectMode::Face => {
                    for fid in bm.face_ids() {
                        let c = xf(bm.face_centroid(fid));
                        let hit = b.contains(c, 1e-5);
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::Sphere {
            center,
            radius,
            world_space,
        } => {
            let c0 = Vec3::from_array(*center);
            let r2 = radius * radius;
            let xf = |p: Vec3| {
                if *world_space {
                    object_matrix.transform_point(p)
                } else {
                    p
                }
            };
            match bm.select_mode {
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let hit = xf(bm.vert(vid).unwrap().pos).distance_sq(c0) <= r2;
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    for eid in bm.edge_ids() {
                        let e = bm.edge(eid).unwrap();
                        let mid =
                            (xf(bm.vert(e.v1).unwrap().pos) + xf(bm.vert(e.v2).unwrap().pos)) * 0.5;
                        let hit = mid.distance_sq(c0) <= r2;
                        let em = bm.edge_mut(eid).unwrap();
                        em.select = apply_flag(em.select, hit, action);
                    }
                }
                SelectMode::Face => {
                    for fid in bm.face_ids() {
                        let hit = xf(bm.face_centroid(fid)).distance_sq(c0) <= r2;
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::ByNormal {
            direction,
            max_angle_deg,
            world_space,
        } => {
            let target = Vec3::from_array(*direction).normalized_or(Vec3::Z);
            let cos_thresh = max_angle_deg.to_radians().cos();
            let xf_n = |n: Vec3| {
                if *world_space {
                    object_matrix.transform_normal(n)
                } else {
                    n.normalized()
                }
            };
            match bm.select_mode {
                SelectMode::Face => {
                    for fid in bm.face_ids() {
                        let n = xf_n(bm.face(fid).unwrap().normal);
                        let hit = n.dot(target) >= cos_thresh;
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let n = xf_n(bm.vert(vid).unwrap().normal);
                        let hit = n.dot(target) >= cos_thresh;
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    for eid in bm.edge_ids() {
                        let faces = bm.edge_faces(eid);
                        let hit = if faces.is_empty() {
                            false
                        } else {
                            let avg: Vec3 = faces
                                .iter()
                                .filter_map(|&fid| bm.face(fid).map(|f| f.normal))
                                .fold(Vec3::ZERO, |a, b| a + b);
                            xf_n(avg).dot(target) >= cos_thresh
                        };
                        let e = bm.edge_mut(eid).unwrap();
                        e.select = apply_flag(e.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::Extreme {
            axis,
            direction,
            tolerance,
            world_space,
        } => {
            let xf = |p: Vec3| {
                if *world_space {
                    object_matrix.transform_point(p)
                } else {
                    p
                }
            };
            match bm.select_mode {
                SelectMode::Vertex => {
                    let vals: Vec<(VertId, f32)> = bm
                        .vert_ids()
                        .into_iter()
                        .map(|vid| (vid, xf(bm.vert(vid).unwrap().pos).get(*axis)))
                        .collect();
                    if let Some(ext) = extreme_val(vals.iter().map(|x| x.1), *direction) {
                        for (vid, val) in vals {
                            let hit = (val - ext).abs() <= *tolerance;
                            let v = bm.vert_mut(vid).unwrap();
                            v.select = apply_flag(v.select, hit, action);
                        }
                    }
                }
                SelectMode::Edge => {
                    let vals: Vec<(EdgeId, f32)> = bm
                        .edge_ids()
                        .into_iter()
                        .map(|eid| {
                            let e = bm.edge(eid).unwrap();
                            let mid = (xf(bm.vert(e.v1).unwrap().pos)
                                + xf(bm.vert(e.v2).unwrap().pos))
                                * 0.5;
                            (eid, mid.get(*axis))
                        })
                        .collect();
                    if let Some(ext) = extreme_val(vals.iter().map(|x| x.1), *direction) {
                        for (eid, val) in vals {
                            let hit = (val - ext).abs() <= *tolerance;
                            let e = bm.edge_mut(eid).unwrap();
                            e.select = apply_flag(e.select, hit, action);
                        }
                    }
                }
                SelectMode::Face => {
                    let vals: Vec<(FaceId, f32)> = bm
                        .face_ids()
                        .into_iter()
                        .map(|fid| (fid, xf(bm.face_centroid(fid)).get(*axis)))
                        .collect();
                    if let Some(ext) = extreme_val(vals.iter().map(|x| x.1), *direction) {
                        for (fid, val) in vals {
                            let hit = (val - ext).abs() <= *tolerance;
                            let f = bm.face_mut(fid).unwrap();
                            f.select = apply_flag(f.select, hit, action);
                        }
                    }
                }
            }
        }
        SelectionQuery::ClosestTo {
            point,
            count,
            world_space,
        } => {
            let target = Vec3::from_array(*point);
            let k = (*count).max(1);
            let xf = |p: Vec3| {
                if *world_space {
                    object_matrix.transform_point(p)
                } else {
                    p
                }
            };
            match bm.select_mode {
                SelectMode::Vertex => {
                    let mut dists: Vec<(VertId, f32)> = bm
                        .vert_ids()
                        .into_iter()
                        .map(|vid| (vid, xf(bm.vert(vid).unwrap().pos).distance_sq(target)))
                        .collect();
                    dists.sort_by(|a, b| a.1.total_cmp(&b.1));
                    let chosen: HashSet<VertId> = dists.into_iter().take(k).map(|x| x.0).collect();
                    for vid in bm.vert_ids() {
                        let hit = chosen.contains(&vid);
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge => {
                    let mut dists: Vec<(EdgeId, f32)> = bm
                        .edge_ids()
                        .into_iter()
                        .map(|eid| {
                            let e = bm.edge(eid).unwrap();
                            let mid = (xf(bm.vert(e.v1).unwrap().pos)
                                + xf(bm.vert(e.v2).unwrap().pos))
                                * 0.5;
                            (eid, mid.distance_sq(target))
                        })
                        .collect();
                    dists.sort_by(|a, b| a.1.total_cmp(&b.1));
                    let chosen: HashSet<EdgeId> = dists.into_iter().take(k).map(|x| x.0).collect();
                    for eid in bm.edge_ids() {
                        let hit = chosen.contains(&eid);
                        let e = bm.edge_mut(eid).unwrap();
                        e.select = apply_flag(e.select, hit, action);
                    }
                }
                SelectMode::Face => {
                    let mut dists: Vec<(FaceId, f32)> = bm
                        .face_ids()
                        .into_iter()
                        .map(|fid| (fid, xf(bm.face_centroid(fid)).distance_sq(target)))
                        .collect();
                    dists.sort_by(|a, b| a.1.total_cmp(&b.1));
                    let chosen: HashSet<FaceId> = dists.into_iter().take(k).map(|x| x.0).collect();
                    for fid in bm.face_ids() {
                        let hit = chosen.contains(&fid);
                        let f = bm.face_mut(fid).unwrap();
                        f.select = apply_flag(f.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::EdgeLoop { seed_edge } => {
            let seeds: Vec<EdgeId> = if let Some(id) = seed_edge {
                vec![EdgeId(*id)]
            } else {
                bm.edge_ids()
                    .into_iter()
                    .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
                    .collect()
            };
            if seeds.is_empty() {
                return Err("No seed edge specified or selected for EdgeLoop".into());
            }
            let mut hit_edges = HashSet::new();
            for s in seeds {
                for eid in collect_edge_loop(bm, s) {
                    hit_edges.insert(eid);
                }
            }
            bm.select_mode = SelectMode::Edge;
            for eid in bm.edge_ids() {
                let hit = hit_edges.contains(&eid);
                let e = bm.edge_mut(eid).unwrap();
                e.select = apply_flag(e.select, hit, action);
            }
        }
        SelectionQuery::EdgeRing { seed_edge } => {
            let seeds: Vec<EdgeId> = if let Some(id) = seed_edge {
                vec![EdgeId(*id)]
            } else {
                bm.edge_ids()
                    .into_iter()
                    .filter(|&eid| bm.edge(eid).map(|e| e.select).unwrap_or(false))
                    .collect()
            };
            if seeds.is_empty() {
                return Err("No seed edge specified or selected for EdgeRing".into());
            }
            let mut hit_edges = HashSet::new();
            for s in seeds {
                for eid in collect_edge_ring(bm, s) {
                    hit_edges.insert(eid);
                }
            }
            bm.select_mode = SelectMode::Edge;
            for eid in bm.edge_ids() {
                let hit = hit_edges.contains(&eid);
                let e = bm.edge_mut(eid).unwrap();
                e.select = apply_flag(e.select, hit, action);
            }
        }
        SelectionQuery::Boundary => {
            let mut boundary_edges = HashSet::new();
            let mut boundary_verts = HashSet::new();
            for eid in bm.edge_ids() {
                if let Some(e) = bm.edge(eid) {
                    if e.loops.len() == 1 {
                        boundary_edges.insert(eid);
                        boundary_verts.insert(e.v1);
                        boundary_verts.insert(e.v2);
                    }
                }
            }
            match bm.select_mode {
                SelectMode::Vertex => {
                    for vid in bm.vert_ids() {
                        let hit = boundary_verts.contains(&vid);
                        let v = bm.vert_mut(vid).unwrap();
                        v.select = apply_flag(v.select, hit, action);
                    }
                }
                SelectMode::Edge | SelectMode::Face => {
                    bm.select_mode = SelectMode::Edge;
                    for eid in bm.edge_ids() {
                        let hit = boundary_edges.contains(&eid);
                        let e = bm.edge_mut(eid).unwrap();
                        e.select = apply_flag(e.select, hit, action);
                    }
                }
            }
        }
        SelectionQuery::FaceGroup { name } => {
            bm.select_mode = SelectMode::Face;
            for fid in bm.face_ids() {
                let hit = bm.face(fid).and_then(|f| f.face_group.as_deref()) == Some(name.as_str());
                let f = bm.face_mut(fid).unwrap();
                f.select = apply_flag(f.select, hit, action);
            }
        }
        _ => {}
    }

    // If subtracting or toggling in face/edge mode, reset dependent lower dims before re-flushing
    if action != SelectAction::Set && action != SelectAction::Add {
        match bm.select_mode {
            SelectMode::Face => {
                for v in bm.verts.iter_mut().flatten() {
                    v.select = false;
                }
                for e in bm.edges.iter_mut().flatten() {
                    e.select = false;
                }
            }
            SelectMode::Edge => {
                for v in bm.verts.iter_mut().flatten() {
                    v.select = false;
                }
            }
            SelectMode::Vertex => {}
        }
    }

    flush_selection(bm);
    Ok(summarize_selection(bm))
}

pub(super) fn extreme_val<I: Iterator<Item = f32>>(iter: I, kind: ExtremeKind) -> Option<f32> {
    match kind {
        ExtremeKind::Max => iter.reduce(f32::max),
        ExtremeKind::Min => iter.reduce(f32::min),
    }
}
