# Meteor project memory

Meteor is a Rust modeling engine with a BMesh kernel, an MCP and HTTP server, and a Three.js editor. See the [architecture and roadmap](docs/architecture-and-roadmap.md) for the subsystem boundaries and longer-term work.

## Decisions

- The mesh crate's `loft` builds smooth surfaces between matching closed rings with per-corner UV seams. Image maps use bilinear filtering in native previews and mipmaps in the editor.

- The Rust scene is authoritative. The editor uses revisioned binary meshes over HTTP with WebSocket scene metadata.
- Modeling tools and recipes are public interfaces. Keep existing scene files readable and make each user gesture a coherent undo step.
- Interactive recipe opening is for editing. Run a recipe with the CLI to generate its render and export outputs.
- CPU path tracing is opt-in for stills through the Render panel, HTTP, MCP, and recipes. It renders a scene snapshot with evaluated meshes and keeps editor updates independent of the render. Closed geometry supports distance-based glass absorption and random-walk subsurface scattering. Open transmissive geometry uses a thin surface.
- Path-traced stills support opt-in guided denoising and headless GPU compute via the Cargo `gpu` feature. The CPU path remains the deterministic default. Fast Preview requests GPU with CPU fallback and reports which backend ran.
- PBR texture slots (`color`/`base_color`, `normal`, `bump`, `roughness`, `metallic`, `emissive`, `ao`) support per-slot UV scale/offset, channel selection, sRGB emissive decoding, GLB ORM/emissive/`KHR_texture_transform` round-tripping, and per-material-group Three.js viewport binding.
- Materials support an optional validated, topologically compiled `MaterialGraph` (`Geometry`, `Mapping`, `Noise`, `Voronoi`, `Math`, `VectorMath`, `Fresnel`, `ColorRamp`, `Mix`, `SlotInput`, `ImageTexture`, `SurfaceOutput`). UV-only graphs bake to GPU texture tables; view/position/normal/curvature-dependent graphs run on CPU with automatic GPU fallback and a labeled base-material preview in the viewport.
- Cameras support optional thin-lens depth of field (`CameraOptics` with 24 mm sensor height, `focus_distance`, `f_stop`, near/far clipping, and 3D focus-plane guide). Path-traced stills support keyframe-based motion blur (`shutter_frames`, `motion_samples`, unbiased equal-weight temporal strata, isolated snapshots) and world-space volumetric fog/god-rays (analytic Beer–Lambert + Henyey–Greenstein single scattering with direct-light fog attenuation and heterogeneous 3D world-space noise; GPU requests fall back to CPU with an explicit reason).
- Diagnostic passes (`object_id`, `depth`, `normal`, `albedo`, `roughness`, `uv`, plus `uv_valid`/`coverage` masks and per-object visibility stats) run a deterministic CPU visibility pass and write tightly packed little-endian binary sidecars plus a versioned `manifest.json` served via allowlisted `/api/renders/<id>/<artifact>` URLs. `render_sequence` supports cancellable background `animation` and `turntable` jobs (synchronous in `meteor exec`, excluded from `execute_batch`) exporting numbered frames, paginated labeled contact sheets, streaming GIFs, and FFmpeg `libx264` MP4s (probed upfront via `get_media_capabilities`).
- Procedural geometry graphs (`SceneData.geometry_graphs` + `SceneObject.geometry_graph` bindings) run topologically compiled DAGs before downstream modifiers with typed parameter overrides, cycle/budget validation, copy-on-write vertex/face named attributes (`BMesh.attributes`), curve-to-mesh sweeps, and field-driven instancing (`Slope`, `Curvature`, `Proximity`, `Noise`, `NamedAttribute`) rendered via `THREE.InstancedMesh`, CPU/GPU renderers, diagnostic passes, and explicit `bake_geometry_graph`.
- Keep asset-specific generators with local projects. The Rust workspace contains reusable modeling and reconstruction tools.

## Editor workflows

- [Reference modeling](docs/reference-modeling.md) fits labeled orthographic views in the Rust reconstruction crate. The editor, MCP, HTTP and CLI share one working reference session per server. Workers use isolated meshes, and accepting creates a new static mesh in one undo step. Session snapshots under the project directory's `references/` folder are separate from scene files.
- Matched surface features across calibrated views guide local depth fitting. Camera angle estimation requires known noncoplanar world landmarks. Texture baking blends foreground samples and can estimate color on unseen symmetric surfaces. Silhouette scores still measure outlines. Unordered photo calibration and rig generation remain open.

- Local projects use Meteor scene JSON in `projects/` or the directory set by `METEOR_PROJECT_DIR`. The project browser supports search, sorting, duplication, and recovery. Saves capture a WebP thumbnail from the editor camera.
- OBJ and GLB uploads create native editable meshes. GLB import preserves inverse binds, vertex influences, morph positions, and named animation clips. The editor and View mode support clip selection, playback speed, looping, and scrubbing. Rotation and cubic spline channels are sampled into native tracks.
- Native primitive meshes retain their creation shape in scene JSON for outliner icons. Meshes without that metadata use the generic mesh icon.
- Large scenes load visible mesh revisions progressively, decode mesh batches in workers, batch compatible opaque meshes, and use simplified shading during navigation.

## Performance reference

Five hardware-accelerated Chrome runs on the AMD Radeon Direct3D 11 adapter gave Solstice a median of 0.37 seconds to first visible geometry, 1.26 seconds to completed mesh preparation, and 60 FPS during orbit and zoom at 1280 × 800. Median navigation p95 frame time was 16.8 ms with 60 draw calls. The server was ready after 0.51 seconds. One preparation run took 2.01 seconds. Use `tests/viewport-benchmark.py` to repeat the hardware benchmark. Record SwiftShader results separately.

The headless GPU preview benchmark on AMD Radeon Vulkan delivered 1080p at four samples and six bounces in a 2.17 s warm median over ten renders. GPU tracing and submission through readback dominate the remaining time. See [Path-traced previews](docs/native-modeling.md#path-traced-previews).

## Current priorities

- Verify large-scene startup and interaction with Solstice when the local fixture is available.
- Validate imported animation fidelity for unusual files and continue measuring full-quality shader warmup independently from mesh preparation.

Record durable decisions, verified limitations, and the next actionable work here as they change. Keep credentials and private session details out of this file.
