# Developing Meteor

Read [MEMORY.md](MEMORY.md) before beginning work. Update it when a change affects project direction, architecture, workflows, or known limitations.

- Keep mesh topology in the mesh crate, scene and history in the scene crate, file adapters in I/O, and transport in the server. Follow the existing dependency direction.
- Extend the web editor through its feature modules. Keep HTTP and WebSocket handling in shared services and viewport geometry in viewport modules.
- Reuse native operations for modeling. Preserve undo, existing scene serialization, and MCP and HTTP compatibility. Update tool schemas when changing tool arguments.
- Use focused diffs and keep generated models, local projects, logs, and build outputs out of commits.
- Run cargo fmt checks, cargo test --workspace, and the applicable Node tests. Use a release build and the live viewport to verify rendering and responsiveness.
- Follow [CONTRIBUTING.md](CONTRIBUTING.md) for pull requests and [docs/native-modeling.md](docs/native-modeling.md) when creating or reviewing models.
