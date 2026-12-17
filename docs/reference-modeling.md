# Reference modeling

Meteor can build a static editable mesh from labeled orthographic images or fit an existing mesh to them. The solver runs locally in Rust. A connected AI can use the same operations as the editor.

## Editor walkthrough

1. Launch the release server and click **Reference modeling** beside Import. Use **Add images** for individual PNG or JPEG views, or **Split sheet** for a three-column front, left profile, back sheet. A left profile faces right on screen. The sheet is divided into equal columns. Correct each crop if the spacing differs.
2. Check the direction of each view. Use the same pose and consistent proportions. Include at least two nonparallel fitting views for a new mesh. Reserve extra angles with **Test only**. Test images contribute to reporting only.
3. Check the reference pane. Transparent backgrounds work best. Opaque images use the top-left crop color and a tolerance. Use **Erase** or **Restore** to edit the mask directly on the reference, then **Apply alignment**. Changes to the reference set invalidate the current preview. Save a local session first if you want to keep it.
   To guide facial or other internal geometry, enter a **Surface feature** name, choose **Mark point**, and click the feature. Apply alignment and mark the same feature with the same name in at least one nonparallel fitting view. The solver triangulates consistent observations and adjusts nearby surface depth while monitoring silhouette overlap.
4. Choose **Silhouettes** or **Active mesh**. The latter uses the static base mesh in world space. Choose **Round cross-sections** for organic shapes. This estimates horizontal elliptical sections and can thin protrusions. It is unsuitable for sharp corners. Choose **Estimate unseen color** to reuse projected colors where no direct sample is available. Gray indicates missing coverage.
5. Choose **Build preview**. Blue in the error map means missing surface. Coral means extra surface. Review every view, including test angles. Overlap is intersection over union of foreground pixels. Contour error is the mean distance from the rendered outline to the target boundary at the comparison resolution. Color error compares unlit RGB on overlapping pixels. Neither metric establishes depth accuracy.
6. Use **Refine shape** to continue, **Rebake** for color, or **Restore checkpoint** to return to the preview before the last run. **Pause**, **Resume**, and **Cancel** operate at worker checkpoints. Cancellation discards the trial. Closing the panel leaves the worker running.
7. **Add to scene** creates a new object, centered horizontally with its base at Z zero. The requested height is in scene units. The original stays intact. One undo removes the addition. A changed scene revision blocks accepting an outdated preview. Refit against the current scene to continue.

Session files are independent of scene saves. **Save** and **Load** use a named snapshot under the project directory's `references/` folder. Saving the same name replaces its file. Snapshots embed source images and can be large. One server shares one working reference set across connected clients.

| Quality | Grid limit | Comparison | Iteration limit | Atlas |
| --- | ---: | ---: | ---: | ---: |
| Draft | 64³ | 256² | 25 | 1024² |
| Balanced | 128³ | 512² | 100 | 2048² |
| High | 256³ | 1024² | 300 | 4096² |

The solver can stop early when progress stalls. It lowers grid resolution to respect the face budget or avoid ambiguous topology. The default budget is 200,000 faces. New hulls with at least eight fitting iterations can use an additional four-step local subdivision trial. The candidate must improve fitting and stay within budget.

## Tools and recipes

Use `meteor tools <name>` for the schemas. Run the following as an array with `meteor exec steps.json --json`, substituting actual image paths. Use a persistent MCP or HTTP connection for interactive work. Interactive project recipe loading does not run reference jobs.

```json
[
  {"name":"reference_ops","arguments":{"operation":"add","view":"front","path":"front.png"}},
  {"name":"reference_ops","arguments":{"operation":"add","view":"left","path":"left.png"}},
  {"name":"reference_ops","arguments":{"operation":"add","view":"custom","angle":45,"holdout":true,"path":"diagonal.png"}},
  {"name":"reference_analyze","arguments":{}},
  {"name":"reconstruct_model","arguments":{"quality":"draft","budget":20000,"texture":true}},
  {"name":"compare_reference","arguments":{"index":2,"pass":"error","save_path":"target/diagonal-error.png"}},
  {"name":"reconstruction_control","arguments":{"operation":"accept","height":2,"name":"Study"}},
  {"name":"export_model","arguments":{"format":"glb","path":"target/study.glb"}}
]
```

- `reference_ops` takes a local path or raw base64. Maximum 16 views and 4096 pixels per source axis. The HTTP tool payload limit is 16 MiB. Use zero-based indices for updates and removal. Crop uses original pixel coordinates `[x,y,width,height]`. Offsets are frame fractions. Each brush sample is `[x,y,radius]` in normalized preview coordinates with negative radius for erasing.
- Custom azimuth starts at front looking along +Y. Positive 90° places the observer on +X. Elevation is positive above the object. Views are centered and scaled by foreground height. Top and bottom use front width when available.
- Optional `landmarks` are arrays of `[worldX,worldY,worldZ,imageX,imageY]` in centered, unit-height model coordinates and original source pixels. One pair translates a labeled view. Two or more fit orthographic scale and translation. Use `view:"auto"` with at least four noncoplanar landmarks to estimate azimuth, elevation, scale and translation for an upright orthographic camera. `reference_analyze` reports alignment RMS error in pixels.
- Optional `features` map names to original pixel coordinates `[x,y]`. Use identical names for corresponding points in two or more nonparallel views. `reference_analyze` lists triangulated positions and reprojection error as a fraction of image width. `reconstruction_status` reports `feature_rmse` as a fraction of normalized model height.
- `reconstruct_model` starts fresh. `refine_model` continues a preview. Both accept an existing mesh by `object`. Sculpt masks restrict vertex movement. Turn off texture projection when starting from a mesh to retain its material slots. `refine_texture` projects colors again. Use `background:true` for asynchronous calls, then poll `reconstruction_status` and use `reconstruction_control`.
- `compare_reference` returns a PNG for reference, color, silhouette, error, color_error, overlay, depth, normal, UV, object ID, or albedo. These are single-object orthographic diagnostics. In **Color** difference mode interior pixels get brighter as color disagreement increases. Depth is displayed in normalized working coordinates. Color uses simple diagnostic shading.

## Limits

A silhouette hull can leave hidden concavities filled in. Sparse views can leave fused parts, stepped surfaces, misprojected details and seams. The atlas blends foreground samples using visibility and interpolated surface normals. Padding extends edge colors within each tile. Optional unseen color estimation can reuse the opposite side when the reflected surface agrees with a source depth buffer. Estimated colors remain classified as uncovered. Keep this option off for asymmetric artwork when source coverage matters. Reflections, shadows and lighting in the source can become part of the texture.

Arbitrary photo calibration, automatic semantic segmentation, GPU differentiable rendering, physical material separation, rigging and animation-ready retopology remain open. Use separate masked reference sets for separate objects.

## Verification

One local Windows release run per preset used a 1774 × 887 turnaround, three equal crops labeled front, left and back, rounded sections, estimated color and a 200,000 face budget. Times include process startup, PNG loading, fitting and baking through `meteor exec --fast --json`. They exclude export and the browser. Peak working set was sampled from the CLI process. The overlap columns measure the supplied masks at each preset's own resolution.

| Preset | Elapsed | Peak working set | Faces | Front | Left | Back |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Draft | 0.58 s | 57 MiB | 3,534 | 94.71% | 96.24% | 96.70% |
| Balanced | 1.00 s | 158 MiB | 16,878 | 95.48% | 97.05% | 95.11% |
| High | 3.39 s | 277 MiB | 75,980 | 96.47% | 98.30% | 95.40% |

More faces did not improve every view. In the high run, 20,301 faces lacked direct color samples. The side of the head and hands remained visibly approximate. Additional angles and better masks can help.

Run `cargo test --workspace` and the Node tests. For the optional Chrome integration test, set `METEOR_REFERENCE_SHEET` to the local Claude three-column turnaround, then run `node --test tests/reference-browser.mjs`. It uses Playwright, a release binary and an isolated server. Optional `PLAYWRIGHT_ENTRY`, `METEOR_BIN` and `THREE_ROOT` select local installations. Review the workspace and accepted viewport screenshots in `target/`.
