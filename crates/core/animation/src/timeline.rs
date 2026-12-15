use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InterpolationMode {
    Constant,
    #[default]
    Linear,
    Bezier,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnimationTarget {
    ObjectLocation { object: String },
    ObjectRotation { object: String },
    ObjectScale { object: String },
    BoneLocation { armature: String, bone: String },
    BoneRotation { armature: String, bone: String },
    BoneScale { armature: String, bone: String },
    ShapeKeyValue { object: String, shape_key: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Keyframe {
    pub frame: f32,
    pub value: Vec<f32>,
    #[serde(default)]
    pub interpolation: InterpolationMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimationTrack {
    pub target: AnimationTarget,
    pub keyframes: Vec<Keyframe>,
}

impl AnimationTrack {
    pub fn insert_keyframe(
        &mut self,
        frame: f32,
        value: Vec<f32>,
        interpolation: InterpolationMode,
    ) {
        if let Some(existing) = self
            .keyframes
            .iter_mut()
            .find(|k| (k.frame - frame).abs() < 1e-3)
        {
            existing.value = value;
            existing.interpolation = interpolation;
        } else {
            self.keyframes.push(Keyframe {
                frame,
                value,
                interpolation,
            });
            self.keyframes.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        }
    }

    pub fn delete_keyframe(&mut self, frame: f32) -> bool {
        let before = self.keyframes.len();
        self.keyframes.retain(|k| (k.frame - frame).abs() >= 1e-3);
        self.keyframes.len() != before
    }

    /// Evaluates the track at `frame` using Constant, Linear, or smooth cubic Hermite/Bezier interpolation.
    pub fn evaluate(&self, frame: f32) -> Option<Vec<f32>> {
        if self.keyframes.is_empty() {
            return None;
        }
        if self.keyframes.len() == 1 || frame <= self.keyframes[0].frame {
            return Some(self.keyframes[0].value.clone());
        }
        let last = self.keyframes.len() - 1;
        if frame >= self.keyframes[last].frame {
            return Some(self.keyframes[last].value.clone());
        }

        // Locate the last segment whose start keyframe is <= `frame` so exact keyframe
        // boundaries evaluate using the keyframe starting at that frame (critical for Constant).
        let mut seg = 0usize;
        for i in 0..last {
            if frame >= self.keyframes[i].frame {
                seg = i;
            } else {
                break;
            }
        }
        let k0 = &self.keyframes[seg];
        let k1 = &self.keyframes[seg + 1];
        let dt = (k1.frame - k0.frame).max(1e-6);
        let t = ((frame - k0.frame) / dt).clamp(0.0, 1.0);
        let dims = k0.value.len().min(k1.value.len());
        let mut out = Vec::with_capacity(dims);

        match k0.interpolation {
            InterpolationMode::Constant => {
                out.extend_from_slice(&k0.value[..dims]);
            }
            InterpolationMode::Linear => {
                for d in 0..dims {
                    out.push(k0.value[d] + (k1.value[d] - k0.value[d]) * t);
                }
            }
            InterpolationMode::Bezier => {
                // Smooth Catmull-Rom / cubic Hermite interpolation with zero-overshoot endpoints
                let prev = if seg > 0 {
                    Some(&self.keyframes[seg - 1])
                } else {
                    None
                };
                let next = if seg + 2 <= last {
                    Some(&self.keyframes[seg + 2])
                } else {
                    None
                };
                let t2 = t * t;
                let t3 = t2 * t;
                let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
                let h10 = t3 - 2.0 * t2 + t;
                let h01 = -2.0 * t3 + 3.0 * t2;
                let h11 = t3 - t2;

                for d in 0..dims {
                    let p0 = k0.value[d];
                    let p1 = k1.value[d];
                    let m0 = match prev {
                        Some(kp) if kp.value.len() > d => {
                            let span = (k1.frame - kp.frame).max(1e-6);
                            ((p1 - kp.value[d]) / span) * dt
                        }
                        _ => 0.0,
                    };
                    let m1 = match next {
                        Some(kn) if kn.value.len() > d => {
                            let span = (kn.frame - k0.frame).max(1e-6);
                            ((kn.value[d] - p0) / span) * dt
                        }
                        _ => 0.0,
                    };
                    out.push(h00 * p0 + h10 * m0 + h01 * p1 + h11 * m1);
                }
            }
        }
        Some(out)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimationClip {
    pub name: String,
    pub start: f32,
    pub end: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimationData {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<AnimationClip>,
    #[serde(default = "default_frame_start")]
    pub current_frame: f32,
    #[serde(default = "default_frame_start")]
    pub frame_start: f32,
    #[serde(default = "default_frame_end")]
    pub frame_end: f32,
    #[serde(default = "default_fps")]
    pub fps: f32,
    #[serde(default)]
    pub tracks: Vec<AnimationTrack>,
}

fn default_frame_start() -> f32 {
    1.0
}
fn default_frame_end() -> f32 {
    60.0
}
fn default_fps() -> f32 {
    24.0
}

impl Default for AnimationData {
    fn default() -> Self {
        Self {
            current_frame: 1.0,
            frame_start: 1.0,
            frame_end: 60.0,
            fps: 24.0,
            tracks: Vec::new(),
            clips: Vec::new(),
        }
    }
}

impl AnimationData {
    pub fn insert_keyframe(
        &mut self,
        target: AnimationTarget,
        frame: f32,
        value: Vec<f32>,
        interpolation: InterpolationMode,
    ) {
        if let Some(track) = self.tracks.iter_mut().find(|t| t.target == target) {
            track.insert_keyframe(frame, value, interpolation);
        } else {
            let mut track = AnimationTrack {
                target,
                keyframes: Vec::new(),
            };
            track.insert_keyframe(frame, value, interpolation);
            self.tracks.push(track);
        }
    }

    pub fn delete_keyframe(&mut self, target: &AnimationTarget, frame: f32) -> bool {
        let mut removed = false;
        if let Some(track) = self.tracks.iter_mut().find(|t| &t.target == target) {
            removed = track.delete_keyframe(frame);
        }
        self.tracks.retain(|t| !t.keyframes.is_empty());
        removed
    }
}
