//! Named per-vertex and per-face attribute layers stored inside BMesh's copy-on-write storage.

use super::{BMesh, FaceId, VertId};
use math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub const RESERVED_ATTRIBUTE_NAMES: &[&str] = &[
    "position",
    "normal",
    "curvature",
    "mask",
    "material_index",
    "face_group",
];

pub fn is_reserved_attribute(name: &str) -> bool {
    RESERVED_ATTRIBUTE_NAMES.contains(&name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributeDomain {
    Vertex,
    Face,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributeType {
    Float,
    Vector,
    Int,
    Bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum AttributeValue {
    Float(f32),
    Vector([f32; 3]),
    Int(i32),
    Bool(bool),
}

impl AttributeValue {
    pub fn attr_type(&self) -> AttributeType {
        match self {
            Self::Float(_) => AttributeType::Float,
            Self::Vector(_) => AttributeType::Vector,
            Self::Int(_) => AttributeType::Int,
            Self::Bool(_) => AttributeType::Bool,
        }
    }

    pub fn default_for(ty: AttributeType) -> Self {
        match ty {
            AttributeType::Float => Self::Float(0.0),
            AttributeType::Vector => Self::Vector([0.0, 0.0, 0.0]),
            AttributeType::Int => Self::Int(0),
            AttributeType::Bool => Self::Bool(false),
        }
    }

    pub fn is_finite(&self) -> bool {
        match self {
            Self::Float(v) => v.is_finite(),
            Self::Vector(v) => v.iter().all(|c| c.is_finite()),
            Self::Int(_) | Self::Bool(_) => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "values", rename_all = "snake_case")]
pub enum AttributeData {
    Float(Vec<f32>),
    Vector(Vec<[f32; 3]>),
    Int(Vec<i32>),
    Bool(Vec<bool>),
}

impl AttributeData {
    pub fn new_default(ty: AttributeType, len: usize) -> Self {
        match ty {
            AttributeType::Float => Self::Float(vec![0.0; len]),
            AttributeType::Vector => Self::Vector(vec![[0.0; 3]; len]),
            AttributeType::Int => Self::Int(vec![0; len]),
            AttributeType::Bool => Self::Bool(vec![false; len]),
        }
    }

    pub fn attr_type(&self) -> AttributeType {
        match self {
            Self::Float(_) => AttributeType::Float,
            Self::Vector(_) => AttributeType::Vector,
            Self::Int(_) => AttributeType::Int,
            Self::Bool(_) => AttributeType::Bool,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Float(v) => v.len(),
            Self::Vector(v) => v.len(),
            Self::Int(v) => v.len(),
            Self::Bool(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn ensure_len(&mut self, len: usize) {
        match self {
            Self::Float(v) if v.len() < len => v.resize(len, 0.0),
            Self::Vector(v) if v.len() < len => v.resize(len, [0.0; 3]),
            Self::Int(v) if v.len() < len => v.resize(len, 0),
            Self::Bool(v) if v.len() < len => v.resize(len, false),
            _ => {}
        }
    }

    pub fn get(&self, idx: usize) -> AttributeValue {
        match self {
            Self::Float(v) => AttributeValue::Float(v.get(idx).copied().unwrap_or(0.0)),
            Self::Vector(v) => AttributeValue::Vector(v.get(idx).copied().unwrap_or([0.0; 3])),
            Self::Int(v) => AttributeValue::Int(v.get(idx).copied().unwrap_or(0)),
            Self::Bool(v) => AttributeValue::Bool(v.get(idx).copied().unwrap_or(false)),
        }
    }

    pub fn set(&mut self, idx: usize, val: AttributeValue) -> Result<(), String> {
        self.ensure_len(idx + 1);
        match (self, val) {
            (Self::Float(v), AttributeValue::Float(x)) => {
                if !x.is_finite() {
                    return Err("Attribute float value must be finite".into());
                }
                v[idx] = x;
                Ok(())
            }
            (Self::Vector(v), AttributeValue::Vector(x)) => {
                if !x.iter().all(|c| c.is_finite()) {
                    return Err("Attribute vector value must be finite".into());
                }
                v[idx] = x;
                Ok(())
            }
            (Self::Int(v), AttributeValue::Int(x)) => {
                v[idx] = x;
                Ok(())
            }
            (Self::Bool(v), AttributeValue::Bool(x)) => {
                v[idx] = x;
                Ok(())
            }
            (this, other) => Err(format!(
                "Attribute type mismatch: layer is {:?}, value is {:?}",
                this.attr_type(),
                other.attr_type()
            )),
        }
    }

    pub fn set_lerp(&mut self, dst: usize, a: usize, b: usize, t: f32) {
        self.ensure_len(dst.max(a).max(b) + 1);
        match self {
            Self::Float(v) => {
                v[dst] = v[a] + (v[b] - v[a]) * t;
            }
            Self::Vector(v) => {
                let va = v[a];
                let vb = v[b];
                v[dst] = [
                    va[0] + (vb[0] - va[0]) * t,
                    va[1] + (vb[1] - va[1]) * t,
                    va[2] + (vb[2] - va[2]) * t,
                ];
            }
            Self::Int(v) => {
                // Deterministic parent for discrete values
                v[dst] = if t <= 0.5 { v[a] } else { v[b] };
            }
            Self::Bool(v) => {
                v[dst] = if t <= 0.5 { v[a] } else { v[b] };
            }
        }
    }

    pub fn copy_slot(&mut self, dst: usize, src: usize) {
        self.ensure_len(dst.max(src) + 1);
        match self {
            Self::Float(v) => v[dst] = v[src],
            Self::Vector(v) => v[dst] = v[src],
            Self::Int(v) => v[dst] = v[src],
            Self::Bool(v) => v[dst] = v[src],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributeLayer {
    pub domain: AttributeDomain,
    pub data: AttributeData,
}

impl AttributeLayer {
    pub fn attr_type(&self) -> AttributeType {
        self.data.attr_type()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AttributeStore {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vertex: BTreeMap<String, AttributeData>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub face: BTreeMap<String, AttributeData>,
}

impl AttributeStore {
    pub fn is_empty(&self) -> bool {
        self.vertex.is_empty() && self.face.is_empty()
    }

    pub fn map_for(&self, domain: AttributeDomain) -> &BTreeMap<String, AttributeData> {
        match domain {
            AttributeDomain::Vertex => &self.vertex,
            AttributeDomain::Face => &self.face,
        }
    }

    pub fn map_for_mut(&mut self, domain: AttributeDomain) -> &mut BTreeMap<String, AttributeData> {
        match domain {
            AttributeDomain::Vertex => &mut self.vertex,
            AttributeDomain::Face => &mut self.face,
        }
    }

    pub fn on_vert_allocated(&mut self, idx: usize) {
        for layer in self.vertex.values_mut() {
            layer.ensure_len(idx + 1);
            let def = AttributeValue::default_for(layer.attr_type());
            let _ = layer.set(idx, def);
        }
    }

    pub fn on_face_allocated(&mut self, idx: usize) {
        for layer in self.face.values_mut() {
            layer.ensure_len(idx + 1);
            let def = AttributeValue::default_for(layer.attr_type());
            let _ = layer.set(idx, def);
        }
    }

    pub fn on_vert_split_lerp(&mut self, dst: usize, a: usize, b: usize, t: f32) {
        for layer in self.vertex.values_mut() {
            layer.set_lerp(dst, a, b, t);
        }
    }
}

impl BMesh {
    pub fn set_vertex_attribute(
        &mut self,
        name: &str,
        vid: VertId,
        val: AttributeValue,
    ) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("Attribute name cannot be empty".into());
        }
        if is_reserved_attribute(name) {
            return Err(format!("Attribute name '{name}' is reserved for built-ins"));
        }
        if !val.is_finite() {
            return Err("Attribute value must be finite".into());
        }
        let n_verts = self.verts.len();
        let layer = self
            .attributes
            .vertex
            .entry(name.to_string())
            .or_insert_with(|| AttributeData::new_default(val.attr_type(), n_verts));
        layer.set(vid.0 as usize, val)
    }

    pub fn set_face_attribute(
        &mut self,
        name: &str,
        fid: FaceId,
        val: AttributeValue,
    ) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("Attribute name cannot be empty".into());
        }
        if is_reserved_attribute(name) {
            return Err(format!("Attribute name '{name}' is reserved for built-ins"));
        }
        if !val.is_finite() {
            return Err("Attribute value must be finite".into());
        }
        let n_faces = self.faces.len();
        let layer = self
            .attributes
            .face
            .entry(name.to_string())
            .or_insert_with(|| AttributeData::new_default(val.attr_type(), n_faces));
        layer.set(fid.0 as usize, val)
    }

    pub fn store_attribute_layer(
        &mut self,
        name: &str,
        domain: AttributeDomain,
        data: AttributeData,
    ) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("Attribute name cannot be empty".into());
        }
        if is_reserved_attribute(name) {
            return Err(format!("Attribute name '{name}' is reserved for built-ins"));
        }
        let expected = match domain {
            AttributeDomain::Vertex => self.verts.len(),
            AttributeDomain::Face => self.faces.len(),
        };
        let mut data = data;
        data.ensure_len(expected);
        self.attributes
            .map_for_mut(domain)
            .insert(name.to_string(), data);
        Ok(())
    }

    pub fn get_attribute(&self, name: &str, domain: AttributeDomain) -> Option<&AttributeData> {
        self.attributes.map_for(domain).get(name)
    }

    /// Explicit domain conversion: averages vertex values onto faces (continuous) or selects first vertex (discrete).
    pub fn convert_vertex_attr_to_face(&self, data: &AttributeData) -> AttributeData {
        let n_faces = self.faces.len();
        let mut out = AttributeData::new_default(data.attr_type(), n_faces);
        for fid in self.face_ids() {
            let f_verts = self.face_verts(fid);
            if f_verts.is_empty() {
                continue;
            }
            let idx = fid.0 as usize;
            match (&mut out, data) {
                (AttributeData::Float(dst), AttributeData::Float(src)) => {
                    let sum: f32 = f_verts
                        .iter()
                        .map(|v| src.get(v.0 as usize).copied().unwrap_or(0.0))
                        .sum();
                    dst[idx] = sum / f_verts.len() as f32;
                }
                (AttributeData::Vector(dst), AttributeData::Vector(src)) => {
                    let mut sum = [0.0f32; 3];
                    for v in &f_verts {
                        let s = src.get(v.0 as usize).copied().unwrap_or([0.0; 3]);
                        sum[0] += s[0];
                        sum[1] += s[1];
                        sum[2] += s[2];
                    }
                    let inv = 1.0 / f_verts.len() as f32;
                    dst[idx] = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
                }
                (AttributeData::Int(dst), AttributeData::Int(src)) => {
                    dst[idx] = src.get(f_verts[0].0 as usize).copied().unwrap_or(0);
                }
                (AttributeData::Bool(dst), AttributeData::Bool(src)) => {
                    dst[idx] = src.get(f_verts[0].0 as usize).copied().unwrap_or(false);
                }
                _ => {}
            }
        }
        out
    }

    /// Explicit domain conversion: area-weighted average of incident faces onto vertices (continuous)
    /// or deterministic lowest-FaceId value (discrete).
    pub fn convert_face_attr_to_vertex(&self, data: &AttributeData) -> AttributeData {
        let n_verts = self.verts.len();
        let mut out = AttributeData::new_default(data.attr_type(), n_verts);
        let mut weights = vec![0.0f32; n_verts];
        let mut assigned = vec![false; n_verts];
        for fid in self.face_ids() {
            let f_verts = self.face_verts(fid);
            if f_verts.len() < 3 {
                continue;
            }
            let pts: Vec<Vec3> = f_verts
                .iter()
                .filter_map(|&v| self.vert(v).map(|bmv| bmv.pos))
                .collect();
            let mut area = 0.0f32;
            for i in 1..pts.len().saturating_sub(1) {
                area += (pts[i] - pts[0]).cross(pts[i + 1] - pts[0]).length() * 0.5;
            }
            let w = area.max(1e-6);
            let fidx = fid.0 as usize;
            for v in &f_verts {
                let vi = v.0 as usize;
                match (&mut out, data) {
                    (AttributeData::Float(dst), AttributeData::Float(src)) => {
                        dst[vi] += src.get(fidx).copied().unwrap_or(0.0) * w;
                        weights[vi] += w;
                    }
                    (AttributeData::Vector(dst), AttributeData::Vector(src)) => {
                        let s = src.get(fidx).copied().unwrap_or([0.0; 3]);
                        dst[vi][0] += s[0] * w;
                        dst[vi][1] += s[1] * w;
                        dst[vi][2] += s[2] * w;
                        weights[vi] += w;
                    }
                    (AttributeData::Int(dst), AttributeData::Int(src)) => {
                        if !assigned[vi] {
                            dst[vi] = src.get(fidx).copied().unwrap_or(0);
                            assigned[vi] = true;
                        }
                    }
                    (AttributeData::Bool(dst), AttributeData::Bool(src)) => {
                        if !assigned[vi] {
                            dst[vi] = src.get(fidx).copied().unwrap_or(false);
                            assigned[vi] = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        match &mut out {
            AttributeData::Float(dst) => {
                for (v, &w) in dst.iter_mut().zip(&weights) {
                    if w > 0.0 {
                        *v /= w;
                    }
                }
            }
            AttributeData::Vector(dst) => {
                for (v, &w) in dst.iter_mut().zip(&weights) {
                    if w > 0.0 {
                        v[0] /= w;
                        v[1] /= w;
                        v[2] /= w;
                    }
                }
            }
            _ => {}
        }
        out
    }

    /// Joins `other` into `self`, remapping vertex/face IDs, preserving UVs and `has_uv`,
    /// propagating compatible named attribute layers, filling absent layers with defaults,
    /// and rejecting same-name/same-domain type conflicts.
    /// Returns true if the face has explicitly authored UVs (`has_uv`) OR legacy nonzero UV coordinates.
    pub fn face_has_valid_uvs(&self, fid: FaceId) -> bool {
        let Some(f) = self.face(fid) else {
            return false;
        };
        if f.loops.is_empty() {
            return false;
        }
        let explicit = f
            .loops
            .iter()
            .all(|&lid| self.loop_data(lid).is_some_and(|l| l.has_uv));
        if explicit {
            return true;
        }
        f.loops.iter().any(|&lid| {
            self.loop_data(lid)
                .is_some_and(|l| l.uv.x.abs() > 1e-7 || l.uv.y.abs() > 1e-7)
        })
    }

    pub fn append_bmesh_with_attributes(
        &mut self,
        other: &BMesh,
        material_remap: Option<&[usize]>,
    ) -> Result<(), String> {
        // Validate attribute type compatibility up front before mutating self.
        for (name, other_layer) in &other.attributes.vertex {
            if let Some(self_layer) = self.attributes.vertex.get(name) {
                if self_layer.attr_type() != other_layer.attr_type() {
                    return Err(format!(
                        "Vertex attribute '{name}' type conflict during join: {:?} vs {:?}",
                        self_layer.attr_type(),
                        other_layer.attr_type()
                    ));
                }
            }
        }
        for (name, other_layer) in &other.attributes.face {
            if let Some(self_layer) = self.attributes.face.get(name) {
                if self_layer.attr_type() != other_layer.attr_type() {
                    return Err(format!(
                        "Face attribute '{name}' type conflict during join: {:?} vs {:?}",
                        self_layer.attr_type(),
                        other_layer.attr_type()
                    ));
                }
            }
        }

        // Ensure self has all layers present in other (pre-filled with defaults for existing elements).
        let self_vert_len = self.verts.len();
        let self_face_len = self.faces.len();
        for (name, other_layer) in &other.attributes.vertex {
            self.attributes
                .vertex
                .entry(name.clone())
                .or_insert_with(|| {
                    AttributeData::new_default(other_layer.attr_type(), self_vert_len)
                });
        }
        for (name, other_layer) in &other.attributes.face {
            self.attributes.face.entry(name.clone()).or_insert_with(|| {
                AttributeData::new_default(other_layer.attr_type(), self_face_len)
            });
        }

        let mut vert_map: HashMap<VertId, VertId> = HashMap::with_capacity(other.verts.len());
        for vid in other.vert_ids() {
            let Some(v) = other.vert(vid) else { continue };
            let new_vid = self.add_vert(v.pos);
            if let Some(nv) = self.vert_mut(new_vid) {
                nv.normal = v.normal;
                nv.mask = v.mask;
            }
            for (name, other_layer) in &other.attributes.vertex {
                let val = other_layer.get(vid.0 as usize);
                if let Some(dst) = self.attributes.vertex.get_mut(name) {
                    let _ = dst.set(new_vid.0 as usize, val);
                }
            }
            vert_map.insert(vid, new_vid);
        }

        for fid in other.face_ids() {
            let Some(f) = other.face(fid) else { continue };
            let old_verts = other.face_verts(fid);
            let new_verts: Vec<VertId> = old_verts
                .iter()
                .filter_map(|v| vert_map.get(v).copied())
                .collect();
            if new_verts.len() < 3 {
                continue;
            }
            let f_uvs: Vec<Vec2> = other.face_uvs(fid);
            let has_uv = other.face_has_valid_uvs(fid);
            let mat_idx = material_remap
                .and_then(|m| m.get(f.material_index).copied())
                .unwrap_or(f.material_index);
            if let Ok(new_fid) = self.add_face_with_optional_uvs(
                &new_verts,
                has_uv.then_some(f_uvs.as_slice()),
                mat_idx,
                f.smooth,
            ) {
                if let Some(nf) = self.face_mut(new_fid) {
                    nf.face_group = f.face_group.clone();
                }
                for (name, other_layer) in &other.attributes.face {
                    let val = other_layer.get(fid.0 as usize);
                    if let Some(dst) = self.attributes.face.get_mut(name) {
                        let _ = dst.set(new_fid.0 as usize, val);
                    }
                }
            }
        }
        Ok(())
    }
}
