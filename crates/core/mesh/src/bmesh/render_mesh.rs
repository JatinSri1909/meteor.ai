use super::*;
impl BMesh {
    pub fn to_render_mesh(&self) -> RenderMesh {
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let mut masks = Vec::new();
        let mut curvatures = Vec::new();
        let mut source_vert_ids = Vec::new();
        let mut indices = Vec::new();
        let mut material_indices = Vec::new();
        let mut face_selected = Vec::new();
        let mut face_has_uv = Vec::new();

        // Precompute per-BMVert discrete signed curvature (positive = cavity, negative = ridge)
        let mut vert_curvature = vec![0.0f32; self.verts.len()];
        for (i, v_opt) in self.verts.iter().enumerate() {
            let Some(v) = v_opt else { continue };
            let vid = VertId(i as u32);
            let mut sum_pos = Vec3::ZERO;
            let mut sum_len = 0.0f32;
            let mut cnt = 0usize;
            for &eid in &v.edges {
                if let Some(ov) = self.edge(eid).and_then(|e| e.other_vert(vid)) {
                    if let Some(nb) = self.vert(ov) {
                        sum_pos += nb.pos;
                        sum_len += nb.pos.distance(v.pos);
                        cnt += 1;
                    }
                }
            }
            if cnt > 0 {
                let avg_len = sum_len / (cnt as f32);
                if avg_len > 1e-6 {
                    let laplacian = (sum_pos / (cnt as f32)) - v.pos;
                    vert_curvature[i] =
                        ((laplacian.dot(v.normal) / avg_len) * 2.5).clamp(-1.0, 1.0);
                }
            }
        }

        for fid in self.face_ids() {
            let Some(face) = self.face(fid) else {
                continue;
            };
            let f_verts = self.face_verts(fid);
            if f_verts.len() < 3 {
                continue;
            }
            let f_uvs = self.face_uvs(fid);
            let explicit_uv = !face.loops.is_empty()
                && face
                    .loops
                    .iter()
                    .all(|&lid| self.loop_data(lid).is_some_and(|l| l.has_uv));
            let nonzero_uv = f_uvs
                .iter()
                .any(|uv| uv.x.abs() > 1e-7 || uv.y.abs() > 1e-7);
            let this_face_has_uv = explicit_uv || nonzero_uv;
            let pts: Vec<Vec3> = f_verts.iter().map(|&v| self.vert(v).unwrap().pos).collect();
            let v_norms: Vec<Vec3> = f_verts
                .iter()
                .map(|&v| self.vert(v).unwrap().normal)
                .collect();
            let f_norm = polygon_normal_newell(&pts);
            let tris = ear_clip_triangulate(&pts, f_norm);

            let base_idx = positions.len() as u32;
            for i in 0..pts.len() {
                let vid = f_verts[i];
                let bmv = self.vert(vid).unwrap();
                positions.push(pts[i].to_array());
                let n = if face.smooth { v_norms[i] } else { f_norm };
                normals.push(n.to_array());
                uvs.push([f_uvs[i].x, f_uvs[i].y]);
                masks.push(bmv.mask.clamp(0.0, 1.0));
                curvatures.push(vert_curvature[vid.0 as usize]);
                source_vert_ids.push(vid.0);
            }
            for tri in tris {
                indices.push(base_idx + tri[0] as u32);
                indices.push(base_idx + tri[1] as u32);
                indices.push(base_idx + tri[2] as u32);
                material_indices.push(face.material_index);
                face_selected.push(face.select);
                face_has_uv.push(this_face_has_uv);
            }
        }

        let mut wire_positions = Vec::new();
        let mut vert_to_wire = vec![None; self.verts.len()];
        let mut vert_positions = Vec::new();
        let mut vert_selected = Vec::new();
        let mut vert_masks = Vec::new();

        for (i, v_opt) in self.verts.iter().enumerate() {
            if let Some(v) = v_opt {
                let vid = VertId(i as u32);
                let wi = wire_positions.len() as u32;
                wire_positions.push(v.pos.to_array());
                vert_to_wire[vid.0 as usize] = Some(wi);
                vert_positions.push(v.pos.to_array());
                vert_selected.push(v.select);
                vert_masks.push(v.mask.clamp(0.0, 1.0));
            }
        }

        let mut wire_edges = Vec::new();
        let mut wire_selected = Vec::new();
        for e in self.edges.iter().flatten() {
            if let (Some(i1), Some(i2)) =
                (vert_to_wire[e.v1.0 as usize], vert_to_wire[e.v2.0 as usize])
            {
                wire_edges.push([i1, i2]);
                wire_selected.push(e.select);
            }
        }

        RenderMesh {
            closed: self.edges.iter().flatten().all(|e| e.loops.len() == 2),
            positions,
            normals,
            uvs,
            masks,
            curvatures,
            source_vert_ids,
            indices,
            material_indices,
            face_selected,
            face_has_uv,
            wire_edges,
            wire_positions,
            wire_selected,
            vert_positions,
            vert_selected,
            vert_masks,
        }
    }
}
