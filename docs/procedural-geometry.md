# Node-based procedural geometry

Proposal for [roadmap section E](architecture-and-roadmap.md#e-node-based-procedural-geometry). The API names, evaluation order and defaults below are design proposals. Start with one reusable staircase graph on two objects. Change the step count on one, bevel both with the existing modifier stack, then save, reload and undo the change. This exercises the most important integration points before introducing fields or thousands of instances.

## Evaluation and ownership

| Component | Responsibility |
| --- | --- |
| `crates/core/mesh` | BMesh topology and attribute storage, primitive and curve kernels, mesh joining, interpolation and element provenance |
| `crates/core/scene` | Graph definitions and bindings, compilation, dependency tracking, field evaluation, placement, evaluation cache, scene history and baking |
| `crates/core/render` | Consume evaluated meshes and instance transforms for beauty, picking and diagnostic passes |
| `crates/foundation/io` | Scene round trips, format-specific instance sharing, material mapping and export warnings |
| `apps/server/src/tools` | Argument schemas, validation responses and dispatch for MCP, HTTP and CLI recipes |
| `web/features` | Graph authoring, parameter inspector, field previews and viewport instance batches. Use shared services for transport |

Keep graph bindings on scene objects. The existing `Modifier` enum lives in mesh, while a graph may depend on other scene objects and their transforms. A scene-level binding lets evaluation resolve those references without introducing a mesh-to-scene dependency. Keep reusable geometry kernels independent of tool dispatch and modeling ops.

Proposed order for a bound mesh host

1. Read the original BMesh and evaluate shape keys as today.
2. Evaluate the optional graph in host-local space. Its geometry input exposes the pre-graph mesh. A generator may ignore that input. Resolve external geometry into host space with the relative world transform.
3. Run the existing enabled modifiers in order on the graph's mesh output. Pass generated instances alongside it. Require an explicit **Realize Instances** node before a downstream mesh modifier can deform those copies. Warn when a mesh-only modifier receives only instances.
4. Publish the evaluated result to consumers. Keep Edit mode on the original mesh and label generated geometry as read-only. Offer **Bake to new mesh** for direct editing. Objects without bindings retain their existing evaluation path.

## 1. Reusable graphs and exposed parameters

- Add an optional graph library to `SceneData` and a binding with graph ID and parameter overrides to `SceneObject`. Use serde defaults and omit empty fields. Keep compiled instructions, previews and generated buffers out of project JSON and undo history. Start with mesh hosts and allow named mesh, curve and text objects as inputs.
- Define a versioned DAG with stable node and parameter IDs, named sockets, typed links and one output. Support scalar, integer, vector, boolean, mesh and transform values first. Parameters carry a label, default, optional bounds and units. Store overrides by ID so changing a label preserves values. Editing a definition updates all users. Duplicating a definition makes it independent.
- Follow the material graph's validation and topological compilation pattern. Reject unknown node versions, invalid sockets, duplicate input links, cycles, nonfinite values and excessive expansion before committing. Report graph, node, socket and dependency path. Compile reachable nodes once per definition revision and evaluate shared branches once per input set.
- Start with Group Input, Base Mesh, Box, Grid, Math, Vector Math, Transform, Repeat, Join Geometry and Group Output. Repeat is a bounded copy operation with an index-based transform. Keep feedback loops outside the initial scope. Compose the staircase from a box and repeated offsets. Add group references for reusable subgraphs with explicit inputs and outputs.
- Extend `scene/evaluation.rs` and `scene/eval_cache.rs`. Track graph revisions, overrides, referenced evaluated geometry, relative transforms and relevant animation inputs. Check cycles through group references, object inputs, instance sources and modifier targets before recursive evaluation. Resolve missing or deleted dependencies explicitly. Preserve local geometry caches when only the host moves and no field depends on world space.

**Acceptance.** For 12 steps of rise 0.18 and run 0.28, use a first tread starting at ground level with one rise of thickness. Check total height 2.16 and run 3.36. Confirm independent overrides, shared definition updates and downstream bevel. Reject a graph that reads its own evaluated output through a second object. Verify history and mesh revisions remain unchanged after a rejected edit.

## 2. Named attributes and fields

Store named layers in BMesh's shared storage, keyed by domain and name. Begin with vertex and face domains and float, vector, integer and boolean values. Track live element IDs, initialize newly allocated elements and remap layers during compaction. Preserve copy-on-write behavior. Reserve built-in names for position, normal, curvature, mask, material index and face group. Keep UVs and UV availability on loops so seams survive.

A field is an expression evaluated on the consuming node's geometry and domain. A stored attribute captures values at one stage. Require an explicit domain conversion when vertex and face inputs differ. Start with face averages of vertex values and area-weighted averages of incident faces for continuous data. Require an explicit selection or reduction for categorical data. Make missing attributes an error unless the node supplies a typed fallback.

| Operation | Propagation rule |
| --- | --- |
| Transform or displace | Retain element IDs and stored values. Transform geometric direction inputs appropriately and recompute derived normals and curvature |
| Copy, repeat or join | Remap IDs and material slots, copy compatible layers, fill absent layers with declared defaults and reject type conflicts |
| Edge split or subdivision | Interpolate continuous vertex data by kernel weights. Copy parent face values to child faces. Use a documented deterministic parent for discrete values |
| Delete, compact or triangulate | Drop removed entries, remap survivors and retain the source face for each triangle |
| New topology without a unique parent | Require an explicit default or transfer strategy. Report unsupported propagation before baking |

Add Named Attribute, Store Attribute, Position, Normal, Compare, Map Range, Selection and Set Position. Reuse existing signed curvature and seeded noise where their semantics match. Audit native edit operations and modifiers for propagation. Gate combinations that would silently lose required layers until their transfer rules exist.

**Acceptance.** Paint a vertex weight and assign two face labels. Split an edge, repeat and join the result, then save, reload and undo. Verify interpolated weights, unchanged labels and UV seams. Confirm procedural terrain generated from a grid and seeded displacement produces repeatable vertices and finite normals.

## 3. Curve-to-mesh sweeps and architectural trims

- Add curve and profile sockets, Curve Input, Resample Curve, Profile and Curve to Mesh. Read editable curve data before scene evaluation converts it to a BMesh. Reuse `CurveObject`, `BevelProfile` and the sweep implementation in `mesh/src/curves.rs`. Extract shared path sampling or ring construction into mesh when needed.
- Expose path resolution, profile width and height, per-sample radius, twist and end caps. Define local axes and use a continuous transported frame through bends. Close cyclic paths without duplicating a visible seam. Reject coincident paths and degenerate profiles with node-specific errors.
- Map path distance and profile perimeter to per-corner UVs. Transfer path weights to ring vertices and profile segment labels to side faces. Assign cap materials explicitly. Treat path and profile edits as cache dependencies.

**Acceptance.** Sweep a custom molding profile around an open path and a closed loop. Check cap winding, continuity, UV seams and material slots. Moving a Bézier handle should refresh both users of a shared trim graph without changing an unrelated staircase.

## 4. Field-driven scattering and linked instances

Extend `crates/core/scene/src/placement.rs` with a shared sampler returning placement records. Preserve the legacy world-area sampler, seed sequence, `min_normal_z`, scale range, Z rotation, offset and 1–10,000 count behavior when fields are omitted. Existing `scatter_objects` calls still create a named collection in one undo step. Existing `add_instance` calls still create a single linked object.

| Field | Proposed semantics |
| --- | --- |
| Slope | Angle in degrees between the world-space surface normal and +Z. A horizontal upward face is 0°. Handle nonuniform scale and mirrored transforms |
| Curvature | Interpolate the mesh's signed vertex curvature at the sampled triangle. Expose signed and absolute modes with explicit remapping |
| Proximity | Nearest distance to the evaluated surface of a referenced object, in scene units. Reuse a cached triangle BVH |
| Noise | Seeded 3D noise with scale, octaves and explicit local or world coordinates |
| Named attribute | Interpolate continuous vertex weights barycentrically and read face values from the source polygon |

1. Add Distribute Points on Faces, Instance on Points, Align to Normal, Random Value and Realize Instances. Combine masks with Math and Compare. Expose per-point density, scale, orientation and offset. Keep reusable fields in the graph definition.
2. Sample candidate triangles by world area and points uniformly within each triangle. Evaluate the density mask at each candidate and accept with probability clamped to [0, 1]. Apply hard exclusions before acceptance. Bound attempts and report requested, accepted and rejected counts. Treat a zero mask as empty graph output. For a count-based tool call report a shortfall before committing unless partial placement is explicitly allowed.
3. Derive independent random values for acceptance, yaw and scale from the seed, node ID and candidate ordinal. Changing scale alone should preserve positions. Promise repeatability for unchanged inputs and triangulation. Document that topology edits can change placements.
4. Extend `scatter_objects` with an optional field-group reference and overrides. Let `add_instance` optionally sample a target at one supplied triangle and barycentric coordinate to apply the same orientation, offset and scale fields. Reject ambiguous explicit transforms. Keep multi-point distribution in scatter and the graph nodes.
5. Keep live graph placements as compact source references, stable placement keys and host-local transforms. Evaluation must never append objects or collections to `SceneData`. Provide separate undoable actions to materialize linked objects or bake a combined mesh. Estimate realized vertex and face counts before expansion.

**Acceptance.** Scatter foliage on sloped terrain using curvature, a painted mask, seeded noise and a path exclusion distance. Verify no accepted point violates hard masks, a zero mask terminates promptly, scale-only edits preserve coordinates and legacy recipes reproduce their original transforms. Compare a single sampled instance against the matching graph placement.

## 5. Integrate evaluation, tools, editor and exports

- Extend scene evaluation with a result containing a mesh and an instance list. Preserve `evaluated_mesh` and `render_mesh` for mesh consumers. Audit bounds, picking, rendering, diagnostics, exports and linked-instance evaluation so instance-only outputs remain visible. Reuse source geometry and update transforms independently. Check nested instance depth and total counts before flattening.
- Keep the existing MET1 geometry format. Let capable clients fetch revisioned placement buffers keyed by host and source, with one source mesh per revision. Keep the existing HTTP and WebSocket payloads usable through a bounded compatibility path. Reuse Three.js instancing in `web/features/viewport`. Map picks to host, source and placement key. Generated copies select their host until materialized.
- Use the same evaluated result in CPU rasterization, path tracing and sequence snapshots. Assign the host's diagnostic object ID to generated placements and offer a separate placement lookup for inspection. Preserve the current IDs of ordinary linked objects. Retain explicit GPU errors and automatic CPU fallback for unsupported graphs or resource limits.
- Save procedural definitions in Meteor JSON. For GLB, use shared mesh nodes where transforms and materials allow. For OBJ, stream transformed geometry within export limits. Report omitted custom attributes and unsupported animation before writing. Keep baking explicit and preserve original hosts by default.

### Proposed authoring API

| Tool | Behavior |
| --- | --- |
| `set_geometry_graph` | Validate and atomically create or replace a named definition, including dependent bindings |
| `bind_geometry_graph` | Attach, replace or detach a graph on a host with typed overrides |
| `set_geometry_parameters` | Update several exposed values in one undo step |
| `inspect_geometry_graph` | Return sockets, parameter ranges, dependencies, warnings, bounds and estimated output counts without mutation |
| `bake_geometry_graph` | Create an editable mesh or a collection of linked objects in one undo step |

Example recipe fragment after creating the graph and hosts

```json
[
  {
    "name": "bind_geometry_graph",
    "arguments": {
      "object": "EastStair",
      "graph": "StraightStair",
      "parameters": { "steps": 12, "rise": 0.18, "run": 0.28, "width": 1.2 }
    }
  },
  {
    "name": "set_geometry_parameters",
    "arguments": { "object": "EastStair", "parameters": { "steps": 16 } }
  }
]
```

Register MCP and HTTP schemas, CLI recipe dispatch and editor controls together. Build a geometry feature module with typed socket connections, inline errors, exposed parameter sliders, node previews and an attribute inspector. Preview slider drags on disposable snapshots, discard stale responses and commit once on release. Display instance counts and estimated realization cost before baking.

**Acceptance.** Load the same graph through MCP, HTTP, CLI and the editor. Check save/reopen, undo/redo, graph duplication, source renaming, missing references, picking, instance-only bounds and GLB/OBJ output. Verify parameter edits leave unrelated mesh revisions unchanged.

## Delivery and verification

Land milestones 1–4 as working slices with their own schemas, minimal authoring controls and tests. Start the shared evaluation result and viewport integration before exposing live scatter. Finish milestone 5 with cross-renderer parity and the full editor. Ship four small recipes for stairs, terrain, trim and foliage. Build them from reusable nodes so the examples also test graph composition.

Validate graph size, nesting, repeat products, field buffers, candidate attempts, instance counts and realized geometry with checked arithmetic. Profile before choosing default memory limits. Reject over-budget work before allocation. Never install partially evaluated results or silently substitute an old mesh after a failed edit.

Run `cargo fmt --all -- --check`, `cargo test --workspace`, `cargo clippy --workspace --all-targets`, `cargo test -p render --features gpu`, `node --test tests/viewport-mesh.mjs` and focused graph editor and placement-buffer tests. Use a release server and live viewport to measure cold and cached evaluation, parameter-to-preview latency, peak memory, draw calls and navigation frame times at 1,000 and 10,000 placements. Repeat `tests/viewport-benchmark.py` on a legacy scene to check for regressions. Keep generated models, render outputs and benchmark logs out of commits.
