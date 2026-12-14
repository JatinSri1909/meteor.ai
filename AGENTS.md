# AI-Native Blender

Use the native modeling tools for geometry, sculpting, rendering, and export. Tool calls can run through MCP, the HTTP API, or a JSON command sequence with `blend_server exec`.

1. Read the running server's schemas with MCP `tools/list`, HTTP `GET /api/tools`, or `blend_server tools [name]` from the CLI.
2. Call `get_scene_info` before editing an existing scene. Name the target object explicitly in modeling calls.
3. Use the [native modeling guide](docs/native-modeling.md) for coordinates, camera settings, organic blockout, and how to take a sculpt point from a render.
4. Render the result from relevant angles, then export with `export_model`.

When testing local source changes, use `cargo run --release -p blend_server -- tools` to build and discover the current tools. For large linear recipes run `cargo run --release -p blend_server -- exec <steps.json> --fast`. In interactive sessions group scene changes with `execute_batch` and render after the transaction.

Use `set_camera` and `view: "camera"` for reproducible framing. Prefer `add_instance` and `scatter_objects` for repeated objects. Use modeling tools to build the source geometry. The [roadmap](docs/architecture-and-roadmap.md) lists supported features and known limits.
