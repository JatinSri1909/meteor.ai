# Architecture, Implemented Capabilities & Roadmap

AI-Native Blender is a lightweight, standalone 3D modeling engine built in Rust around a **BMesh n-gon half-edge kernel** (`Object`, `Edit`, and `Sculpt` workflows), exposed to AI agents and users over **MCP (stdio)**, **HTTP/REST + WebSocket**, **CLI batch execution**, a **CPU software PNG rasterizer**, **GLB/OBJ/JSON exporters**, and a **Three.js live web viewport**.

---

## 1. Repository Architecture

| Component | Path | Responsibility |
| --- | --- | --- |
| **Core Geometry & Render Kernel** | `crates/blend_core/src/` | Pure Rust mesh data structures, operators, sculpting, modifiers, materials, software renderer, and exporters. |
| **Server & Tool Runtime** | `crates/blend_server/src/` | Unified tool dispatcher (`tools.rs`), MCP JSON-RPC 2.0 stdio transport (`mcp.rs`), HTTP + RFC 6455 WebSocket server (`http_ws.rs`), and CLI entrypoint (`main.rs`). |
| **Live Web Viewport** | `web/` | Browser-based Three.js viewport (`app.js`, `index.html`, `style.css`) with scene outliner, history timeline, transform/material/modifier inspectors, quad snapshot modal, and AI command console. |
| **Examples & Guides** | `examples/`, `docs/` | Declarative JSON tool-call modeling recipes and technical guides (`docs/native-modeling.md`). |

### Core Modules (`crates/blend_core/src/`)
- **`bmesh.rs`** — Half-edge/loop n-gon topology (`BMVert`, `BMEdge`, `BMLoop`, `BMFace`), per-vertex sculpt `mask`, discrete signed vertex curvature (`curvatures` in `RenderMesh`), AABB/manifold validation (`validate`, `stats`), normal recomputation (`recompute_normals`, `recalculate_normals`).
- **`primitives.rs`** — Z-up mesh generators (`Cube`, `Plane`, `Grid`, `Circle`, `Cylinder`, `Cone`, `UvSphere`, `Icosphere`, `Torus`).
- **`curves.rs`** — Catmull-Rom spline tube/ribbon mesh generation (`build_curve_mesh`) with per-point or tapered radii, vertical squash (`aspect_y`), end caps, and `mirror_x`.
- **`selection.rs`** — Edit-mode selection queries (`all`, `none`, `invert`, `by_ids`, `box`, `sphere`, `by_normal`, `extreme`, `closest_to`, `edge_loop`, `edge_ring`, `linked`, `more`, `less`, `boundary`, `face_group`) across `vertex` / `edge` / `face` modes.
- **`edit_ops.rs`** — Edit-mode operators: `transform_selection` (with pivots and proportional falloff), `extrude_region` (collective or `individual`), `inset_faces`, `bevel` (multi-segment edges/verts), `loop_cut`, `subdivide`, `bridge_edge_loops`, `spin` (lathe), `make_face`, `merge_vertices`, `delete_selected` (`Vertices`, `Edges`, `Faces`, `OnlyFaces`, `Dissolve`), `smooth_vertices`, `to_sphere`, `flatten`, `triangulate_selected`, `poke_faces`, `box_project_uvs`, `set_shade_smooth`, `assign_material_to_selected`, `assign_face_group`, `set_edge_crease`.
- **`sculpt.rs`** — Sculpt brushes (`Draw`, `Clay`, `Crease`, `Grab`, `SnakeHook`, `Inflate`, `Flatten`, `Pinch`, `Smooth`, `Mask`) with X-symmetry, surface-ray snapping (`snap_to_surface` + `ray_origin`), Dyntopo local edge split & collapse, `sculpt_mask` (`Clear`, `Invert`, `Fill`, `Smooth`), `voxel_remesh` (spatial-grid signed-winding SDF + Surface Nets all-quad extraction + Taubin smoothing), `shrinkwrap_to_mesh`, and `symmetrize_x`.
- **`modifiers.rs`** — Non-destructive modifier stack: `Mirror`, `SubdivisionSurface` (Catmull-Clark), `Solidify`, `Array` (linear/radial), `Bevel`, and `Boolean` (`Union`, `Difference`, `Intersection`).
- **`material.rs`** — PBR `Material` (`base_color`, `metallic`, `roughness`, `emissive`) with baked procedural `Wood` and `Checker` textures.
- **`scene.rs`** — Scene graph (`Scene`, `SceneObject`, `ObjectData::{Mesh, Light, Empty}`), parent hierarchy transforms, `InteractionMode::{Object, Edit}`, undo/redo stack, checkpoints, and WebSocket payload serialization.
- **`renderer.rs`** — Pure CPU rasterizer supporting `Quad`, `Perspective`, `Front`, `Back`, `Right`, `Left`, `Top`, `Bottom`, and `Iso` views; `Solid`, `SolidWireframe`, `Wireframe` shading; curvature `cavity` shading, Fresnel `rim_shading`, sculpt mask tinting, and PNG encoding.
- **`export.rs`** — Binary glTF 2.0 (`.glb` with baked PNG textures), Wavefront `.obj`, and `.json` scene/OBJ import/export.

---

## 2. What Is Left to Implement

### A. Edit-Mode & Curve Modeling
- **Knife Cut & Bisect (`knife` / `bisect`):** Freeform edge cuts across arbitrary faces/loops and planar slice cuts (currently only structured quad `loop_cut` and uniform `subdivide` exist).
- **Edge & Vertex Slide (`edge_slide` / `vert_slide`):** Sliding selected topology strictly along adjacent edges without altering the surrounding silhouette.
- **Structured `grid_fill`:** `make_face` creates a single N-gon face instead of filling closed loops with an interpolated quad grid.
- **Seam-Based UV Unwrapping:** `BMEdge.seam` exists in `bmesh.rs`, but only `box_project_uvs` is implemented — LSCM/ABF seam unwrapping and UV island packing are missing.
- **Live Editable Curves & Winding Fix:** `add_curve_mesh` immediately bakes to a static `BMesh` (there is no editable `ObjectData::Curve` with Bezier handles or bevel profiles), and swept tubes can wind inward for signed SDF `voxel_remesh` unless `recalculate_normals` is run explicitly.

### B. Sculpting & Retopology
- **Multiresolution Modifier (`Multires`):** Hierarchical sculpt subdivision levels where coarse proportions and high-frequency detail remain independently editable.
- **Higher-Resolution `voxel_remesh` & Sliver Prevention:** `voxel_remesh` is capped at `128` voxels along the max axis (`diag / 110.0`), and aggressive `dyntopo` split/collapse strokes can still produce occasional pinched sliver triangles on sharp ridges (causing pinpoint cavity highlights).

### C. Materials, Lighting & Rendering
- **Expanded Procedural Shaders & Maps:** `material.rs` only supports scalar PBR values plus `Wood` and `Checker` textures — missing Noise/Voronoi/Musgrave generators, normal/bump maps, alpha/transmission (glass), and subsurface scattering (skin/wax).
- **Scene-Light Shadows & Camera Objects:** `LightKind` (`Sun`, `Point`, `Area`) exists in `scene.rs`, and `ObjectData::Camera` does not exist yet; `renderer.rs` currently uses fixed studio directional + rim/cavity lighting rather than tracing shadows from scene lights or HDRIs.

### D. Rigging, Skinning & Animation
- Not yet started: **Armatures / Bones** (`ObjectData::Armature`), vertex weight groups / skinning, IK/FK constraints, **Shape Keys / Blendshapes**, timeline/keyframe interpolation, and animated `.glb` export.

### E. Interactive Web Viewport (`web/`)
- **Interactive Sculpting & Direct Canvas Manipulation:** `web/index.html` currently toggles only `Object` and `Edit` modes (no `Sculpt` mode tab or mouse-driven brush strokes), lacks interactive 3D Move/Rotate/Scale gizmos, and lacks direct viewport click/box picking for vertices, edges, and faces.
- **Full Tool Panel Parity:** The Web UI's `AI Command` dropdown exposes only 8 basic modeling operators directly (`add_primitive`, `extrude_region`, `inset_faces`, `bevel`, `loop_cut`, `subdivide`, `select_elements`, `set_material`), requiring `Custom JSON…` for `sculpt_stroke`, `voxel_remesh`, `sculpt_mask`, `add_curve_mesh`, `shrinkwrap`, and `bridge_edge_loops`.
