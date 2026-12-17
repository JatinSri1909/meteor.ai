# PBR textures, shader nodes and camera optics

Proposed implementation for [roadmap section C](architecture-and-roadmap.md#c-full-pbr-texture-slots-shader-nodes--camera-optics). These features are planned. The field names and defaults below are proposals.

Start with a roughness map on a single material and trace it from a tool call through save, reload, rendering and undo. Use that path for the remaining slots. The graph depends on the resulting surface sampler. Camera work can proceed independently. Combine shutter and lens sampling before adding fog so every ray sees the correct camera, lights and geometry.

## Shared contract

- Keep serializable material and render settings in `crates/foundation/assets`, object cameras and undoable edits in `crates/core/scene`, evaluation of light transport in `crates/core/render` and file conversion in `crates/foundation/io`. Keep render code independent of modeling ops and server dispatch.
- Give new fields serde defaults. Preserve existing texture fields, procedural variants, camera precedence and the appearance of old scenes. Skip disabled effects without consuming random samples. Keep compiled graphs, acceleration structures and sampled frames out of scene JSON and history.
- Update server dispatch, argument schemas, validation and recipe examples together. Exercise changes through MCP, HTTP and CLI. Validate before committing one history entry per edit. Send material and camera changes through viewport metadata without invalidating unchanged geometry.
- Use CPU path-traced stills as the reference. Check feature support before GPU upload. For unsupported combinations, report the reason through the existing automatic CPU fallback and return an actionable error for explicit GPU requests. Label approximations in the editor and render response.

## 1. Image maps and UV transforms

1. Extend `load_texture` in `apps/server/src/tools/production.rs` with `roughness`, `metallic`, `emissive` and `ao`. Preserve omitted-slot color loading and the `base_color` alias. Add optional per-slot `uv_scale` and `uv_offset` pairs, defaulting to [1, 1] and [0, 0]. Apply scale, then offset, then repeat wrapping. Allow editing transforms and clearing a slot without reloading the image.
2. In `assets/src/material.rs`, return a single sampled surface containing base RGBA, tangent normal, roughness, metallic, emission and occlusion. Start with red for standalone scalar maps and allow explicit channel selection for packed images. Decode new emissive RGB from sRGB. Keep scalar and normal data linear. Preserve legacy color decoding. Use map values directly by default so zero metallic and black emission defaults cannot suppress a new map. Allow explicit multipliers and retain the material value for absent maps.
3. Use the sampler in the rasterizer and path tracer. Apply AO to approximate ambient lighting only. Keep direct light and physically traced visibility independent of baked AO. In `path_tracer/world.rs`, include textured emitters in the light distribution even if their constant emission is black. Evaluate radiance at the sampled UV for both light samples and ray hits. Use consistent selection probabilities for multiple importance sampling.
4. Extend GPU texture tables and WGSL within the existing memory budget. In `web/features/viewport/materials.js`, bind maps per material group instead of using the first textured material across faces. Match channel selection, UV orientation and transforms, include sampling state in cache keys and dispose unused maps. Preserve navigation batching for compatible materials.
5. Round-trip supported GLB maps through I/O, including occlusion in R, roughness in G and metallic in B. Preserve factors and representable UV transforms. Report conversion losses for incompatible mappings.

**Acceptance.** Use an asymmetric test image with distinct channels on two face groups sharing one image with different transforms. Check negative offsets, seams, normal and bump orientation, slot removal, serialization and undo. Verify a partially emissive panel lights a diffuse receiver and AO leaves direct light unchanged.

## 2. Lightweight material graph

1. Add an optional graph to `Material` with stable node IDs, named typed sockets, links and one surface output. Unconnected outputs inherit the sampled surface from milestone 1. Connected outputs replace only their channels. Provide slot inputs so a graph can reuse the original maps without recursive evaluation.
2. Support scalar, RGB and vector values. Start with UV, object position, normal, view direction and existing signed curvature inputs, coordinate mapping, image sampling, seeded Noise and Voronoi, Math, Vector Math, Fresnel, ColorRamp and Mix. Specify linear and constant ramp interpolation, endpoint clamping, safe division and normalization. Mix surface parameters for layered wear. Separate BSDF lobes are outside this first graph.
3. Reject cycles, dangling links, duplicate IDs, invalid stops, type errors and excessive node or link counts on load and edit. Compile reachable nodes once per material revision into a topological instruction list. Reuse scratch storage per worker. Evaluate view-dependent inputs per hit, including for emissive light samples.
4. Expose an atomic graph replacement and clear operation with errors identifying the node and socket. Add a material editor feature for wiring, ramp stops and previews. Reuse the validated operations in GPU and viewport shaders in stages. Bake only UV-only subgraphs to textures. Show a labeled base-material preview for unsupported inputs and offer a CPU still.

**Acceptance.** Build a chipped paint fixture using curvature and mapped noise through a ramp to mix paint and metal. Verify the Fresnel mask changes with view angle, seeded patterns stay stable and invalid graphs leave history untouched. Compare CPU, WGSL and viewport sample values for their shared node set.

## 3. Thin-lens depth of field

- Share optional optics between `ObjectData::Camera` and the render settings `Camera` used by `set_camera`. Carry them through camera creation, editing, active-camera resolution and the render snapshot. Expose focus distance and f-stop in camera controls. An absent f-stop keeps pinhole rendering.
- Propose a 24 mm sensor height for the existing vertical field of view and one scene unit per meter. Derive focal length from field of view and lens radius from focal length divided by twice the f-stop. Convert to scene units. Require finite positive values and a focus plane beyond the focal length.
- Sample a uniform lens disk in the camera basis and aim at the original ray's intersection with the plane perpendicular to the optical axis at focus distance. Keep orthographic views and picking sharp. Draw a focus guide in the editor.

**Acceptance.** Render near, focused and far targets, including one near the frame edge. The focus plane stays sharp across the frame, doubling the f-stop halves the lens radius and disabling the lens reproduces the baseline.

## 4. Motion blur from animation tracks

- Add shutter duration in frames to render settings, centered on the requested frame with zero as the default. Stratify a bounded number of time samples across the exposure. Define endpoint behavior by clamping to the active clip range. Keep a fixed seed reproducible.
- Reuse fractional-frame evaluation from `Scene::set_frame` and `AnimationTrack::evaluate` on isolated scene snapshots. Include camera, parented objects and lights first, then armatures, shape keys and evaluated modifiers. Preserve constant holds and existing interpolation. Never scrub the live timeline or write history during rendering.
- Process time samples sequentially, reuse static geometry and rebuild changed acceleration data as needed. Split the total sample budget across times and report the effective count. Keep all bounces of a path at one time. Accumulate linear radiance before denoising and tone mapping. Check depth and normal guides for ghosting.

**Acceptance.** Compare a moving bar against the projected distance traveled during exposure. Test a held key, a moving camera, a deforming mesh and clip boundaries. Verify static-scene equivalence within sampling noise and unchanged editor state after completion or cancellation.

## 5. Volumetric fog and light shafts

- Start with disabled-by-default homogeneous world fog in environment settings. Define extinction per scene unit, scattering albedo, anisotropy and a finite integration distance for sky and directional rays. Validate nonnegative extinction, bounded albedo and anisotropy strictly between -1 and 1.
- Use analytic Beer–Lambert transmittance and single scattering with a normalized phase function. Sample existing lights with visibility and attenuate the light path as well as the camera path. March only to the nearest surface or distance limit. Keep glass absorption and subsurface transport separate from world fog.
- Add heterogeneous density using bounded, seeded 3D noise in world coordinates. Use jittered steps, a step limit and early termination at low transmittance. Expose quality controls and report when the budget limits resolution. Preview uniform fog in the viewport and use rendered stills for shadowed shafts. Defer multiple scattering and simulation caches.

**Acceptance.** Compare a uniform slab to analytic transmittance, verify zero density matches clear air and render a slatted occluder with a directional light. Check that shafts follow the shadows, density stays fixed as the camera moves and smaller steps converge toward a high-quality reference.

## Release checks

For each milestone, add focused Rust tests and applicable Node tests. Run `cargo fmt --all -- --check`, `cargo test --workspace`, `cargo clippy --workspace --all-targets` and `node --test tests/viewport-mesh.mjs`. Exercise the optional `gpu` build on supported hardware, including forced GPU errors and automatic fallback.

Use small deterministic recipes for image comparisons, with exact checks for unchanged CPU paths and documented tolerances for stochastic and cross-backend results. Render a final scene combining chipped paint, a moving subject, shallow focus and light shafts. Compare against versions with each feature disabled. Record render time, peak memory and sample counts.

Use a release build and the live editor to verify save/reopen, undo/redo, camera switching, scrubbing and navigation. Repeat `tests/viewport-benchmark.py` against the same fixture and hardware as the baseline when available. Report shader warmup separately from geometry loading. Keep generated images, local projects and logs out of commits.
