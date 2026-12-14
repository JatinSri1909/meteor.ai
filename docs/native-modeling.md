# Native modeling for AI agents

## Discover the tools

| Connection | Tool discovery | Execute |
| --- | --- | --- |
| MCP | `tools/list` | `tools/call` with `name` and `arguments` |
| HTTP | `GET /api/tools` | `POST /api/tool` with `name` and `arguments` |
| CLI | `blend_server tools` or `blend_server tools sculpt_stroke` | `blend_server exec <steps.json> [--json]` |

All three return schemas from the same source. From the repository root, run the CLI through Cargo to pick up source changes. On Windows with MSVC, run these commands in a Visual Studio Developer PowerShell.

```powershell
cargo run --release -p blend_server -- tools voxel_remesh
cargo run --release -p blend_server -- exec examples/sculpt_workflow.json --json
```

Each `exec` run starts an empty scene and executes the array in order. With `--json`, standard output carries one JSON object per completed step. A failure emits a final object with an `error` field and exits with status 1. A tool failure also includes its step number and tool name. Use a persistent MCP or HTTP session for interactive edits.

If an expected tool is missing, relaunch the server from a current build and query the schemas again. On Windows, stop any server running from `target/release/blend_server.exe` if the rebuild cannot replace that file.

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
