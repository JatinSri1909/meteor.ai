# Architecture, Implemented Capabilities & Roadmap

AI-Native Blender is a lightweight, standalone 3D modeling engine built in Rust around a **BMesh n-gon half-edge kernel** (`Object`, `Edit`, and `Sculpt` workflows), exposed to AI agents and users over **MCP (stdio)**, **HTTP/REST + WebSocket**, **CLI batch execution**, a **CPU software PNG rasterizer**, **GLB/OBJ/JSON exporters**, and a **Three.js live web viewport**.

---

## 1. Repository Architecture

| Component | Path | Responsibility |
| --- | --- | --- |
| **Core Geometry & Render Kernel** | `crates/blend_core/src/` | Pure Rust mesh data structures, operators, sculpting, modifiers, materials, software renderer, and exporters. |
| **Server & Tool Runtime** | `crates/blend_server/src/` | Unified tool dispatcher (`tools.rs`), MCP JSON-RPC 2.0 stdio transport (`mcp.rs`), HTTP + RFC 6455 WebSocket server (`http_ws.rs`), and CLI entrypoint (`main.rs`). |
| **Live Web Viewport** | `web/` | Browser-based Three.js viewport (`app.js`, `index.html`, `style.css`) with GPU `InstancedMesh` batching for linked instances, scene outliner, history timeline, transform/material/modifier inspectors, quad snapshot modal, and AI command console. |
| **Examples & Guides** | `examples/`, `docs/` | Declarative JSON tool-call modeling recipes and technical guides (`docs/native-modeling.md`). |

### Core Modules (`crates/blend_core/src/`)
- **`bmesh.rs`** — Half-edge/loop n-gon topology (`BMVert`, `BMEdge`, `BMLoop`, `BMFace`), per-vertex sculpt `mask`, discrete signed vertex curvature (`curvatures` in `RenderMesh`), AABB/manifold validation (`validate`, `stats`), normal recomputation (`recompute_normals`, `recalculate_normals`).
- **`primitives.rs`** — Z-up mesh generators (`Cube`, `Plane`, `Grid`, `Circle`, `Cylinder`, `Cone`, `UvSphere`, `Icosphere`, `Torus`).
- **`curves.rs`** generates Catmull-Rom sweeps and editable Bézier curves with circle, square, ribbon or custom profiles.
- **`selection.rs`** — Edit-mode selection queries (`all`, `none`, `invert`, `by_ids`, `box`, `sphere`, `by_normal`, `extreme`, `closest_to`, `edge_loop`, `edge_ring`, `linked`, `more`, `less`, `boundary`, `face_group`) across `vertex` / `edge` / `face` modes.
- **`edit_ops.rs`** — Edit-mode operators: `transform_selection` (with pivots and proportional falloff), `extrude_region` (collective or `individual`), `inset_faces`, `bevel` (multi-segment edges/verts), `loop_cut`, `subdivide`, `bridge_edge_loops`, `spin` (lathe), `make_face`, `merge_vertices`, `delete_selected` (`Vertices`, `Edges`, `Faces`, `OnlyFaces`, `Dissolve`), `smooth_vertices`, `to_sphere`, `flatten`, `triangulate_selected`, `poke_faces`, `bisect_mesh`, `knife_cut_with_options` (view-projected cuts, occlusion control, interior endpoints), `edge_slide`, `vert_slide`, `grid_fill`, `mark_seam`, `unwrap_uvs_with_options` (`Lscm` / `Abf`), `diagnose_uv_overlaps`, `box_project_uvs`, `set_shade_smooth`, `assign_material_to_selected`, `assign_face_group`, `set_edge_crease`.
- **`sculpt.rs`** — Sculpt brushes (`Draw`, `Clay`, `Crease`, `Grab`, `SnakeHook`, `Inflate`, `Flatten`, `Pinch`, `Smooth`, `Mask`) with X-symmetry, surface-ray snapping (`snap_to_surface` + `ray_origin`), Dyntopo local edge split/collapse, sliver edge flipping, and fold-guarded relaxation (`mesh_sliver_stats`), `sculpt_mask` (`Clear`, `Invert`, `Fill`, `Smooth`), `voxel_remesh_with_options` (narrow-band spatial-grid signed-winding SDF up to `256` resolution + Surface Nets all-quad extraction + Taubin smoothing), `shrinkwrap_to_mesh`, and `symmetrize_x`.
- **`modifiers.rs`** — Non-destructive modifier stack: `Mirror`, `SubdivisionSurface` (Catmull-Clark), `Solidify`, `Array` (linear/radial), `Bevel`, `Boolean` (`Union`, `Difference`, `Intersection`), and `Multires` (hierarchical sculpt subdivision levels `0..=4` with per-level tangent-space displacements and sculpt masks).
- **`material.rs`** samples embedded PNG/JPEG image data and procedural wood/checker textures, and stores PBR parameters.
- **`scene.rs`** manages mesh, curve, text, linked instance, light, camera and empty objects, hierarchical collections (`collection_parents`), parenting, edit selection, undo/redo, checkpoints, and viewport payloads.
- **`renderer.rs`** rasterizes CPU views, projects viewport picks, and renders a saved orthographic or perspective camera.
- **`studio.rs`** stores scene render settings and implements scene lights, shadow maps, radial backgrounds, ambient occlusion, bloom, and pixelation.
- **`placement.rs`** creates linked instances and samples surfaces for scattering.
- **`text.rs`** builds extruded 3D lettering from supplied strings using bitmap or proportional outline fonts with kerning, letter spacing, stroke width, alignment, and live editable `Text` objects.
- **`blend_server/src/tools/production.rs`** registers and dispatches batch, generation, material, camera, render settings, and comparison tools.
- **`export.rs`** — Binary glTF 2.0 (`.glb` with baked PNG textures), Wavefront `.obj`, and `.json` scene/OBJ import/export.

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

- `load_texture` embeds PNG or JPEG data in a scene material. `set_shader` and `set_material` edit the same material properties. GLB export embeds color maps.
- `set_camera` saves a scene camera for rendering and picking via `view: "camera"`. `set_environment` controls a radial RGB background.
- `set_render_settings` controls scene lighting, filtered shadow maps, screen-space ambient occlusion, bloom, and pixel size. The CPU preview uses a metallic and roughness approximation plus emissive color.
- `compare_reference` returns normalized RGB mean absolute error and can write an absolute-difference image.

See the [agent guide](native-modeling.md) for usage and the [Lilac Square recipe](../examples/lilac_square/studio.json) for a complete camera and lighting setup.

## 3. What is left to implement

### A. Materials, lighting and rendering

- Add procedural noise and Voronoi maps, normal and bump maps, alpha blending, transmission, and subsurface scattering.
- Extend the single shadow projection per light to omnidirectional point shadows, physically sampled area lights, and HDR environments.
- Add multiple selectable camera objects, camera and light export, and matching real-time web preview controls for CPU post-processing effects.

### B. Rigging, Skinning & Animation
- Not yet started: **Armatures / Bones** (`ObjectData::Armature`), vertex weight groups / skinning, IK/FK constraints, **Shape Keys / Blendshapes**, timeline/keyframe interpolation, and animated `.glb` export.

### C. Interactive Web Viewport (`web/`)
- **Interactive Sculpting & Direct Canvas Manipulation:** `web/index.html` currently toggles only `Object` and `Edit` modes (no `Sculpt` mode tab or mouse-driven brush strokes), lacks interactive 3D Move/Rotate/Scale gizmos, and lacks direct viewport click/box picking for vertices, edges, and faces.
- **Full Tool Panel Parity:** The Web UI's `AI Command` dropdown exposes only 8 basic modeling operators directly (`add_primitive`, `extrude_region`, `inset_faces`, `bevel`, `loop_cut`, `subdivide`, `select_elements`, `set_material`), requiring `Custom JSON…` for `sculpt_stroke`, `voxel_remesh`, `sculpt_mask`, `add_curve_mesh`, `shrinkwrap`, and `bridge_edge_loops`.
