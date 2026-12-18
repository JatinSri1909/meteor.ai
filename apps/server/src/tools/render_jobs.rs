use super::*;
use meteor::io::media::{
    probe_media_capabilities, FrameSheetWriter, GifStreamWriter, MediaCapabilities, Mp4StreamWriter,
};
use meteor::passes::{
    build_object_id_table, render_diagnostic_passes, render_diagnostic_passes_cancellable,
    resolve_camera_manifest, write_atomic, write_diagnostic_bundle, PassFileDescriptor,
};
use meteor::renderer::{
    render_path_traced_cancellable, render_scene_png_checked, CameraView, PathTraceBackend,
    ShadingMode,
};
use meteor::sequence::{
    frame_render_options, plan_sequence, SequenceFrameRecord, SequenceManifest, SequenceMode,
    SequenceOutputKind, SequencePlan, SequenceRequest,
};
use meteor::studio::RenderPass;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_MANAGED_BUNDLES: usize = 64;
const MAX_RETAINED_JOBS: usize = 32;
const MAX_CONCURRENT_JOBS: usize = 2;

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_opaque_id(prefix: &str) -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id();
    format!("{prefix}_{pid:x}_{seq}_{nanos:x}")
}

fn is_valid_opaque_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn mime_for_artifact(rel_path: &str) -> &'static str {
    if rel_path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if rel_path.ends_with(".png") {
        "image/png"
    } else if rel_path.ends_with(".gif") {
        "image/gif"
    } else if rel_path.ends_with(".mp4") {
        "video/mp4"
    } else {
        "application/octet-stream"
    }
}

fn normalize_dir_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    })
}

struct BundleEntry {
    dir: PathBuf,
    managed: bool,
    files: BTreeMap<String, &'static str>,
}

struct JobRecord {
    job_id: String,
    render_id: String,
    mode: SequenceMode,
    status: String,
    total_frames: usize,
    completed_frames: usize,
    current_frame: Option<f32>,
    started: Instant,
    finished_ms: Option<u64>,
    output_dir: PathBuf,
    manifest_rel: String,
    artifacts: BTreeMap<String, String>,
    warnings: Vec<String>,
    estimated_disk_bytes: u64,
    error: Option<String>,
    cancel_flag: Arc<AtomicBool>,
}

impl JobRecord {
    fn to_json(&self) -> Value {
        let elapsed_ms = self
            .finished_ms
            .unwrap_or_else(|| self.started.elapsed().as_millis() as u64);
        let manifest_path = self.output_dir.join(&self.manifest_rel);
        json!({
            "job_id": self.job_id,
            "render_id": self.render_id,
            "mode": self.mode,
            "status": self.status,
            "completed_frames": self.completed_frames,
            "total_frames": self.total_frames,
            "current_frame": self.current_frame,
            "elapsed_ms": elapsed_ms,
            "output_dir": self.output_dir.to_string_lossy(),
            "manifest_path": manifest_path.to_string_lossy(),
            "manifest_url": format!("/api/renders/{}/{}", self.render_id, self.manifest_rel),
            "artifacts": self.artifacts,
            "estimated_disk_bytes": self.estimated_disk_bytes,
            "warnings": self.warnings,
            "error": self.error,
        })
    }
}

#[derive(Default)]
struct ManagerInner {
    bundles: HashMap<String, BundleEntry>,
    bundle_order: VecDeque<String>,
    jobs: HashMap<String, JobRecord>,
    job_order: VecDeque<String>,
    active_dirs: std::collections::HashSet<PathBuf>,
}

#[derive(Clone, Default)]
pub struct RenderJobManager {
    inner: Arc<Mutex<ManagerInner>>,
}

impl RenderJobManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn allocate_bundle_dir(
        &self,
        explicit_dir: Option<&str>,
    ) -> Result<(String, PathBuf, bool), String> {
        let render_id = next_opaque_id("r");
        let (dir, managed) = if let Some(raw) = explicit_dir {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err("output_dir cannot be empty".into());
            }
            (PathBuf::from(trimmed), false)
        } else {
            let base = std::env::temp_dir().join("meteor_renders").join(&render_id);
            (base, true)
        };
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create output directory '{}': {e}", dir.display()))?;
        Ok((render_id, dir, managed))
    }

    pub fn register_bundle(
        &self,
        render_id: &str,
        dir: PathBuf,
        managed: bool,
        rel_files: &[String],
    ) -> BTreeMap<String, String> {
        let mut files_map = BTreeMap::new();
        let mut urls = BTreeMap::new();
        for rel in rel_files {
            let normalized = rel.replace('\\', "/");
            if normalized.is_empty() || normalized.starts_with('/') || normalized.contains("..") {
                continue;
            }
            files_map.insert(normalized.clone(), mime_for_artifact(&normalized));
            urls.insert(
                normalized.clone(),
                format!("/api/renders/{render_id}/{normalized}"),
            );
        }

        let mut inner = self.inner.lock().unwrap();
        inner.bundles.insert(
            render_id.to_string(),
            BundleEntry {
                dir,
                managed,
                files: files_map,
            },
        );
        if !inner.bundle_order.iter().any(|id| id == render_id) {
            inner.bundle_order.push_back(render_id.to_string());
        }
        let active_render_ids: std::collections::HashSet<String> = inner
            .jobs
            .values()
            .filter(|j| matches!(j.status.as_str(), "queued" | "running"))
            .map(|j| j.render_id.clone())
            .collect();
        while inner.bundle_order.len() > MAX_MANAGED_BUNDLES {
            if let Some(oldest) = inner.bundle_order.pop_front() {
                if active_render_ids.contains(&oldest) {
                    inner.bundle_order.push_back(oldest);
                    break;
                }
                if let Some(removed) = inner.bundles.remove(&oldest) {
                    if removed.managed {
                        let _ = std::fs::remove_dir_all(&removed.dir);
                    }
                }
            } else {
                break;
            }
        }
        urls
    }

    pub fn read_artifact(
        &self,
        render_id: &str,
        artifact: &str,
    ) -> Option<(&'static str, Vec<u8>)> {
        if !is_valid_opaque_id(render_id)
            || artifact.is_empty()
            || artifact.starts_with('/')
            || artifact.contains("..")
            || artifact.contains('\\')
        {
            return None;
        }
        let (path, mime) = {
            let inner = self.inner.lock().unwrap();
            let entry = inner.bundles.get(render_id)?;
            let mime = *entry.files.get(artifact)?;
            (entry.dir.join(artifact), mime)
        };
        let bytes = std::fs::read(&path).ok()?;
        Some((mime, bytes))
    }

    pub fn get_job(&self, job_id: &str) -> Result<Value, String> {
        let inner = self.inner.lock().unwrap();
        let job = inner
            .jobs
            .get(job_id)
            .ok_or_else(|| format!("Render job '{job_id}' not found"))?;
        Ok(job.to_json())
    }

    pub fn cancel_job(&self, job_id: &str) -> Result<Value, String> {
        let mut inner = self.inner.lock().unwrap();
        let job = inner
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| format!("Render job '{job_id}' not found"))?;
        if matches!(job.status.as_str(), "queued" | "running") {
            job.cancel_flag.store(true, Ordering::Relaxed);
        }
        Ok(job.to_json())
    }

    pub fn start_sequence(
        &self,
        scene_snapshot: Scene,
        args: &Value,
        synchronous: bool,
    ) -> Result<ToolOutput, String> {
        let req: SequenceRequest = serde_json::from_value(args.clone())
            .map_err(|e| format!("Invalid render_sequence arguments: {e}"))?;
        let plan = plan_sequence(&scene_snapshot, &req)?;

        if req.outputs.contains(&SequenceOutputKind::Mp4) {
            let caps = probe_media_capabilities();
            if !caps.mp4 {
                return Err(caps.mp4_unavailable_reason.unwrap_or_else(|| {
                    "MP4 export requires ffmpeg in PATH with libx264 support".into()
                }));
            }
        }

        let render_id = next_opaque_id("r");
        let (output_dir, managed) = if let Some(ref raw_dir) = req.output_dir {
            let trimmed = raw_dir.trim();
            if trimmed.is_empty() {
                return Err("output_dir cannot be empty".into());
            }
            (PathBuf::from(trimmed), false)
        } else {
            (
                std::env::temp_dir().join("meteor_renders").join(&render_id),
                true,
            )
        };
        let job_id = next_opaque_id("job");
        let cancel_flag = Arc::new(AtomicBool::new(false));

        // Atomically enforce concurrency limit, create/canonicalize & reserve destination, and register job.
        let dir_key = {
            let mut inner = self.inner.lock().unwrap();
            let active = inner
                .jobs
                .values()
                .filter(|j| matches!(j.status.as_str(), "queued" | "running"))
                .count();
            if active >= MAX_CONCURRENT_JOBS {
                return Err(format!(
                    "Maximum concurrent render jobs ({MAX_CONCURRENT_JOBS}) reached; wait for an active job to finish or cancel it"
                ));
            }
            let existed_before = output_dir.exists();
            if !managed && !req.overwrite && existed_before {
                if let Ok(mut entries) = std::fs::read_dir(&output_dir) {
                    if entries.next().is_some() {
                        return Err(format!(
                            "Output directory '{}' already exists and is non-empty; pass overwrite=true to overwrite",
                            output_dir.display()
                        ));
                    }
                }
            }
            std::fs::create_dir_all(&output_dir).map_err(|e| {
                format!(
                    "Failed to create output directory '{}': {e}",
                    output_dir.display()
                )
            })?;
            let dir_key = normalize_dir_key(&output_dir);
            if inner.active_dirs.contains(&dir_key) {
                return Err(format!(
                    "Output directory '{}' is currently reserved by an active render job",
                    output_dir.display()
                ));
            }
            inner.active_dirs.insert(dir_key.clone());
            inner.jobs.insert(
                job_id.clone(),
                JobRecord {
                    job_id: job_id.clone(),
                    render_id: render_id.clone(),
                    mode: plan.mode,
                    status: if synchronous { "running" } else { "queued" }.into(),
                    total_frames: plan.frames.len(),
                    completed_frames: 0,
                    current_frame: plan.frames.first().map(|f| f.source_frame),
                    started: Instant::now(),
                    finished_ms: None,
                    output_dir: output_dir.clone(),
                    manifest_rel: "manifest.json".into(),
                    artifacts: BTreeMap::new(),
                    warnings: Vec::new(),
                    estimated_disk_bytes: plan.estimated_disk_bytes,
                    error: None,
                    cancel_flag: Arc::clone(&cancel_flag),
                },
            );
            inner.job_order.push_back(job_id.clone());
            while inner.job_order.len() > MAX_RETAINED_JOBS {
                if let Some(old_id) = inner.job_order.pop_front() {
                    let is_active = inner
                        .jobs
                        .get(&old_id)
                        .is_some_and(|j| matches!(j.status.as_str(), "queued" | "running"));
                    if is_active {
                        inner.job_order.push_back(old_id);
                        break;
                    }
                    inner.jobs.remove(&old_id);
                } else {
                    break;
                }
            }
            dir_key
        };

        if synchronous {
            let final_json = run_sequence_worker(
                self.clone(),
                job_id.clone(),
                render_id,
                output_dir,
                dir_key,
                managed,
                scene_snapshot,
                req,
                plan,
                cancel_flag,
            );
            if let Some(err) = final_json["error"].as_str() {
                return Err(err.to_string());
            }
            let status = final_json["status"].as_str().unwrap_or("completed");
            let completed = final_json["completed_frames"].as_u64().unwrap_or(0);
            let total = final_json["total_frames"].as_u64().unwrap_or(0);
            Ok(ToolOutput::ok(
                format!("Sequence {job_id} {status} ({completed}/{total} frames)"),
                final_json,
                false,
            ))
        } else {
            let mgr = self.clone();
            let job_id_bg = job_id.clone();
            let render_id_bg = render_id.clone();
            let output_dir_bg = output_dir.clone();
            std::thread::spawn(move || {
                let _ = run_sequence_worker(
                    mgr,
                    job_id_bg,
                    render_id_bg,
                    output_dir_bg,
                    dir_key,
                    managed,
                    scene_snapshot,
                    req,
                    plan,
                    cancel_flag,
                );
            });
            let snapshot_json = self.get_job(&job_id)?;
            Ok(ToolOutput::ok(
                format!(
                    "Started sequence render job '{job_id}' ({} frames)",
                    snapshot_json["total_frames"].as_u64().unwrap_or(0)
                ),
                snapshot_json,
                false,
            ))
        }
    }
}

fn write_pass_sidecars_for_frame(
    output_dir: &Path,
    frame_prefix: &str,
    diag: &meteor::passes::DiagnosticBuffers,
) -> Result<(Vec<PassFileDescriptor>, Vec<String>), String> {
    let mut pass_files = Vec::new();
    let mut rel_files = Vec::new();

    if let Some(ids) = &diag.object_id {
        let rel = format!("{frame_prefix}_object_id.u32");
        let mut bytes = Vec::with_capacity(ids.len() * 4);
        for &v in ids {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        write_atomic(&output_dir.join(&rel), &bytes)?;
        pass_files.push(PassFileDescriptor {
            name: "object_id".into(),
            path: rel.clone(),
            format: "raw_le".into(),
            dtype: "u32".into(),
            channels: 1,
            width: diag.width,
            height: diag.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "object_id".into(),
            missing_value: "0".into(),
        });
        rel_files.push(rel);
    }
    if let Some(depth) = &diag.depth {
        let rel = format!("{frame_prefix}_depth.f32");
        let mut bytes = Vec::with_capacity(depth.len() * 4);
        for &v in depth {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        write_atomic(&output_dir.join(&rel), &bytes)?;
        pass_files.push(PassFileDescriptor {
            name: "depth".into(),
            path: rel.clone(),
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 1,
            width: diag.width,
            height: diag.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "scene_units_camera_forward".into(),
            missing_value: "0.0".into(),
        });
        rel_files.push(rel);
    }
    if let Some(normal) = &diag.normal {
        let rel = format!("{frame_prefix}_normal.f32");
        let mut bytes = Vec::with_capacity(normal.len() * 12);
        for row in normal {
            for &v in row {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        write_atomic(&output_dir.join(&rel), &bytes)?;
        pass_files.push(PassFileDescriptor {
            name: "normal".into(),
            path: rel.clone(),
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 3,
            width: diag.width,
            height: diag.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "unit_world_xyz".into(),
            missing_value: "[0.0,0.0,0.0]".into(),
        });
        rel_files.push(rel);
    }
    if let Some(albedo) = &diag.albedo {
        let rel = format!("{frame_prefix}_albedo.f32");
        let mut bytes = Vec::with_capacity(albedo.len() * 12);
        for row in albedo {
            for &v in row {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        write_atomic(&output_dir.join(&rel), &bytes)?;
        pass_files.push(PassFileDescriptor {
            name: "albedo".into(),
            path: rel.clone(),
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 3,
            width: diag.width,
            height: diag.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "linear_rgb".into(),
            missing_value: "[0.0,0.0,0.0]".into(),
        });
        rel_files.push(rel);
    }
    if let Some(roughness) = &diag.roughness {
        let rel = format!("{frame_prefix}_roughness.f32");
        let mut bytes = Vec::with_capacity(roughness.len() * 4);
        for &v in roughness {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        write_atomic(&output_dir.join(&rel), &bytes)?;
        pass_files.push(PassFileDescriptor {
            name: "roughness".into(),
            path: rel.clone(),
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 1,
            width: diag.width,
            height: diag.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "scalar_0_to_1".into(),
            missing_value: "0.0".into(),
        });
        rel_files.push(rel);
    }
    if let Some(uv) = &diag.uv {
        let rel = format!("{frame_prefix}_uv.f32");
        let mut bytes = Vec::with_capacity(uv.len() * 8);
        for row in uv {
            for &v in row {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        write_atomic(&output_dir.join(&rel), &bytes)?;
        pass_files.push(PassFileDescriptor {
            name: "uv".into(),
            path: rel.clone(),
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 2,
            width: diag.width,
            height: diag.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "mesh_uv".into(),
            missing_value: "[0.0,0.0]".into(),
        });
        rel_files.push(rel);
    }
    if let Some(uv_valid) = &diag.uv_valid {
        let rel = format!("{frame_prefix}_uv_valid.u8");
        write_atomic(&output_dir.join(&rel), uv_valid)?;
        pass_files.push(PassFileDescriptor {
            name: "uv_valid".into(),
            path: rel.clone(),
            format: "raw_le".into(),
            dtype: "u8".into(),
            channels: 1,
            width: diag.width,
            height: diag.height,
            byte_length: uv_valid.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "boolean_mask".into(),
            missing_value: "0".into(),
        });
        rel_files.push(rel);
    }
    if let Some(cov) = &diag.coverage {
        let rel = format!("{frame_prefix}_coverage.u8");
        write_atomic(&output_dir.join(&rel), cov)?;
        pass_files.push(PassFileDescriptor {
            name: "coverage".into(),
            path: rel.clone(),
            format: "raw_le".into(),
            dtype: "u8".into(),
            channels: 1,
            width: diag.width,
            height: diag.height,
            byte_length: cov.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "boolean_mask".into(),
            missing_value: "0".into(),
        });
        rel_files.push(rel);
    }
    Ok((pass_files, rel_files))
}

#[allow(clippy::too_many_arguments)]
fn run_sequence_worker(
    mgr: RenderJobManager,
    job_id: String,
    render_id: String,
    output_dir: PathBuf,
    dir_key: PathBuf,
    managed: bool,
    mut scene: Scene,
    req: SequenceRequest,
    plan: SequencePlan,
    cancel_flag: Arc<AtomicBool>,
) -> Value {
    {
        let mut inner = mgr.inner.lock().unwrap();
        if let Some(job) = inner.jobs.get_mut(&job_id) {
            job.status = "running".into();
        }
    }

    if plan.mode == SequenceMode::Turntable && !req.allow_motion_blur {
        scene.data.render.shutter_frames = 0.0;
    }
    let object_id_table = build_object_id_table(&scene);
    let requested_passes = req
        .passes
        .clone()
        .unwrap_or_else(|| scene.data.render.passes.clone());
    let (passes, want_diag) = meteor::passes::normalize_passes(&requested_passes);

    let want_frames = req.outputs.contains(&SequenceOutputKind::Frames);
    let want_sheet = req.outputs.contains(&SequenceOutputKind::Sheet);
    let want_gif = req.outputs.contains(&SequenceOutputKind::Gif);
    let want_mp4 = req.outputs.contains(&SequenceOutputKind::Mp4);
    let want_beauty =
        passes.contains(&RenderPass::Beauty) || want_frames || want_sheet || want_gif || want_mp4;

    let mut sheet_writer = if want_sheet {
        Some(FrameSheetWriter::new(
            output_dir.clone(),
            plan.width,
            plan.height,
            req.sheet_columns,
            req.sheet_tile_size,
        ))
    } else {
        None
    };
    let mut gif_writer = None;
    let mut mp4_writer = None;
    let mut init_err: Option<String> = None;

    if want_gif {
        match GifStreamWriter::new(output_dir.join("preview.gif"), plan.output_fps) {
            Ok(w) => gif_writer = Some(w),
            Err(e) => init_err = Some(e),
        }
    }
    if init_err.is_none() && want_mp4 {
        match Mp4StreamWriter::new(
            output_dir.join("preview.mp4"),
            plan.width,
            plan.height,
            plan.output_fps,
        ) {
            Ok(w) => mp4_writer = Some(w),
            Err(e) => init_err = Some(e),
        }
    }

    let mut manifest = SequenceManifest::new(&plan, object_id_table.clone());
    let mut registered_files: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut final_status = "completed".to_string();
    let mut final_error: Option<String> = init_err;

    if final_error.is_some() {
        final_status = "failed".into();
    } else {
        for planned in &plan.frames {
            if cancel_flag.load(Ordering::Relaxed) {
                final_status = "cancelled".into();
                break;
            }
            {
                let mut inner = mgr.inner.lock().unwrap();
                if let Some(job) = inner.jobs.get_mut(&job_id) {
                    job.current_frame = Some(planned.source_frame);
                }
            }

            scene.set_frame(planned.source_frame);
            let (frame_opts, pt_opts) = frame_render_options(&req, planned);
            let frame_num = planned.ordinal + 1;
            let frame_prefix = format!("frames/frame_{frame_num:04}");
            let mut pass_files = Vec::new();
            let mut beauty_rel = String::new();

            let frame_camera = resolve_camera_manifest(&scene, &frame_opts);
            let mut beauty_backend = "raster".to_string();
            let mut frame_fallback: Option<String> = None;
            let beauty_png = if want_beauty {
                if req.engine == "path_tracer" {
                    match render_path_traced_cancellable(
                        &scene,
                        &frame_opts,
                        pt_opts,
                        Some(&cancel_flag),
                    ) {
                        Ok(res) => {
                            beauty_backend = match res.backend {
                                PathTraceBackend::Gpu => "gpu".into(),
                                _ => "cpu".into(),
                            };
                            frame_fallback = res.fallback;
                            Some(res.png)
                        }
                        Err(e) => {
                            if cancel_flag.load(Ordering::Relaxed) || e == "Render cancelled" {
                                final_status = "cancelled".into();
                            } else {
                                final_status = "failed".into();
                                final_error = Some(format!("Frame {frame_num}: {e}"));
                            }
                            break;
                        }
                    }
                } else {
                    match render_scene_png_checked(&scene, &frame_opts) {
                        Ok(png) => Some(png),
                        Err(e) => {
                            final_status = "failed".into();
                            final_error = Some(format!("Frame {frame_num}: {e}"));
                            break;
                        }
                    }
                }
            } else {
                None
            };

            if let Some(ref png) = beauty_png {
                if want_frames {
                    let rel = format!("{frame_prefix}.png");
                    if let Err(e) = write_atomic(&output_dir.join(&rel), png) {
                        final_status = "failed".into();
                        final_error = Some(e);
                        break;
                    }
                    pass_files.push(PassFileDescriptor {
                        name: "beauty".into(),
                        path: rel.clone(),
                        format: "png".into(),
                        dtype: "u8".into(),
                        channels: 4,
                        width: plan.width,
                        height: plan.height,
                        byte_length: png.len() as u64,
                        layout: "row_major_top_left_interleaved".into(),
                        units: "display_srgb".into(),
                        missing_value: "background".into(),
                    });
                    beauty_rel = rel.clone();
                    registered_files.push(rel);
                }

                if want_sheet || want_gif || want_mp4 {
                    match image::load_from_memory(png) {
                        Ok(img) => {
                            let rgba = img.to_rgba8();
                            let (rw, rh) = rgba.dimensions();
                            let raw = rgba.as_raw();
                            if let Some(ref mut sw) = sheet_writer {
                                let label = if let Some(ang) = planned.angle_deg {
                                    format!("#{frame_num:02} {ang:.0}deg")
                                } else {
                                    format!("f{:.2}", planned.source_frame)
                                };
                                if let Err(e) = sw.push_frame(rw, rh, raw, label) {
                                    final_status = "failed".into();
                                    final_error = Some(e);
                                    break;
                                }
                            }
                            if let Some(ref mut gw) = gif_writer {
                                if let Err(e) = gw.push_rgba_frame(rw, rh, raw) {
                                    final_status = "failed".into();
                                    final_error = Some(e);
                                    break;
                                }
                            }
                            if let Some(ref mut mw) = mp4_writer {
                                if let Err(e) = mw.push_rgba_frame(raw) {
                                    final_status = "failed".into();
                                    final_error = Some(e);
                                    break;
                                }
                            }
                        }
                        Err(e) => {
                            final_status = "failed".into();
                            final_error =
                                Some(format!("Failed to decode frame {frame_num} PNG: {e}"));
                            break;
                        }
                    }
                }
            }

            if want_diag {
                match render_diagnostic_passes_cancellable(
                    &scene,
                    &frame_opts,
                    &passes,
                    Some(&object_id_table),
                    Some(&cancel_flag),
                ) {
                    Ok(diag) => {
                        match write_pass_sidecars_for_frame(&output_dir, &frame_prefix, &diag) {
                            Ok((sidecars, rels)) => {
                                pass_files.extend(sidecars);
                                registered_files.extend(rels);
                            }
                            Err(e) => {
                                final_status = "failed".into();
                                final_error = Some(e);
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        if cancel_flag.load(Ordering::Relaxed) || e == "Render cancelled" {
                            final_status = "cancelled".into();
                        } else {
                            final_status = "failed".into();
                            final_error =
                                Some(format!("Frame {frame_num} diagnostic pass failed: {e}"));
                        }
                        break;
                    }
                }
            }

            manifest.frames.push(SequenceFrameRecord {
                ordinal: planned.ordinal,
                source_frame: planned.source_frame,
                pts_sec: planned.pts_sec,
                seed: planned.seed,
                angle_deg: planned.angle_deg,
                eye: planned.eye,
                target: planned.target,
                beauty_path: beauty_rel,
                beauty_backend,
                fallback: frame_fallback,
                camera: frame_camera,
                passes: pass_files,
            });
            manifest.completed_frames = manifest.frames.len();

            {
                let mut inner = mgr.inner.lock().unwrap();
                if let Some(job) = inner.jobs.get_mut(&job_id) {
                    job.completed_frames = manifest.completed_frames;
                }
            }
        }
    }

    if final_status == "completed" && cancel_flag.load(Ordering::Relaxed) {
        final_status = "cancelled".into();
    }
    if final_status == "completed" {
        if let Some(sw) = sheet_writer.take() {
            match sw.finish() {
                Ok(sheets) => {
                    for s in sheets {
                        manifest.artifacts.push(s.clone());
                        registered_files.push(s);
                    }
                }
                Err(e) => {
                    final_status = "failed".into();
                    final_error = Some(e);
                }
            }
        }
        if let Some(gw) = gif_writer.take() {
            match gw.finish() {
                Ok(_) => {
                    manifest.artifacts.push("preview.gif".into());
                    registered_files.push("preview.gif".into());
                }
                Err(e) => {
                    final_status = "failed".into();
                    final_error = Some(e);
                }
            }
        }
        if let Some(mw) = mp4_writer.take() {
            let crop = mw.display_crop();
            match mw.finish() {
                Ok(_) => {
                    manifest.artifacts.push("preview.mp4".into());
                    registered_files.push("preview.mp4".into());
                    if let Some([cw, ch]) = crop {
                        manifest.mp4_display_crop = Some([cw, ch]);
                        warnings.push(format!(
                            "MP4 dimensions padded to even size for YUV420p; display crop is {cw}x{ch}"
                        ));
                    }
                }
                Err(e) => {
                    final_status = "failed".into();
                    final_error = Some(e);
                }
            }
        }
    } else {
        if let Some(gw) = gif_writer.take() {
            gw.cancel();
        }
        if let Some(mw) = mp4_writer.take() {
            mw.cancel();
        }
    }

    manifest.status = final_status.clone();
    manifest.error = final_error.clone();

    match serde_json::to_vec_pretty(&manifest)
        .map_err(|e| format!("Failed to serialize sequence manifest: {e}"))
        .and_then(|bytes| {
            write_atomic(&output_dir.join("manifest.json"), &bytes)
                .map_err(|e| format!("Failed to write sequence manifest: {e}"))
        }) {
        Ok(()) => {
            registered_files.push("manifest.json".into());
        }
        Err(err) => {
            final_status = "failed".into();
            final_error = Some(match final_error {
                Some(prev) => format!("{prev}; {err}"),
                None => err,
            });
        }
    }

    let artifact_urls = mgr.register_bundle(&render_id, output_dir, managed, &registered_files);

    let mut inner = mgr.inner.lock().unwrap();
    inner.active_dirs.remove(&dir_key);
    if let Some(job) = inner.jobs.get_mut(&job_id) {
        job.status = final_status;
        job.finished_ms = Some(job.started.elapsed().as_millis() as u64);
        job.artifacts = artifact_urls;
        job.warnings = warnings;
        job.error = final_error;
        job.to_json()
    } else {
        json!({ "job_id": job_id, "status": "failed", "error": "Job record missing" })
    }
}

pub(crate) fn parse_passes_arg(args: &Value) -> Result<Option<Vec<RenderPass>>, String> {
    let Some(val) = args.get("passes") else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(Some(Vec::new()));
    }
    let arr = val
        .as_array()
        .ok_or_else(|| "'passes' must be an array of pass names".to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| "Every entry in 'passes' must be a string".to_string())?;
        out.push(RenderPass::parse(s)?);
    }
    Ok(Some(out))
}

pub(crate) fn render_viewport_with_passes(
    mgr: &RenderJobManager,
    scene: &Scene,
    args: &Value,
) -> Result<ToolOutput, String> {
    let explicit_passes = parse_passes_arg(args)?;
    let requested = match explicit_passes {
        Some(list) => list,
        None => scene.data.render.passes.clone(),
    };
    let (passes, has_diagnostics) = meteor::passes::normalize_passes(&requested);
    let include_stats = args
        .get("include_stats")
        .and_then(|v| v.as_bool())
        .unwrap_or(has_diagnostics);

    // Beauty-only fast path: zero diagnostic overhead and identical response shape.
    if !has_diagnostics {
        let (opts, png, metadata) = output::render_request(scene, args)?;
        if let Some(save_path) = args.get("save_path").and_then(|v| v.as_str()) {
            output::write_output_file(save_path, &png)?;
        }
        let summary = scene.summary();
        return Ok(ToolOutput::with_image(
            format!(
                "Rendered {:?} ({:?}) {}x{} ({} bytes)",
                opts.view,
                opts.shading,
                opts.width,
                opts.height,
                png.len()
            ),
            json!({
                "view": opts.view,
                "shading": opts.shading,
                "png_bytes": png.len(),
                "backend": metadata.backend,
                "fallback": metadata.fallback,
                "gpu_timings": metadata.gpu_timings,
                "preparation_ms": metadata.preparation_ms,
                "png_ms": metadata.png_ms,
                "effective_samples": metadata.effective_samples,
                "motion_time_samples": metadata.motion_time_samples,
                "fog_step_limited": metadata.fog_step_limited,
                "base64_preview_len": png.len().div_ceil(3) * 4,
                "scene": summary
            }),
            png,
        ));
    }

    // Diagnostic path: validate options first, reject Quad view.
    let mut opts: RenderOptions =
        serde_json::from_value(args.clone()).map_err(|err| err.to_string())?;
    let engine_name = match args.get("engine") {
        None => "raster",
        Some(value) => match value.as_str() {
            Some("raster") => "raster",
            Some("path_tracer") => "path_tracer",
            _ => return Err("engine must be raster or path_tracer".into()),
        },
    };
    if engine_name == "path_tracer" {
        if args.get("view").is_none() {
            opts.view = CameraView::Perspective;
        }
        if args.get("shading").is_none() {
            opts.shading = ShadingMode::Solid;
        }
    }
    if opts.view == CameraView::Quad {
        return Err(
            "Diagnostic passes require a single-camera view (quad view is not supported)".into(),
        );
    }

    let (opts, beauty_png, metadata) = output::render_request(scene, args)?;
    if let Some(save_path) = args.get("save_path").and_then(|v| v.as_str()) {
        output::write_output_file(save_path, &beauty_png)?;
    }

    let diag = render_diagnostic_passes(scene, &opts, &passes, None)?;
    let (render_id, output_dir, managed) =
        mgr.allocate_bundle_dir(args.get("output_dir").and_then(|v| v.as_str()))?;
    let seed = args.get("seed").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let beauty_backend = match metadata.backend {
        Some(meteor::renderer::PathTraceBackend::Gpu) => "gpu",
        Some(_) => "cpu",
        None => "raster",
    };

    let manifest = write_diagnostic_bundle(
        &output_dir,
        "",
        &beauty_png,
        &diag,
        seed,
        beauty_backend,
        metadata.fallback.clone(),
        include_stats,
    )?;

    let mut rel_files = vec!["manifest.json".to_string()];
    for desc in &manifest.passes {
        rel_files.push(desc.path.clone());
    }
    let artifacts = mgr.register_bundle(&render_id, output_dir.clone(), managed, &rel_files);

    let png_bytes = beauty_png.len();
    let pass_names: Vec<&str> = passes.iter().map(|p| p.as_str()).collect();
    let summary = scene.summary();
    let data = json!({
        "view": opts.view,
        "shading": opts.shading,
        "png_bytes": png_bytes,
        "backend": metadata.backend,
        "fallback": metadata.fallback,
        "gpu_timings": metadata.gpu_timings,
        "preparation_ms": metadata.preparation_ms,
        "png_ms": metadata.png_ms,
        "effective_samples": metadata.effective_samples,
        "motion_time_samples": metadata.motion_time_samples,
        "fog_step_limited": metadata.fog_step_limited,
        "base64_preview_len": png_bytes.div_ceil(3) * 4,
        "render_id": render_id,
        "output_dir": output_dir.to_string_lossy(),
        "manifest_path": output_dir.join("manifest.json").to_string_lossy(),
        "manifest_url": format!("/api/renders/{render_id}/manifest.json"),
        "artifacts": artifacts,
        "passes": pass_names,
        "manifest": manifest,
        "scene": summary
    });

    let msg = format!(
        "Rendered {:?} {}x{} with passes [{}]",
        opts.view,
        opts.width,
        opts.height,
        pass_names.join(", ")
    );
    Ok(ToolOutput::with_image(msg, data, beauty_png))
}

pub(crate) fn media_capabilities_json() -> MediaCapabilities {
    probe_media_capabilities()
}

pub(super) fn register(definitions: &mut Vec<Value>) {
    let pass_enum = json!({
        "type": "array",
        "items": { "type": "string", "enum": ["beauty", "object_id", "depth", "normal", "albedo", "roughness", "uv"] }
    });
    let mut seq_props = serde_json::Map::new();
    for part in [
        json!({
            "mode": { "type": "string", "enum": ["animation", "turntable"], "default": "animation" },
            "engine": { "type": "string", "enum": ["raster", "path_tracer"], "default": "raster" },
            "backend": { "type": "string", "enum": ["cpu", "auto", "gpu"], "default": "cpu" },
            "denoise": { "type": "boolean", "default": false },
            "samples": { "type": "integer", "minimum": 1, "maximum": 4096, "default": 16 },
            "max_bounces": { "type": "integer", "minimum": 1, "maximum": 64, "default": 6 },
            "seed": { "type": "integer", "minimum": 0, "maximum": 4294967295u32, "default": 0 },
            "view": { "type": "string", "enum": ["camera", "perspective", "front", "back", "right", "left", "top", "bottom", "iso"] },
            "shading": { "type": "string", "enum": ["solid", "solid_wireframe", "wireframe"] },
            "width": { "type": "integer", "default": 512 },
            "height": { "type": "integer", "default": 512 },
            "camera_object": { "type": "string" }
        }),
        json!({
            "passes": pass_enum,
            "outputs": {
                "type": "array",
                "items": { "type": "string", "enum": ["frames", "sheet", "gif", "mp4"] },
                "default": ["frames"]
            },
            "output_dir": { "type": "string" },
            "overwrite": { "type": "boolean", "default": false },
            "sheet_columns": { "type": "integer", "minimum": 1, "maximum": 16, "default": 4 },
            "sheet_tile_size": { "type": "integer", "minimum": 64, "maximum": 1024, "default": 256 },
            "output_fps": { "type": "number" },
            "frame_start": { "type": "number" },
            "frame_end": { "type": "number" },
            "step": { "type": "number", "default": 1.0 },
            "clip": { "type": "string" }
        }),
        json!({
            "frame": { "type": "number" },
            "views": { "type": "integer", "minimum": 1, "maximum": 360, "default": 12 },
            "start_angle": { "type": "number", "default": 0.0 },
            "sweep": { "type": "number", "default": 360.0 },
            "angles": { "type": "array", "items": { "type": "number" } },
            "elevation": { "type": "number", "default": 20.0 },
            "distance": { "type": "number" },
            "pivot": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
            "pivot_object": { "type": "string" },
            "fov_deg": { "type": "number", "default": 45.0 },
            "ortho_height": { "type": "number" },
            "framing_margin": { "type": "number", "default": 1.18 },
            "allow_motion_blur": { "type": "boolean", "default": false },
            "max_output_bytes": { "type": "integer", "minimum": 0 },
            "synchronous": { "type": "boolean", "default": false }
        }),
    ] {
        if let Value::Object(map) = part {
            seq_props.extend(map);
        }
    }
    definitions.push(json!({
        "name": "render_sequence",
        "description": "Render an animation frame range or 360-degree/partial-sweep turntable sequence on an isolated scene snapshot, exporting numbered frames, paginated frame sheets, animated GIF, MP4 (via ffmpeg), and optional per-frame diagnostic passes. Runs as a cancellable background job (synchronous in CLI meteor exec).",
        "inputSchema": {
            "type": "object",
            "properties": Value::Object(seq_props)
        }
    }));
    definitions.push(json!({
        "name": "get_render_job",
        "description": "Poll the status, frame progress, warnings, and artifact URLs of a background render_sequence job.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "job_id": { "type": "string" }
            },
            "required": ["job_id"]
        }
    }));
    definitions.push(json!({
        "name": "cancel_render_job",
        "description": "Request cooperative cancellation of an active render_sequence job. Stops between frames and writes a partial manifest.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "job_id": { "type": "string" }
            },
            "required": ["job_id"]
        }
    }));
    definitions.push(json!({
        "name": "get_media_capabilities",
        "description": "Report available sequence export formats (frames, sheet, gif, mp4) and whether ffmpeg with libx264 is available.",
        "inputSchema": { "type": "object", "properties": {} }
    }));
}
