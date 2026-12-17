# Agent-native diagnostic and sequence rendering

Proposal for [roadmap section D](architecture-and-roadmap.md#d-agent-native-diagnostic--sequence-rendering). Tool names, formats and defaults below are proposed. The first deliverable is a still with beauty, depth and object IDs that an agent can read back and compare with a known scene.

## 1. Define one render result for stills and frames

Keep the existing beauty PNG and metadata. Add optional typed image buffers and a versioned JSON manifest in `crates/core/render`. Allocate only requested passes. Preserve the existing PNG entry points as wrappers, including `compare_reference`. A beauty-only request must skip all diagnostic work.

Start with a deterministic CPU visibility pass shared by raster and path-traced beauty, including GPU beauty. Resolve the same evaluated scene, camera, clip planes, resolution and frame. Trace one pixel-center ray per pixel against evaluated triangles using the existing BVH and material evaluation. Reuse the path tracer's prepared geometry where available. The existing `diagnostic.rs` projects one mesh orthographically for reconstruction. Keep its callers and coordinate conventions intact.

Sample the center of the shutter with a pinhole or orthographic camera. Exclude selection, grid, axes, outlines and post-processing. Apply material alpha-mask cutoffs, skip fully transparent surfaces and take the first remaining surface, including glass. Document that these crisp geometric boundaries can differ from blurred, blended or antialiased beauty. Denoiser guides alone cannot supply these semantics. Support single views first and reject explicit multi-pass quad views with a clear error until per-tile cameras are represented.

| Pass | Encoding | Meaning at a visible pixel |
| --- | --- | --- |
| `beauty` | Existing PNG | Display image using the selected renderer and effects |
| `object_id` | u32 × 1 | Positive ID of the visible object or linked instance |
| `depth` | f32 × 1 | Positive distance along camera forward from the eye plane, in scene units |
| `normal` | f32 × 3 | Unit world-space shading normal after normal and bump mapping, oriented toward the viewer |
| `albedo` | f32 × 3 | Linear base RGB after texture and graph evaluation, before illumination, emission or tone mapping |
| `roughness` | f32 × 1 | Evaluated material roughness in [0, 1] before BSDF remapping |
| `uv` | f32 × 2 | Interpolated mesh UV before slot transforms and wrapping, preserving seams and values outside [0, 1] |

Use zero for background ID and depth. Zero-fill other missing pixels and include a coverage mask when neither depth nor ID is present. Flag missing UV data separately from a legitimate (0, 0). Assign IDs once per job in sorted object-name order before visibility filtering. Include the ID, object name and instance source in the manifest. Compare independent renders by name since edits can change the numbering.

Write numeric planes as tightly packed little-endian binary files with interleaved channels, top-left origin and row-major order. Record relative paths, shape, type, channels, units, byte length and missing-value rules. Include frame time, resolution, camera projection, view and projection matrices with storage order and clip-space conventions, seed, actual beauty and diagnostic backends, fallback reason and sampling policy. Keep false-color previews separate. Never encode IDs or metric depth through a display color transform.

**Acceptance.** Decode a fixture with overlapping cubes, a linked instance and an alpha-cutout plane. Check exact IDs and silhouettes. Compare front-facing and off-axis depths with analytic camera-space depth. Reconstruct world positions and compare them with existing viewport picks. Verify that a raised cube has a measurable gap above the ground, and that a touching cube does not.

## 2. Expose passes to agents and the editor

- Add an optional `passes` array to `set_render_settings` and `render_viewport`. The settings tool stores an undoable default and returns the resolved list. Rendering emits files. An explicit request replaces the defaults, beauty is always included and an empty list requests beauty alone. Older scenes deserialize to beauty only. Validate names before rendering.
- Keep `save_path` pointing to the beauty PNG. Use an explicit `output_dir` or a managed per-request directory for the manifest and sidecars. Return one beauty preview and compact manifest metadata through MCP and HTTP tools. Expose managed artifacts by opaque render ID and allowlisted artifact name, with cleanup and expiry documented. CLI recipes can write persistent files. Never put full numeric arrays into scene JSON, WebSocket updates or tool logs.
- Preserve `/api/render.png` as a single PNG endpoint. Keep it and internal comparison renders beauty-only even when scene defaults include diagnostics. Use `/api/tool` or MCP for bundles. Update dispatch, schemas, HTTP services, the Render panel and `docs/native-modeling.md` together.
- Add a pass selector, legend, pixel inspector and download controls. Show linear depth in scene units, signed normals and object names. Provide per-object visible pixel counts, bounding boxes and depth ranges computed from the same buffers when requested. Label fully occluded objects as having no visible pixels.

Proposed `render_viewport` arguments

```json
{
  "view": "camera",
  "width": 768,
  "height": 768,
  "passes": ["depth", "normal", "albedo", "object_id", "roughness", "uv"],
  "output_dir": "renders/inspection"
}
```

**Acceptance.** Read the same manifest from MCP, HTTP and a CLI recipe. Check a tiled UV seam, normal map, graph-driven roughness and unlit albedo. Compare legacy PNG bytes with diagnostics disabled and enabled for a fixed CPU seed. Save, reopen and undo default changes. Verify that per-request overrides leave the scene and project revision unchanged.

## 3. Render animation ranges as cancellable jobs

Introduce `render_sequence` with `mode: "animation"`. Keep frame planning and rendering in core, encoding in foundation I/O and scheduling, progress and artifact access in the server. Share the still renderer and pass contract. Keep I/O independent of render internals by passing dimensions, pixel slices and timestamps to encoders.

1. Clone scene data once under the same short lock used by `render_viewport`. Release it before evaluating frames. Resolve the requested clip or current timeline on the snapshot. Default to its range and FPS. Generate `start + i * step` up to and including the end when aligned. Support fractional and negative frame numbers, require a positive step, and reject reversed or out-of-clip ranges. Index filenames by zero-based output ordinal and store source frames separately.
2. Evaluate each frame with `Scene::snapshot_at_frame` and the existing animation tracks. Resolve animated cameras, parents, lights, armatures, shape keys and modifiers. Center existing shutter sampling on each output frame. Derive reproducible per-frame seeds from the job seed and ordinal. Freeze the ID table for the entire run.
3. Preserve animation speed by default using output FPS equal to timeline FPS divided by step. An explicit output FPS changes playback speed only. Record exact presentation timestamps and duration. A 24 FPS timeline sampled at frames 1, 3, …, 47 produces 24 images at 12 FPS and lasts two seconds.
4. Preflight frame count, memory, disk estimates, requested codecs and destination conflicts. Use checked arithmetic and bounded queues. Start with one active render per job and bounded server concurrency. Stream completed frames to sinks and release buffers. Reuse static evaluated meshes and acceleration data only when geometry and transforms are unchanged.
5. Return a job ID for interactive use. Provide `get_render_job` and `cancel_render_job` with queued, running, completed, cancelled and failed states. Report completed frame count, current source frame, timings and errors. Check cancellation between frames and during long render or encoding work. Write temporary files, publish completed artifacts atomically and retain a partial manifest identifying valid frames. Leave existing destinations untouched by default.
6. Run CLI recipe steps synchronously through final encoding and propagate errors. Skip sequence side effects during interactive recipe opening, as for stills. Exclude output-producing operations from atomic editing batches. Keep job progress separate from scene history and revisions.

**Acceptance.** Compare a frame with a standalone still using the recorded seed and camera. Test fractional samples, constant holds, clip endpoints, moving cameras, deformations and motion blur. Edit the live scene during a job and verify isolation. Cancel midway and simulate a failed write. Confirm that no incomplete file is advertised as complete.

## 4. Generate turntable cameras

Add `mode: "turntable"` to the same job API. Freeze animation at a chosen frame, defaulting to the current frame. Use a world-space pivot, a named object's evaluated bounds center or the visible scene bounds center. Orbit the camera about world Z with fixed elevation, distance and projection. Keep lights, environment and object transforms fixed. Avoid writing camera objects, keyframes or active-camera changes.

Use `start_angle + i * sweep / views` for a full loop so 360° does not duplicate the first frame. Allow signed sweeps and explicit angle lists for front, side and three-quarter checks. For partial sweeps include both endpoints when there are at least two views. Fit the subject once using its bounding sphere, aspect ratio and framing margin. Preserve a user-specified distance or orthographic height. Record each resolved camera and angle in the frame manifest.

Proposed `render_sequence` arguments

```json
{
  "mode": "turntable",
  "frame": 24,
  "views": 12,
  "start_angle": 0,
  "sweep": 360,
  "elevation": 20,
  "width": 512,
  "height": 512,
  "output_fps": 6,
  "passes": ["object_id", "depth"],
  "outputs": ["frames", "sheet", "gif", "mp4"],
  "output_dir": "renders/turntable"
}
```

**Acceptance.** Twelve views yield angles 0° through 330° in 30° increments. Verify constant camera radius, stable framing, object identity and unchanged live camera state. Test off-center pivots, portrait frames, orthographic projection and empty scenes.

## 5. Export review media directly

| Output | Implementation | Verification |
| --- | --- | --- |
| Frames | Numbered beauty PNGs and requested numeric sidecars with a job manifest | Reopen every file and verify count, ordering, dimensions and ID stability |
| Frame sheet | Composite labeled thumbnails in Rust with configurable columns, tile size and bounded page dimensions | Check labels, partial last rows, pagination and aspect ratio |
| GIF | Enable GIF encoding in the existing image dependency. Stream frames with looping and cumulative centisecond timing | Decode frames and check duration, loop setting and palette quality |
| MP4 | Pipe display RGB frames directly to an FFmpeg process with H.264 and YUV420p. Use a configured executable and fixed argument list | Probe codec, frame count, FPS, duration, pixel format and first and last frames |

Require no user-written post-processing scripts. Detect FFmpeg and encoder support before rendering when MP4 is requested. Expose availability in the editor and tools. If unavailable, report the missing capability early and keep frames, sheet and GIF usable independently. Pad odd MP4 dimensions to even values and record the display crop. Bound encoder diagnostics, handle broken pipes and terminate the encoder on cancellation. Keep diagnostic sidecars lossless even for video-only beauty requests.

Add Animation and Turntable modes to the Render panel with range or orbit controls, output selection, projected frame count and duration, progress, cancel and artifact downloads. Keep transport in shared services. Provide one animation recipe and one turntable recipe that agents can execute unchanged.

## Release checks

Run `cargo fmt --all -- --check`, `cargo test --workspace`, `cargo clippy --workspace --all-targets`, `cargo test -p render --features gpu`, `node --test tests/viewport-mesh.mjs` and new manifest, job and panel tests. Exercise GPU beauty with CPU diagnostics on hardware. Check exact IDs and use documented numeric tolerances for depth, normals and materials.

Use a release server and the live viewport to check interaction during rendering, cancellation, downloads, save/reopen and undo. Compare still latency with diagnostics off and on. Measure peak memory, disk usage, frame throughput and navigation responsiveness on short and long runs of the same scene. Confirm image-buffer memory stays bounded as frame count grows. Keep generated media, manifests, local projects and logs out of commits.
