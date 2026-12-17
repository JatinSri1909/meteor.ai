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

/// A depth-first node. `next` skips the subtree when its bounds miss the ray.
pub struct LinearBvhNode {
    pub bounds: Aabb,
    pub start: usize,
    pub count: usize,
    pub next: usize,
}
impl TriangleBvh {
    /// Build an indexed tree with a binned surface-area heuristic.
    pub fn build_sah(positions: impl Fn(usize) -> [Vec3; 3], order: &mut [usize]) -> Self {
        let bounds: Vec<_> = (0..order.len())
            .map(|i| {
                let mut bounds = Aabb::empty();
                for p in positions(i) {
                    bounds.expand_point(p);
                }
                bounds
            })
            .collect();
        Self::partition_sah(order, &bounds, 0, 0)
    }

    fn partition_sah(order: &mut [usize], triangles: &[Aabb], start: usize, depth: usize) -> Self {
        const BINS: usize = 12;
        let mut bounds = Aabb::empty();
        let mut centers = Aabb::empty();
        for &index in order.iter() {
            bounds.merge(&triangles[index]);
            centers.expand_point(triangles[index].center());
        }
        let count = order.len();
        let mut children = None;
        if count > 4 && depth < 40 {
            let lo = centers.min.to_array();
            let size = centers.size().to_array();
            let bin = |index: usize, axis: usize| {
                (((triangles[index].center().to_array()[axis] - lo[axis]) / size[axis])
                    * BINS as f32)
                    .clamp(0.0, (BINS - 1) as f32) as usize
            };
            let area = |bounds: Aabb| {
                let s = bounds.size();
                s.x * s.y + s.y * s.z + s.z * s.x
            };
            let mut best = (f32::INFINITY, 0, 0);
            for (axis, span) in size.into_iter().enumerate() {
                if span <= 1e-8 {
                    continue;
                }
                let mut boxes = [Aabb::empty(); BINS];
                let mut lengths = [0; BINS];
                for &index in order.iter() {
                    let b = bin(index, axis);
                    boxes[b].merge(&triangles[index]);
                    lengths[b] += 1;
                }
                let mut prefix = [(0, Aabb::empty()); BINS];
                for i in 0..BINS {
                    let (n, mut b) = if i == 0 {
                        (0, Aabb::empty())
                    } else {
                        prefix[i - 1]
                    };
                    b.merge(&boxes[i]);
                    prefix[i] = (n + lengths[i], b);
                }
                let mut right = Aabb::empty();
                for i in (1..BINS).rev() {
                    right.merge(&boxes[i]);
                    let (n, left) = prefix[i - 1];
                    if n == 0 || n == count {
                        continue;
                    }
                    let cost = area(left) * n as f32 + area(right) * (count - n) as f32;
                    if cost < best.0 {
                        best = (cost, axis, i);
                    }
                }
            }
            if best.0.is_finite() {
                let mut middle = 0;
                for i in 0..count {
                    if bin(order[i], best.1) < best.2 {
                        order.swap(middle, i);
                        middle += 1;
                    }
                }
                let (left, right) = order.split_at_mut(middle);
                children = Some(Box::new([
                    Self::partition_sah(left, triangles, start, depth + 1),
                    Self::partition_sah(right, triangles, start + middle, depth + 1),
                ]));
            }
        }
        Self {
            bounds,
            children,
            start,
            count,
        }
    }

    pub fn linear_nodes(&self) -> Vec<LinearBvhNode> {
        fn append(tree: &TriangleBvh, nodes: &mut Vec<LinearBvhNode>) {
            let index = nodes.len();
            nodes.push(LinearBvhNode {
                bounds: tree.bounds,
                start: tree.start,
                count: if tree.children.is_some() {
                    0
                } else {
                    tree.count
                },
                next: 0,
            });
            if let Some(children) = tree.children.as_deref() {
                for child in children {
                    append(child, nodes);
                }
            }
            nodes[index].next = nodes.len();
        }
        let mut nodes = Vec::new();
        if self.count > 0 {
            append(self, &mut nodes);
        }
        nodes
    }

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
