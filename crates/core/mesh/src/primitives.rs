use crate::bmesh::{BMesh, VertId};
use math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircleFill {
    Ngon,
    TriangleFan,
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimitiveKind {
    Cube,
    Plane,
    Grid,
    Circle,
    Cylinder,
    Cone,
    UvSphere,
    Icosphere,
    Torus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PrimitiveSpec {
    Cube {
        #[serde(default = "default_size_2")]
        size: f32,
    },
    Plane {
        #[serde(default = "default_size_2")]
        size: f32,
    },
    Grid {
        #[serde(default = "default_10")]
        x_subdivisions: usize,
        #[serde(default = "default_10")]
        y_subdivisions: usize,
        #[serde(default = "default_size_2")]
        size: f32,
    },
    Circle {
        #[serde(default = "default_32")]
        vertices: usize,
        #[serde(default = "default_1")]
        radius: f32,
        #[serde(default = "default_circle_fill")]
        fill_type: CircleFill,
    },
    Cylinder {
        #[serde(default = "default_32")]
        vertices: usize,
        #[serde(default = "default_1")]
        radius: f32,
        #[serde(default = "default_size_2")]
        depth: f32,
        #[serde(default = "default_true")]
        cap_ends: bool,
    },
    Cone {
        #[serde(default = "default_32")]
        vertices: usize,
        #[serde(default = "default_1")]
        radius1: f32,
        #[serde(default)]
        radius2: f32,
        #[serde(default = "default_size_2")]
        depth: f32,
        #[serde(default = "default_true")]
        cap_ends: bool,
    },
    UvSphere {
        #[serde(default = "default_32")]
        segments: usize,
        #[serde(default = "default_16")]
        rings: usize,
        #[serde(default = "default_1")]
        radius: f32,
    },
    Icosphere {
        #[serde(default = "default_2")]
        subdivisions: usize,
        #[serde(default = "default_1")]
        radius: f32,
    },
    Torus {
        #[serde(default = "default_32")]
        major_segments: usize,
        #[serde(default = "default_16")]
        minor_segments: usize,
        #[serde(default = "default_1")]
        major_radius: f32,
        #[serde(default = "default_quarter")]
        minor_radius: f32,
    },
}

impl PrimitiveSpec {
    pub fn kind(&self) -> PrimitiveKind {
        match self {
            Self::Cube { .. } => PrimitiveKind::Cube,
            Self::Plane { .. } => PrimitiveKind::Plane,
            Self::Grid { .. } => PrimitiveKind::Grid,
            Self::Circle { .. } => PrimitiveKind::Circle,
            Self::Cylinder { .. } => PrimitiveKind::Cylinder,
            Self::Cone { .. } => PrimitiveKind::Cone,
            Self::UvSphere { .. } => PrimitiveKind::UvSphere,
            Self::Icosphere { .. } => PrimitiveKind::Icosphere,
            Self::Torus { .. } => PrimitiveKind::Torus,
        }
    }
}

fn default_1() -> f32 {
    1.0
}
fn default_size_2() -> f32 {
    2.0
}
fn default_quarter() -> f32 {
    0.25
}
fn default_2() -> usize {
    2
}
fn default_10() -> usize {
    10
}
fn default_16() -> usize {
    16
}
fn default_32() -> usize {
    32
}
fn default_true() -> bool {
    true
}
fn default_circle_fill() -> CircleFill {
    CircleFill::Ngon
}

pub fn create_primitive(spec: &PrimitiveSpec) -> BMesh {
    let mut bm = BMesh::new();
    match *spec {
        PrimitiveSpec::Cube { size } => build_cube(&mut bm, size),
        PrimitiveSpec::Plane { size } => build_plane(&mut bm, size),
        PrimitiveSpec::Grid {
            x_subdivisions,
            y_subdivisions,
            size,
        } => build_grid(&mut bm, x_subdivisions.max(1), y_subdivisions.max(1), size),
        PrimitiveSpec::Circle {
            vertices,
            radius,
            fill_type,
        } => build_circle(&mut bm, vertices.max(3), radius, fill_type),
        PrimitiveSpec::Cylinder {
            vertices,
            radius,
            depth,
            cap_ends,
        } => build_cone_or_cyl(&mut bm, vertices.max(3), radius, radius, depth, cap_ends),
        PrimitiveSpec::Cone {
            vertices,
            radius1,
            radius2,
            depth,
            cap_ends,
        } => build_cone_or_cyl(&mut bm, vertices.max(3), radius1, radius2, depth, cap_ends),
        PrimitiveSpec::UvSphere {
            segments,
            rings,
            radius,
        } => build_uv_sphere(&mut bm, segments.max(3), rings.max(3), radius),
        PrimitiveSpec::Icosphere {
            subdivisions,
            radius,
        } => build_icosphere(&mut bm, subdivisions.min(5), radius),
        PrimitiveSpec::Torus {
            major_segments,
            minor_segments,
            major_radius,
            minor_radius,
        } => build_torus(
            &mut bm,
            major_segments.max(3),
            minor_segments.max(3),
            major_radius,
            minor_radius,
        ),
    }
    bm.recompute_normals();
    bm.source_primitive = Some(spec.kind());
    bm
}

fn quad_uvs() -> [Vec2; 4] {
    [
        Vec2::new(0.0, 0.0),
        Vec2::new(1.0, 0.0),
        Vec2::new(1.0, 1.0),
        Vec2::new(0.0, 1.0),
    ]
}

fn build_cube(bm: &mut BMesh, size: f32) {
    let h = size * 0.5;
    let v = [
        bm.add_vert(Vec3::new(-h, -h, -h)), // 0: ---
        bm.add_vert(Vec3::new(h, -h, -h)),  // 1: +--
        bm.add_vert(Vec3::new(h, h, -h)),   // 2: ++-
        bm.add_vert(Vec3::new(-h, h, -h)),  // 3: -+-
        bm.add_vert(Vec3::new(-h, -h, h)),  // 4: --+
        bm.add_vert(Vec3::new(h, -h, h)),   // 5: +-+
        bm.add_vert(Vec3::new(h, h, h)),    // 6: +++
        bm.add_vert(Vec3::new(-h, h, h)),   // 7: -++
    ];
    let uvs = quad_uvs();
    // Outward CCW faces (Z-up)
    let faces = [
        [v[0], v[3], v[2], v[1]], // -Z bottom
        [v[4], v[5], v[6], v[7]], // +Z top
        [v[0], v[1], v[5], v[4]], // -Y front
        [v[1], v[2], v[6], v[5]], // +X right
        [v[2], v[3], v[7], v[6]], // +Y back
        [v[3], v[0], v[4], v[7]], // -X left
    ];
    for f in faces {
        let _ = bm.add_face_with_uvs(&f, &uvs, 0, false);
    }
}

fn build_plane(bm: &mut BMesh, size: f32) {
    let h = size * 0.5;
    let v = [
        bm.add_vert(Vec3::new(-h, -h, 0.0)),
        bm.add_vert(Vec3::new(h, -h, 0.0)),
        bm.add_vert(Vec3::new(h, h, 0.0)),
        bm.add_vert(Vec3::new(-h, h, 0.0)),
    ];
    let _ = bm.add_face_with_uvs(&v, &quad_uvs(), 0, false);
}

fn build_grid(bm: &mut BMesh, nx: usize, ny: usize, size: f32) {
    let h = size * 0.5;
    let mut grid = Vec::with_capacity((nx + 1) * (ny + 1));
    for iy in 0..=ny {
        let fy = iy as f32 / ny as f32;
        let y = -h + fy * size;
        for ix in 0..=nx {
            let fx = ix as f32 / nx as f32;
            let x = -h + fx * size;
            grid.push(bm.add_vert(Vec3::new(x, y, 0.0)));
        }
    }
    let stride = nx + 1;
    for iy in 0..ny {
        for ix in 0..nx {
            let v0 = grid[iy * stride + ix];
            let v1 = grid[iy * stride + ix + 1];
            let v2 = grid[(iy + 1) * stride + ix + 1];
            let v3 = grid[(iy + 1) * stride + ix];
            let uvs = [
                Vec2::new(ix as f32 / nx as f32, iy as f32 / ny as f32),
                Vec2::new((ix + 1) as f32 / nx as f32, iy as f32 / ny as f32),
                Vec2::new((ix + 1) as f32 / nx as f32, (iy + 1) as f32 / ny as f32),
                Vec2::new(ix as f32 / nx as f32, (iy + 1) as f32 / ny as f32),
            ];
            let _ = bm.add_face_with_uvs(&[v0, v1, v2, v3], &uvs, 0, false);
        }
    }
}

fn build_circle(bm: &mut BMesh, n: usize, radius: f32, fill: CircleFill) {
    let mut ring = Vec::with_capacity(n);
    let mut uvs = Vec::with_capacity(n);
    for i in 0..n {
        let a = (i as f32 / n as f32) * TAU;
        let (s, c) = a.sin_cos();
        ring.push(bm.add_vert(Vec3::new(c * radius, s * radius, 0.0)));
        uvs.push(Vec2::new(0.5 + 0.5 * c, 0.5 + 0.5 * s));
    }
    match fill {
        CircleFill::Ngon => {
            let _ = bm.add_face_with_uvs(&ring, &uvs, 0, false);
        }
        CircleFill::TriangleFan => {
            let center = bm.add_vert(Vec3::ZERO);
            let cuv = Vec2::new(0.5, 0.5);
            for i in 0..n {
                let j = (i + 1) % n;
                let _ = bm.add_face_with_uvs(
                    &[center, ring[i], ring[j]],
                    &[cuv, uvs[i], uvs[j]],
                    0,
                    false,
                );
            }
        }
        CircleFill::Nothing => {
            for i in 0..n {
                let _ = bm.ensure_edge(ring[i], ring[(i + 1) % n]);
            }
        }
    }
}

fn build_cone_or_cyl(bm: &mut BMesh, n: usize, r1: f32, r2: f32, depth: f32, cap_ends: bool) {
    let hz = depth * 0.5;
    let mut bot = Vec::with_capacity(n);
    for i in 0..n {
        let a = (i as f32 / n as f32) * TAU;
        bot.push(bm.add_vert(Vec3::new(a.cos() * r1, a.sin() * r1, -hz)));
    }

    if r2.abs() <= 1e-6 {
        let apex = bm.add_vert(Vec3::new(0.0, 0.0, hz));
        for i in 0..n {
            let j = (i + 1) % n;
            let u0 = i as f32 / n as f32;
            let u1 = (i + 1) as f32 / n as f32;
            let _ = bm.add_face_with_uvs(
                &[bot[i], bot[j], apex],
                &[
                    Vec2::new(u0, 0.0),
                    Vec2::new(u1, 0.0),
                    Vec2::new(0.5 * (u0 + u1), 1.0),
                ],
                0,
                false,
            );
        }
        if cap_ends {
            let rev_bot: Vec<VertId> = bot.iter().copied().rev().collect();
            let uvs: Vec<Vec2> = (0..n)
                .rev()
                .map(|i| {
                    let a = (i as f32 / n as f32) * TAU;
                    Vec2::new(0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin())
                })
                .collect();
            let _ = bm.add_face_with_uvs(&rev_bot, &uvs, 0, false);
        }
        return;
    }

    let mut top = Vec::with_capacity(n);
    for i in 0..n {
        let a = (i as f32 / n as f32) * TAU;
        top.push(bm.add_vert(Vec3::new(a.cos() * r2, a.sin() * r2, hz)));
    }

    for i in 0..n {
        let j = (i + 1) % n;
        let u0 = i as f32 / n as f32;
        let u1 = (i + 1) as f32 / n as f32;
        let _ = bm.add_face_with_uvs(
            &[bot[i], bot[j], top[j], top[i]],
            &[
                Vec2::new(u0, 0.0),
                Vec2::new(u1, 0.0),
                Vec2::new(u1, 1.0),
                Vec2::new(u0, 1.0),
            ],
            0,
            false,
        );
    }

    if cap_ends {
        let rev_bot: Vec<VertId> = bot.iter().copied().rev().collect();
        let bot_uvs: Vec<Vec2> = (0..n)
            .rev()
            .map(|i| {
                let a = (i as f32 / n as f32) * TAU;
                Vec2::new(0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin())
            })
            .collect();
        let _ = bm.add_face_with_uvs(&rev_bot, &bot_uvs, 0, false);

        let top_uvs: Vec<Vec2> = (0..n)
            .map(|i| {
                let a = (i as f32 / n as f32) * TAU;
                Vec2::new(0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin())
            })
            .collect();
        let _ = bm.add_face_with_uvs(&top, &top_uvs, 0, false);
    }
}

fn build_uv_sphere(bm: &mut BMesh, segs: usize, rings: usize, radius: f32) {
    let top_pole = bm.add_vert(Vec3::new(0.0, 0.0, radius));
    let bot_pole = bm.add_vert(Vec3::new(0.0, 0.0, -radius));

    let mut ring_verts: Vec<Vec<VertId>> = Vec::with_capacity(rings - 1);
    for r in 1..rings {
        let phi = (r as f32 / rings as f32) * PI; // 0 (top) to PI (bot)
        let z = radius * phi.cos();
        let rr = radius * phi.sin();
        let mut row = Vec::with_capacity(segs);
        for s in 0..segs {
            let theta = (s as f32 / segs as f32) * TAU;
            row.push(bm.add_vert(Vec3::new(rr * theta.cos(), rr * theta.sin(), z)));
        }
        ring_verts.push(row);
    }

    // Top cap tris (CCW from outside +Z)
    for s in 0..segs {
        let s2 = (s + 1) % segs;
        let _ = bm.add_face_with_uvs(
            &[top_pole, ring_verts[0][s], ring_verts[0][s2]],
            &[
                Vec2::new((s as f32 + 0.5) / segs as f32, 1.0),
                Vec2::new(s as f32 / segs as f32, 1.0 - 1.0 / rings as f32),
                Vec2::new((s + 1) as f32 / segs as f32, 1.0 - 1.0 / rings as f32),
            ],
            0,
            true,
        );
    }

    // Middle quad bands
    for r in 0..(ring_verts.len() - 1) {
        let v0_y = 1.0 - (r + 1) as f32 / rings as f32;
        let v1_y = 1.0 - (r + 2) as f32 / rings as f32;
        for s in 0..segs {
            let s2 = (s + 1) % segs;
            let u0 = s as f32 / segs as f32;
            let u1 = (s + 1) as f32 / segs as f32;
            let _ = bm.add_face_with_uvs(
                &[
                    ring_verts[r][s],
                    ring_verts[r + 1][s],
                    ring_verts[r + 1][s2],
                    ring_verts[r][s2],
                ],
                &[
                    Vec2::new(u0, v0_y),
                    Vec2::new(u0, v1_y),
                    Vec2::new(u1, v1_y),
                    Vec2::new(u1, v0_y),
                ],
                0,
                true,
            );
        }
    }

    // Bottom cap tris
    let last = ring_verts.len() - 1;
    for s in 0..segs {
        let s2 = (s + 1) % segs;
        let _ = bm.add_face_with_uvs(
            &[bot_pole, ring_verts[last][s2], ring_verts[last][s]],
            &[
                Vec2::new((s as f32 + 0.5) / segs as f32, 0.0),
                Vec2::new((s + 1) as f32 / segs as f32, 1.0 / rings as f32),
                Vec2::new(s as f32 / segs as f32, 1.0 / rings as f32),
            ],
            0,
            true,
        );
    }
}

fn build_icosphere(bm: &mut BMesh, subdivisions: usize, radius: f32) {
    let t = (1.0 + 5.0_f32.sqrt()) * 0.5;
    let raw_verts = vec![
        Vec3::new(-1.0, t, 0.0).normalized(),
        Vec3::new(1.0, t, 0.0).normalized(),
        Vec3::new(-1.0, -t, 0.0).normalized(),
        Vec3::new(1.0, -t, 0.0).normalized(),
        Vec3::new(0.0, -1.0, t).normalized(),
        Vec3::new(0.0, 1.0, t).normalized(),
        Vec3::new(0.0, -1.0, -t).normalized(),
        Vec3::new(0.0, 1.0, -t).normalized(),
        Vec3::new(t, 0.0, -1.0).normalized(),
        Vec3::new(t, 0.0, 1.0).normalized(),
        Vec3::new(-t, 0.0, -1.0).normalized(),
        Vec3::new(-t, 0.0, 1.0).normalized(),
    ];
    let mut positions = raw_verts;
    let mut tris: Vec<[usize; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];

    for _ in 0..subdivisions {
        let mut mid_cache: HashMap<(usize, usize), usize> = HashMap::new();
        let mut next_tris = Vec::with_capacity(tris.len() * 4);
        let mut get_mid = |a: usize, b: usize, pos_vec: &mut Vec<Vec3>| -> usize {
            let key = if a < b { (a, b) } else { (b, a) };
            if let Some(&idx) = mid_cache.get(&key) {
                return idx;
            }
            let mid = ((pos_vec[a] + pos_vec[b]) * 0.5).normalized();
            let idx = pos_vec.len();
            pos_vec.push(mid);
            mid_cache.insert(key, idx);
            idx
        };

        for [a, b, c] in tris {
            let ab = get_mid(a, b, &mut positions);
            let bc = get_mid(b, c, &mut positions);
            let ca = get_mid(c, a, &mut positions);
            next_tris.push([a, ab, ca]);
            next_tris.push([b, bc, ab]);
            next_tris.push([c, ca, bc]);
            next_tris.push([ab, bc, ca]);
        }
        tris = next_tris;
    }

    let vids: Vec<VertId> = positions
        .into_iter()
        .map(|p| bm.add_vert(p * radius))
        .collect();
    for [a, b, c] in tris {
        let _ = bm.add_face_with_uvs(
            &[vids[a], vids[b], vids[c]],
            &[Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(0.5, 1.0)],
            0,
            true,
        );
    }
}

fn build_torus(bm: &mut BMesh, major_seg: usize, minor_seg: usize, major_r: f32, minor_r: f32) {
    let mut ring_grid: Vec<Vec<VertId>> = Vec::with_capacity(major_seg);
    for i in 0..major_seg {
        let u = (i as f32 / major_seg as f32) * TAU;
        let (su, cu) = u.sin_cos();
        let mut ring = Vec::with_capacity(minor_seg);
        for j in 0..minor_seg {
            let v = (j as f32 / minor_seg as f32) * TAU;
            let (sv, cv) = v.sin_cos();
            let r = major_r + minor_r * cv;
            ring.push(bm.add_vert(Vec3::new(r * cu, r * su, minor_r * sv)));
        }
        ring_grid.push(ring);
    }

    for i in 0..major_seg {
        let i2 = (i + 1) % major_seg;
        let u0 = i as f32 / major_seg as f32;
        let u1 = (i + 1) as f32 / major_seg as f32;
        for j in 0..minor_seg {
            let j2 = (j + 1) % minor_seg;
            let v0 = j as f32 / minor_seg as f32;
            let v1 = (j + 1) as f32 / minor_seg as f32;
            let _ = bm.add_face_with_uvs(
                &[
                    ring_grid[i][j],
                    ring_grid[i2][j],
                    ring_grid[i2][j2],
                    ring_grid[i][j2],
                ],
                &[
                    Vec2::new(u0, v0),
                    Vec2::new(u1, v0),
                    Vec2::new(u1, v1),
                    Vec2::new(u0, v1),
                ],
                0,
                true,
            );
        }
    }
}
