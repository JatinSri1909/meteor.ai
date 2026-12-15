use crate::{Aabb, Vec3};

pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

impl Ray {
    fn intersects(&self, bounds: Aabb, mut far: f32) -> bool {
        let mut near = 0.0_f32;
        for (o, d, lo, hi) in [
            (self.origin.x, self.direction.x, bounds.min.x, bounds.max.x),
            (self.origin.y, self.direction.y, bounds.min.y, bounds.max.y),
            (self.origin.z, self.direction.z, bounds.min.z, bounds.max.z),
        ] {
            if d == 0.0 {
                if o < lo || o > hi {
                    return false;
                }
                continue;
            }
            let a = (lo - o) / d;
            let b = (hi - o) / d;
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return false;
            }
        }
        true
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
        Self::partition(tris, 0)
    }
    fn partition(tris: &mut [[Vec3; 3]], start: usize) -> Self {
        let mut bounds = Aabb::empty();
        for &p in tris.as_flattened() {
            bounds.expand_point(p)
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
            let key = |t: &[Vec3; 3]| (t[0] + t[1] + t[2]).dot(axis);
            tris.select_nth_unstable_by(middle, |a, b| key(a).total_cmp(&key(b)));
            let (left, right) = tris.split_at_mut(middle);
            Some(Box::new([
                Self::partition(left, start),
                Self::partition(right, start + middle),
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
        if self.count == 0 || !ray.intersects(self.bounds, far) {
            return;
        }
        if let Some(children) = &self.children {
            for child in children.iter() {
                child.visit(ray, far, f)
            }
        } else {
            f(self.start..self.start + self.count)
        }
    }
}
