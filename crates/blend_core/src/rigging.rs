use crate::bmesh::BMesh;
use crate::math::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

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
    pub fn new(name: impl Into<String>, head: [f32; 3], tail: [f32; 3], parent: Option<String>) -> Self {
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
        let ref_up = if y_axis.z.abs() < 0.98 { Vec3::Z } else { Vec3::X };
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
}

impl Armature {
    pub fn new(bones: Vec<Bone>) -> Self {
        Self { bones }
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
            visit(i, &self.bones, &name_to_idx, &mut visited, &mut visiting, &mut order);
        }
        order
    }

    pub fn evaluate_rest_matrices(&self) -> HashMap<String, Mat4> {
        self.bones
            .iter()
            .map(|b| (b.name.clone(), b.rest_matrix()))
            .collect()
    }

    /// Evaluates posed bone matrices in armature space, applying FK hierarchy,
    /// rotation constraints (CopyRotation, LimitRotation, TrackTo), and iterative CCD IK.
    pub fn evaluate_pose_matrices(&self) -> HashMap<String, Mat4> {
        let rest = self.evaluate_rest_matrices();
        let order = self.topological_order();
        let mut pose: HashMap<String, Mat4> = HashMap::with_capacity(self.bones.len());
        let mut effective_rot: HashMap<String, [f32; 3]> = HashMap::with_capacity(self.bones.len());

        // Pass 1: FK propagation + CopyRotation / LimitRotation / TrackTo
        for &idx in &order {
            let bone = &self.bones[idx];
            let mut rot = bone.pose_rotation_deg;
            for c in &bone.constraints {
                match c {
                    BoneConstraint::CopyRotation {
                        target_bone,
                        influence,
                        enabled: true,
                    } => {
                        let inf = influence.clamp(0.0, 1.0);
                        let src = effective_rot
                            .get(target_bone)
                            .copied()
                            .or_else(|| self.find_bone(target_bone).map(|b| b.pose_rotation_deg))
                            .unwrap_or([0.0, 0.0, 0.0]);
                        for k in 0..3 {
                            rot[k] = rot[k] * (1.0 - inf) + src[k] * inf;
                        }
                    }
                    BoneConstraint::LimitRotation {
                        min_deg,
                        max_deg,
                        enabled: true,
                    } => {
                        for k in 0..3 {
                            rot[k] = rot[k].clamp(min_deg[k], max_deg[k]);
                        }
                    }
                    _ => {}
                }
            }
            effective_rot.insert(bone.name.clone(), rot);

            let rest_m = rest[&bone.name];
            let (parent_rest_inv, parent_pose) = match &bone.parent {
                Some(p) => {
                    let pr = rest.get(p).copied().unwrap_or(Mat4::IDENTITY);
                    let pp = pose.get(p).copied().unwrap_or(Mat4::IDENTITY);
                    (pr.inverse().unwrap_or(Mat4::IDENTITY), pp)
                }
                None => (Mat4::IDENTITY, Mat4::IDENTITY),
            };
            let local_rest = parent_rest_inv * rest_m;
            let mut world_m = parent_pose * local_rest * bone.local_pose_matrix(Some(rot));

            // Optional TrackTo constraint: orient local +Y toward target
            for c in &bone.constraints {
                if let BoneConstraint::TrackTo {
                    target,
                    influence,
                    enabled: true,
                } = c
                {
                    let inf = influence.clamp(0.0, 1.0);
                    let origin = world_m.transform_point(Vec3::ZERO);
                    let cur_y = world_m.transform_vector(Vec3::Y).normalized_or(Vec3::Y);
                    let desired = (Vec3::from_array(*target) - origin).normalized_or(cur_y);
                    let delta = rotation_between_vectors(cur_y, desired, inf);
                    let pivot = Mat4::translation(origin);
                    let inv_pivot = Mat4::translation(-origin);
                    world_m = pivot * delta * inv_pivot * world_m;
                }
            }

            pose.insert(bone.name.clone(), world_m);
        }

        // Pass 2: Iterative CCD Inverse Kinematics for any enabled IK constraints
        for &idx in &order {
            let end_bone = &self.bones[idx];
            for c in &end_bone.constraints {
                let BoneConstraint::Ik {
                    target,
                    chain_length,
                    iterations,
                    pole_target,
                    enabled: true,
                } = c
                else {
                    continue;
                };
                let chain_len = (*chain_length).clamp(1, 32);
                let iters = (*iterations).clamp(1, 128);
                let target_pos = Vec3::from_array(*target);

                // Collect bone chain from end effector up to root of chain
                let mut chain: Vec<String> = Vec::with_capacity(chain_len);
                let mut cur_name = Some(end_bone.name.clone());
                while let Some(cname) = cur_name {
                    chain.push(cname.clone());
                    if chain.len() >= chain_len {
                        break;
                    }
                    cur_name = self.find_bone(&cname).and_then(|b| b.parent.clone());
                }
                if chain.is_empty() {
                    continue;
                }
                // Precompute descendants of each bone in the chain (for propagation)
                let end_len = end_bone.length();

                for _ in 0..iters {
                    let end_mat = pose[&chain[0]];
                    let eff_pos = end_mat.transform_point(Vec3::new(0.0, end_len, 0.0));
                    if (target_pos - eff_pos).length() < 1e-4 {
                        break;
                    }
                    for bone_name in &chain {
                        let b_mat = pose[bone_name];
                        let joint_pos = b_mat.transform_point(Vec3::ZERO);
                        let cur_eff = pose[&chain[0]].transform_point(Vec3::new(0.0, end_len, 0.0));
                        let to_eff = (cur_eff - joint_pos).normalized_or(Vec3::Y);
                        let to_tgt = (target_pos - joint_pos).normalized_or(to_eff);
                        let rot_m = rotation_between_vectors(to_eff, to_tgt, 1.0);
                        let pivot_xf = Mat4::translation(joint_pos) * rot_m * Mat4::translation(-joint_pos);

                        // Apply pivot_xf to `bone_name` and all of its descendants in `pose`
                        for &cand_idx in &order {
                            let cand = &self.bones[cand_idx];
                            if cand.name == *bone_name || self.is_descendant(&cand.name, bone_name) {
                                if let Some(m) = pose.get_mut(&cand.name) {
                                    *m = pivot_xf * *m;
                                }
                            }
                        }
                    }
                }

                // Optional pole target twist for 2+ bone chain
                if let (Some(pole), true) = (pole_target, chain.len() >= 2) {
                    let root_name = chain.last().unwrap();
                    let mid_name = &chain[chain.len() - 2];
                    let root_pos = pose[root_name].transform_point(Vec3::ZERO);
                    let mid_pos = pose[mid_name].transform_point(Vec3::ZERO);
                    let eff_pos = pose[&chain[0]].transform_point(Vec3::new(0.0, end_len, 0.0));
                    let axis = (eff_pos - root_pos).normalized_or(Vec3::Z);
                    let cur_bend = (mid_pos - root_pos) - axis * (mid_pos - root_pos).dot(axis);
                    let pole_vec = Vec3::from_array(*pole) - root_pos;
                    let tgt_bend = pole_vec - axis * pole_vec.dot(axis);
                    if cur_bend.length() > 1e-4 && tgt_bend.length() > 1e-4 {
                        let twist = rotation_between_vectors(
                            cur_bend.normalized(),
                            tgt_bend.normalized(),
                            1.0,
                        );
                        let pivot_xf =
                            Mat4::translation(root_pos) * twist * Mat4::translation(-root_pos);
                        for &cand_idx in &order {
                            let cand = &self.bones[cand_idx];
                            if cand.name == *root_name || self.is_descendant(&cand.name, root_name) {
                                if let Some(m) = pose.get_mut(&cand.name) {
                                    *m = pivot_xf * *m;
                                }
                            }
                        }
                    }
                }
            }
        }

        pose
    }

    fn is_descendant(&self, candidate: &str, ancestor: &str) -> bool {
        let mut cur = self.find_bone(candidate).and_then(|b| b.parent.as_deref());
        let mut guard = 0;
        while let Some(p) = cur {
            if p == ancestor {
                return true;
            }
            guard += 1;
            if guard > self.bones.len() + 1 {
                break;
            }
            cur = self.find_bone(p).and_then(|b| b.parent.as_deref());
        }
        false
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
                let m = pose.get(&b.name).copied().unwrap_or_else(|| b.rest_matrix());
                let head = m.transform_point(Vec3::ZERO).to_array();
                let tail = m.transform_point(Vec3::new(0.0, b.length(), 0.0)).to_array();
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
        (a.cross(fallback).normalized_or(Vec3::X), std::f32::consts::PI)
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
        (
            (m21 - m12) / s,
            (m02 - m20) / s,
            (m10 - m01) / s,
            0.25 * s,
        )
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        (
            0.25 * s,
            (m01 + m10) / s,
            (m02 + m20) / s,
            (m21 - m12) / s,
        )
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        (
            (m01 + m10) / s,
            0.25 * s,
            (m12 + m21) / s,
            (m02 - m20) / s,
        )
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        (
            (m02 + m20) / s,
            (m12 + m21) / s,
            0.25 * s,
            (m10 - m01) / s,
        )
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

// ============================================================================
// Shape Keys / Blendshapes
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShapeKey {
    pub name: String,
    #[serde(default)]
    pub value: f32,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "default_one")]
    pub max: f32,
    /// Per-vertex position offsets keyed by `VertId.0`.
    #[serde(default)]
    pub deltas: BTreeMap<u32, [f32; 3]>,
}

impl ShapeKey {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: 0.0,
            min: 0.0,
            max: 1.0,
            deltas: BTreeMap::new(),
        }
    }
}

pub fn apply_shape_keys(mesh: &mut BMesh) {
    if mesh.shape_keys.is_empty() {
        return;
    }
    let mut changed = false;
    for sk in &mesh.shape_keys {
        let w = sk.value.clamp(sk.min, sk.max);
        if w.abs() <= 1e-6 {
            continue;
        }
        for (&vid_raw, &delta) in &sk.deltas {
            if let Some(Some(v)) = mesh.verts.get_mut(vid_raw as usize) {
                v.pos.x += delta[0] * w;
                v.pos.y += delta[1] * w;
                v.pos.z += delta[2] * w;
                changed = true;
            }
        }
    }
    if changed {
        mesh.recompute_normals();
    }
}

// ============================================================================
// Vertex Weighting & Linear Blend Skinning
// ============================================================================

fn point_to_segment_distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 1e-8 {
        return (p - a).length();
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = a + ab * t;
    (p - proj).length()
}

/// Automatically computes normalized per-vertex bone weights based on inverse distance
/// to each bone's rest-pose `[head, tail]` segment.
pub fn auto_weight_mesh(
    mesh: &mut BMesh,
    mesh_world: &Mat4,
    armature: &Armature,
    armature_world: &Mat4,
    max_influences: usize,
    falloff_power: f32,
) -> usize {
    if armature.bones.is_empty() {
        return 0;
    }
    let arm_inv = armature_world.inverse().unwrap_or(Mat4::IDENTITY);
    let mesh_to_arm = arm_inv * *mesh_world;
    let max_inf = max_influences.clamp(1, 8);
    let power = falloff_power.clamp(1.0, 8.0);
    let mut weighted_verts = 0usize;

    for v in mesh.verts.iter_mut().flatten() {
        let p_arm = mesh_to_arm.transform_point(v.pos);
        let mut scores: Vec<(&str, f32)> = Vec::with_capacity(armature.bones.len());
        for b in &armature.bones {
            let d = point_to_segment_distance(
                p_arm,
                Vec3::from_array(b.head),
                Vec3::from_array(b.tail),
            );
            let w = 1.0 / (d + 0.02).powf(power);
            scores.push((b.name.as_str(), w));
        }
        scores.sort_by(|a, b| b.1.total_cmp(&a.1));
        scores.truncate(max_inf);
        let sum: f32 = scores.iter().map(|(_, w)| *w).sum();
        v.weights.clear();
        if sum > 1e-8 {
            for (bname, w) in scores {
                let nw = w / sum;
                if nw > 1e-4 {
                    v.weights.insert(bname.to_string(), nw);
                }
            }
            weighted_verts += 1;
        }
    }
    weighted_verts
}

/// Applies Linear Blend Skinning (LBS) to `mesh` in its local space using `armature`.
pub fn apply_armature_skinning(
    mesh: &mut BMesh,
    mesh_world: &Mat4,
    armature: &Armature,
    armature_world: &Mat4,
) {
    if armature.bones.is_empty() {
        return;
    }
    let skin_mats = armature.skinning_matrices();
    let arm_inv = armature_world.inverse().unwrap_or(Mat4::IDENTITY);
    let mesh_inv = mesh_world.inverse().unwrap_or(Mat4::IDENTITY);
    let mesh_to_arm = arm_inv * *mesh_world;
    let arm_to_mesh = mesh_inv * *armature_world;

    let mut changed = false;
    for v in mesh.verts.iter_mut().flatten() {
        if v.weights.is_empty() {
            continue;
        }
        let p_arm = mesh_to_arm.transform_point(v.pos);
        let mut acc = Vec3::ZERO;
        let mut w_sum = 0.0f32;
        for (bname, &w) in &v.weights {
            if w <= 1e-6 {
                continue;
            }
            if let Some(skin_m) = skin_mats.get(bname) {
                acc += skin_m.transform_point(p_arm) * w;
                w_sum += w;
            }
        }
        if w_sum > 1e-6 {
            let blended = acc * (1.0 / w_sum);
            v.pos = arm_to_mesh.transform_point(blended);
            changed = true;
        }
    }
    if changed {
        mesh.recompute_normals();
    }
}
