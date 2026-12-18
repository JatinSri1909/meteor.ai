use super::*;
impl BMesh {
    pub fn find_edge(&self, a: VertId, b: VertId) -> Option<EdgeId> {
        self.edge_map.get(&Self::edge_key(a, b)).copied()
    }

    pub fn add_vert(&mut self, pos: Vec3) -> VertId {
        let v = BMVert {
            pos,
            normal: Vec3::Z,
            select: false,
            mask: 0.0,
            weights: BTreeMap::new(),
            edges: Vec::new(),
        };
        let vid = if let Some(idx) = self.free_verts.pop() {
            self.verts[idx as usize] = Some(v);
            VertId(idx)
        } else {
            let idx = self.verts.len() as u32;
            self.verts.push(Some(v));
            VertId(idx)
        };
        self.attributes.on_vert_allocated(vid.0 as usize);
        vid
    }

    pub fn ensure_edge(&mut self, v1: VertId, v2: VertId) -> Result<EdgeId, String> {
        if v1 == v2 {
            return Err("Cannot create edge between identical vertices".into());
        }
        if self.vert(v1).is_none() || self.vert(v2).is_none() {
            return Err("Vertex does not exist".into());
        }
        let key = Self::edge_key(v1, v2);
        if let Some(&eid) = self.edge_map.get(&key) {
            return Ok(eid);
        }
        let edge = BMEdge {
            v1,
            v2,
            select: false,
            crease: 0.0,
            sharp: false,
            seam: false,
            loops: Vec::new(),
        };
        let eid = if let Some(idx) = self.free_edges.pop() {
            self.edges[idx as usize] = Some(edge);
            EdgeId(idx)
        } else {
            let idx = self.edges.len() as u32;
            self.edges.push(Some(edge));
            EdgeId(idx)
        };
        self.edge_map.insert(key, eid);
        self.vert_mut(v1).unwrap().edges.push(eid);
        self.vert_mut(v2).unwrap().edges.push(eid);
        Ok(eid)
    }

    fn alloc_loop(&mut self, l: BMLoop) -> LoopId {
        if let Some(idx) = self.free_loops.pop() {
            self.loops[idx as usize] = Some(l);
            LoopId(idx)
        } else {
            let idx = self.loops.len() as u32;
            self.loops.push(Some(l));
            LoopId(idx)
        }
    }

    pub fn add_face(&mut self, verts: &[VertId]) -> Result<FaceId, String> {
        let uvs = vec![Vec2::ZERO; verts.len()];
        self.add_face_inner(verts, &uvs, false, 0, false)
    }

    pub fn add_face_with_uvs(
        &mut self,
        verts: &[VertId],
        uvs: &[Vec2],
        material_index: usize,
        smooth: bool,
    ) -> Result<FaceId, String> {
        self.add_face_inner(verts, uvs, true, material_index, smooth)
    }

    pub fn add_face_with_optional_uvs(
        &mut self,
        verts: &[VertId],
        uvs: Option<&[Vec2]>,
        material_index: usize,
        smooth: bool,
    ) -> Result<FaceId, String> {
        match uvs {
            Some(coords) => self.add_face_inner(verts, coords, true, material_index, smooth),
            None => {
                let zeros = vec![Vec2::ZERO; verts.len()];
                self.add_face_inner(verts, &zeros, false, material_index, smooth)
            }
        }
    }

    fn add_face_inner(
        &mut self,
        verts: &[VertId],
        uvs: &[Vec2],
        has_uv: bool,
        material_index: usize,
        smooth: bool,
    ) -> Result<FaceId, String> {
        if verts.len() < 3 {
            return Err("Face requires at least 3 vertices".into());
        }
        if uvs.len() != verts.len() {
            return Err("UV count must match vertex count".into());
        }
        let mut seen = HashSet::with_capacity(verts.len());
        for &v in verts {
            if self.vert(v).is_none() {
                return Err(format!("Vertex {:?} does not exist", v));
            }
            if !seen.insert(v) {
                return Err("Face cannot contain duplicate vertices".into());
            }
        }

        let fid = if let Some(idx) = self.free_faces.pop() {
            self.faces[idx as usize] = Some(BMFace {
                loops: Vec::new(),
                normal: Vec3::Z,
                material_index,
                smooth,
                select: false,
                face_group: None,
            });
            FaceId(idx)
        } else {
            let idx = self.faces.len() as u32;
            self.faces.push(Some(BMFace {
                loops: Vec::new(),
                normal: Vec3::Z,
                material_index,
                smooth,
                select: false,
                face_group: None,
            }));
            FaceId(idx)
        };

        let n = verts.len();
        let mut face_loops = Vec::with_capacity(n);
        for i in 0..n {
            let va = verts[i];
            let vb = verts[(i + 1) % n];
            let eid = self.ensure_edge(va, vb)?;
            let lid = self.alloc_loop(BMLoop {
                vert: va,
                edge: eid,
                face: fid,
                uv: uvs[i],
                has_uv,
            });
            self.edge_mut(eid).unwrap().loops.push(lid);
            face_loops.push(lid);
        }

        let pts: Vec<Vec3> = verts.iter().map(|&v| self.vert(v).unwrap().pos).collect();
        let normal = polygon_normal_newell(&pts);
        let face = self.face_mut(fid).unwrap();
        face.loops = face_loops;
        face.normal = normal;
        self.attributes.on_face_allocated(fid.0 as usize);
        Ok(fid)
    }

    pub fn face_verts(&self, fid: FaceId) -> Vec<VertId> {
        let Some(face) = self.face(fid) else {
            return Vec::new();
        };
        face.loops
            .iter()
            .filter_map(|&lid| self.loop_data(lid).map(|l| l.vert))
            .collect()
    }

    pub fn face_edges(&self, fid: FaceId) -> Vec<EdgeId> {
        let Some(face) = self.face(fid) else {
            return Vec::new();
        };
        face.loops
            .iter()
            .filter_map(|&lid| self.loop_data(lid).map(|l| l.edge))
            .collect()
    }

    pub fn face_uvs(&self, fid: FaceId) -> Vec<Vec2> {
        let Some(face) = self.face(fid) else {
            return Vec::new();
        };
        face.loops
            .iter()
            .filter_map(|&lid| self.loop_data(lid).map(|l| l.uv))
            .collect()
    }

    pub fn face_centroid(&self, fid: FaceId) -> Vec3 {
        let pts: Vec<Vec3> = self
            .face_verts(fid)
            .into_iter()
            .filter_map(|v| self.vert(v).map(|bmv| bmv.pos))
            .collect();
        polygon_centroid(&pts)
    }

    pub fn edge_faces(&self, eid: EdgeId) -> Vec<FaceId> {
        let Some(edge) = self.edge(eid) else {
            return Vec::new();
        };
        edge.loops
            .iter()
            .filter_map(|&lid| self.loop_data(lid).map(|l| l.face))
            .collect()
    }

    /// Every edge bounds two faces. Winding and self-intersections are separate checks.
    pub fn has_closed_edges(&self) -> bool {
        let mut edges = self.edges.iter().flatten().peekable();
        edges.peek().is_some()
            && edges.all(|edge| match edge.loops.as_slice() {
                [a, b] => self
                    .loop_data(*a)
                    .zip(self.loop_data(*b))
                    .is_some_and(|(a, b)| a.face != b.face),
                _ => false,
            })
    }

    pub fn vert_faces(&self, vid: VertId) -> Vec<FaceId> {
        let Some(v) = self.vert(vid) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for &eid in &v.edges {
            for fid in self.edge_faces(eid) {
                if seen.insert(fid) {
                    out.push(fid);
                }
            }
        }
        out
    }

    pub fn remove_face(&mut self, fid: FaceId, cleanup_orphans: bool) {
        let Some(face) = self.faces.get_mut(fid.0 as usize).and_then(|f| f.take()) else {
            return;
        };
        self.free_faces.push(fid.0);
        if self.active_face == Some(fid) {
            self.active_face = None;
        }

        let mut candidate_edges = Vec::new();
        let mut candidate_verts = Vec::new();

        for lid in face.loops {
            if let Some(lp) = self.loops.get_mut(lid.0 as usize).and_then(|l| l.take()) {
                self.free_loops.push(lid.0);
                candidate_edges.push(lp.edge);
                candidate_verts.push(lp.vert);
                if let Some(edge) = self.edge_mut(lp.edge) {
                    edge.loops.retain(|&x| x != lid);
                }
            }
        }

        if cleanup_orphans {
            for eid in candidate_edges {
                if let Some(edge) = self.edge(eid) {
                    if edge.loops.is_empty() {
                        self.remove_edge(eid, false);
                    }
                }
            }
            for vid in candidate_verts {
                if let Some(v) = self.vert(vid) {
                    if v.edges.is_empty() {
                        self.remove_vert(vid);
                    }
                }
            }
        }
    }

    pub fn remove_edge(&mut self, eid: EdgeId, cleanup_orphan_verts: bool) {
        let Some(edge) = self.edge(eid).cloned() else {
            return;
        };
        let adj_faces = self.edge_faces(eid);
        for fid in adj_faces {
            self.remove_face(fid, false);
        }

        if let Some(e) = self.edges.get_mut(eid.0 as usize).and_then(|x| x.take()) {
            self.edge_map.remove(&Self::edge_key(e.v1, e.v2));
            self.free_edges.push(eid.0);
        }
        if self.active_edge == Some(eid) {
            self.active_edge = None;
        }
        if let Some(v) = self.vert_mut(edge.v1) {
            v.edges.retain(|&x| x != eid);
        }
        if let Some(v) = self.vert_mut(edge.v2) {
            v.edges.retain(|&x| x != eid);
        }
        if cleanup_orphan_verts {
            for vid in [edge.v1, edge.v2] {
                if let Some(v) = self.vert(vid) {
                    if v.edges.is_empty() {
                        self.remove_vert(vid);
                    }
                }
            }
        }
    }

    pub fn remove_vert(&mut self, vid: VertId) {
        let Some(v) = self.vert(vid).cloned() else {
            return;
        };
        for eid in v.edges {
            self.remove_edge(eid, false);
        }
        if self
            .verts
            .get_mut(vid.0 as usize)
            .and_then(|x| x.take())
            .is_some()
        {
            self.free_verts.push(vid.0);
        }
        if self.active_vert == Some(vid) {
            self.active_vert = None;
        }
    }

    /// Splits an edge at factor `t` in [0, 1] from v1 to v2, creating a new vertex
    /// and updating all incident face loops in-place. Returns `(new_vert, edge_v1_mid, edge_mid_v2)`.
    pub fn split_edge(&mut self, eid: EdgeId, t: f32) -> Result<(VertId, EdgeId, EdgeId), String> {
        let edge = self.edge(eid).cloned().ok_or("Edge does not exist")?;
        let p1 = self.vert(edge.v1).ok_or("Missing v1")?.pos;
        let p2 = self.vert(edge.v2).ok_or("Missing v2")?.pos;
        let mid_pos = p1.lerp(p2, t);
        let mid_v = self.add_vert(mid_pos);
        self.attributes.on_vert_split_lerp(
            mid_v.0 as usize,
            edge.v1.0 as usize,
            edge.v2.0 as usize,
            t,
        );

        // Create two sub-edges
        let e_a = self.ensure_edge(edge.v1, mid_v)?;
        let e_b = self.ensure_edge(mid_v, edge.v2)?;
        if let Some(ea) = self.edge_mut(e_a) {
            ea.select = edge.select;
            ea.crease = edge.crease;
            ea.sharp = edge.sharp;
            ea.seam = edge.seam;
        }
        if let Some(eb) = self.edge_mut(e_b) {
            eb.select = edge.select;
            eb.crease = edge.crease;
            eb.sharp = edge.sharp;
            eb.seam = edge.seam;
        }

        // Update every face loop referencing `eid`
        for lid in edge.loops.clone() {
            let Some(lp) = self.loop_data(lid).cloned() else {
                continue;
            };
            let fid = lp.face;
            let Some(face) = self.face(fid).cloned() else {
                continue;
            };
            let pos_in_face = face.loops.iter().position(|&x| x == lid).unwrap();
            let next_lid = face.loops[(pos_in_face + 1) % face.loops.len()];
            let next_uv = self.loop_data(next_lid).map(|x| x.uv).unwrap_or(lp.uv);
            let next_has_uv = self
                .loop_data(next_lid)
                .map(|x| x.has_uv)
                .unwrap_or(lp.has_uv);

            let forward = lp.vert == edge.v1;
            let (first_edge, second_edge) = if forward { (e_a, e_b) } else { (e_b, e_a) };

            // Update existing loop's edge to first_edge
            self.loop_mut(lid).unwrap().edge = first_edge;
            self.edge_mut(first_edge).unwrap().loops.push(lid);

            // Insert new loop for mid_v right after lid
            let mid_uv = lp.uv.lerp(next_uv, if forward { t } else { 1.0 - t });
            let new_lid = self.alloc_loop(BMLoop {
                vert: mid_v,
                edge: second_edge,
                face: fid,
                uv: mid_uv,
                has_uv: lp.has_uv && next_has_uv,
            });
            self.edge_mut(second_edge).unwrap().loops.push(new_lid);
            self.face_mut(fid)
                .unwrap()
                .loops
                .insert(pos_in_face + 1, new_lid);
        }

        // Remove the old edge itself (loops were already reassigned!)
        if let Some(old_e) = self.edges.get_mut(eid.0 as usize).and_then(|x| x.take()) {
            self.edge_map.remove(&Self::edge_key(old_e.v1, old_e.v2));
            self.free_edges.push(eid.0);
        }
        if let Some(v) = self.vert_mut(edge.v1) {
            v.edges.retain(|&x| x != eid);
        }
        if let Some(v) = self.vert_mut(edge.v2) {
            v.edges.retain(|&x| x != eid);
        }
        if self.active_edge == Some(eid) {
            self.active_edge = Some(e_a);
        }

        Ok((mid_v, e_a, e_b))
    }

    /// Splits a face along chord (va, vb) where both va and vb are non-adjacent vertices on `fid`.
    pub fn split_face(
        &mut self,
        fid: FaceId,
        va: VertId,
        vb: VertId,
    ) -> Result<(FaceId, FaceId, EdgeId), String> {
        let face = self.face(fid).cloned().ok_or("Face does not exist")?;
        let verts = self.face_verts(fid);
        let uvs = self.face_uvs(fid);
        let n = verts.len();
        let ia = verts
            .iter()
            .position(|&v| v == va)
            .ok_or("va not on face")?;
        let ib = verts
            .iter()
            .position(|&v| v == vb)
            .ok_or("vb not on face")?;
        if ia == ib || (ia + 1) % n == ib || (ib + 1) % n == ia {
            return Err("Vertices are identical or already adjacent on face".into());
        }

        let mut poly1_v = Vec::new();
        let mut poly1_uv = Vec::new();
        let mut i = ia;
        loop {
            poly1_v.push(verts[i]);
            poly1_uv.push(uvs[i]);
            if i == ib {
                break;
            }
            i = (i + 1) % n;
        }

        let mut poly2_v = Vec::new();
        let mut poly2_uv = Vec::new();
        let mut j = ib;
        loop {
            poly2_v.push(verts[j]);
            poly2_uv.push(uvs[j]);
            if j == ia {
                break;
            }
            j = (j + 1) % n;
        }

        let mat = face.material_index;
        let smooth = face.smooth;
        let was_sel = face.select;
        let group = face.face_group.clone();

        self.remove_face(fid, false);

        let f1 = self.add_face_with_uvs(&poly1_v, &poly1_uv, mat, smooth)?;
        let f2 = self.add_face_with_uvs(&poly2_v, &poly2_uv, mat, smooth)?;
        if let Some(bmf1) = self.face_mut(f1) {
            bmf1.select = was_sel;
            bmf1.face_group.clone_from(&group);
        }
        if let Some(bmf2) = self.face_mut(f2) {
            bmf2.select = was_sel;
            bmf2.face_group = group;
        }
        let chord = self.find_edge(va, vb).ok_or("Chord edge missing")?;
        Ok((f1, f2, chord))
    }
}
