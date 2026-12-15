# Architecture, Implemented Capabilities & Roadmap

AI-Native Blender is a lightweight, standalone 3D modeling engine built in Rust around a **BMesh n-gon half-edge kernel** (`Object`, `Edit`, and `Sculpt` workflows), exposed to AI agents and users over **MCP (stdio)**, **HTTP/REST + WebSocket**, **CLI batch execution**, a **CPU software PNG rasterizer**, **GLB/OBJ/JSON exporters**, and a **Three.js live web viewport**.

---

## 1. Repository Architecture

| Component | Path | Responsibility |
| --- | --- | --- |
| **Core Geometry & Render Kernel** | `crates/blend_core/src/` | Pure Rust mesh data structures, operators, sculpting, modifiers, materials, software renderer, and exporters. |
| **Server & Tool Runtime** | `crates/blend_server/src/` | Unified tool dispatcher (`tools.rs`), MCP JSON-RPC 2.0 stdio transport (`mcp.rs`), HTTP + RFC 6455 WebSocket server (`http_ws.rs`), and CLI entrypoint (`main.rs`). |
| **Live Web Viewport** | `web/` | Browser-based Three.js viewport (`app.js`, `index.html`, `style.css`) with GPU `InstancedMesh` batching for linked instances, `EffectComposer` post-processing (perspective/orthographic SSAO, `UnrealBloomPass`, pixelation), HDR `PMREMGenerator` IBL, selectable camera snapping, Render & Post-FX panel, skeleton visualization, Shape Keys inspector, floating Animation Timeline scrubber/playback bar, scene outliner, history timeline, transform/material/modifier inspectors, quad snapshot modal, and AI command console. |
| **Examples & Guides** | `examples/`, `docs/` | Declarative JSON tool-call modeling recipes and technical guides (`docs/native-modeling.md`). |

### Core Modules (`crates/blend_core/src/`)
- **`bmesh.rs`** — Half-edge/loop n-gon topology (`BMVert`, `BMEdge`, `BMLoop`, `BMFace`), per-vertex sculpt `mask` and bone `weights`, `shape_keys` (`ShapeKey`), discrete signed vertex curvature (`curvatures` in `RenderMesh`), AABB/manifold validation (`validate`, `stats`), normal recomputation (`recompute_normals`, `recalculate_normals`).
- **`primitives.rs`** — Z-up mesh generators (`Cube`, `Plane`, `Grid`, `Circle`, `Cylinder`, `Cone`, `UvSphere`, `Icosphere`, `Torus`).
- **`curves.rs`** generates Catmull-Rom sweeps and editable Bézier curves with circle, square, ribbon or custom profiles.
- **`selection.rs`** — Edit-mode selection queries (`all`, `none`, `invert`, `by_ids`, `box`, `sphere`, `by_normal`, `extreme`, `closest_to`, `edge_loop`, `edge_ring`, `linked`, `more`, `less`, `boundary`, `face_group`) across `vertex` / `edge` / `face` modes.
- **`edit_ops.rs`** — Edit-mode operators: `transform_selection` (with pivots and proportional falloff), `extrude_region` (collective or `individual`), `inset_faces`, `bevel` (multi-segment edges/verts), `loop_cut`, `subdivide`, `bridge_edge_loops`, `spin` (lathe), `make_face`, `merge_vertices`, `delete_selected` (`Vertices`, `Edges`, `Faces`, `OnlyFaces`, `Dissolve`), `smooth_vertices`, `to_sphere`, `flatten`, `triangulate_selected`, `poke_faces`, `bisect_mesh`, `knife_cut_with_options` (view-projected cuts, occlusion control, interior endpoints), `edge_slide`, `vert_slide`, `grid_fill`, `mark_seam`, `unwrap_uvs_with_options` (`Lscm` / `Abf`), `diagnose_uv_overlaps`, `box_project_uvs`, `set_shade_smooth`, `assign_material_to_selected`, `assign_face_group`, `set_edge_crease`.
- **`sculpt.rs`** — Sculpt brushes (`Draw`, `Clay`, `Crease`, `Grab`, `SnakeHook`, `Inflate`, `Flatten`, `Pinch`, `Smooth`, `Mask`) with X-symmetry, surface-ray snapping (`snap_to_surface` + `ray_origin`), Dyntopo local edge split/collapse, sliver edge flipping, and fold-guarded relaxation (`mesh_sliver_stats`), `sculpt_mask` (`Clear`, `Invert`, `Fill`, `Smooth`), `voxel_remesh_with_options` (narrow-band spatial-grid signed-winding SDF up to `256` resolution + Surface Nets all-quad extraction + Taubin smoothing), `shrinkwrap_to_mesh`, and `symmetrize_x`.
- **`modifiers.rs`** — Non-destructive modifier stack: `Mirror`, `SubdivisionSurface` (Catmull-Clark), `Solidify`, `Array` (linear/radial), `Bevel`, `Boolean` (`Union`, `Difference`, `Intersection`), `Multires` (hierarchical sculpt subdivision levels `0..=4` with per-level tangent-space displacements and sculpt masks), and `Armature` (Linear Blend Skinning).
- **`rigging.rs`** — Skeletal rigging (`Armature`, `Bone`, topological FK evaluation, `BoneConstraint::{Ik, CopyRotation, LimitRotation, TrackTo}` with iterative CCD IK + `pole_target`), distance-based `auto_weight_mesh`, `apply_armature_skinning` (LBS), and `ShapeKey` blendshape evaluation (`apply_shape_keys`).
- **`animation.rs`** — Timeline playback state (`AnimationData`, `frame_start`..`frame_end`, `fps`) and keyframe tracks (`AnimationTrack`, `AnimationTarget`) with `Constant`, `Linear`, and cubic Hermite `Bezier` interpolation across object TRS, bone TRS, and shape key values.
- **`material.rs`** samples embedded PNG/JPEG image data and procedural `Wood`, `Checker`, `Noise` (2D FBM), and `Voronoi` (2D Worley F1) textures, normal/bump maps (`sample_normal_tangent`, `bake_normal_png`), `AlphaMode` (`Opaque`, `Blend`, `Mask`), `transmission`/`ior`, and `subsurface`/`subsurface_color`.
- **`scene.rs`** manages mesh, curve, text, linked instance, light (with area `size`/`size_y`), selectable camera (`ObjectData::Camera`, `active_camera`), armature (`ObjectData::Armature`), and empty objects, hierarchical collections (`collection_parents`), parenting, edit selection, shape keys, timeline evaluation (`set_frame`), undo/redo, checkpoints, and viewport payloads (including downsampled HDR environment previews).
- **`renderer.rs`** rasterizes CPU views (with per-triangle tangent-bitangent normal/bump mapping, sorted transparency/transmission pass, HDR IBL, ACES Filmic tone mapping, and wireframe armature bone overlays), projects viewport picks, and renders saved or selectable orthographic/perspective camera objects (`camera_object`).
- **`studio.rs`** stores scene render settings and implements 6-face omnidirectional `CubeShadowMap` point shadows, 3×3 per-sample rectangular area light integration & shadows, alpha-tested cutout shadows, `HdrEnvironment` (procedural physical sky dome + Radiance `.hdr` RGBE / PNG / JPEG equirectangular loader), radial backgrounds, ambient occlusion, bloom, and pixelation.
- **`placement.rs`** creates linked instances and samples surfaces for scattering.
- **`text.rs`** builds extruded 3D lettering from supplied strings using bitmap or proportional outline fonts with kerning, letter spacing, stroke width, alignment, and live editable `Text` objects.
- **`blend_server/src/tools/production.rs`** registers and dispatches batch, generation, material, camera, render settings, and comparison tools.
- **`blend_server/src/tools/rigging.rs`** registers and dispatches armature creation/editing, IK/FK bone posing, skin weighting, shape key, and timeline animation tools.
- **`export.rs`** — Binary glTF 2.0 (`.glb` with baked color/normal PNGs, `alphaMode`/`alphaCutoff`, `KHR_materials_transmission`, `KHR_materials_ior`, `cameras[]`, `KHR_lights_punctual`, `skins[]` + `inverseBindMatrices` + `JOINTS_0`/`WEIGHTS_0`, morph `targets[]`/`weights`, and `animations[]` with `STEP`/`LINEAR` sampling, evaluated rig constraints, and shared clip time origin), Wavefront `.obj`, and `.json` scene/OBJ import/export.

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

See the [agent guide](native-modeling.md) for usage and the [Lilac Square recipe](../examples/lilac_square/studio.json) for a complete camera and lighting setup.

## 3. What is left to implement

### A. Interactive Web Viewport (`web/`)
- **Interactive Sculpting & Direct Canvas Manipulation:** `web/index.html` currently toggles only `Object` and `Edit` modes (no `Sculpt` mode tab or mouse-driven brush strokes), lacks interactive 3D Move/Rotate/Scale gizmos, and lacks direct viewport click/box picking for vertices, edges, and faces.
- **Full Tool Panel Parity:** The Web UI's `AI Command` dropdown exposes 19 operators directly (`add_primitive`, `extrude_region`, `inset_faces`, `bevel`, `loop_cut`, `subdivide`, `select_elements`, `set_material`, `add_light`, `add_camera`, `set_active_camera`, `set_environment`, `set_render_settings`, `add_armature`, `edit_armature`, `pose_bone`, `skin_mesh`, `shape_key_ops`, `animation_ops`), requiring `Custom JSON…` for `sculpt_stroke`, `voxel_remesh`, `sculpt_mask`, `add_curve_mesh`, `shrinkwrap`, `bridge_edge_loops`, `knife_cut`, `bisect_mesh`, and other advanced modeling/UV tools.
