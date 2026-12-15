use super::*;
impl BMesh {
    pub fn recompute_normals(&mut self) {
        let mut vert_accum: HashMap<VertId, Vec3> = HashMap::new();
        let face_ids = self.face_ids();
        for fid in face_ids {
            let verts = self.face_verts(fid);
            if verts.len() < 3 {
                continue;
            }
            let pts: Vec<Vec3> = verts
                .iter()
                .filter_map(|&v| self.vert(v).map(|bmv| bmv.pos))
                .collect();
            let normal = polygon_normal_newell(&pts);
            // Area-weighted contribution (cross product magnitude ~ 2*area)
            let mut area_vec = Vec3::ZERO;
            for i in 1..(pts.len() - 1) {
                area_vec += (pts[i] - pts[0]).cross(pts[i + 1] - pts[0]);
            }
            if area_vec.length_sq() < 1e-16 {
                area_vec = normal;
            }
            if let Some(f) = self.face_mut(fid) {
                f.normal = normal;
            }
            for &vid in &verts {
                *vert_accum.entry(vid).or_insert(Vec3::ZERO) += area_vec;
            }
        }
        for vid in self.vert_ids() {
            let n = vert_accum
                .get(&vid)
                .copied()
                .unwrap_or(Vec3::Z)
                .normalized_or(Vec3::Z);
            if let Some(v) = self.vert_mut(vid) {
                v.normal = n;
            }
        }
    }

    pub fn flip_face(&mut self, fid: FaceId) {
        let Some(face) = self.face(fid).cloned() else {
            return;
        };
        let n = face.loops.len();
        if n < 3 {
            return;
        }
        let old_verts = self.face_verts(fid);
        let old_uvs = self.face_uvs(fid);
        let mat = face.material_index;
        let smooth = face.smooth;
        let sel = face.select;
        let grp = face.face_group;

        let rev_verts: Vec<VertId> = old_verts.into_iter().rev().collect();
        let rev_uvs: Vec<Vec2> = old_uvs.into_iter().rev().collect();

        self.remove_face(fid, false);
        if let Ok(nf) = self.add_face_with_uvs(&rev_verts, &rev_uvs, mat, smooth) {
            if let Some(f) = self.face_mut(nf) {
                f.select = sel;
                f.face_group = grp;
            }
        }
    }

    /// Makes connected components consistently wound and oriented outward (or inward).
    pub fn recalculate_normals(&mut self, inside: bool) {
        let all_faces = self.face_ids();
        let mut visited: HashSet<FaceId> = HashSet::new();

        for start in all_faces {
            if !visited.insert(start) {
                continue;
            }
            let mut component = Vec::new();
            let mut queue = VecDeque::new();
            queue.push_back(start);

            while let Some(fid) = queue.pop_front() {
                component.push(fid);
                let edges = self.face_edges(fid);
                let verts = self.face_verts(fid);
                for (idx, &eid) in edges.iter().enumerate() {
                    let va = verts[idx];
                    let vb = verts[(idx + 1) % verts.len()];
                    for adj in self.edge_faces(eid) {
                        if adj == fid || visited.contains(&adj) {
                            continue;
                        }
                        // Check if adj traverses edge in same direction (va -> vb) => needs flip!
                        let adj_verts = self.face_verts(adj);
                        let mut same_dir = false;
                        for j in 0..adj_verts.len() {
                            if adj_verts[j] == va && adj_verts[(j + 1) % adj_verts.len()] == vb {
                                same_dir = true;
                                break;
                            }
                        }
                        if same_dir {
                            self.flip_face(adj);
                        }
                        // Re-fetch active id in case flip recreated face at same/different slot?
                        // Note: remove_face pushes to free_faces, add_face pops from free_faces -> same id!
                        visited.insert(adj);
                        queue.push_back(adj);
                    }
                }
            }

            // Compute signed volume of component to check outward vs inward
            let mut signed_vol6 = 0.0f32;
            for &fid in &component {
                let pts: Vec<Vec3> = self
                    .face_verts(fid)
                    .into_iter()
                    .filter_map(|v| self.vert(v).map(|bmv| bmv.pos))
                    .collect();
                if pts.len() >= 3 {
                    let normal = polygon_normal_newell(&pts);
                    for tri in ear_clip_triangulate(&pts, normal) {
                        let a = pts[tri[0]];
                        let b = pts[tri[1]];
                        let c = pts[tri[2]];
                        signed_vol6 += a.dot(b.cross(c));
                    }
                }
            }

            let should_flip = if inside {
                signed_vol6 > 0.0
            } else {
                signed_vol6 < 0.0
            };
            if should_flip {
                for fid in component {
                    self.flip_face(fid);
                }
            }
        }
        self.recompute_normals();
    }
}
