use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

pub const EPS: f32 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn unit_vec(self) -> Vec3 {
        match self {
            Axis::X => Vec3::X,
            Axis::Y => Vec3::Y,
            Axis::Z => Vec3::Z,
        }
    }
}

pub fn orthonormal_basis(n: Vec3) -> (Vec3, Vec3) {
    let n = n.normalized_or(Vec3::Z);
    let helper = if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let u = helper.cross(n).normalized();
    let v = n.cross(u).normalized();
    (u, v)
}

pub fn polygon_normal_newell(pts: &[Vec3]) -> Vec3 {
    let n = pts.len();
    if n < 3 {
        return Vec3::Z;
    }
    let mut normal = Vec3::ZERO;
    for i in 0..n {
        let cur = pts[i];
        let nxt = pts[(i + 1) % n];
        normal.x += (cur.y - nxt.y) * (cur.z + nxt.z);
        normal.y += (cur.z - nxt.z) * (cur.x + nxt.x);
        normal.z += (cur.x - nxt.x) * (cur.y + nxt.y);
    }
    normal.normalized_or(Vec3::Z)
}

pub fn polygon_centroid(pts: &[Vec3]) -> Vec3 {
    if pts.is_empty() {
        return Vec3::ZERO;
    }
    let mut sum = Vec3::ZERO;
    for p in pts {
        sum += *p;
    }
    sum / (pts.len() as f32)
}

/// Ear-clipping triangulation of a 3D polygon onto its Newell plane.
/// Returns local vertex indices into `pts`.
pub fn ear_clip_triangulate(pts: &[Vec3], normal: Vec3) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[0, 1, 2]];
    }

    let (u, v) = orthonormal_basis(normal);
    let origin = pts[0];
    let pts2: Vec<Vec2> = pts
        .iter()
        .map(|&p| {
            let d = p - origin;
            Vec2::new(d.dot(u), d.dot(v))
        })
        .collect();

    // Ensure CCW orientation in 2D
    let mut area2 = 0.0f32;
    for i in 0..n {
        let j = (i + 1) % n;
        area2 += pts2[i].perp_dot(pts2[j]);
    }
    let ccw = area2 >= 0.0;

    let mut indices: Vec<usize> = if ccw {
        (0..n).collect()
    } else {
        (0..n).rev().collect()
    };

    let mut tris = Vec::with_capacity(n - 2);
    let mut guard = 0usize;
    let max_iters = n * n + 10;

    while indices.len() > 3 && guard < max_iters {
        guard += 1;
        let len = indices.len();
        let mut ear_found = false;

        for i in 0..len {
            let prev = indices[(i + len - 1) % len];
            let curr = indices[i];
            let next = indices[(i + 1) % len];

            let a = pts2[prev];
            let b = pts2[curr];
            let c = pts2[next];

            let cross = (b - a).perp_dot(c - a);
            if cross <= 1e-8 {
                continue;
            }

            let mut contains_other = false;
            for &other in &indices {
                if other == prev || other == curr || other == next {
                    continue;
                }
                if point_in_triangle_2d(pts2[other], a, b, c) {
                    contains_other = true;
                    break;
                }
            }

            if !contains_other {
                tris.push(if ccw {
                    [prev, curr, next]
                } else {
                    [next, curr, prev]
                });
                indices.remove(i);
                ear_found = true;
                break;
            }
        }

        if !ear_found {
            // Fallback fan for nearly-collinear or degenerate polygons
            break;
        }
    }

    match indices.len().cmp(&3) {
        std::cmp::Ordering::Equal => {
            tris.push(if ccw {
                [indices[0], indices[1], indices[2]]
            } else {
                [indices[2], indices[1], indices[0]]
            });
        }
        std::cmp::Ordering::Greater => {
            let root = indices[0];
            for i in 1..(indices.len() - 1) {
                tris.push(if ccw {
                    [root, indices[i], indices[i + 1]]
                } else {
                    [indices[i + 1], indices[i], root]
                });
            }
        }
        std::cmp::Ordering::Less => {}
    }

    tris
}

#[inline]
fn point_in_triangle_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let c1 = (b - a).perp_dot(p - a);
    let c2 = (c - b).perp_dot(p - b);
    let c3 = (a - c).perp_dot(p - c);
    c1 >= -1e-7 && c2 >= -1e-7 && c3 >= -1e-7
}

pub fn ray_triangle_intersect(
    orig: Vec3,
    dir: Vec3,
    v0: Vec3,
    v1: Vec3,
    v2: Vec3,
) -> Option<(f32, f32, f32)> {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let pvec = dir.cross(e2);
    let det = e1.dot(pvec);
    if det.abs() < 1e-8 {
        return None;
    }
    let inv_det = 1.0 / det;
    let tvec = orig - v0;
    let u = tvec.dot(pvec) * inv_det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qvec = tvec.cross(e1);
    let v = dir.dot(qvec) * inv_det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(qvec) * inv_det;
    if t > 1e-6 {
        Some((t, u, v))
    } else {
        None
    }
}

mod vec;
pub use vec::*;

mod mat;
pub use mat::*;

mod bounds;
pub use bounds::*;

pub mod bvh;
