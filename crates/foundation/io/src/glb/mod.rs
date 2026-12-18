use animation::rigging::{decompose_trs, mat4_to_quat};
use animation::{AnimationTarget, InterpolationMode};
use assets::material::AlphaMode;
use math::{Mat4, Vec3};
use mesh::modifiers::Modifier;
use scene::{LightKind, ObjectData, Scene};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Converts Blender Z-up `(x, y, z)` to glTF Y-up `(x, z, -y)`.
#[inline]
fn zup_to_yup(p: [f32; 3]) -> [f32; 3] {
    [p[0], p[2], -p[1]]
}

mod animation_tracks;
mod geometry;
mod materials;
mod rigging;
mod scene_nodes;
use geometry::push_f32_accessor;

struct ExportedArmatureInfo {
    arm_root_idx: usize,
    arm_world: Mat4,
    joint_nodes: Vec<usize>,
    rest_inv_mats: Vec<Mat4>,
    imported_bind_space: bool,
}

#[derive(Default)]
struct Writer {
    bin: Vec<u8>,
    mat_index_map: HashMap<String, usize>,
    extensions_used: Vec<String>,
    scene_nodes: Vec<usize>,
    buffer_views: Vec<serde_json::Value>,
    accessors: Vec<serde_json::Value>,
    meshes: Vec<serde_json::Value>,
    nodes: Vec<serde_json::Value>,
    gltf_cameras: Vec<serde_json::Value>,
    gltf_lights: Vec<serde_json::Value>,
    gltf_skins: Vec<serde_json::Value>,
    gltf_materials: Vec<serde_json::Value>,
    gltf_images: Vec<serde_json::Value>,
    gltf_textures: Vec<serde_json::Value>,
    anim_channels: Vec<serde_json::Value>,
    anim_samplers: Vec<serde_json::Value>,
    animations: Vec<serde_json::Value>,
    object_node_map: HashMap<String, usize>,
    node_glb_world: HashMap<String, Mat4>,
    armature_infos: HashMap<String, ExportedArmatureInfo>,
    armature_order: Vec<String>,
    skin_cache: HashMap<(String, [u32; 16]), usize>,
    joint_node_map: HashMap<(String, String), usize>,
    joint_skin_slot: HashMap<(String, String), u16>,
    bone_local_rest_zup: HashMap<(String, String), Mat4>,
}
pub fn export_glb_bytes(scene: &Scene) -> Result<Vec<u8>, String> {
    scene.check_procedural_errors()?;
    let mut out = Writer::default();
    out.materials(scene);
    out.rigging(scene);
    out.scene_nodes(scene);
    if scene.data.animation.clips.is_empty() {
        out.animation_tracks(scene);
        out.finish_animation("SceneAnimation");
    } else {
        let mut clip_scene = Scene::new();
        clip_scene.data = scene.data.clone();
        let tracks = &scene.data.animation.tracks;
        for clip in &scene.data.animation.clips {
            clip_scene.data.animation.tracks = tracks
                .iter()
                .filter_map(|track| {
                    let mut keys: Vec<_> = track
                        .keyframes
                        .iter()
                        .filter(|key| key.frame >= clip.start && key.frame <= clip.end)
                        .cloned()
                        .collect();
                    if keys.is_empty() {
                        return None;
                    }
                    for key in &mut keys {
                        key.frame -= clip.start;
                    }
                    Some(animation::AnimationTrack {
                        target: track.target.clone(),
                        keyframes: keys,
                    })
                })
                .collect();
            out.animation_tracks(&clip_scene);
            out.finish_animation(&clip.name);
        }
    }
    out.finish()
}
impl Writer {
    fn finish_animation(&mut self, name: &str) {
        if self.anim_channels.is_empty() {
            self.anim_samplers.clear();
            return;
        }
        self.animations.push(
            json!({"name": name, "channels": std::mem::take(&mut self.anim_channels),
            "samplers": std::mem::take(&mut self.anim_samplers)}),
        );
    }

    fn finish(mut self) -> Result<Vec<u8>, String> {
        let gltf_samplers = vec![json!({
            "magFilter": 9729,
            "minFilter": 9987,
            "wrapS": 10497,
            "wrapT": 10497
        })];
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }

        let mut gltf_json = json!({
            "asset": {
                "version": "2.0",
                "generator": "meteor"
            },
            "scene": 0,
            "scenes": [{ "nodes": self.scene_nodes }],
            "nodes": self.nodes,
            "meshes": self.meshes,
            "materials": self.gltf_materials,
            "buffers": [{ "byteLength": self.bin.len() }],
            "bufferViews": self.buffer_views,
            "accessors": self.accessors
        });
        if !self.gltf_textures.is_empty() {
            gltf_json["images"] = json!(self.gltf_images);
            gltf_json["textures"] = json!(self.gltf_textures);
            gltf_json["samplers"] = json!(gltf_samplers);
        }
        if !self.gltf_cameras.is_empty() {
            gltf_json["cameras"] = json!(self.gltf_cameras);
        }
        if !self.gltf_skins.is_empty() {
            gltf_json["skins"] = json!(self.gltf_skins);
        }
        if !self.animations.is_empty() {
            gltf_json["animations"] = json!(self.animations);
        }
        if !self.gltf_lights.is_empty() {
            gltf_json["extensions"] = json!({
                "KHR_lights_punctual": {
                    "lights": self.gltf_lights
                }
            });
        }
        if !self.extensions_used.is_empty() {
            self.extensions_used.sort();
            self.extensions_used.dedup();
            gltf_json["extensionsUsed"] = json!(self.extensions_used);
        }

        let mut json_bytes = serde_json::to_vec(&gltf_json).map_err(|e| e.to_string())?;
        while json_bytes.len() % 4 != 0 {
            json_bytes.push(b' ');
        }

        let total_len = 12 + 8 + json_bytes.len() + 8 + self.bin.len();
        let mut out = Vec::with_capacity(total_len);
        // GLB Header
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total_len as u32).to_le_bytes());
        // JSON Chunk
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
        out.extend_from_slice(&json_bytes);
        // BIN Chunk
        out.extend_from_slice(&(self.bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E4942u32.to_le_bytes());
        out.extend_from_slice(&self.bin);
        Ok(out)
    }
}
