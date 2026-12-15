use math::{Mat4, Vec3};
use mesh::bmesh::BMesh;
pub use mesh::shape_keys::ShapeKey;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BoneConstraint {
    Ik {
        target: [f32; 3],
        #[serde(default = "default_ik_chain")]
        chain_length: usize,
        #[serde(default = "default_ik_iters")]
        iterations: usize,
        #[serde(default)]
        pole_target: Option<[f32; 3]>,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    CopyRotation {
        target_bone: String,
        #[serde(default = "default_one")]
        influence: f32,
        #[serde(default = "default_true")]
        enabled: bool,
    },
    LimitRotation {
        min_deg: [f32; 3],
        max_deg: [f32; 3],
        #[serde(default = "default_true")]
        enabled: bool,
    },
    TrackTo {
        target: [f32; 3],
        #[serde(default = "default_one")]
        influence: f32,
        #[serde(default = "default_true")]
        enabled: bool,
    },
}

fn default_ik_chain() -> usize {
    2
}
fn default_ik_iters() -> usize {
    24
}
fn default_true() -> bool {
    true
}
fn default_one() -> f32 {
    1.0
}
fn default_scale() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bone {
    pub name: String,
    #[serde(default)]
    pub parent: Option<String>,
    pub head: [f32; 3],
    pub tail: [f32; 3],
    #[serde(default)]
    pub roll_deg: f32,
    #[serde(default)]
    pub pose_location: [f32; 3],
    #[serde(default)]
    pub pose_rotation_deg: [f32; 3],
    #[serde(default = "default_scale")]
    pub pose_scale: [f32; 3],
    #[serde(default)]
    pub constraints: Vec<BoneConstraint>,
}

impl Bone {
    pub fn new(
        name: impl Into<String>,
        head: [f32; 3],
        tail: [f32; 3],
        parent: Option<String>,
    ) -> Self {
        Self {
            name: name.into(),
            parent,
            head,
            tail,
            roll_deg: 0.0,
            pose_location: [0.0, 0.0, 0.0],
            pose_rotation_deg: [0.0, 0.0, 0.0],
            pose_scale: [1.0, 1.0, 1.0],
            constraints: Vec::new(),
        }
    }

    pub fn length(&self) -> f32 {
        let h = Vec3::from_array(self.head);
        let t = Vec3::from_array(self.tail);
        (t - h).length().max(1e-4)
    }

    /// Rest-pose matrix in armature space: origin at `head`, local `+Y` along `(tail - head)`.
    pub fn rest_matrix(&self) -> Mat4 {
        let h = Vec3::from_array(self.head);
        let t = Vec3::from_array(self.tail);
        let y_axis = (t - h).normalized_or(Vec3::Z);
        let ref_up = if y_axis.z.abs() < 0.98 {
            Vec3::Z
        } else {
            Vec3::X
        };
        let mut x_axis = ref_up.cross(y_axis).normalized_or(Vec3::X);
        let mut z_axis = x_axis.cross(y_axis).normalized_or(Vec3::Z);
        if self.roll_deg.abs() > 1e-5 {
            let rad = self.roll_deg.to_radians();
            x_axis = x_axis.rotate_around_axis(y_axis, rad).normalized_or(x_axis);
            z_axis = x_axis.cross(y_axis).normalized_or(z_axis);
        }
        Mat4::from_cols(
            [x_axis.x, x_axis.y, x_axis.z, 0.0],
            [y_axis.x, y_axis.y, y_axis.z, 0.0],
            [z_axis.x, z_axis.y, z_axis.z, 0.0],
            [h.x, h.y, h.z, 1.0],
        )
    }

    pub fn local_pose_matrix(&self, rot_deg_override: Option<[f32; 3]>) -> Mat4 {
        Mat4::compose_trs(
            Vec3::from_array(self.pose_location),
            Vec3::from_array(rot_deg_override.unwrap_or(self.pose_rotation_deg)),
            Vec3::from_array(self.pose_scale),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluatedBone {
    pub name: String,
    pub parent: Option<String>,
    pub head: [f32; 3],
    pub tail: [f32; 3],
    pub matrix: [[f32; 4]; 4],
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Armature {
    #[serde(default)]
    pub bones: Vec<Bone>,
    /// GLB inverse binds map directly from mesh coordinates into joint coordinates.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub imported_inverse_binds: HashMap<String, [[f32; 4]; 4]>,
}

impl Armature {
    pub fn new(bones: Vec<Bone>) -> Self {
        Self {
            bones,
            ..Self::default()
        }
    }

    pub fn find_bone(&self, name: &str) -> Option<&Bone> {
        self.bones.iter().find(|b| b.name == name)
    }

    pub fn find_bone_mut(&mut self, name: &str) -> Option<&mut Bone> {
        self.bones.iter_mut().find(|b| b.name == name)
    }

    pub fn add_bone(&mut self, bone: Bone) -> Result<(), String> {
        if bone.name.trim().is_empty() {
            return Err("Bone name cannot be empty".into());
        }
        if self.find_bone(&bone.name).is_some() {
            return Err(format!("Bone '{}' already exists in armature", bone.name));
        }
        if let Some(ref p) = bone.parent {
            if self.find_bone(p).is_none() {
                return Err(format!("Parent bone '{}' not found", p));
            }
        }
        self.bones.push(bone);
        Ok(())
    }

    pub fn remove_bone(&mut self, name: &str) -> Result<(), String> {
        let idx = self
            .bones
            .iter()
            .position(|b| b.name == name)
            .ok_or_else(|| format!("Bone '{}' not found", name))?;
        let old_parent = self.bones[idx].parent.clone();
        self.bones.remove(idx);
        for b in &mut self.bones {
            if b.parent.as_deref() == Some(name) {
                b.parent = old_parent.clone();
            }
        }
        Ok(())
    }

    pub fn reparent_bone(&mut self, name: &str, new_parent: Option<String>) -> Result<(), String> {
        if self.find_bone(name).is_none() {
            return Err(format!("Bone '{}' not found", name));
        }
        if let Some(ref p) = new_parent {
            if p == name {
                return Err("Bone cannot be its own parent".into());
            }
            if self.find_bone(p).is_none() {
                return Err(format!("Parent bone '{}' not found", p));
            }
            // Cycle check
            let mut cur = Some(p.as_str());
            let mut guard = 0;
            while let Some(c) = cur {
                if c == name {
                    return Err("Cyclic bone hierarchy is not allowed".into());
                }
                guard += 1;
                if guard > self.bones.len() + 1 {
                    break;
                }
                cur = self.find_bone(c).and_then(|b| b.parent.as_deref());
            }
        }
        if let Some(b) = self.find_bone_mut(name) {
            b.parent = new_parent;
        }
        Ok(())
    }

    /// Returns bone indices ordered so every parent appears before its children.
    pub fn topological_order(&self) -> Vec<usize> {
        let mut order = Vec::with_capacity(self.bones.len());
        let mut visited = HashSet::new();
        let name_to_idx: HashMap<&str, usize> = self
            .bones
            .iter()
            .enumerate()
            .map(|(i, b)| (b.name.as_str(), i))
            .collect();

        fn visit(
            idx: usize,
            bones: &[Bone],
            map: &HashMap<&str, usize>,
            visited: &mut HashSet<usize>,
            visiting: &mut HashSet<usize>,
            order: &mut Vec<usize>,
        ) {
            if visited.contains(&idx) || visiting.contains(&idx) {
                return;
            }
            visiting.insert(idx);
            if let Some(ref p) = bones[idx].parent {
                if let Some(&pidx) = map.get(p.as_str()) {
                    visit(pidx, bones, map, visited, visiting, order);
                }
            }
            visiting.remove(&idx);
            visited.insert(idx);
            order.push(idx);
        }

        let mut visiting = HashSet::new();
        for i in 0..self.bones.len() {
            visit(
                i,
                &self.bones,
                &name_to_idx,
                &mut visited,
                &mut visiting,
                &mut order,
            );
        }
        order
    }

    pub fn evaluate_rest_matrices(&self) -> HashMap<String, Mat4> {
        self.bones
            .iter()
            .map(|b| {
                (
                    b.name.clone(),
                    if self.imported_inverse_binds.is_empty() {
                        b.rest_matrix()
                    } else {
                        Mat4::IDENTITY
                    },
                )
            })
            .collect()
    }

    /// Returns per-bone skinning delta matrices `pose * rest^-1` in armature space.
    pub fn skinning_matrices(&self) -> HashMap<String, Mat4> {
        let rest = self.evaluate_rest_matrices();
        let pose = self.evaluate_pose_matrices();
        let mut out = HashMap::with_capacity(self.bones.len());
        for b in &self.bones {
            let r_inv = rest
                .get(&b.name)
                .and_then(|m| m.inverse())
                .unwrap_or(Mat4::IDENTITY);
            let r_inv = self
                .imported_inverse_binds
                .get(&b.name)
                .map(|c| Mat4::from_cols(c[0], c[1], c[2], c[3]))
                .unwrap_or(r_inv);
            let p = pose.get(&b.name).copied().unwrap_or(Mat4::IDENTITY);
            out.insert(b.name.clone(), p * r_inv);
        }
        out
    }

    /// Evaluated bone segments (in armature local space) for rendering and viewport display.
    pub fn evaluated_bones(&self) -> Vec<EvaluatedBone> {
        let pose = self.evaluate_pose_matrices();
        self.bones
            .iter()
            .map(|b| {
                let m = pose
                    .get(&b.name)
                    .copied()
                    .unwrap_or_else(|| b.rest_matrix());
                let head = m.transform_point(Vec3::ZERO).to_array();
                let tail = m
                    .transform_point(Vec3::new(0.0, b.length(), 0.0))
                    .to_array();
                EvaluatedBone {
                    name: b.name.clone(),
                    parent: b.parent.clone(),
                    head,
                    tail,
                    matrix: m.cols,
                }
            })
            .collect()
    }
}

/// Computes a 3D rotation matrix rotating unit vector `from` toward `to` scaled by `influence` (0..1).
pub fn rotation_between_vectors(from: Vec3, to: Vec3, influence: f32) -> Mat4 {
    let a = from.normalized_or(Vec3::Y);
    let b = to.normalized_or(a);
    let dot = a.dot(b).clamp(-1.0, 1.0);
    if dot > 0.99999 {
        return Mat4::IDENTITY;
    }
    let (axis, angle) = if dot < -0.99999 {
        let fallback = if a.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
        (
            a.cross(fallback).normalized_or(Vec3::X),
            std::f32::consts::PI,
        )
    } else {
        (a.cross(b).normalized_or(Vec3::X), dot.acos())
    };
    mat4_from_axis_angle(axis, angle * influence.clamp(0.0, 1.0))
}

pub fn mat4_from_axis_angle(axis: Vec3, angle_rad: f32) -> Mat4 {
    let u = axis.normalized_or(Vec3::Z);
    let (s, c) = angle_rad.sin_cos();
    let t = 1.0 - c;
    Mat4::from_cols(
        [
            t * u.x * u.x + c,
            t * u.x * u.y + s * u.z,
            t * u.x * u.z - s * u.y,
            0.0,
        ],
        [
            t * u.x * u.y - s * u.z,
            t * u.y * u.y + c,
            t * u.y * u.z + s * u.x,
            0.0,
        ],
        [
            t * u.x * u.z + s * u.y,
            t * u.y * u.z - s * u.x,
            t * u.z * u.z + c,
            0.0,
        ],
        [0.0, 0.0, 0.0, 1.0],
    )
}

/// Converts XYZ Euler angles in degrees (matching `Mat4::from_euler_xyz_deg`) to a unit quaternion `[x, y, z, w]`.
pub fn euler_xyz_deg_to_quat(deg: [f32; 3]) -> [f32; 4] {
    let m = Mat4::from_euler_xyz_deg(Vec3::from_array(deg));
    mat4_to_quat(&m)
}

/// Extracts a unit quaternion `[x, y, z, w]` from the upper-left 3x3 rotation part of `Mat4`.
pub fn mat4_to_quat(m: &Mat4) -> [f32; 4] {
    let c0 = Vec3::new(m.cols[0][0], m.cols[0][1], m.cols[0][2]).normalized_or(Vec3::X);
    let c1 = Vec3::new(m.cols[1][0], m.cols[1][1], m.cols[1][2]).normalized_or(Vec3::Y);
    let c2 = Vec3::new(m.cols[2][0], m.cols[2][1], m.cols[2][2]).normalized_or(Vec3::Z);

    let m00 = c0.x;
    let m01 = c1.x;
    let m02 = c2.x;
    let m10 = c0.y;
    let m11 = c1.y;
    let m12 = c2.y;
    let m20 = c0.z;
    let m21 = c1.z;
    let m22 = c2.z;

    let trace = m00 + m11 + m22;
    let (x, y, z, w) = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        ((m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s)
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        (0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s)
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        ((m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s)
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        ((m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s)
    };
    let len = (x * x + y * y + z * z + w * w).sqrt();
    if len > 1e-8 {
        [x / len, y / len, z / len, w / len]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// Decomposes a transform matrix into `(translation, rotation_quat_xyzw, scale)`.
pub fn decompose_trs(m: &Mat4) -> ([f32; 3], [f32; 4], [f32; 3]) {
    let t = [m.cols[3][0], m.cols[3][1], m.cols[3][2]];
    let sx = Vec3::new(m.cols[0][0], m.cols[0][1], m.cols[0][2]).length();
    let sy = Vec3::new(m.cols[1][0], m.cols[1][1], m.cols[1][2]).length();
    let sz = Vec3::new(m.cols[2][0], m.cols[2][1], m.cols[2][2]).length();
    let s = [
        if sx > 1e-6 { sx } else { 1.0 },
        if sy > 1e-6 { sy } else { 1.0 },
        if sz > 1e-6 { sz } else { 1.0 },
    ];
    let q = mat4_to_quat(m);
    (t, q, s)
}

#[path = "shape_keys.rs"]
mod shape_keys;
pub use shape_keys::*;

#[path = "skinning.rs"]
mod skinning;
pub use skinning::*;

#[path = "constraints.rs"]
mod constraints;
