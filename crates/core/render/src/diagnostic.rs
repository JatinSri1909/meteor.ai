//! Unlit orthographic measurement pass. Coordinates are in pixels, y down.
//! Depth increases toward the observer. Background pixels have no face.
use math::{ear_clip_triangulate, Vec2, Vec3};
use mesh::bmesh::BMesh;

#[derive(Clone, Copy)]
pub struct Projection {
    pub right: Vec3,
    pub down: Vec3,
    pub eye: Vec3,
    pub scale: f32,
    pub center: Vec2,
}
impl Projection {
    pub fn project(self, p: Vec3) -> Vec3 {
        Vec3::new(
            self.center.x + self.scale * self.right.dot(p),
            self.center.y + self.scale * self.down.dot(p),
            self.eye.dot(p),
        )
    }
    pub fn point(self, x: f32, y: f32, z: f32) -> Vec3 {
        self.right * ((x - self.center.x) / self.scale)
            + self.down * ((y - self.center.y) / self.scale)
            + self.eye * z
    }
}

#[derive(Clone, Copy)]
pub struct Hit {
    pub depth: f32,
    pub face: Option<u32>,
    pub uv: Vec2,
    pub normal: Vec3,
}

pub fn raster(mesh: &BMesh, camera: Projection, n: usize) -> Vec<Hit> {
    let mut pixels = vec![
        Hit {
            depth: f32::NEG_INFINITY,
            face: None,
            uv: Vec2::new(0., 0.),
            normal: Vec3::ZERO
        };
        n * n
    ];
    let mut points = Vec::new();
    let mut uv = Vec::new();
    let mut normals = Vec::new();
    for (id, face) in mesh.faces.iter().enumerate() {
        let Some(face) = face else { continue };
        points.clear();
        uv.clear();
        normals.clear();
        for &lid in &face.loops {
            let l = mesh.loop_data(lid).unwrap();
            let vertex = mesh.vert(l.vert).unwrap();
            points.push(vertex.pos);
            normals.push(if face.smooth {
                vertex.normal
            } else {
                face.normal
            });
            uv.push(l.uv);
        }
        for [i, j, k] in ear_clip_triangulate(&points, face.normal) {
            let [a, b, c] = [i, j, k].map(|q| camera.project(points[q]));
            let ab = b - a;
            let ac = c - a;
            let det = ab.x * ac.y - ab.y * ac.x;
            if det.abs() < 1e-8 {
                continue;
            }
            let span = |a: f32, b: f32, c: f32| {
                (a.min(b).min(c) as usize)..(a.max(b).max(c).ceil() as usize).min(n)
            };
            for y in span(a.y, b.y, c.y) {
                for x in span(a.x, b.x, c.x) {
                    let dx = x as f32 + 0.5 - a.x;
                    let dy = y as f32 + 0.5 - a.y;
                    let v = (dx * ac.y - dy * ac.x) / det;
                    let w = (dy * ab.x - dx * ab.y) / det;
                    let u = 1. - v - w;
                    if u.min(v).min(w) < -0.00001 {
                        continue;
                    }
                    let depth = a.z + ab.z * v + ac.z * w;
                    let pixel = &mut pixels[y * n + x];
                    if depth > pixel.depth {
                        *pixel = Hit {
                            depth,
                            face: Some(id as u32),
                            normal: (normals[i] * u + normals[j] * v + normals[k] * w)
                                .normalized_or(face.normal),
                            uv: Vec2::new(
                                uv[i].x * u + uv[j].x * v + uv[k].x * w,
                                uv[i].y * u + uv[j].y * v + uv[k].y * w,
                            ),
                        };
                    }
                }
            }
        }
    }
    pixels
}
