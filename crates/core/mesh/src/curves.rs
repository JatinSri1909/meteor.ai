use crate::bmesh::{BMesh, VertId};
use math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurveSweepSpec {
    pub points: Vec<[f32; 3]>,
    #[serde(default)]
    pub radii: Option<Vec<f32>>,
    #[serde(default = "default_radius")]
    pub radius: f32,
    #[serde(default = "default_taper_start")]
    pub taper_start: f32,
    #[serde(default = "default_taper_end")]
    pub taper_end: f32,
    /// Cross-section vertical squash (`1.0` = circular, `0.35` = flat hair lock / eyebrow)
    #[serde(default = "default_one")]
    pub aspect_y: f32,
    #[serde(default = "default_steps")]
    pub steps_per_segment: usize,
    #[serde(default = "default_ring")]
    pub ring_segments: usize,
    #[serde(default = "default_true")]
    pub cap_ends: bool,
    #[serde(default)]
    pub smooth: bool,
    #[serde(default)]
    pub up_hint: Option<[f32; 3]>,
    #[serde(default)]
    pub mirror_x: bool,
}

fn default_radius() -> f32 {
    0.03
}
fn default_taper_start() -> f32 {
    0.6
}
fn default_taper_end() -> f32 {
    0.1
}
fn default_one() -> f32 {
    1.0
}
fn default_steps() -> usize {
    6
}
fn default_ring() -> usize {
    8
}
fn default_true() -> bool {
    true
}
fn default_curve_res() -> usize {
    12
}
fn default_bevel_depth() -> f32 {
    0.05
}
fn default_profile_segs() -> usize {
    12
}

// ============================================================================
// Live Editable Bezier Curve Object (ObjectData::Curve)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BezierPoint {
    pub co: [f32; 3],
    pub handle_left: [f32; 3],
    pub handle_right: [f32; 3],
    #[serde(default = "default_one")]
    pub radius: f32,
    #[serde(default)]
    pub tilt_deg: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BevelProfile {
    Circle {
        #[serde(default = "default_profile_segs")]
        segments: usize,
    },
    Square,
    Ribbon,
    Custom {
        points: Vec<[f32; 2]>,
    },
}

impl Default for BevelProfile {
    fn default() -> Self {
        Self::Circle { segments: 12 }
    }
}

impl BevelProfile {
    /// Returns ordered 2D cross-section points (CCW in local `(side, binorm)` plane).
    pub fn sample_2d(&self, aspect_y: f32) -> Vec<Vec2> {
        let ay = aspect_y.clamp(0.05, 4.0);
        match self {
            BevelProfile::Circle { segments } => {
                let n = (*segments).clamp(3, 64);
                (0..n)
                    .map(|i| {
                        let ang = (i as f32 / n as f32) * TAU;
                        Vec2::new(ang.cos(), ang.sin() * ay)
                    })
                    .collect()
            }
            BevelProfile::Square => vec![
                Vec2::new(1.0, -ay),
                Vec2::new(1.0, ay),
                Vec2::new(-1.0, ay),
                Vec2::new(-1.0, -ay),
            ],
            BevelProfile::Ribbon => {
                let h = (0.15 * ay).max(0.02);
                vec![
                    Vec2::new(1.0, -h),
                    Vec2::new(1.0, h),
                    Vec2::new(-1.0, h),
                    Vec2::new(-1.0, -h),
                ]
            }
            BevelProfile::Custom { points } => {
                if points.len() < 3 {
                    BevelProfile::Circle { segments: 8 }.sample_2d(ay)
                } else {
                    points.iter().map(|&[x, y]| Vec2::new(x, y * ay)).collect()
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurveObject {
    pub points: Vec<BezierPoint>,
    #[serde(default)]
    pub cyclic: bool,
    #[serde(default = "default_curve_res")]
    pub resolution: usize,
    #[serde(default = "default_bevel_depth")]
    pub bevel_depth: f32,
    #[serde(default = "default_one")]
    pub aspect_y: f32,
    #[serde(default = "default_one")]
    pub taper_start: f32,
    #[serde(default = "default_one")]
    pub taper_end: f32,
    #[serde(default = "default_true")]
    pub cap_ends: bool,
    #[serde(default = "default_true")]
    pub smooth: bool,
    #[serde(default)]
    pub up_hint: Option<[f32; 3]>,
    #[serde(default)]
    pub profile: BevelProfile,
}

impl CurveObject {
    /// Builds a smooth `CurveObject` from plain 3D control points by computing Catmull-Rom Bezier handles.
    pub fn from_control_points(
        pts: &[[f32; 3]],
        cyclic: bool,
        bevel_depth: f32,
        profile: BevelProfile,
    ) -> Result<Self, String> {
        if pts.len() < 2 {
            return Err("Curve requires at least 2 control points".into());
        }
        let n = pts.len();
        let mut bezier_pts = Vec::with_capacity(n);
        for i in 0..n {
            let cur = Vec3::from_array(pts[i]);
            let prev = if i == 0 {
                if cyclic {
                    Vec3::from_array(pts[n - 1])
                } else {
                    cur * 2.0 - Vec3::from_array(pts[1])
                }
            } else {
                Vec3::from_array(pts[i - 1])
            };
            let next = if i + 1 == n {
                if cyclic {
                    Vec3::from_array(pts[0])
                } else {
                    cur * 2.0 - Vec3::from_array(pts[n - 2])
                }
            } else {
                Vec3::from_array(pts[i + 1])
            };
            let tangent = (next - prev) * (1.0 / 6.0);
            bezier_pts.push(BezierPoint {
                co: cur.to_array(),
                handle_left: (cur - tangent).to_array(),
                handle_right: (cur + tangent).to_array(),
                radius: 1.0,
                tilt_deg: 0.0,
            });
        }
        Ok(Self {
            points: bezier_pts,
            cyclic,
            resolution: default_curve_res(),
            bevel_depth: bevel_depth.max(0.0005),
            aspect_y: 1.0,
            taper_start: 1.0,
            taper_end: 1.0,
            cap_ends: true,
            smooth: true,
            up_hint: None,
            profile,
        })
    }

    /// Evaluates the live Bezier curve into a closed/swept outward-wound `BMesh`.
    pub fn to_bmesh(&self) -> Result<BMesh, String> {
        let n = self.points.len();
        if n < 2 {
            return Err("Curve requires at least 2 Bezier points".into());
        }
        if self.cyclic && n < 3 {
            return Err("Cyclic curves require at least three points".into());
        }
        let steps = self.resolution.clamp(2, 64);
        let seg_count = if self.cyclic { n } else { n - 1 };

        let mut samples = Vec::new();
        let mut sample_radii = Vec::new();
        let mut sample_tilts = Vec::new();

        for seg in 0..seg_count {
            let a = &self.points[seg];
            let b = &self.points[(seg + 1) % n];
            let p0 = Vec3::from_array(a.co);
            let p1 = Vec3::from_array(a.handle_right);
            let p2 = Vec3::from_array(b.handle_left);
            let p3 = Vec3::from_array(b.co);

            let count = if !self.cyclic && seg + 1 == seg_count {
                steps + 1
            } else {
                steps
            };
            for s in 0..count {
                let t = s as f32 / steps as f32;
                let u_global = (seg as f32 + t) / seg_count as f32;
                let taper = if self.cyclic {
                    1.0
                } else if u_global < 0.25 {
                    let k = u_global / 0.25;
                    self.taper_start + (1.0 - self.taper_start) * k
                } else if u_global > 0.75 {
                    let k = (u_global - 0.75) / 0.25;
                    1.0 + (self.taper_end - 1.0) * k
                } else {
                    1.0
                };
                let r = (a.radius + (b.radius - a.radius) * t) * self.bevel_depth * taper;
                let tilt = (a.tilt_deg + (b.tilt_deg - a.tilt_deg) * t).to_radians();
                samples.push(cubic_bezier(p0, p1, p2, p3, t));
                sample_radii.push(r.max(0.0005));
                sample_tilts.push(tilt);
            }
        }

        let m = samples.len();
        if m < 2 {
            return Err("Curve evaluation produced fewer than 2 samples".into());
        }

        if let BevelProfile::Custom { points } = &self.profile {
            if points.len() < 3 {
                return Err("Custom bevel requires at least three points".into());
            }
        }
        let mut profile_2d = self.profile.sample_2d(self.aspect_y);
        let signed_area: f32 = profile_2d
            .iter()
            .zip(profile_2d.iter().cycle().skip(1))
            .map(|(a, b)| a.x * b.y - b.x * a.y)
            .sum();
        if signed_area.abs() < 1e-9 {
            return Err("Degenerate bevel profile".into());
        }
        if signed_area < 0. {
            profile_2d.reverse();
        }
        let ring_n = profile_2d.len();
        let up_hint = self
            .up_hint
            .map(Vec3::from_array)
            .unwrap_or(Vec3::Z)
            .normalized_or(Vec3::Z);

        // Compute tangents
        let mut tangents = Vec::with_capacity(m);
        for i in 0..m {
            let tan = if self.cyclic {
                samples[(i + 1) % m] - samples[(i + m - 1) % m]
            } else if i == 0 {
                samples[1] - samples[0]
            } else if i + 1 == m {
                samples[m - 1] - samples[m - 2]
            } else {
                samples[i + 1] - samples[i - 1]
            };
            tangents.push(tan.normalized_or(Vec3::Y));
        }

        // Right-handed parallel-transport frame: (side, binorm, tangent) where binorm = tangent x side
        let mut side = tangents[0].cross(up_hint);
        if side.length_sq() < 1e-6 {
            side = tangents[0].cross(Vec3::X);
        }
        side = side.normalized_or(Vec3::X);
        let mut binorm = tangents[0].cross(side).normalized_or(Vec3::Z);

        let mut bm = BMesh::new();
        let mut rings: Vec<Vec<VertId>> = Vec::with_capacity(m);
        for i in 0..m {
            if i > 0 {
                let t = tangents[i];
                let proj_side = (side - t * side.dot(t)).normalized_or(side);
                side = proj_side;
                binorm = t.cross(side).normalized_or(binorm);
            }
            let (ct, st) = (sample_tilts[i].cos(), sample_tilts[i].sin());
            let r_side = side * ct + binorm * st;
            let r_binorm = binorm * ct - side * st;
            let rad = sample_radii[i];

            let mut ring = Vec::with_capacity(ring_n);
            for &p2 in &profile_2d {
                let pos = samples[i] + r_side * (p2.x * rad) + r_binorm * (p2.y * rad);
                ring.push(bm.add_vert(pos));
            }
            rings.push(ring);
        }

        let ring_links = if self.cyclic { m } else { m - 1 };
        for i in 0..ring_links {
            let i_next = (i + 1) % m;
            let v0 = i as f32 / ring_links.max(1) as f32;
            let v1 = (i + 1) as f32 / ring_links.max(1) as f32;
            for j in 0..ring_n {
                let j2 = (j + 1) % ring_n;
                let u0 = j as f32 / ring_n as f32;
                let u1 = (j + 1) as f32 / ring_n as f32;
                let _ = bm.add_face_with_uvs(
                    &[
                        rings[i][j],
                        rings[i][j2],
                        rings[i_next][j2],
                        rings[i_next][j],
                    ],
                    &[
                        Vec2::new(u0, v0),
                        Vec2::new(u1, v0),
                        Vec2::new(u1, v1),
                        Vec2::new(u0, v1),
                    ],
                    0,
                    self.smooth,
                );
            }
        }

        if !self.cyclic && self.cap_ends {
            let start_cap: Vec<VertId> = rings[0].iter().copied().rev().collect();
            let uvs = vec![Vec2::ZERO; ring_n];
            let _ = bm.add_face_with_uvs(&start_cap, &uvs, 0, self.smooth);
            let _ = bm.add_face_with_uvs(&rings[m - 1], &uvs, 0, self.smooth);
        }

        bm.recompute_normals();
        Ok(bm)
    }
}

fn cubic_bezier(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let u = 1.0 - t;
    let u2 = u * u;
    let t2 = t * t;
    p0 * (u2 * u) + p1 * (3.0 * u2 * t) + p2 * (3.0 * u * t2) + p3 * (t2 * t)
}

// ============================================================================
// Direct Catmull-Rom Curve Sweep (`add_curve_mesh`)
// ============================================================================

fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    (p1 * 2.0
        + (p2 - p0) * t
        + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2
        + (-p0 + p1 * 3.0 - p2 * 3.0 + p3) * t3)
        * 0.5
}

fn catmull_rom_f32(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * (2.0 * b
        + (c - a) * t
        + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
        + (-a + 3.0 * b - 3.0 * c + d) * t3)
}

pub fn build_curve_mesh(spec: &CurveSweepSpec) -> Result<BMesh, String> {
    if spec.points.len() < 2 {
        return Err("Curve requires at least 2 points".into());
    }
    let mut bm = BMesh::new();
    let pts: Vec<Vec3> = spec.points.iter().map(|&p| Vec3::from_array(p)).collect();
    append_curve_to_bmesh(&mut bm, &pts, spec, false)?;
    if spec.mirror_x {
        let mirrored: Vec<Vec3> = pts.iter().map(|p| Vec3::new(-p.x, p.y, p.z)).collect();
        append_curve_to_bmesh(&mut bm, &mirrored, spec, true)?;
    }
    bm.recompute_normals();
    Ok(bm)
}

fn append_curve_to_bmesh(
    bm: &mut BMesh,
    pts: &[Vec3],
    spec: &CurveSweepSpec,
    is_mirrored: bool,
) -> Result<(), String> {
    let n_ctrl = pts.len();
    let ctrl_radii: Vec<f32> = if let Some(rs) = &spec.radii {
        if rs.len() == n_ctrl {
            rs.clone()
        } else {
            return Err("radii length must match points length".into());
        }
    } else {
        (0..n_ctrl)
            .map(|i| {
                let u = i as f32 / ((n_ctrl - 1).max(1) as f32);
                let taper = if u < 0.25 {
                    let k = u / 0.25;
                    spec.taper_start + (1.0 - spec.taper_start) * k
                } else if u > 0.55 {
                    let k = (u - 0.55) / 0.45;
                    1.0 + (spec.taper_end - 1.0) * k
                } else {
                    1.0
                };
                (spec.radius * taper).max(0.0005)
            })
            .collect()
    };

    let steps = spec.steps_per_segment.clamp(2, 24);
    let mut samples = Vec::new();
    let mut sample_radii = Vec::new();

    for i in 0..(n_ctrl - 1) {
        let p0 = if i == 0 {
            pts[0] * 2.0 - pts[1]
        } else {
            pts[i - 1]
        };
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = if i + 2 >= n_ctrl {
            pts[n_ctrl - 1] * 2.0 - pts[n_ctrl - 2]
        } else {
            pts[i + 2]
        };
        let r0 = ctrl_radii[if i == 0 { 0 } else { i - 1 }];
        let r1 = ctrl_radii[i];
        let r2 = ctrl_radii[i + 1];
        let r3 = ctrl_radii[if i + 2 >= n_ctrl { n_ctrl - 1 } else { i + 2 }];

        let seg_steps = if i + 2 == n_ctrl { steps + 1 } else { steps };
        for s in 0..seg_steps {
            let t = s as f32 / steps as f32;
            samples.push(catmull_rom(p0, p1, p2, p3, t));
            sample_radii.push(catmull_rom_f32(r0, r1, r2, r3, t).max(0.0005));
        }
    }

    let m = samples.len();
    let ring_n = spec.ring_segments.clamp(4, 32);
    let up_hint = spec
        .up_hint
        .map(Vec3::from_array)
        .unwrap_or(Vec3::Z)
        .normalized_or(Vec3::Z);

    // Right-handed parallel-transport frame along curve: (side, binorm, tangent) -> outward winding!
    let mut tangents = Vec::with_capacity(m);
    for i in 0..m {
        let tan = if i == 0 {
            samples[1] - samples[0]
        } else if i + 1 == m {
            samples[m - 1] - samples[m - 2]
        } else {
            samples[i + 1] - samples[i - 1]
        };
        tangents.push(tan.normalized_or(Vec3::Y));
    }

    let mut side = tangents[0].cross(up_hint);
    if side.length_sq() < 1e-6 {
        side = tangents[0].cross(Vec3::X);
    }
    side = side.normalized_or(Vec3::X);
    let mut binorm = tangents[0].cross(side).normalized_or(Vec3::Z);

    let mut rings: Vec<Vec<VertId>> = Vec::with_capacity(m);
    for i in 0..m {
        if i > 0 {
            let t = tangents[i];
            let proj_side = (side - t * side.dot(t)).normalized_or(side);
            side = proj_side;
            binorm = t.cross(side).normalized_or(binorm);
        }
        let r_x = sample_radii[i];
        let r_y = sample_radii[i] * spec.aspect_y.clamp(0.1, 3.0);
        let mut ring = Vec::with_capacity(ring_n);
        for j in 0..ring_n {
            let ang = (j as f32 / ring_n as f32) * TAU;
            let pos = samples[i] + side * (ang.cos() * r_x) + binorm * (ang.sin() * r_y);
            ring.push(bm.add_vert(pos));
        }
        rings.push(ring);
    }

    let _ = is_mirrored;
    for i in 0..(m - 1) {
        let v0 = i as f32 / (m - 1) as f32;
        let v1 = (i + 1) as f32 / (m - 1) as f32;
        for j in 0..ring_n {
            let j2 = (j + 1) % ring_n;
            let u0 = j as f32 / ring_n as f32;
            let u1 = (j + 1) as f32 / ring_n as f32;
            let _ = bm.add_face_with_uvs(
                &[rings[i][j], rings[i][j2], rings[i + 1][j2], rings[i + 1][j]],
                &[
                    Vec2::new(u0, v0),
                    Vec2::new(u1, v0),
                    Vec2::new(u1, v1),
                    Vec2::new(u0, v1),
                ],
                0,
                spec.smooth,
            );
        }
    }

    if spec.cap_ends {
        let start_cap: Vec<VertId> = rings[0].iter().copied().rev().collect();
        let uvs = vec![Vec2::ZERO; ring_n];
        let _ = bm.add_face_with_uvs(&start_cap, &uvs, 0, spec.smooth);
        let _ = bm.add_face_with_uvs(&rings[m - 1], &uvs, 0, spec.smooth);
    }

    Ok(())
}
