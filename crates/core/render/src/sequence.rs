//! Animation and turntable sequence planning, deterministic per-frame seeds,
//! camera orbit math, and sequence manifest types.

use crate::passes::{CameraManifest, ObjectIdEntry, PassFileDescriptor, MANIFEST_SCHEMA_VERSION};
use crate::renderer::viewport::scene_world_aabb;
use crate::renderer::{CameraView, PathTraceBackend, PathTraceOptions, RenderOptions, ShadingMode};
use assets::hdr::RenderPass;
use math::{Aabb, Vec3};
use scene::Scene;
use serde::{Deserialize, Serialize};

pub const MAX_SEQUENCE_FRAMES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SequenceMode {
    #[default]
    Animation,
    Turntable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SequenceOutputKind {
    Frames,
    Sheet,
    Gif,
    Mp4,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceRequest {
    #[serde(default)]
    pub mode: SequenceMode,
    #[serde(default = "default_engine")]
    pub engine: String,
    #[serde(default = "default_width")]
    pub width: usize,
    #[serde(default = "default_height")]
    pub height: usize,
    #[serde(default)]
    pub view: Option<CameraView>,
    #[serde(default)]
    pub camera_object: Option<String>,
    #[serde(default)]
    pub shading: Option<ShadingMode>,
    #[serde(default)]
    pub passes: Option<Vec<RenderPass>>,
    #[serde(default = "default_outputs")]
    pub outputs: Vec<SequenceOutputKind>,
    #[serde(default)]
    pub output_dir: Option<String>,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub seed: u32,
    #[serde(default = "default_samples")]
    pub samples: u32,
    #[serde(default = "default_bounces")]
    pub max_bounces: u32,
    #[serde(default)]
    pub backend: PathTraceBackend,
    #[serde(default)]
    pub denoise: bool,
    // Animation parameters
    #[serde(default)]
    pub clip: Option<String>,
    #[serde(default)]
    pub frame_start: Option<f32>,
    #[serde(default)]
    pub frame_end: Option<f32>,
    #[serde(default = "default_step")]
    pub step: f32,
    #[serde(default)]
    pub output_fps: Option<f32>,
    // Turntable parameters
    #[serde(default)]
    pub frame: Option<f32>,
    #[serde(default = "default_views")]
    pub views: usize,
    #[serde(default)]
    pub start_angle: f32,
    #[serde(default = "default_sweep")]
    pub sweep: f32,
    #[serde(default)]
    pub angles: Option<Vec<f32>>,
    #[serde(default = "default_elevation")]
    pub elevation: f32,
    #[serde(default)]
    pub pivot: Option<[f32; 3]>,
    #[serde(default)]
    pub pivot_object: Option<String>,
    #[serde(default)]
    pub distance: Option<f32>,
    #[serde(default = "default_fov")]
    pub fov_deg: f32,
    #[serde(default)]
    pub ortho_height: Option<f32>,
    #[serde(default = "default_margin")]
    pub framing_margin: f32,
    // Sheet parameters
    #[serde(default = "default_sheet_cols")]
    pub sheet_columns: u32,
    #[serde(default = "default_sheet_tile")]
    pub sheet_tile_size: u32,
    #[serde(default)]
    pub allow_motion_blur: bool,
    #[serde(default)]
    pub max_output_bytes: Option<u64>,
}

fn default_engine() -> String {
    "raster".into()
}
fn default_width() -> usize {
    512
}
fn default_height() -> usize {
    512
}
fn default_outputs() -> Vec<SequenceOutputKind> {
    vec![SequenceOutputKind::Frames]
}
fn default_samples() -> u32 {
    16
}
fn default_bounces() -> u32 {
    6
}
fn default_step() -> f32 {
    1.0
}
fn default_views() -> usize {
    12
}
fn default_sweep() -> f32 {
    360.0
}
fn default_elevation() -> f32 {
    20.0
}
fn default_fov() -> f32 {
    45.0
}
fn default_margin() -> f32 {
    1.18
}
fn default_sheet_cols() -> u32 {
    4
}
fn default_sheet_tile() -> u32 {
    256
}

impl Default for SequenceRequest {
    fn default() -> Self {
        Self {
            mode: SequenceMode::Animation,
            engine: default_engine(),
            width: default_width(),
            height: default_height(),
            view: None,
            camera_object: None,
            shading: None,
            passes: None,
            outputs: default_outputs(),
            output_dir: None,
            overwrite: false,
            seed: 0,
            samples: default_samples(),
            max_bounces: default_bounces(),
            backend: PathTraceBackend::Cpu,
            denoise: false,
            clip: None,
            frame_start: None,
            frame_end: None,
            step: default_step(),
            output_fps: None,
            frame: None,
            views: default_views(),
            start_angle: 0.0,
            sweep: default_sweep(),
            angles: None,
            elevation: default_elevation(),
            pivot: None,
            pivot_object: None,
            distance: None,
            fov_deg: default_fov(),
            ortho_height: None,
            framing_margin: default_margin(),
            sheet_columns: default_sheet_cols(),
            sheet_tile_size: default_sheet_tile(),
            allow_motion_blur: false,
            max_output_bytes: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedFrame {
    pub ordinal: usize,
    pub source_frame: f32,
    pub pts_sec: f64,
    pub seed: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eye: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fov_deg: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ortho_height: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequencePlan {
    pub mode: SequenceMode,
    pub width: u32,
    pub height: u32,
    pub timeline_fps: f32,
    pub output_fps: f32,
    pub duration_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orbit_radius: Option<f32>,
    pub frames: Vec<PlannedFrame>,
    pub estimated_disk_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceFrameRecord {
    pub ordinal: usize,
    pub source_frame: f32,
    pub pts_sec: f64,
    pub seed: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eye: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<[f32; 3]>,
    pub beauty_path: String,
    pub beauty_backend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    pub camera: CameraManifest,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passes: Vec<PassFileDescriptor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceManifest {
    pub schema_version: u32,
    pub mode: SequenceMode,
    pub status: String,
    pub width: u32,
    pub height: u32,
    pub timeline_fps: f32,
    pub output_fps: f32,
    pub duration_sec: f64,
    pub planned_frames: usize,
    pub completed_frames: usize,
    pub objects: Vec<ObjectIdEntry>,
    pub frames: Vec<SequenceFrameRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mp4_display_crop: Option<[u32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SequenceManifest {
    pub fn new(plan: &SequencePlan, objects: Vec<ObjectIdEntry>) -> Self {
        Self {
            schema_version: MANIFEST_SCHEMA_VERSION,
            mode: plan.mode,
            status: "running".into(),
            width: plan.width,
            height: plan.height,
            timeline_fps: plan.timeline_fps,
            output_fps: plan.output_fps,
            duration_sec: plan.duration_sec,
            planned_frames: plan.frames.len(),
            completed_frames: 0,
            objects,
            frames: Vec::new(),
            artifacts: Vec::new(),
            mp4_display_crop: None,
            error: None,
        }
    }
}

/// Deterministic per-frame seed derived from the job seed and zero-based frame ordinal.
#[inline]
pub fn derive_frame_seed(job_seed: u32, ordinal: usize) -> u32 {
    let mut z = ((job_seed as u64) << 32) ^ (ordinal as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)) as u32
}

/// Plans either an Animation or Turntable sequence without mutating `scene`.
pub fn plan_sequence(scene: &Scene, req: &SequenceRequest) -> Result<SequencePlan, String> {
    if !matches!(req.engine.as_str(), "raster" | "path_tracer") {
        return Err("engine must be 'raster' or 'path_tracer'".into());
    }
    if req.outputs.is_empty() {
        return Err("outputs must contain at least one output format".into());
    }
    if !(128..=2048).contains(&req.width) || !(128..=2048).contains(&req.height) {
        return Err("Sequence width and height must be in 128..=2048".into());
    }
    if req.engine == "path_tracer"
        && (!(1..=4096).contains(&req.samples) || !(1..=64).contains(&req.max_bounces))
    {
        return Err("Path tracing requires 1..=4096 samples and 1..=64 max_bounces".into());
    }
    if let Some(fps) = req.output_fps {
        if !fps.is_finite() || fps <= 0.0 || fps > 240.0 {
            return Err("output_fps must be finite and in (0, 240]".into());
        }
    }
    if req.view == Some(CameraView::Quad) {
        return Err("Sequence rendering requires a single view (quad is not supported)".into());
    }

    let plan = match req.mode {
        SequenceMode::Animation => plan_animation_frames(scene, req)?,
        SequenceMode::Turntable => plan_turntable_frames(scene, req)?,
    };
    if req.outputs.contains(&SequenceOutputKind::Gif) && plan.output_fps > 100.0 {
        return Err(format!(
            "GIF output supports output_fps <= 100.0 (1 centisecond minimum frame delay); requested {:.2} FPS",
            plan.output_fps
        ));
    }
    let default_budget: u64 = std::env::var("METEOR_MAX_SEQUENCE_BYTES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2 * 1024 * 1024 * 1024);
    let max_bytes = req.max_output_bytes.unwrap_or(default_budget);
    if max_bytes > 0 && plan.estimated_disk_bytes > max_bytes {
        return Err(format!(
            "Estimated sequence output ({:.1} MiB) exceeds max_output_bytes budget ({:.1} MiB). Reduce resolution, frame count, or passes, or raise max_output_bytes.",
            plan.estimated_disk_bytes as f64 / (1024.0 * 1024.0),
            max_bytes as f64 / (1024.0 * 1024.0)
        ));
    }
    Ok(plan)
}

fn plan_animation_frames(scene: &Scene, req: &SequenceRequest) -> Result<SequencePlan, String> {
    if !req.step.is_finite() || req.step <= 0.0 {
        return Err("Animation step must be finite and > 0".into());
    }
    let (clip_start, clip_end, timeline_fps) = if let Some(ref clip_name) = req.clip {
        let clip = scene
            .data
            .animation
            .clips
            .iter()
            .find(|c| c.name == *clip_name)
            .ok_or_else(|| format!("Animation clip '{clip_name}' not found"))?;
        (clip.start, clip.end, scene.data.animation.fps.max(1.0))
    } else {
        (
            scene.data.animation.frame_start,
            scene.data.animation.frame_end,
            scene.data.animation.fps.max(1.0),
        )
    };

    let start = req.frame_start.unwrap_or(clip_start);
    let end = req.frame_end.unwrap_or(clip_end);
    if !start.is_finite() || !end.is_finite() {
        return Err("frame_start and frame_end must be finite".into());
    }
    if start > end {
        return Err(format!(
            "Reversed frame range: frame_start ({start}) > frame_end ({end})"
        ));
    }
    if req.clip.is_some() && (start < clip_start - 1e-4 || end > clip_end + 1e-4) {
        return Err(format!(
            "Requested range [{start}, {end}] lies outside clip range [{clip_start}, {clip_end}]"
        ));
    }

    let eps = (req.step * 1e-4).max(1e-5);
    let mut frames = Vec::new();
    let output_fps = req.output_fps.unwrap_or(timeline_fps / req.step).max(0.01);
    let mut i = 0usize;
    loop {
        let f = start + (i as f32) * req.step;
        if f > end + eps {
            break;
        }
        if frames.len() >= MAX_SEQUENCE_FRAMES {
            return Err(format!(
                "Sequence exceeds maximum of {MAX_SEQUENCE_FRAMES} frames"
            ));
        }
        let clamped_f = if f > end { end } else { f };
        frames.push(PlannedFrame {
            ordinal: i,
            source_frame: clamped_f,
            pts_sec: i as f64 / f64::from(output_fps),
            seed: derive_frame_seed(req.seed, i),
            angle_deg: None,
            eye: None,
            target: None,
            fov_deg: None,
            ortho_height: None,
        });
        i += 1;
    }

    let duration_sec = frames.len() as f64 / f64::from(output_fps);
    let effective_passes = req.passes.as_deref().unwrap_or(&scene.data.render.passes);
    let est_bytes = estimate_disk_bytes(
        req.width,
        req.height,
        frames.len(),
        effective_passes,
        &req.outputs,
    );
    Ok(SequencePlan {
        mode: SequenceMode::Animation,
        width: req.width as u32,
        height: req.height as u32,
        timeline_fps,
        output_fps,
        duration_sec,
        pivot: None,
        orbit_radius: None,
        frames,
        estimated_disk_bytes: est_bytes,
    })
}

fn object_world_aabb(scene: &Scene, name: &str) -> Result<Aabb, String> {
    let _obj = scene
        .find_object(name)
        .ok_or_else(|| format!("Pivot object '{name}' not found"))?;
    let mut b = Aabb::empty();
    if let Some(bm) = scene.evaluated_mesh(name) {
        let wm = scene.object_world_matrix(name);
        for v in bm.verts.iter().flatten() {
            b.expand_point(wm.transform_point(v.pos));
        }
    }
    if !b.is_valid() {
        let wm = scene.object_world_matrix(name);
        let p = wm.transform_point(Vec3::ZERO);
        b.expand_point(p - Vec3::new(0.5, 0.5, 0.5));
        b.expand_point(p + Vec3::new(0.5, 0.5, 0.5));
    }
    Ok(b)
}

fn plan_turntable_frames(scene: &Scene, req: &SequenceRequest) -> Result<SequencePlan, String> {
    if !req.elevation.is_finite() || !(-89.0..=89.0).contains(&req.elevation) {
        return Err("Turntable elevation must be in -89..=89 degrees".into());
    }
    if !req.fov_deg.is_finite() || !(1.0..179.0).contains(&req.fov_deg) {
        return Err("Turntable fov_deg must be in (1, 179)".into());
    }
    if let Some(d) = req.distance {
        if !d.is_finite() || d <= 1e-4 {
            return Err("Turntable distance must be finite and positive".into());
        }
    }
    if let Some(oh) = req.ortho_height {
        if !oh.is_finite() || oh <= 1e-4 {
            return Err("Turntable ortho_height must be finite and positive".into());
        }
    }
    if !req.framing_margin.is_finite() || req.framing_margin <= 0.1 {
        return Err("Turntable framing_margin must be > 0.1".into());
    }

    let frozen_frame = req.frame.unwrap_or(scene.data.animation.current_frame);
    let snap = scene.snapshot_at_frame(frozen_frame);
    let bounds = if let Some(ref obj_name) = req.pivot_object {
        object_world_aabb(&snap, obj_name)?
    } else {
        scene_world_aabb(&snap)
    };
    let pivot = req
        .pivot
        .map(Vec3::from_array)
        .unwrap_or_else(|| bounds.center());
    let sphere_radius = (bounds.diagonal() * 0.5).max(0.5);
    let aspect = req.width as f32 / req.height as f32;

    let (distance, ortho_height) = if let Some(oh) = req.ortho_height {
        let d = req.distance.unwrap_or((sphere_radius * 3.0).max(2.0));
        (d, Some(oh))
    } else if let Some(d) = req.distance {
        (d, None)
    } else {
        // Fit bounding sphere inside both vertical and horizontal frustum with framing_margin.
        let half_vfov = req.fov_deg.to_radians() * 0.5;
        let half_hfov = (half_vfov.tan() * aspect).atan();
        let limiting_sin = half_vfov.min(half_hfov).sin().max(1e-3);
        let d = (sphere_radius * req.framing_margin / limiting_sin).max(sphere_radius + 0.5);
        (d, None)
    };

    let angles: Vec<f32> = if let Some(ref explicit) = req.angles {
        if explicit.is_empty() {
            return Err("Turntable angles list cannot be empty".into());
        }
        if explicit.len() > MAX_SEQUENCE_FRAMES {
            return Err(format!(
                "Turntable exceeds maximum of {MAX_SEQUENCE_FRAMES} views"
            ));
        }
        if !explicit.iter().all(|a| a.is_finite()) {
            return Err("All turntable angles must be finite".into());
        }
        explicit.clone()
    } else {
        if req.views == 0 || req.views > MAX_SEQUENCE_FRAMES {
            return Err(format!(
                "Turntable views must be in 1..={MAX_SEQUENCE_FRAMES}"
            ));
        }
        if !req.start_angle.is_finite() || !req.sweep.is_finite() {
            return Err("Turntable start_angle and sweep must be finite".into());
        }
        let full_loop = (req.sweep.abs() - 360.0).abs() < 1e-3;
        (0..req.views)
            .map(|i| {
                if req.views == 1 {
                    req.start_angle
                } else if full_loop {
                    req.start_angle + (i as f32) * (req.sweep / req.views as f32)
                } else {
                    req.start_angle + (i as f32) * (req.sweep / (req.views - 1) as f32)
                }
            })
            .collect()
    };

    let timeline_fps = scene.data.animation.fps.max(1.0);
    let output_fps = req.output_fps.unwrap_or(12.0).max(0.01);
    let elev_rad = req.elevation.to_radians();
    let cos_e = elev_rad.cos();
    let sin_e = elev_rad.sin();

    let mut frames = Vec::with_capacity(angles.len());
    for (i, angle_deg) in angles.into_iter().enumerate() {
        // Angle 0° starts on -Y looking toward +Y (matching Meteor's Front view), orbiting CCW around +Z.
        let az = angle_deg.to_radians();
        let dir = Vec3::new(az.sin() * cos_e, -az.cos() * cos_e, sin_e);
        let eye = pivot + dir * distance;
        frames.push(PlannedFrame {
            ordinal: i,
            source_frame: frozen_frame,
            pts_sec: i as f64 / f64::from(output_fps),
            seed: derive_frame_seed(req.seed, i),
            angle_deg: Some(angle_deg),
            eye: Some(eye.to_array()),
            target: Some(pivot.to_array()),
            fov_deg: Some(req.fov_deg),
            ortho_height,
        });
    }

    let duration_sec = frames.len() as f64 / f64::from(output_fps);
    let effective_passes = req.passes.as_deref().unwrap_or(&scene.data.render.passes);
    let est_bytes = estimate_disk_bytes(
        req.width,
        req.height,
        frames.len(),
        effective_passes,
        &req.outputs,
    );
    Ok(SequencePlan {
        mode: SequenceMode::Turntable,
        width: req.width as u32,
        height: req.height as u32,
        timeline_fps,
        output_fps,
        duration_sec,
        pivot: Some(pivot.to_array()),
        orbit_radius: Some(distance),
        frames,
        estimated_disk_bytes: est_bytes,
    })
}

fn estimate_disk_bytes(
    width: usize,
    height: usize,
    frame_count: usize,
    raw_passes: &[RenderPass],
    outputs: &[SequenceOutputKind],
) -> u64 {
    let (passes, has_diag) = crate::passes::normalize_passes(raw_passes);
    let px = (width as u64).saturating_mul(height as u64);
    let mut bytes_per_frame = if outputs.contains(&SequenceOutputKind::Frames) {
        px.saturating_mul(2)
    } else {
        0
    };
    if has_diag {
        for p in &passes {
            bytes_per_frame = bytes_per_frame.saturating_add(match p {
                RenderPass::Beauty => 0,
                RenderPass::ObjectId | RenderPass::Depth | RenderPass::Roughness => {
                    px.saturating_mul(4)
                }
                RenderPass::Uv => px.saturating_mul(9), // 8B f32x2 + 1B uv_valid
                RenderPass::Normal | RenderPass::Albedo => px.saturating_mul(12),
            });
        }
        let has_id_or_depth =
            passes.contains(&RenderPass::ObjectId) || passes.contains(&RenderPass::Depth);
        if !has_id_or_depth {
            bytes_per_frame = bytes_per_frame.saturating_add(px); // 1B coverage mask
        }
    }
    let mut total = bytes_per_frame.saturating_mul(frame_count as u64);
    if outputs.contains(&SequenceOutputKind::Sheet) {
        total = total.saturating_add((frame_count as u64).saturating_mul(256 * 256));
    }
    if outputs.contains(&SequenceOutputKind::Gif) {
        total = total.saturating_add(px.saturating_mul(frame_count as u64) / 2);
    }
    if outputs.contains(&SequenceOutputKind::Mp4) {
        total = total.saturating_add(px.saturating_mul(frame_count as u64) / 8);
    }
    total
}

/// Builds the `RenderOptions` and `PathTraceOptions` for a single planned frame.
pub fn frame_render_options(
    req: &SequenceRequest,
    frame: &PlannedFrame,
) -> (RenderOptions, PathTraceOptions) {
    let view = if frame.eye.is_some() {
        CameraView::Perspective
    } else if req.camera_object.is_some() {
        CameraView::Camera
    } else {
        req.view.unwrap_or(CameraView::Camera)
    };
    let render_opts = RenderOptions {
        view,
        shading: req.shading.unwrap_or(ShadingMode::Solid),
        width: req.width,
        height: req.height,
        eye: frame.eye,
        target: frame.target,
        camera_object: if frame.eye.is_some() {
            None
        } else {
            req.camera_object.clone()
        },
        fov_deg: frame.fov_deg,
        ortho_height: frame.ortho_height,
        show_grid: false,
        show_axes: false,
        show_selection: false,
        cavity: false,
        rim_shading: false,
    };
    let pt_opts = PathTraceOptions {
        samples: req.samples,
        max_bounces: req.max_bounces,
        seed: frame.seed,
        backend: req.backend,
        denoise: req.denoise,
    };
    (render_opts, pt_opts)
}
