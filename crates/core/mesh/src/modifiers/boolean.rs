use super::*;
// ============================================================================
// BSP-Tree CSG Boolean Engine (Union / Difference / Intersection)
// ============================================================================

#[derive(Clone)]
struct CsgPoly {
    verts: Vec<Vec3>,
    normal: Vec3,
    mat: usize,
    smooth: bool,
}

impl CsgPoly {
    fn from_pts(verts: Vec<Vec3>, mat: usize, smooth: bool) -> Self {
        let normal = polygon_normal_newell(&verts);
        Self {
            verts,
            normal,
            mat,
            smooth,
        }
    }

    fn flip(&mut self) {
        self.verts.reverse();
        self.normal = -self.normal;
    }
}

struct BspNode {
    plane_pt: Vec3,
    plane_n: Vec3,
    coplanar: Vec<CsgPoly>,
    front: Option<Box<BspNode>>,
    back: Option<Box<BspNode>>,
}

const CSG_EPS: f32 = 1e-4;

impl BspNode {
    fn build(mut polys: Vec<CsgPoly>) -> Option<Box<Self>> {
        if polys.is_empty() {
            return None;
        }
        let pivot = polys.remove(0);
        let plane_pt = pivot.verts[0];
        let plane_n = pivot.normal;
        let mut coplanar = vec![pivot];
        let mut front = Vec::new();
        let mut back = Vec::new();

        for poly in polys {
            let mut coplanar_back = Vec::new();
            split_poly_by_plane(
                poly,
                plane_pt,
                plane_n,
                &mut coplanar,
                &mut coplanar_back,
                &mut front,
                &mut back,
            );
            coplanar.extend(coplanar_back);
        }

        Some(Box::new(Self {
            plane_pt,
            plane_n,
            coplanar,
            front: Self::build(front),
            back: Self::build(back),
        }))
    }

    fn invert(&mut self) {
        for p in &mut self.coplanar {
            p.flip();
        }
        self.plane_n = -self.plane_n;
        std::mem::swap(&mut self.front, &mut self.back);
        if let Some(f) = &mut self.front {
            f.invert();
        }
        if let Some(b) = &mut self.back {
            b.invert();
        }
    }

    fn clip_polygons(&self, polys: Vec<CsgPoly>) -> Vec<CsgPoly> {
        let mut front = Vec::new();
        let mut back = Vec::new();
        for poly in polys {
            let mut cf = Vec::new();
            let mut cb = Vec::new();
            split_poly_by_plane(
                poly,
                self.plane_pt,
                self.plane_n,
                &mut cf,
                &mut cb,
                &mut front,
                &mut back,
            );
            front.extend(cf);
            back.extend(cb);
        }
        let mut out_front = match &self.front {
            Some(f) => f.clip_polygons(front),
            None => front,
        };
        let out_back = match &self.back {
            Some(b) => b.clip_polygons(back),
            None => Vec::new(),
        };
        out_front.extend(out_back);
        out_front
    }

    fn clip_to(&mut self, other: &BspNode) {
        self.coplanar = other.clip_polygons(std::mem::take(&mut self.coplanar));
        if let Some(f) = &mut self.front {
            f.clip_to(other);
        }
        if let Some(b) = &mut self.back {
            b.clip_to(other);
        }
    }

    fn all_polygons(&self) -> Vec<CsgPoly> {
        let mut out = self.coplanar.clone();
        if let Some(f) = &self.front {
            out.extend(f.all_polygons());
        }
        if let Some(b) = &self.back {
            out.extend(b.all_polygons());
        }
        out
    }
}

fn split_poly_by_plane(
    poly: CsgPoly,
    plane_pt: Vec3,
    plane_n: Vec3,
    coplanar_front: &mut Vec<CsgPoly>,
    coplanar_back: &mut Vec<CsgPoly>,
    front: &mut Vec<CsgPoly>,
    back: &mut Vec<CsgPoly>,
) {
    let mut types = Vec::with_capacity(poly.verts.len());
    let mut has_front = false;
    let mut has_back = false;

    for &v in &poly.verts {
        let d = (v - plane_pt).dot(plane_n);
        if d > CSG_EPS {
            types.push(1i8);
            has_front = true;
        } else if d < -CSG_EPS {
            types.push(-1i8);
            has_back = true;
        } else {
            types.push(0i8);
        }
    }

    if !has_front && !has_back {
        if poly.normal.dot(plane_n) >= 0.0 {
            coplanar_front.push(poly);
        } else {
            coplanar_back.push(poly);
        }
    } else if !has_back {
        front.push(poly);
    } else if !has_front {
        back.push(poly);
    } else {
        let mut f_pts = Vec::new();
        let mut b_pts = Vec::new();
        let n = poly.verts.len();
        for i in 0..n {
            let j = (i + 1) % n;
            let ti = types[i];
            let tj = types[j];
            let vi = poly.verts[i];
            let vj = poly.verts[j];
            if ti >= 0 {
                f_pts.push(vi);
            }
            if ti <= 0 {
                b_pts.push(vi);
            }
            if (ti == 1 && tj == -1) || (ti == -1 && tj == 1) {
                let denom = (vj - vi).dot(plane_n);
                let t = if denom.abs() > 1e-12 {
                    ((plane_pt - vi).dot(plane_n) / denom).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                let v_mid = vi.lerp(vj, t);
                f_pts.push(v_mid);
                b_pts.push(v_mid);
            }
        }
        if f_pts.len() >= 3 {
            front.push(CsgPoly::from_pts(f_pts, poly.mat, poly.smooth));
        }
        if b_pts.len() >= 3 {
            back.push(CsgPoly::from_pts(b_pts, poly.mat, poly.smooth));
        }
    }
}

fn bmesh_to_csg(bm: &BMesh) -> Vec<CsgPoly> {
    let mut polys = Vec::new();
    for fid in bm.face_ids() {
        let f = bm.face(fid).unwrap();
        let pts: Vec<Vec3> = bm
            .face_verts(fid)
            .into_iter()
            .map(|v| bm.vert(v).unwrap().pos)
            .collect();
        if pts.len() >= 3 {
            for tri in ear_clip_triangulate(&pts, f.normal) {
                let tpts = vec![pts[tri[0]], pts[tri[1]], pts[tri[2]]];
                polys.push(CsgPoly::from_pts(tpts, f.material_index, f.smooth));
            }
        }
    }
    polys
}

fn csg_to_bmesh(polys: Vec<CsgPoly>) -> BMesh {
    let mut out = BMesh::new();
    let mut vert_cache: HashMap<(i64, i64, i64), VertId> = HashMap::new();
    let quant = |p: Vec3| -> (i64, i64, i64) {
        (
            (p.x * 10000.0).round() as i64,
            (p.y * 10000.0).round() as i64,
            (p.z * 10000.0).round() as i64,
        )
    };
    for poly in polys {
        if poly.verts.len() < 3 {
            continue;
        }
        let mut vids = Vec::with_capacity(poly.verts.len());
        for p in poly.verts {
            let q = quant(p);
            let vid = *vert_cache.entry(q).or_insert_with(|| out.add_vert(p));
            if vids.last().copied() != Some(vid) {
                vids.push(vid);
            }
        }
        if vids.len() >= 3 && vids.first() != vids.last() {
            let uvs = vec![Vec2::ZERO; vids.len()];
            let _ = out.add_face_with_uvs(&vids, &uvs, poly.mat, poly.smooth);
        }
    }
    out.recompute_normals();
    out
}

pub fn apply_boolean(a: &BMesh, b: &BMesh, op: BooleanOp) -> BMesh {
    let polys_a = bmesh_to_csg(a);
    let polys_b = bmesh_to_csg(b);
    let Some(mut node_a) = BspNode::build(polys_a) else {
        return match op {
            BooleanOp::Union => b.clone(),
            _ => a.clone(),
        };
    };
    let Some(mut node_b) = BspNode::build(polys_b) else {
        return a.clone();
    };

    match op {
        BooleanOp::Union => {
            node_a.clip_to(&node_b);
            node_b.clip_to(&node_a);
            node_b.invert();
            node_b.clip_to(&node_a);
            node_b.invert();
            let mut all = node_a.all_polygons();
            all.extend(node_b.all_polygons());
            csg_to_bmesh(all)
        }
        BooleanOp::Difference => {
            node_a.invert();
            node_a.clip_to(&node_b);
            node_b.clip_to(&node_a);
            node_b.invert();
            node_b.clip_to(&node_a);
            node_b.invert();
            let mut combined = node_a.all_polygons();
            combined.extend(node_b.all_polygons());
            if let Some(mut res) = BspNode::build(combined) {
                res.invert();
                csg_to_bmesh(res.all_polygons())
            } else {
                BMesh::new()
            }
        }
        BooleanOp::Intersection => {
            node_a.invert();
            node_b.clip_to(&node_a);
            node_b.invert();
            node_a.clip_to(&node_b);
            node_b.clip_to(&node_a);
            let mut all = node_a.all_polygons();
            all.extend(node_b.all_polygons());
            if let Some(mut res) = BspNode::build(all) {
                res.invert();
                csg_to_bmesh(res.all_polygons())
            } else {
                BMesh::new()
            }
        }
    }
}
