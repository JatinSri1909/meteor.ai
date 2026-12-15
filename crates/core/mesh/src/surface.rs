use crate::bmesh::BMesh;
use math::{ear_clip_triangulate, Vec3};
pub fn ray_triangle_intersect(orig: Vec3, dir: Vec3, v0: Vec3, v1: Vec3, v2: Vec3) -> Option<f32> {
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
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * dir.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * e2.dot(q);
    if t > 1e-6 {
        Some(t)
    } else {
        None
    }
}

pub fn build_triangle_soup(bm: &BMesh) -> Vec<([Vec3; 3], Vec3)> {
    let mut tris = Vec::new();
    for fid in bm.face_ids() {
        let Some(f) = bm.face(fid) else { continue };
        let pts: Vec<Vec3> = bm
            .face_verts(fid)
            .into_iter()
            .filter_map(|v| bm.vert(v).map(|bmv| bmv.pos))
            .collect();
        if pts.len() < 3 {
            continue;
        }
        for tri in ear_clip_triangulate(&pts, f.normal) {
            let a = pts[tri[0]];
            let b = pts[tri[1]];
            let c = pts[tri[2]];
            let n = (b - a).cross(c - a).normalized_or(f.normal);
            tris.push(([a, b, c], n));
        }
    }
    tris
}
