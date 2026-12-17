# Architecture, Implemented Capabilities & Roadmap

Meteor is a lightweight, standalone 3D modeling engine built in Rust around a **BMesh n-gon half-edge kernel** (`Object`, `Edit`, and `Sculpt` workflows), exposed to AI agents and users over **MCP (stdio)**, **HTTP/REST + WebSocket**, **CLI batch execution**, a **CPU software PNG rasterizer**, **GLB/OBJ/JSON exporters**, and a **Three.js live web viewport**.

---

## 1. Repository Architecture

| Component | Path | Responsibility |
| --- | --- | --- |
| Foundation | `crates/foundation/{math,assets,io}` | Vector, matrix and BVH operations, materials, HDR, PNG and file adapters. The io adapter also depends on core to read and write scenes. |
| Core | `crates/core/{mesh,animation,scene,render}` | Shared evaluation, playback and CPU rendering. Mesh owns reusable modifier kernels, including bevel, so playback never imports ops. |
| Modeling | `crates/modeling/ops` | Authoring operators, sculpting and multiresolution displacement editing. |
| Runtime | `crates/runtime/` | Reserved for player crates that depend only on foundation and core. |
| Library | `crates/meteor/` | Public facade and integration suites. |
| Server | `apps/server/` | CLI, MCP, HTTP, WebSocket and domain dispatch under `src/tools/`. |
| Editor | `web/main.js` | Three.js viewport, inspector, timeline and command console. |

### Scene synchronization

The editor connects to `/ws?mesh=1`. Each scene update carries an opaque `mesh_rev` string for each mesh source. Fetch `GET /api/mesh/{percent-encoded name}/{mesh_rev}.bin` once per revision per connection. Linked instances use their source. Reconnects clear the browser cache. Expired revisions return HTTP 404. The original `/ws` and `/api/scene` still supply nested JSON arrays.

A payload starts with ASCII `MET1`, a little-endian u32 closed-surface flag and 15 little-endian u32 scalar counts. Contiguous arrays follow in count order. The decoder is in `web/features/viewport/mesh-cache.js`.

| Type | Arrays in wire order |
| --- | --- |
| f32 | positions, normals, uvs, masks, curvatures |
| u32 | source_vert_ids, indices, material_indices, wire_edges |
| f32 | wire_positions, vert_positions, vert_masks |
| u8 | face_selected, wire_selected, vert_selected |

History shares mesh storage until mutation. Evaluation checks input storage identity, modifier values and dependencies before reusing geometry. Render buffers are built lazily. Local geometry survives object transforms unless a modifier uses world space. In combined solid and wire display the editor samples up to 40,000 edges per object. Edit mode and wireframe mode retain every edge.

### Subsystems
- **`mesh/src/bmesh/`** — Half-edge/loop n-gon topology (`BMVert`, `BMEdge`, `BMLoop`, `BMFace`), per-vertex sculpt `mask` and bone `weights`, `shape_keys` (`ShapeKey`), discrete signed vertex curvature (`curvatures` in `RenderMesh`), AABB/manifold validation (`validate`, `stats`), normal recomputation (`recompute_normals`, `recalculate_normals`).
- **`primitives.rs`** — Z-up mesh generators (`Cube`, `Plane`, `Grid`, `Circle`, `Cylinder`, `Cone`, `UvSphere`, `Icosphere`, `Torus`).
- **`curves.rs`** generates Catmull-Rom sweeps and editable Bézier curves with circle, square, ribbon or custom profiles.
- **`mesh/src/selection/`** — Edit-mode selection queries (`all`, `none`, `invert`, `by_ids`, `box`, `sphere`, `by_normal`, `extreme`, `closest_to`, `edge_loop`, `edge_ring`, `linked`, `more`, `less`, `boundary`, `face_group`) across `vertex` / `edge` / `face` modes.
- **`ops/src/edit/`** — Edit-mode operators: `transform_selection` (with pivots and proportional falloff), `extrude_region` (collective or `individual`), `inset_faces`, `bevel` (multi-segment edges/verts), `loop_cut`, `subdivide`, `bridge_edge_loops`, `spin` (lathe), `make_face`, `merge_vertices`, `delete_selected` (`Vertices`, `Edges`, `Faces`, `OnlyFaces`, `Dissolve`), `smooth_vertices`, `to_sphere`, `flatten`, `triangulate_selected`, `poke_faces`, `bisect_mesh`, `knife_cut_with_options` (view-projected cuts, occlusion control, interior endpoints), `edge_slide`, `vert_slide`, `grid_fill`, `mark_seam`, `unwrap_uvs_with_options` (`Lscm` / `Abf`), `diagnose_uv_overlaps`, `box_project_uvs`, `set_shade_smooth`, `assign_material_to_selected`, `assign_face_group`, `set_edge_crease`.
- **`ops/src/sculpt/`** — Sculpt brushes (`Draw`, `Clay`, `Crease`, `Grab`, `SnakeHook`, `Inflate`, `Flatten`, `Pinch`, `Smooth`, `Mask`) with X-symmetry, surface-ray snapping (`snap_to_surface` + `ray_origin`), Dyntopo local edge split/collapse, sliver edge flipping, and fold-guarded relaxation (`mesh_sliver_stats`), `sculpt_mask` (`Clear`, `Invert`, `Fill`, `Smooth`), `voxel_remesh_with_options` (narrow-band spatial-grid signed-winding SDF up to `256` resolution + Surface Nets all-quad extraction + Taubin smoothing), `shrinkwrap_to_mesh`, and `symmetrize_x`.
- **`mesh/src/modifiers/`** — Non-destructive modifier stack: `Mirror`, `SubdivisionSurface` (Catmull-Clark), `Solidify`, `Array` (linear/radial), `Bevel`, `Boolean` (`Union`, `Difference`, `Intersection`), `Multires` (hierarchical sculpt subdivision levels `0..=4` with per-level tangent-space displacements and sculpt masks), and `Armature` (Linear Blend Skinning).
- **`animation/src/armature.rs`** — Skeletal rigging (`Armature`, `Bone`, topological FK evaluation, `BoneConstraint::{Ik, CopyRotation, LimitRotation, TrackTo}` with iterative CCD IK + `pole_target`), distance-based `auto_weight_mesh`, `apply_armature_skinning` (LBS), and `ShapeKey` blendshape evaluation (`apply_shape_keys`).
- **`animation/src/timeline.rs`** — Timeline playback state (`AnimationData`, `frame_start`..`frame_end`, `fps`) and keyframe tracks (`AnimationTrack`, `AnimationTarget`) with `Constant`, `Linear`, and cubic Hermite `Bezier` interpolation across object TRS, bone TRS, and shape key values.
- **`material.rs`** samples embedded PNG/JPEG image data and procedural `Wood`, `Checker`, `Noise` (2D FBM), and `Voronoi` (2D Worley F1) textures, normal/bump maps (`sample_normal_tangent`, `bake_normal_png`), `AlphaMode` (`Opaque`, `Blend`, `Mask`), `transmission`/`ior`, and `subsurface`/`subsurface_color`.
- **`scene/src/scene/`** manages mesh, curve, text, linked instance, light (with area `size`/`size_y`), selectable camera (`ObjectData::Camera`, `active_camera`), armature (`ObjectData::Armature`), and empty objects, hierarchical collections (`collection_parents`), parenting, edit selection, shape keys, timeline evaluation (`set_frame`), undo/redo, checkpoints, and viewport payloads (including downsampled HDR environment previews).
- **`renderer.rs`** rasterizes CPU views (with per-triangle tangent-bitangent normal/bump mapping, sorted transparency/transmission pass, HDR IBL, ACES Filmic tone mapping, and wireframe armature bone overlays), projects viewport picks, and renders saved or selectable orthographic/perspective camera objects (`camera_object`).
- **`studio.rs`** stores scene render settings and implements 6-face omnidirectional `CubeShadowMap` point shadows, 3×3 per-sample rectangular area light integration & shadows, alpha-tested cutout shadows, `HdrEnvironment` (procedural physical sky dome + Radiance `.hdr` RGBE / PNG / JPEG equirectangular loader), radial backgrounds, ambient occlusion, bloom, and pixelation.
- **`placement.rs`** creates linked instances and samples surfaces for scattering.
- **`text.rs`** builds extruded 3D lettering from supplied strings using bitmap or proportional outline fonts with kerning, letter spacing, stroke width, alignment, and live editable `Text` objects.
- **`apps/server/src/tools/production.rs`** registers and dispatches batch, generation, material, camera, render settings, and comparison tools.
- **`apps/server/src/tools/rigging.rs`** registers and dispatches armature creation/editing, IK/FK bone posing, skin weighting, shape key, and timeline animation tools.
- **`io/src/`** — Binary glTF 2.0 (`.glb` with baked color/normal PNGs, `alphaMode`/`alphaCutoff`, `KHR_materials_transmission`, `KHR_materials_ior`, `cameras[]`, `KHR_lights_punctual`, `skins[]` + `inverseBindMatrices` + `JOINTS_0`/`WEIGHTS_0`, morph `targets[]`/`weights`, and `animations[]` with `STEP`/`LINEAR` sampling, evaluated rig constraints, and shared clip time origin), Wavefront `.obj`, and `.json` scene/OBJ import/export.

---

## 2. Implemented workflows

### Edit mode and curves

| Workflow | Native tools |
| --- | --- |
| Cut topology | `bisect_mesh` slices against a plane with optional clearing and fill. `knife_cut` supports 3D polylines, view-projected cuts (`view_dir`), `occlude_geometry` ray occlusion, and arbitrary interior endpoints. |
| Slide and fill | `mesh_ops` supports `edge_slide`, `vert_slide`, and `grid_fill` for an even closed edge loop with span and offset. |
| UV mapping | `mark_seam`, `unwrap_uvs` (`lscm` or `abf` Angle-Based Flattening), and `uv_overlap_check` in `mesh_ops` split UV fans at seams, relax coordinates, shelf-pack islands, and report flipped, degenerate, out-of-bounds, and overlapping triangles. `uv_project` supports box, planar, and cylindrical mapping. |
| Curve editing | `add_curve`, `edit_curve`, and `convert_curve_to_mesh` support handles, tilt, radius, cyclic paths, taper, and bevel profiles. `add_curve_mesh` builds a baked sweep. Closed profiles use outward winding. |

### Large scenes and procedural generation

- `execute_batch` commits scene edits as one undoable transaction. CLI `exec --fast` skips history snapshots for linear recipes.
- `add_instance` links geometry. GLB nodes share mesh data for compatible copies, and the Three.js viewport batches linked instances into GPU `InstancedMesh` draw calls. `scatter_objects` samples triangles by world-space area, with a seed, scale range, normal filter, and optional independent copies.
- `create_collection` and `collection_ops` manage hierarchical nested collections (`parent`, `children`, `clear_parent`, `recursive` visibility/offset, `add_objects`, `remove_objects`).
- `add_curve_mesh` builds tapered forms from supplied paths and radii. `add_text`, `edit_text`, and `convert_text_to_mesh` create and edit 3D lettering with `bitmap` or proportional `outline` fonts, kerning, letter spacing, stroke width, alignment, and live editable `Text` objects.

### Sculpting and retopology

- `add_modifier` (`type: "multires"`) and `modifier_ops` (`subdivide`, `set_level`, `delete_higher`, `apply_base`) provide hierarchical sculpt subdivision levels (`0..=4`) with per-level tangent-space displacements and persisted sculpt masks across `sculpt_stroke` and `sculpt_mask` (`clear`, `invert`, `fill`, `smooth`).
- `voxel_remesh` supports narrow-band SDF remeshing up to `max_resolution: 256` (`16..=256`, with `blend_iterations`) and bakes the full `Multires` surface when remeshing a `Multires` object.
- Dyntopo `sculpt_stroke` combines local edge split/collapse with sliver edge flipping and fold-guarded tangential relaxation to prevent pinched sliver triangles and wire edges.

### Materials, lighting and rendering

- `load_texture` embeds PNG or JPEG data into `color`, `normal`, or `bump` slots. `set_shader` and `set_material` configure `Noise`/`Voronoi`/`Wood`/`Checker` procedural textures, `normal_strength`/`bump_strength`, `alpha_mode` (`opaque`/`blend`/`mask` with `alpha_cutoff`), `transmission`/`ior`, and `subsurface`/`subsurface_color`.
- CPU rasterization renders per-triangle tangent-space normal/bump detail, a back-to-front sorted transparency & Fresnel transmission pass, 6-face omnidirectional point shadows, 3×3 per-sample rectangular area light lighting & shadows (`add_light` with `size`/`size_y`), and alpha-tested cutout shadows.
- `add_camera`, `set_active_camera`, and `set_camera` manage selectable perspective/orthographic camera objects (`camera_object` override on `render_viewport` and `pick_surface`).
- `set_environment` and `set_render_settings` control radial RGB backgrounds, `HdrEnvironment` (procedural physical sky dome or Radiance `.hdr` RGBE / PNG / JPEG equirectangular maps with diffuse/specular IBL and ACES Filmic exposure), filtered shadow maps, SSAO, bloom, and pixel size.
- GLB export emits `normalTexture`, `alphaMode`/`alphaCutoff`, `KHR_materials_transmission`, `KHR_materials_ior`, `cameras[]`, and `KHR_lights_punctual`, and the Three.js web UI provides matching Render & Post-FX controls (perspective/orthographic camera snapping, WebGL SSAO, `UnrealBloomPass`, pixelation, HDR IBL, and **Sync to CPU Renderer**).
- `compare_reference` returns normalized RGB mean absolute error and can write an absolute-difference image.

### Rigging, skinning and animation

- `add_armature`, `edit_armature` (`add_bone`, `remove_bone`, `reparent_bone`, `set_constraint`, `clear_constraints`), and `pose_bone` manage bone hierarchies, FK transforms, and constraints (`Ik` CCD solver with `pole_target`, `CopyRotation`, `LimitRotation`, `TrackTo`), rendered as bone overlays in both the CPU rasterizer and Three.js viewport.
- `skin_mesh` computes automatic distance-based vertex weights (`bind_auto` with `Modifier::Armature`) or manual weight assignments (`set_weights`), evaluated via Linear Blend Skinning after shape keys in `Scene::evaluated_mesh`.
- `shape_key_ops` (`add`, `set_value`, `remove`, `list`) creates and drives blendshapes/morph targets, paired with a Shape Keys inspector in the web UI.
- `animation_ops` (`set_frame`, `set_range`, `insert_keyframe`, `delete_keyframe`, `list_tracks`, `clear_tracks`) drives `Constant`, `Linear`, and `Bezier` tracks across object TRS, bone TRS, and shape key values, paired with a floating Animation Timeline scrubber/playback bar in the web UI.
- GLB export writes `skins[]` (with relative mesh-to-armature `inverseBindMatrices` and `JOINTS_0`/`WEIGHTS_0`), morph `targets[]`/`weights`, and `animations[]` sampling evaluated rig poses (with adaptive subdivision across constrained bone spans, mixed `Constant`+`Linear` hold samples, morph `STEP`/`LINEAR` interpolation, and shared time origins for negative keyframes).

### Interactive Web Viewport (`web/`)

- **Modes & Direct Canvas Manipulation:** `Object`, `Edit`, and `Sculpt` mode tabs with `TransformControls` 3D Move/Rotate/Scale gizmos (`G`/`R`/`S`) wired to `object_transform` and `transform_selection`.
- **Direct Picking & Box Select:** Raycast object picking in `Object` mode (`object_ops`), `Vert`/`Edge`/`Face` click picking (`closest_to`), and screen-space box marquee selection (`B` or `Shift+Drag` → `box` query) in `Edit` mode with live vertex point overlays.
- **Interactive Sculpting & Full Tool Parity:** Mouse-driven `sculpt_stroke` brush bar (`Draw`, `Clay`, `Crease`, `Grab`, `Snake Hook`, `Inflate`, `Flatten`, `Pinch`, `Smooth`, `Mask`, radius/strength/invert/SymX/Dyntopo, and `Remesh`), plus dynamic `/api/tools` schema-driven form generation in `AI Command` exposing every registered MCP tool.

See the [agent guide](native-modeling.md) for usage and the [sculpt recipe](../examples/sculpt_workflow.json) for a complete render and picking example.

## 3. Roadmap Status

All core architecture and workflow items (`Editing and geometry`, `Sculpting & Retopology`, `Materials, lighting and rendering`, `Rigging, Skinning & Animation`, and `Interactive Web Viewport`) are implemented.

## 4. Next-Tier Roadmap & Future Capabilities

### A. Global Illumination & Path Tracing

Implemented as an opt-in CPU still renderer. See [Path-traced stills](native-modeling.md#path-traced-stills) for controls and limitations.
- A BVH accelerates multi-bounce diffuse and glossy transport, including color bleeding and reflections between objects.
- Dielectric surfaces use Fresnel refraction and Beer–Lambert absorption. Closed meshes also support random-walk subsurface scattering.
- Next Event Estimation samples HDR environments, rectangular area emitters, emissive meshes, point lights, and directional sun lights. Multiple Importance Sampling combines the area and environment samples with BSDF sampling.

### B. Denoising & Headless GPU Acceleration
- The optional CPU and GPU à-trous denoisers use linear radiance, sample variance, albedo, shading normals, and depth to reduce noise in low-sample previews.
- The optional headless `wgpu` build enables compute path tracing for editor stills, MCP and HTTP requests, and CLI recipes. The Fast Preview preset uses four samples and six bounces with CPU fallback.
- The sub-second 1080p target remains a performance goal. See [Path-traced previews](native-modeling.md#path-traced-previews) for usage, limits, and measurements.

### C. Full PBR Texture Slots, Shader Nodes & Camera Optics

The [implementation plan](pbr-nodes-and-optics.md) divides this work into five milestones with compatibility rules and rendering tests for each.

- **Complete PBR Texture Mapping:** Extend `load_texture` beyond `color`, `normal`, and `bump` slots to support `roughness`, `metallic`, `emissive`, and `ao` (ambient occlusion) image maps with UV tiling/offset controls.
- **Lightweight Shader Node & Color-Ramp Graph:** Introduce a composable material node graph (Mix, ColorRamp, Fresnel, Noise/Voronoi coordinate mapping, Math/Vector ops) for procedural wear, edge masks, and layered shaders without hardcoding material variants.
- **Physical Camera Optics & Volumetrics:** Add thin-lens Depth of Field (aperture/f-stop and focus distance on `ObjectData::Camera`), temporal motion blur across `animation_ops` keyframes, and heterogeneous/homogeneous volumetric fog and god-rays.

### D. Agent-Native Diagnostic & Sequence Rendering

The [implementation plan](diagnostic-and-sequence-rendering.md) defines the pass formats, frame scheduling, turntable cameras, review exports and acceptance tests.

- **Multi-Pass AOV Output:** Allow `render_viewport` and `set_render_settings` to emit machine-readable Arbitrary Output Variables (`depth`, `normal`, `albedo`, `object_id`, `roughness`, `uv`) alongside the `beauty` pass so AI agents can programmatically verify silhouettes, scale, grounding, and material separation.
- **Batch Sequence & Turntable Rendering:** Add first-class sequence rendering across `animation_ops` frame ranges, automated multi-angle camera turntables, and direct frame-sheet / GIF / MP4 export for visual review without external post-processing scripts.

### E. Node-Based Procedural Geometry

The [implementation plan](procedural-geometry.md) covers reusable graphs, mesh attributes, curve sweeps, field-driven placement and integration with the modifier stack.

- **Procedural Geometry Graphs:** Introduce a Geometry Nodes-style directed acyclic graph beyond the fixed `Modifier` stack, enabling reusable parametric generators (stairs, foliage, architectural trims, procedural terrain) driven by exposed scalar/vector parameters.
- **Attribute & Instancing Fields:** Support per-vertex/per-face attribute propagation, curve-to-mesh sweeps, and field-driven `scatter_objects` / `add_instance` distributions (slope, curvature, proximity, and noise masks).

### F. Physics & Particle Simulation
- **Rigid-Body & Collision Baking:** Add rigid-body dynamics (gravity, friction, restitution, convex/mesh colliders) that bake directly into `animation_ops` keyframe tracks for deterministic playback and `.glb` export.
- **Deformable Cloth, Soft-Body & Fluid:** Support pinned cloth meshes, soft-body volume preservation, and basic smoke/liquid simulation caches for organic draping, capes, flags, and environmental effects.
- **Hair & Particle Systems:** Add strand/card hair grooming and particle emitters (sparks, dust, debris, rain) with instanced geometry rendering.

### G. Native `.blend` I/O & 3D Texture Painting
- **Direct `.blend` Read/Write Interop:** Support importing and exporting native Blender `.blend` scenes (meshes, materials, lights, cameras, armatures, and keyframe animations) alongside `.glb`, `.obj`, `.ply`, `.stl`, and `.json`.
- **3D Viewport Texture Painting:** Add brush-based albedo, roughness, metallic, and mask painting directly onto UV-unwrapped meshes via MCP tools and interactive canvas strokes in the web viewport.

### H. Live Browser & Viewport QA
- **End-to-End WebGL Verification:** Add automated headless-browser (Playwright/WebGL) test suites that render and inspect live Three.js viewport output against the CPU renderer.
- **Interactive Tool Parity Checks:** Continuously verify interactive `Sculpt` strokes (`sculpt_stroke`), `TransformControls` gizmos (`object_transform`, `transform_selection`), `Edit`-mode click/box picking (`closest_to`, `box`), camera switching, and animation timeline scrubbing in a real browser environment.


## Animated GLB interop

The native importer maps GLB nodes to editable scene objects and creates armatures for skin bindings. Imported inverse binds use mesh-local input coordinates, while authored Meteor rigs retain their rest-pose skinning path. Imported morph positions become editable shape keys. Clip ranges and animation keys are serialized with scene data. GLB export writes named animations and preserves imported inverse binds.

Viewport mesh buffers are decoded in workers for large scenes. The browser reuses unchanged revisions, renders a partial scene during loading, and batches compatible geometry for navigation.
