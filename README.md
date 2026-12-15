# Meteor

A lightweight, AI-native 3D modeling engine built in Rust with a real **BMesh n-gon half-edge kernel**, **Edit Mode & Modifiers**, **built-in multi-view software PNG rasterizer** (for LLM visual feedback), **MCP stdio server**, and a **live Three.js Web Viewport** over WebSocket.

## Why AI-Native?
Instead of asking an LLM to write raw triangle soups or drive a heavy external process, this engine gives the AI modeler:
- **Semantic & Geometric Edit-Mode Selection** (`by_normal`, `extreme`, `box`, `sphere`, `closest_to`, `edge_loop`, `edge_ring`, `boundary`, `linked`, `face_group`) so LLMs never have to guess raw vertex IDs.
- **Real N-gon BMesh Modeling Operators**: `extrude_region`, `inset_faces`, `bevel` (multi-segment rounded), `loop_cut`, `subdivide`, `bridge_edge_loops`, `transform_selection` with **Proportional Editing**, `spin` (lathe), `merge_vertices`, `make_face`, `dissolve`, `poke_faces`, `smooth_vertices`, `to_sphere`, `flatten`.
- **Non-Destructive Modifier Stack**: `Mirror`, `SubdivisionSurface` (Catmull-Clark), `Solidify`, `Array` (linear & radial), `Bevel`, and `Boolean` (BSP CSG union/difference/intersection).
- **Visual Feedback Loop**: Built-in CPU software rasterizer renders Quad (`TOP`, `PERSP`, `FRONT`, `RIGHT`) or single-camera PNG snapshots directly into MCP `image` tool responses with zero GPU/browser dependency.
- **Undo / Redo & Named Checkpoints** (`undo`, `redo`, `checkpoint`).
- **Standard Exports**: Binary glTF 2.0 (`.glb`), Wavefront `.obj`, and `.json` scene files.

## Architecture
- `crates/foundation` provides math, assets and scene file adapters.
- `crates/core` contains the mesh kernel, animation, scene and CPU renderer.
- `crates/modeling/ops` provides edit and sculpt tools. The `meteor` library re-exports all eight subsystems.
- `apps/server` builds the `meteor` CLI, MCP and HTTP/WebSocket server.
- `web` contains the Three.js editor. Its live connection uses revisioned binary meshes. JSON clients can continue using `/ws` or `GET /api/scene`.
- [Runtime boundary](crates/runtime/README.md) describes the dependencies available to a future player.

## Build & Test
On Windows with Visual Studio Build Tools:
```powershell
cmd /c '"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" && cargo build --release --workspace'
cmd /c '"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" && cargo test --workspace'
```

## Run Modes

For agent onboarding and the sculpting workflow, see [AGENTS.md](AGENTS.md) and the [native modeling guide](docs/native-modeling.md). For full module details and what remains on the roadmap, see [Architecture & Roadmap](docs/architecture-and-roadmap.md). MCP `tools/list`, HTTP `GET /api/tools`, and `meteor tools [name]` expose the running build's schemas.

### 1. Live Web Viewport + HTTP/WebSocket API
```powershell
.\target\release\meteor.exe serve --port 8765
```
Open `http://127.0.0.1:8765` in your browser. When testing local source changes, use `cargo run --release -p server -- serve --port 8765` so Cargo rebuilds if needed.

#### Loading a scene at startup
Load a saved scene (`.json`), modeling script (`[{ "name", "arguments" }, ...]`), or mesh (`.obj`, `.glb`) directly at startup with `--load` (aliases `--file`, `--model`):
```powershell
cargo run --release -p server -- serve --port 8765 --load examples/sculpt_workflow.json
```

#### Loading a model into a running session

Open `http://127.0.0.1:8765` in your browser to use the live viewport.

1. **Import a saved scene (`.json`) or mesh (`.obj`) via `import_file`** (in the Web UI JSON tool console or via `POST /api/tool`):
   ```powershell
   Invoke-RestMethod -Method Post -Uri http://127.0.0.1:8765/api/tool -ContentType 'application/json' -Body '{"name":"import_file","arguments":{"format":"json","path":"my-scene.json"}}'
   ```
   For `.obj` files, set `"format":"obj"`.
2. **Replay a modeling script (`[{ "name", "arguments" }, ...]`)** such as `examples/sculpt_workflow.json` against `POST /api/tool`:
   ```powershell
   $steps = Get-Content .\examples\sculpt_workflow.json -Raw | ConvertFrom-Json
   foreach ($step in $steps) {
     Invoke-RestMethod -Method Post -Uri http://127.0.0.1:8765/api/tool -ContentType 'application/json' -Body ($step | ConvertTo-Json -Depth 20 -Compress) | Out-Null
   }
   ```
3. **Drive the viewport from an MCP client** with `mcp --viewport-port 8765` (see Run Mode 2 below).

### Editor files and projects

Use **Import** or drop a file on the viewport to add an OBJ or GLB. **Projects ? Open file** opens a standalone model or Meteor JSON scene. Browser uploads support files up to 256 MiB. GLB import supports editable triangle meshes, hierarchy, transforms, and embedded base color and normal textures. GLB import also creates editable armatures, skin weights, shape keys, and named timeline clips. Rotation and cubic spline channels are sampled into native tracks. The timeline lets you select a clip, change playback speed, loop, and scrub.

Use **Projects** to create, open, rename, or save local scenes. Meteor writes projects to `projects/` by default. Set `METEOR_PROJECT_DIR` before starting the server to use another directory. The editor periodically saves a recovery copy of unsaved changes. Save and Save As capture a thumbnail of the current camera without editing overlays. The project dialog includes search, sorting, and duplication.

Use **View** or **V** to hide editing overlays. Orbit and zoom remain available. Animated Meteor scenes also show playback and scrubbing controls. Press **Escape** to return to the editor.

Interactive loading of recipes skips render and export commands and keeps the most recent self-contained recipe in memory for repeat opens during the session. Use `meteor exec <steps.json> --fast` when you want the recipe to perform its render and export steps.

Run `python tests/viewport-benchmark.py --chrome "<path-to-chrome>"` with Playwright installed to measure Solstice on hardware WebGL in Windows. Use `--software` for a separately labeled SwiftShader run.

See [CONTRIBUTING.md](CONTRIBUTING.md) for development conventions and the [Code of Conduct](CODE_OF_CONDUCT.md) for community expectations. Meteor is licensed under [MIT](LICENSE).

### 2. MCP Server (with optional Live Viewport!)
```powershell
.\target\release\meteor.exe mcp --viewport-port 8765
```
Example MCP client config:
```json
{
  "mcpServers": {
    "meteor": {
      "command": "C:/Users/jatin/projects/meteor/target/release/meteor.exe",
      "args": ["mcp", "--viewport-port", "8765"]
    }
  }
}
```

### 3. Headless Modeling Script

Use `--fast` for long recipes that can skip undo history. See the [agent guide](docs/native-modeling.md) for batch editing and scene generation.

```powershell
cargo run --release -p server -- exec examples/sculpt_workflow.json --json
cargo run --release -p server -- exec examples/sculpt_workflow.json --fast
```
