# Native modeling for AI agents

For image-based modeling, see [Reference modeling](reference-modeling.md) for input conventions, a complete CLI recipe, and the comparison and refinement tools.

## Discover the tools

| Connection | Tool discovery | Execute |
| --- | --- | --- |
| MCP | `tools/list` | `tools/call` with `name` and `arguments` |
| HTTP | `GET /api/tools` | `POST /api/tool` with `name` and `arguments` |
| CLI | `meteor tools` or `meteor tools sculpt_stroke` | `meteor exec <steps.json> [--json]` |

All three return schemas from the same source. From the repository root, run the CLI through Cargo to pick up source changes. On Windows with MSVC, run these commands in a Visual Studio Developer PowerShell.

```powershell
cargo run --release -p server -- tools voxel_remesh
cargo run --release -p server -- exec examples/sculpt_workflow.json --json
```

Each `exec` run starts an empty scene and executes the array in order. With `--json`, standard output carries one JSON object per completed step. A failure emits a final object with an `error` field and exits with status 1. A tool failure also includes its step number and tool name. Use a persistent MCP or HTTP session for interactive edits.

If an expected tool is missing, relaunch the server from a current build and query the schemas again. On Windows, stop any server running from `target/release/meteor.exe` if the rebuild cannot replace that file.

## Large recipes

Use `exec recipe.json --fast` for linear builds. The process skips per-step history and rejects recipes containing undo or redo. Add `--json` for machine-readable results. The CLI stops at the first error, and any earlier file writes persist.

For an interactive, undoable edit, send `execute_batch` with a `steps` array of tool calls. The scene commits once after all steps succeed. Send rendering, file export, comparison, history operations and checkpoints outside the batch. Use `get_scene_info` to inspect collections and render settings.

## Repeated geometry

- Use `add_instance` with a mesh or curve `source`. Copies follow the source geometry and have their own transforms and material slots. Compatible GLB nodes share one mesh. Delete linked copies before deleting the source.
- Use `add_curve_mesh` with explicit points and radii to model tapered forms. Build a source mesh or curve, assign its material, then scatter it over a target mesh. Hide the source and target when they serve only as construction objects.
- `scatter_objects` samples triangles by their world-space area. A fixed seed reproduces the distribution for the same triangulation. The normal filter uses world Z. Rotation varies around Z. Scale factors multiply the source scale. Each run creates a named collection.
- With `create_collection`, specify a name and a list of object names in `objects`. Calling it again replaces the membership. `collection_ops` accepts a name, a local position offset, and visibility.

```json
{
  "name": "scatter_objects",
  "arguments": {
    "name": "Surface Details", "source": "Detail", "target": "Surface",
    "count": 250, "seed": 42, "min_normal_z": 0.8,
    "scale_range": [0.7, 1.25], "random_rotation": true
  }
}
```

## Text, curves and materials

`add_text` creates extruded 8×8 bitmap lettering facing −Y. Use `size` for character height and `depth` for extrusion.

Create editable paths with `add_curve`. Pass `points` for automatic handles or `bezier_points` for explicit handles. Use `edit_curve.update_point` with a zero-based index. Each control point accepts position, handles, radius and tilt. Use `convert_curve_to_mesh` before mesh-only operations such as applying transforms, joining into the curve, or sculpting.

To texture an existing mesh, run these tools in order.

```json
[
  {"name":"uv_project","arguments":{"object":"Print","mode":"xz"}},
  {"name":"load_texture","arguments":{"material_name":"Photo","path":"photo.png"}},
  {"name":"set_shader","arguments":{"material_name":"Photo","assign_to_object":"Print","roughness":0.65}}
]
```

Planar, box and cylindrical projections cover the entire mesh. Use `mesh_ops` with `mark_seam` and `unwrap_uvs` for packed UV islands. Embedded image maps use RGB color. Transparency is outside the current surface shader.

## Camera and reference checks

The `examples/sculpt_workflow.json` recipe renders a front view and uses matching pixel coordinates with `pick_surface`.

Use `set_camera` with world-space `eye` and `target`. Supply `ortho_height` for the vertical field in world units, or omit it and use `fov_deg` for perspective. Set `view` to `camera` in both renders and picks. Use `set_environment.background` for center and edge RGB triples in [0, 1]. Enable `lighting` in `set_render_settings` to use scene lights and `shadows` for filtered shadow maps. The sun shines along its local negative Z axis.

`compare_reference` takes a PNG/JPEG `path`, a `camera` object with render options, and an optional difference image `save_path`. It resizes the reference to the render dimensions and returns mean absolute RGB error in [0, 1]. Zero means matching RGB pixels. Keep framing, shading and dimensions fixed between evaluations.

## Coordinates and scale

- The scene is right-handed and Z-up. Front looks from −Y, right from +X, and top from +Z.
- `get_scene_info` reports scene objects and bounds for sizing operations.
- Name the object you want to edit. Sculpt stroke points default to world coordinates. Brush radius and X symmetry are evaluated in the object's local space. Apply non-uniform scale before sculpting if you want a circular brush footprint in world space.

## Block out a head or other organic form

1. Add closed, overlapping primitives for the main volumes. Use `object_ops` with `operation: "join"` to put their geometry in a single object.
2. Run `voxel_remesh` to fuse the shells. Make overlaps thicker than a few voxels. Start with `blend_iterations: 2` or `3` to soften seams. Blending can shrink thin forms, so do this before adding ears, lids, and other details where practical. `smooth_iterations` polishes the extracted surface. The remesher limits resolution based on the mesh bounds, so requesting a very small voxel size eventually stops adding detail.
3. Inspect the front, profile, and three-quarter renders. Use broad Grab strokes for silhouette, then subdivide if the brush radius covers too few vertices for fine work.
4. Add detail with Draw, Crease, and Smooth. Render again after small batches of strokes and export with `export_model`.

## Turn a reference point on a render into a sculpt point

Render a single view with `render_viewport`. For example, use `{"view":"front","width":768,"height":768,"shading":"solid","show_grid":false,"show_axes":false}`.

Use pixel coordinates from that image at its original resolution. Set `camera.view` explicitly to the same single view and pass the same dimensions and any custom perspective `eye` or `target` to `pick_surface`.

```json
{
  "object": "Bust",
  "camera": {"view": "front", "width": 768, "height": 768},
  "pixels": [[360, 350], [376, 341], [393, 349]]
}
```

The returned `points` array contains world-space coordinates in input order. A miss is `null`. Replace missed pixels before constructing a brush path. The picker intersects the requested object's evaluated mesh, even if a different object is in front of it. Apply shape-changing modifiers before using those points on the base sculpt mesh. For a local region such as an eyelid or ear fold, render and pick again after changes that move the surface or alter the framing.

Pass the picked coordinates as `sculpt_stroke.points` with `world_space: true`. Set `symmetry_x: false` for independent edits on each side. For Grab, use the picked point as the start and set the end to the start plus the intended displacement.

## Agent workflow

Use the native modeling tools for geometry, sculpting, rendering, and export. Tool calls can run through MCP, the HTTP API, or a JSON command sequence with `meteor exec`.

1. Read the running server's schemas with MCP `tools/list`, HTTP `GET /api/tools`, or `meteor tools [name]` from the CLI.
2. Call `get_scene_info` before editing an existing scene. Name the target object explicitly in modeling calls.
3. Use the [native modeling guide](docs/native-modeling.md) for coordinates, camera settings, organic blockout, and how to take a sculpt point from a render.
4. Render the result from relevant angles, then export with `export_model`.

When testing local source changes, use `cargo run --release -p server -- tools` to build and discover the current tools. For large linear recipes run `cargo run --release -p server -- exec <steps.json> --fast`. In interactive sessions group scene changes with `execute_batch` and render after the transaction.

Use `set_camera` and `view: "camera"` for reproducible framing. Prefer `add_instance` and `scatter_objects` for repeated objects. Use modeling tools to build the source geometry. The [roadmap](docs/architecture-and-roadmap.md) lists supported features and known limits.

## Path-traced stills

Run `cargo run --release -p server -- exec examples/path_tracing.json --fast` to render the enclosed studio to `target/path-tracing.png`. The recipe includes diffuse color bleeding, an area emitter, a mirror, tinted glass, and wax.

Choose **Path Tracer** in the editor's Render panel and submit a still, or pass `engine: "path_tracer"` to `render_viewport` through MCP, HTTP or a CLI recipe. Send the same arguments as JSON to `POST /api/render.png` for a raw PNG. A GET request with an explicit engine accepts `view`, `shading`, `width`, `height`, `samples`, `max_bounces`, and `seed` in the query string. `compare_reference` accepts the engine and quality settings inside its `camera` object.

The tracer defaults to a solid perspective view, 32 samples per pixel, 8 bounces and seed 0. Select a camera for a composed perspective or orthographic view. Valid sample and bounce ranges are 1–4096 and 1–64. Higher sample counts reduce noise and increase render time. Grid, wireframe, selection, SSAO, and raster shadow maps are specific to raster rendering. Scene light objects require the **Scene lights** render setting. An HDR environment lights the whole scene. A procedural sky supplies illumination if the scene has no active emitter or environment.

Set `transmission` and `ior` for glass. For tinted closed volumes, `absorption_color` is the RGB fraction transmitted at `absorption_distance` scene units. The defaults are white and one scene unit. Use `subsurface` to mix in scattering, `subsurface_color` to set scattering albedo, and `subsurface_radius` to set RGB mean free paths in scene units. Each radius defaults to 0.1 scene units. Pass `null` to restore a new field's default. Use closed meshes with consistent outward normals for volume effects. Open geometry uses thin-surface transmission. Direct light connections test visibility along straight segments, so refraction through multiple interfaces is sampled by continuation rays and caustics from delta lights are outside this renderer's scope.

### CPU performance reference

A Windows release smoke test on the bundled studio scene used a 12-logical-processor machine and six bounces. Times include the HTTP request, scene preparation, tracing, and PNG encoding.

| Resolution | Samples per pixel | Wall time |
| --- | ---: | ---: |
| 512 × 512 | 2 | 2.34 s |
| 512 × 512 | 8 | 13.59 s |
| 1920 × 1080 | 1 | 5.96 s |
| 1920 × 1080 | 4 | 20.78 s |

The server's peak working set was 50.3 MiB. A material edit returned in 5 ms during the first 1080p render. A short Chrome orbit while rendering at 512 × 512 and 8 samples averaged 18.2 ms per frame on the AMD Radeon Direct3D 11 adapter. A separate five-run synthetic BVH build test had medians of 116 ms for 100,000 triangles and 1.46 s for 1,000,000 triangles.

## Path-traced previews

Build with `cargo build --release -p server --features gpu` to enable headless compute. The renderer requests a hardware adapter without opening a window. Choose **Fast Preview** in the Render panel to request four samples per pixel, six bounces, guided denoising, and automatic backend selection. Adjust the backend, denoising, or sampling controls for individual renders.

Pass `backend` and `denoise` to `render_viewport` with `engine: "path_tracer"`, or put them in the `camera` object for `compare_reference`. These fields also work in recipe steps and on `/api/render.png`. The default is `backend: "cpu"` and `denoise: false`. An `auto` request can fall back to the deterministic CPU renderer if GPU initialization or rendering fails. A `gpu` request requires GPU success. The tool response and PNG headers identify the backend and any fallback. The PNG endpoint exposes adapter and timing information for benchmarking.

GPU requests support up to 512 samples per still. GPU texture lookups use bilinearly filtered 256 × 256 tables across each material's used UV bounds. Fine or densely tiled texture detail can differ from CPU output. Denoising reduces noise and can soften fine reflected or refracted detail at low sample counts.

Run `python tests/path-tracing-benchmark.py --bin target/release/meteor.exe` on Windows to measure the bundled studio scene at 1080p, four samples, and six bounces. The script verifies GPU execution and records cold CLI and warm HTTP timings.

On the local AMD Radeon Vulkan adapter, ten warm requests had a median of **2.17 s** and a p95 of **2.31 s**. The cold CLI run took **9.93 s**. A representative warm request spent approximately 5 ms preparing the scene, 5 ms packing GPU data, 1.03 s in the trace pass, 42 ms filtering, 3 ms converting to RGBA, and 32 ms encoding PNG. The measured interval from GPU submission through readback was about 2.10 s and includes the compute passes. The one-second end-to-end target remains open.

In a separate 128 × 128 studio comparison against a 256-sample CPU render, GPU denoising reduced normalized RGB mean absolute error from 0.0935 to 0.0448 at four samples, from 0.0745 to 0.0417 at eight samples, and from 0.0491 to 0.0366 at 32 samples.

## Diagnostic passes and sequence rendering

### Diagnostic passes

Pass `passes` to `set_render_settings` (undoable scene default) or `render_viewport` (per-request override leaving scene state and revision unchanged). Supported pass names are `beauty`, `object_id`, `depth`, `normal`, `albedo`, `roughness`, and `uv`. Beauty-only requests skip all diagnostic tracing and preserve identical PNG output and `/api/render.png` / `compare_reference` behavior. Quad views are rejected for diagnostic passes.

Diagnostic passes run a deterministic CPU visibility pass against evaluated meshes using the exact resolved camera, clip planes, and resolution:

- `object_id`: tightly packed little-endian `u32` (0 = background; IDs assigned in sorted object-name order before visibility filtering and frozen across a sequence).
- `depth`: `f32` positive distance along camera forward from the eye plane in scene units (0 = background).
- `normal`: `f32 × 3` unit world shading normal oriented toward the viewer.
- `albedo`: `f32 × 3` linear base RGB before illumination, emission, and tone mapping.
- `roughness`: `f32` scalar in `[0, 1]`.
- `uv`: `f32 × 2` interpolated mesh UV before slot transforms and wrapping, paired with `uv_valid` (`u8`) to distinguish `(0, 0)` from missing UVs. When neither `depth` nor `object_id` is requested, a `coverage` (`u8`) mask is also written.

Bundles write a versioned `manifest.json` (`schema_version: 1`) recording camera matrices, pass descriptors, object ID table, and optional per-object visibility statistics (`pixel_count`, `bbox_px`, `depth_range`). Managed bundles are served via `/api/renders/<render_id>/<artifact>` using opaque IDs and allowlisted filenames (capped at 64 retained managed bundles with oldest inactive eviction).

### Animation and turntable sequences

Use `render_sequence` (with `mode: "animation"` or `mode: "turntable"`), `get_render_job`, `cancel_render_job`, and `get_media_capabilities` to render multi-frame sequences on an isolated scene snapshot:

- **Animation mode**: schedules `frame_start..=frame_end` with fractional or negative frame support and `step`, defaulting `output_fps` to `timeline_fps / step`, deriving deterministic per-frame seeds, and leaving existing non-empty `output_dir` untouched unless `overwrite: true`.
- **Turntable mode**: freezes animation at `frame` (defaulting to current frame), fits the subject bounding sphere once, and orbits world Z at fixed elevation without mutating live camera objects. Full 360° loops use `start_angle + i * sweep / views` (no duplicate seam frame); partial sweeps include both endpoints when `views >= 2`; explicit `angles` lists are also supported.
- **Review outputs**: `frames` (numbered PNGs + optional diagnostic sidecars), `sheet` (paginated labeled contact sheets up to 4096×4096), `gif` (streaming looping animated GIF with cumulative centisecond timing), and `mp4` (H.264 YUV420p piped to `ffmpeg`, with odd-dimension padding and `mp4_display_crop` metadata; `get_media_capabilities` / `GET /api/media-capabilities` probes `ffmpeg` + `libx264` upfront).

`render_sequence` runs as a cancellable background job over HTTP/MCP (up to 2 concurrent jobs, writing partial `manifest.json` on cancellation), executes synchronously through final encoding in `meteor exec` (see `examples/sequence_animation.json` and `examples/sequence_turntable.json`), and is excluded from `execute_batch`.

## Node-based procedural geometry

### Reusable geometry graphs and exposed parameters

Store reusable procedural `GeometryGraph` definitions in `SceneData.geometry_graphs` and bind them to mesh hosts via `SceneObject.geometry_graph` with typed parameter overrides (`Float`, `Int`, `Vector`, `Bool`, `String`). Graphs are topologically validated and compiled before committing (rejecting cycles across links, subgraphs, or object references, invalid sockets, nonfinite values, and over-budget expansions).

Evaluation order for a bound mesh host:

1. Read the base `BMesh` and apply shape keys.
2. Evaluate the bound `GeometryGraph` in host-local space (`GroupInput`, `BaseMesh`, `ObjectInput`, `Box`, `Grid`, `Math`, `VectorMath`, `Transform`, `Repeat`, `JoinGeometry`, `GroupReference`, `GroupOutput`).
3. Run enabled downstream `Modifier` stack entries on the graph's mesh output, passing live `GeneratedInstance` placements alongside (insert `RealizeInstances` before deforming copies with mesh modifiers).
4. Publish the evaluated result to the Three.js viewport (`THREE.InstancedMesh` batching), CPU rasterizer, CPU/GPU path tracer, diagnostic passes (under the host's object ID), picking, bounds, and OBJ/GLB exports.

### Named attributes, fields, curve sweeps, and field-driven instancing

- **Named attributes & fields**: `BMesh` stores copy-on-write vertex and face attribute layers (`Float`, `Vector`, `Int`, `Bool`) via `set_mesh_attribute` or `StoreAttribute`, propagated across `split_edge` and `JoinGeometry`/`Repeat`. Fields (`Position`, `Normal`, `Curvature`, `Slope`, `Proximity`, `Noise`, `NamedAttribute`, `Compare`, `MapRange`, `RandomValue`, `ConvertDomain`, `SetPosition`) evaluate lazily on the consuming domain.
- **Curve-to-mesh sweeps**: `CurveInput`, `ResampleCurve`, `Profile`, and `CurveToMesh` sweep custom or preset 2D profiles along editable `CurveObject` paths with UVs and cap materials.
- **Field-driven scattering**: `DistributePointsOnFaces`, `AlignToNormal`, `InstanceOnPoints`, and `RealizeInstances` sample triangles by world area with hard exclusions, clamped density acceptance, and independent per-channel RNG streams (changing scale preserves positions). `scatter_objects` accepts an optional `field_graph`, and `add_instance` accepts single-triangle surface sampling (`target`, `triangle_index`, `barycentric`).

Authoring tools: `set_geometry_graph`, `duplicate_geometry_graph`, `bind_geometry_graph`, `set_geometry_parameters`, `inspect_geometry_graph`, `bake_geometry_graph`, and `set_mesh_attribute`. See `examples/procedural_stairs.json`, `examples/procedural_terrain.json`, `examples/procedural_trim.json`, and `examples/procedural_foliage.json`.
