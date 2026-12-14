# AI-Native Blender

A lightweight, AI-native 3D modeling engine built in Rust with a real **BMesh n-gon half-edge kernel**, **Blender-style Edit Mode & Modifiers**, **built-in multi-view software PNG rasterizer** (for LLM visual feedback), **MCP stdio server**, and a **live Three.js Web Viewport** over WebSocket.

## Why AI-Native?
Instead of asking an LLM to write raw triangle soups or drive a heavy external Blender process, this engine gives the AI modeler:
- **Semantic & Geometric Edit-Mode Selection** (`by_normal`, `extreme`, `box`, `sphere`, `closest_to`, `edge_loop`, `edge_ring`, `boundary`, `linked`, `face_group`) so LLMs never have to guess raw vertex IDs.
- **Real N-gon BMesh Modeling Operators**: `extrude_region`, `inset_faces`, `bevel` (multi-segment rounded), `loop_cut`, `subdivide`, `bridge_edge_loops`, `transform_selection` with **Proportional Editing**, `spin` (lathe), `merge_vertices`, `make_face`, `dissolve`, `poke_faces`, `smooth_vertices`, `to_sphere`, `flatten`.
- **Non-Destructive Modifier Stack**: `Mirror`, `SubdivisionSurface` (Catmull-Clark), `Solidify`, `Array` (linear & radial), `Bevel`, and `Boolean` (BSP CSG union/difference/intersection).
- **Visual Feedback Loop**: Built-in CPU software rasterizer renders Quad (`TOP`, `PERSP`, `FRONT`, `RIGHT`) or single-camera PNG snapshots directly into MCP `image` tool responses with zero GPU/browser dependency.
- **Undo / Redo & Named Checkpoints** (`undo`, `redo`, `checkpoint`).
- **Standard Exports**: Binary glTF 2.0 (`.glb`), Wavefront `.obj`, and `.json` scene files.

## Architecture
- `crates/blend_core` — Pure Rust BMesh topology, primitives, selection, edit-mode ops, modifiers, scene graph, software renderer + PNG encoder, GLB/OBJ exporters.
- `crates/blend_server` — Unified tool dispatcher, MCP JSON-RPC 2.0 stdio server, HTTP/REST + RFC 6455 WebSocket server.
- `web/` — Lightweight Blender-dark Three.js live viewport, Outliner, Modifiers panel, AI activity log, and JSON tool console.

## Build & Test
On Windows with Visual Studio Build Tools:
```powershell
cmd /c '"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" && cargo build --release --workspace'
cmd /c '"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" && cargo test --workspace'
```

## Run Modes

For agent onboarding and the sculpting workflow, see [AGENTS.md](AGENTS.md) and the [native modeling guide](docs/native-modeling.md). For full module details and what remains on the roadmap, see [Architecture & Roadmap](docs/architecture-and-roadmap.md). MCP `tools/list`, HTTP `GET /api/tools`, and `blend_server tools [name]` expose the running build's schemas.

### 1. Live Web Viewport + HTTP/WebSocket API
```powershell
.\target\release\blend_server.exe serve --port 8765 --demo
```
Open `http://127.0.0.1:8765` in your browser.

### 2. MCP Server (with optional Live Viewport!)
```powershell
.\target\release\blend_server.exe mcp --viewport-port 8765
```
Example MCP client config:
```json
{
  "mcpServers": {
    "ai-native-blender": {
      "command": "C:/Users/jatin/projects/ai-native-blender/target/release/blend_server.exe",
      "args": ["mcp", "--viewport-port", "8765"]
    }
  }
}
```

### 3. Headless Modeling Script
```powershell
cargo run --release -p blend_server -- exec examples/sculpt_workflow.json --json
```
