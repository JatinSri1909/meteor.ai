use math::{ear_clip_triangulate, Mat4, Vec3};
use mesh::bmesh::{BMesh, EdgeId, FaceId, VertId};
use mesh::surface::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SculptBrush {
    Draw,
    Clay,
    Crease,
    Grab,
    SnakeHook,
    Inflate,
    Flatten,
    Pinch,
    Smooth,
    Mask,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SculptStrokeParams {
    pub brush: SculptBrush,
    pub points: Vec<[f32; 3]>,
    #[serde(default = "default_radius")]
    pub radius: f32,
    #[serde(default = "default_strength")]
    pub strength: f32,
    #[serde(default)]
    pub invert: bool,
    #[serde(default = "default_true")]
    pub symmetry_x: bool,
    #[serde(default = "default_true")]
    pub world_space: bool,
    #[serde(default)]
    pub snap_to_surface: bool,
    #[serde(default)]
    pub ray_origin: Option<[f32; 3]>,
    #[serde(default)]
    pub dyntopo: bool,
    #[serde(default)]
    pub dyntopo_detail: f32,
}

fn default_radius() -> f32 {
    0.08
}
fn default_strength() -> f32 {
    0.5
}
fn default_true() -> bool {
    true
}

#[inline]
fn smooth_falloff(d: f32, radius: f32) -> f32 {
    if d >= radius || radius <= 1e-7 {
        return 0.0;
    }
    let t = 1.0 - d / radius;
    t * t * (3.0 - 2.0 * t)
}

pub fn apply_sculpt_stroke(
    bm: &mut BMesh,
    params: &SculptStrokeParams,
    world_mat: &Mat4,
) -> Result<usize, String> {
    if params.points.is_empty() {
        return Err("Sculpt stroke requires at least 1 point".into());
    }
    let radius = params.radius.max(1e-4);
    let sign = if params.invert { -1.0 } else { 1.0 };
    let strength = params.strength.clamp(-2.0, 2.0) * sign;

    let inv_world = world_mat.inverse().unwrap_or(Mat4::IDENTITY);
    let mut local_pts: Vec<Vec3> = params
        .points
        .iter()
        .map(|&p| {
            let v = Vec3::from_array(p);
            if params.world_space {
                inv_world.transform_point(v)
            } else {
                v
            }
        })
        .collect();

    let local_ray_origin = params.ray_origin.map(|ro| {
        let v = Vec3::from_array(ro);
        if params.world_space {
            inv_world.transform_point(v)
        } else {
            v
        }
    });

    bm.recompute_normals();

    // Surface-Ray Snapping: snap input points onto the mesh surface
    let do_snap = params.snap_to_surface || local_ray_origin.is_some();
    let snap_tris = if do_snap {
        build_triangle_soup(bm)
    } else {
        Vec::new()
    };
    if do_snap && !snap_tris.is_empty() {
        if params.brush == SculptBrush::Grab {
            local_pts[0] = snap_point_to_mesh(local_pts[0], local_ray_origin, &snap_tris);
        } else {
            for p in &mut local_pts {
                *p = snap_point_to_mesh(*p, local_ray_origin, &snap_tris);
            }
        }
    }

    if params.brush == SculptBrush::Grab {
        if local_pts.len() < 2 {
            return Err("Grab brush requires at least 2 points (start -> end)".into());
        }
        let mut total_affected = 0;
        let start = local_pts[0];
        let end = *local_pts.last().unwrap();
        let delta = (end - start) * params.strength.clamp(0.0, 2.0);
        total_affected += apply_grab_dab(bm, start, delta, radius, params.symmetry_x);
        if params.symmetry_x && start.x.abs() > 1e-4 {
            let m_start = Vec3::new(-start.x, start.y, start.z);
            let m_delta = Vec3::new(-delta.x, delta.y, delta.z);
            total_affected += apply_grab_dab(bm, m_start, m_delta, radius, true);
        }
        bm.recompute_normals();
        return Ok(total_affected);
    }

    if params.brush == SculptBrush::SnakeHook {
        if local_pts.len() < 2 {
            return Err("SnakeHook brush requires at least 2 points".into());
        }
        let dyntopo_detail = if params.dyntopo_detail > 1e-5 {
            params.dyntopo_detail
        } else {
            (radius * 0.28).max(0.005)
        };
        let mut dyntopo_budget = 2000usize;
        let step_len = (radius * 0.35).max(0.01);
        let mut total_affected = 0usize;
        let gain = params.strength.clamp(0.0, 2.0);

        for seg in local_pts.windows(2) {
            let a = seg[0];
            let b = seg[1];
            let dist = a.distance(b);
            let n_steps = (dist / step_len).ceil().max(1.0) as usize;
            for i in 0..n_steps {
                let p0 = a.lerp(b, i as f32 / n_steps as f32);
                let p1 = a.lerp(b, (i + 1) as f32 / n_steps as f32);
                let delta = (p1 - p0) * gain;

                if params.dyntopo && dyntopo_budget > 0 {
                    let s1 = dyntopo_remesh_dab(
                        bm,
                        p0,
                        radius,
                        dyntopo_detail,
                        dyntopo_budget.min(256),
                        params.symmetry_x,
                    );
                    dyntopo_budget = dyntopo_budget.saturating_sub(s1);
                    if params.symmetry_x && p0.x.abs() > 1e-4 && dyntopo_budget > 0 {
                        let mp0 = Vec3::new(-p0.x, p0.y, p0.z);
                        let s2 = dyntopo_remesh_dab(
                            bm,
                            mp0,
                            radius,
                            dyntopo_detail,
                            dyntopo_budget.min(256),
                            true,
                        );
                        dyntopo_budget = dyntopo_budget.saturating_sub(s2);
                    }
                }

                total_affected += apply_grab_dab(bm, p0, delta, radius, params.symmetry_x);
                if params.symmetry_x && p0.x.abs() > 1e-4 {
                    let mp0 = Vec3::new(-p0.x, p0.y, p0.z);
                    let m_delta = Vec3::new(-delta.x, delta.y, delta.z);
                    total_affected += apply_grab_dab(bm, mp0, m_delta, radius, true);
                }
            }
        }
        bm.recompute_normals();
        return Ok(total_affected);
    }

    // Resample polyline into smooth dabs
    let step = (radius * 0.25).max(0.005);
    let mut dabs = Vec::new();
    if local_pts.len() == 1 {
        dabs.push(local_pts[0]);
    } else {
        for seg in local_pts.windows(2) {
            let a = seg[0];
            let b = seg[1];
            let len = a.distance(b);
            let n = (len / step).ceil().max(1.0) as usize;
            for i in 0..n {
                dabs.push(a.lerp(b, i as f32 / n as f32));
            }
        }
        dabs.push(*local_pts.last().unwrap());
    }

    if do_snap && !snap_tris.is_empty() && dabs.len() > 2 {
        for p in &mut dabs {
            *p = snap_point_to_mesh(*p, None, &snap_tris);
        }
    }

    let dab_scale = if dabs.len() > 1 {
        (1.0 / (dabs.len() as f32).sqrt()).clamp(0.45, 1.0)
    } else {
        1.0
    };

    let dyntopo_detail = if params.dyntopo_detail > 1e-5 {
        params.dyntopo_detail
    } else {
        (radius * 0.28).max(0.005)
    };
    let mut dyntopo_budget = 2000usize;

    let mut total_affected = 0usize;
    let passes = if params.symmetry_x {
        vec![false, true]
    } else {
        vec![false]
    };

    for mirror in passes {
        for &raw_dab in &dabs {
            if mirror && raw_dab.x.abs() < 1e-4 {
                continue;
            }
            let dab = if mirror {
                Vec3::new(-raw_dab.x, raw_dab.y, raw_dab.z)
            } else {
                raw_dab
            };

            if params.dyntopo && params.brush != SculptBrush::Mask && dyntopo_budget > 0 {
                let ops = dyntopo_remesh_dab(
                    bm,
                    dab,
                    radius,
                    dyntopo_detail,
                    dyntopo_budget.min(256),
                    params.symmetry_x,
                );
                if ops > 0 {
                    dyntopo_budget = dyntopo_budget.saturating_sub(ops);
                    bm.recompute_normals();
                }
            }

            total_affected += apply_surface_dab(
                bm,
                params.brush,
                dab,
                radius,
                strength * dab_scale,
                params.symmetry_x,
            );
            if params.dyntopo && params.brush != SculptBrush::Mask {
                let collapsed = dyntopo_collapse_dab(
                    bm,
                    dab,
                    radius,
                    dyntopo_detail * 0.4,
                    24,
                    params.symmetry_x,
                );
                let flipped = dyntopo_flip_sliver_edges(bm, dab, radius, 24, params.symmetry_x);
                dyntopo_relax_slivers(bm, dab, radius, params.symmetry_x);
                if collapsed > 0 || flipped > 0 {
                    bm.recompute_normals();
                }
            }
        }
        bm.recompute_normals();
    }

    Ok(total_affected)
}

fn snap_point_to_mesh(pt: Vec3, ray_origin: Option<Vec3>, tris: &[([Vec3; 3], Vec3)]) -> Vec3 {
    if let Some(origin) = ray_origin {
        let dir = (pt - origin).normalized_or(Vec3::Z);
        let mut best_t = f32::INFINITY;
        for (tri, _) in tris {
            if let Some(t) = ray_triangle_intersect(origin, dir, tri[0], tri[1], tri[2]) {
                if t > 1e-5 && t < best_t {
                    best_t = t;
                }
            }
        }
        if best_t.is_finite() {
            return origin + dir * best_t;
        }
    }

    let mut best_d2 = f32::INFINITY;
    let mut best_pt = pt;
    for (tri, _) in tris {
        let cp = closest_point_on_triangle(pt, tri[0], tri[1], tri[2]);
        let d2 = cp.distance_sq(pt);
        if d2 < best_d2 {
            best_d2 = d2;
            best_pt = cp;
        }
    }
    best_pt
}

mod dyntopo;
pub use dyntopo::*;

mod brushes;
use brushes::*;

mod mask;
pub use mask::*;

mod remesh;
pub use remesh::*;

mod deform;
pub use deform::*;
