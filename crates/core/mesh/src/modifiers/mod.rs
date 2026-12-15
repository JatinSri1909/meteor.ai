use crate::bevel as edit_ops;
use crate::bmesh::{BMesh, EdgeId, FaceId, VertId};
use crate::selection::clear_selection;
use math::{ear_clip_triangulate, polygon_centroid, polygon_normal_newell, Axis, Mat4, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BooleanOp {
    Union,
    Difference,
    Intersection,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Modifier {
    Mirror {
        #[serde(default = "default_true")]
        axis_x: bool,
        #[serde(default)]
        axis_y: bool,
        #[serde(default)]
        axis_z: bool,
        #[serde(default = "default_merge")]
        merge_threshold: f32,
        #[serde(default)]
        bisect: bool,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    SubdivisionSurface {
        #[serde(default = "default_1")]
        levels: u8,
        #[serde(default = "default_true")]
        smooth: bool,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Solidify {
        #[serde(default = "default_thick")]
        thickness: f32,
        #[serde(default = "default_neg1")]
        offset: f32,
        #[serde(default = "default_true")]
        fill_rim: bool,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Array {
        #[serde(default = "default_count_3")]
        count: usize,
        #[serde(default = "default_rel_x")]
        relative_offset: [f32; 3],
        #[serde(default)]
        constant_offset: [f32; 3],
        #[serde(default)]
        radial_angle_deg: f32,
        #[serde(default)]
        radial_axis: Option<Axis>,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Bevel {
        #[serde(default = "default_bev")]
        width: f32,
        #[serde(default = "default_count_2")]
        segments: usize,
        #[serde(default = "default_angle_30")]
        angle_limit_deg: f32,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Boolean {
        operation: BooleanOp,
        target_object: String,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Multires {
        #[serde(default = "default_1")]
        levels: u8,
        #[serde(default = "default_1")]
        sculpt_level: u8,
        #[serde(default = "default_true")]
        smooth: bool,
        #[serde(default)]
        displacements: std::sync::Arc<HashMap<u8, Vec<[f32; 3]>>>,
        #[serde(default)]
        masks: std::sync::Arc<HashMap<u8, Vec<f32>>>,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    Armature {
        armature: String,
        #[serde(default = "default_true")]
        enabled: bool,
    },
}

fn default_true() -> bool {
    true
}
fn default_1() -> u8 {
    1
}
fn default_merge() -> f32 {
    0.001
}
fn default_thick() -> f32 {
    0.05
}
fn default_neg1() -> f32 {
    -1.0
}
fn default_count_2() -> usize {
    2
}
fn default_count_3() -> usize {
    3
}
fn default_rel_x() -> [f32; 3] {
    [1.0, 0.0, 0.0]
}
fn default_bev() -> f32 {
    0.02
}
fn default_angle_30() -> f32 {
    30.0
}

impl Modifier {
    pub fn name(&self) -> &'static str {
        match self {
            Modifier::Mirror { .. } => "Mirror",
            Modifier::SubdivisionSurface { .. } => "SubdivisionSurface",
            Modifier::Solidify { .. } => "Solidify",
            Modifier::Array { .. } => "Array",
            Modifier::Bevel { .. } => "Bevel",
            Modifier::Boolean { .. } => "Boolean",
            Modifier::Multires { .. } => "Multires",
            Modifier::Armature { .. } => "Armature",
        }
    }

    pub fn is_enabled(&self) -> bool {
        match *self {
            Modifier::Mirror { enabled, .. }
            | Modifier::SubdivisionSurface { enabled, .. }
            | Modifier::Solidify { enabled, .. }
            | Modifier::Array { enabled, .. }
            | Modifier::Bevel { enabled, .. }
            | Modifier::Boolean { enabled, .. }
            | Modifier::Multires { enabled, .. }
            | Modifier::Armature { enabled, .. } => enabled,
        }
    }
}

/// Evaluates a modifier stack on `base` using a lookup closure for external Boolean targets (in local space of this object).
pub fn evaluate_modifiers<F>(
    base: &BMesh,
    modifiers: &[Modifier],
    mut resolve_boolean_target: F,
) -> BMesh
where
    F: FnMut(&str) -> Option<BMesh>,
{
    let mut mesh = base.clone();

    for m in modifiers {
        if !m.is_enabled() {
            continue;
        }
        match m {
            Modifier::Mirror {
                axis_x,
                axis_y,
                axis_z,
                merge_threshold,
                bisect,
                ..
            } => {
                if *axis_x {
                    mesh = apply_mirror(&mesh, Axis::X, *merge_threshold, *bisect);
                }
                if *axis_y {
                    mesh = apply_mirror(&mesh, Axis::Y, *merge_threshold, *bisect);
                }
                if *axis_z {
                    mesh = apply_mirror(&mesh, Axis::Z, *merge_threshold, *bisect);
                }
            }
            Modifier::SubdivisionSurface { levels, smooth, .. } => {
                let lv = (*levels).min(4);
                for _ in 0..lv {
                    mesh = apply_catmull_clark(&mesh, *smooth);
                }
            }
            Modifier::Solidify {
                thickness,
                offset,
                fill_rim,
                ..
            } => {
                mesh = apply_solidify(&mesh, *thickness, *offset, *fill_rim);
            }
            Modifier::Array {
                count,
                relative_offset,
                constant_offset,
                radial_angle_deg,
                radial_axis,
                ..
            } => {
                mesh = apply_array(
                    &mesh,
                    *count,
                    Vec3::from_array(*relative_offset),
                    Vec3::from_array(*constant_offset),
                    *radial_angle_deg,
                    *radial_axis,
                );
            }
            Modifier::Bevel {
                width,
                segments,
                angle_limit_deg,
                ..
            } => {
                mesh = apply_bevel_mod(&mesh, *width, *segments, *angle_limit_deg);
            }
            Modifier::Boolean {
                operation,
                target_object,
                ..
            } => {
                if let Some(target_bm) = resolve_boolean_target(target_object) {
                    mesh = apply_boolean(&mesh, &target_bm, *operation);
                }
            }
            Modifier::Armature { .. } => {}
            Modifier::Multires {
                levels,
                sculpt_level,
                smooth,
                displacements,
                ..
            } => {
                mesh = evaluate_multires(&mesh, *levels, *sculpt_level, *smooth, displacements);
            }
        }
    }

    mesh.recompute_normals();
    mesh
}

mod generative;
use generative::*;

mod subsurf;
pub use subsurf::*;

mod boolean;
pub use boolean::*;

mod multires;
pub use multires::*;
