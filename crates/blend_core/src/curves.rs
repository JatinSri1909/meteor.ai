use crate::bmesh::{BMesh, VertId};
use crate::math::{Vec2, Vec3};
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

fn default_radius() -> f32 { 0.03 }
fn default_taper_start() -> f32 { 0.6 }
fn default_taper_end() -> f32 { 0.1 }
fn default_one() -> f32 { 1.0 }
fn default_steps() -> usize { 6 }
fn default_ring() -> usize { 8 }
fn default_true() -> bool { true }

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
        let p0 = if i == 0 { pts[0] * 2.0 - pts[1] } else { pts[i - 1] };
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

    // Parallel-transport frame along curve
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
    let mut binorm = side.cross(tangents[0]).normalized();

    let mut rings: Vec<Vec<VertId>> = Vec::with_capacity(m);
    for i in 0..m {
        if i > 0 {
            let t = tangents[i];
            let proj_side = (side - t * side.dot(t)).normalized_or(side);
            side = proj_side;
            binorm = side.cross(t).normalized();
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
