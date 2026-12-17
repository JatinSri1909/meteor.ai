use crate::{Aabb, Vec3};

pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

struct PreparedRay {
    origin: [f32; 3],
    reciprocal: [f32; 3],
}

impl PreparedRay {
    fn new(ray: &Ray) -> Self {
        Self {
            origin: ray.origin.to_array(),
            reciprocal: ray.direction.to_array().map(f32::recip),
        }
    }

    #[inline]
    fn entry(&self, bounds: Aabb, mut far: f32) -> Option<f32> {
        let mut near = 0.0_f32;
        let min = bounds.min.to_array();
        let max = bounds.max.to_array();
        for axis in 0..3 {
            let (o, inv, lo, hi) = (
                self.origin[axis],
                self.reciprocal[axis],
                min[axis],
                max[axis],
            );
            if inv.is_infinite() {
                if o < lo || o > hi {
                    return None;
                }
                continue;
            }
            let a = (lo - o) * inv;
            let b = (hi - o) * inv;
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return None;
            }
        }
        Some(near)
    }
}

/// Median split on the longest axis. Leaves reference contiguous triangle ranges.
pub struct TriangleBvh {
    bounds: Aabb,
    children: Option<Box<[Self; 2]>>,
    start: usize,
    count: usize,
}
impl TriangleBvh {
    pub fn build(tris: &mut [[Vec3; 3]]) -> Self {
        Self::build_by(tris, |triangle| *triangle)
    }
    pub fn build_by<T>(tris: &mut [T], positions: impl Fn(&T) -> [Vec3; 3]) -> Self {
        Self::partition(tris, 0, &positions)
    }
    fn partition<T>(tris: &mut [T], start: usize, positions: &impl Fn(&T) -> [Vec3; 3]) -> Self {
        let mut bounds = Aabb::empty();
        for triangle in tris.iter() {
            for p in positions(triangle) {
                bounds.expand_point(p);
            }
        }
        let count = tris.len();
        let children = if count > 16 {
            let size = bounds.max - bounds.min;
            let axis = if size.x >= size.y && size.x >= size.z {
                Vec3::X
            } else if size.y >= size.z {
                Vec3::Y
            } else {
                Vec3::Z
            };
            let middle = count / 2;
            let key = |t: &T| {
                let [a, b, c] = positions(t);
                (a + b + c).dot(axis)
            };
            tris.select_nth_unstable_by(middle, |a, b| key(a).total_cmp(&key(b)));
            let (left, right) = tris.split_at_mut(middle);
            Some(Box::new([
                Self::partition(left, start, positions),
                Self::partition(right, start + middle, positions),
            ]))
        } else {
            None
        };
        Self {
            bounds,
            children,
            start,
            count,
        }
    }
    pub fn visit(&self, ray: &Ray, far: f32, f: &mut impl FnMut(std::ops::Range<usize>)) {
        let mut far = far;
        self.traverse(ray, &mut far, &mut |range, _| {
            f(range);
            false
        });
    }

    /// A visitor can shorten the ray or return true to terminate traversal.
    pub fn traverse(
        &self,
        ray: &Ray,
        far: &mut f32,
        visit: &mut impl FnMut(std::ops::Range<usize>, &mut f32) -> bool,
    ) -> bool {
        let ray = PreparedRay::new(ray);
        self.count > 0
            && ray.entry(self.bounds, *far).is_some()
            && self.traverse_hit(&ray, far, visit)
    }

    fn traverse_hit(
        &self,
        ray: &PreparedRay,
        far: &mut f32,
        visit: &mut impl FnMut(std::ops::Range<usize>, &mut f32) -> bool,
    ) -> bool {
        if let Some([left, right]) = self.children.as_deref() {
            match (ray.entry(left.bounds, *far), ray.entry(right.bounds, *far)) {
                (Some(a), Some(b)) if a <= b => {
                    left.traverse_hit(ray, far, visit)
                        || (b <= *far && right.traverse_hit(ray, far, visit))
                }
                (Some(a), Some(_)) => {
                    right.traverse_hit(ray, far, visit)
                        || (a <= *far && left.traverse_hit(ray, far, visit))
                }
                (Some(_), None) => left.traverse_hit(ray, far, visit),
                (None, Some(_)) => right.traverse_hit(ray, far, visit),
                (None, None) => false,
            }
        } else {
            visit(self.start..self.start + self.count, far)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ray_triangle_intersect;

    #[test]
    fn closest_hit_keeps_triangle_payloads_and_matches_brute_force() {
        let mut triangles: Vec<_> = (0..100)
            .rev()
            .map(|i| {
                let z = (i % 10) as f32;
                let x = (i / 10) as f32;
                (
                    [
                        Vec3::new(x, 0.0, z),
                        Vec3::new(x + 0.9, 0.0, z),
                        Vec3::new(x, 0.9, z),
                    ],
                    i,
                )
            })
            .collect();
        let tree = TriangleBvh::build_by(&mut triangles, |(positions, _)| *positions);
        for i in 0..12 {
            let ray = Ray {
                origin: Vec3::new(i as f32 + 0.2, 0.2, -1.0),
                direction: Vec3::Z,
            };
            let distance = |p: [Vec3; 3]| {
                ray_triangle_intersect(ray.origin, ray.direction, p[0], p[1], p[2])
                    .map(|(t, _, _)| t)
            };
            let expected = triangles
                .iter()
                .filter_map(|&(p, id)| distance(p).map(|t| (t, id)))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let mut nearest = None;
            let mut distance_limit = f32::INFINITY;
            tree.traverse(&ray, &mut distance_limit, &mut |range, far| {
                for &(p, id) in &triangles[range] {
                    if let Some(t) = distance(p).filter(|&t| t < *far) {
                        *far = t;
                        nearest = Some((t, id));
                    }
                }
                false
            });
            assert_eq!(nearest, expected);
        }
    }
}
