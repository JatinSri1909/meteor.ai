//! Deterministic CPU diagnostic visibility passes, typed binary sidecar buffers,
//! per-object visibility statistics, and versioned JSON render manifests.

use crate::renderer::viewport::{resolve_viewport_camera, ResolvedCamera};
use crate::renderer::{CameraView, RenderOptions};
use assets::hdr::RenderPass;
use assets::material::{AlphaMode, Material};
use assets::shader_graph::{CompiledGraph, GraphEvalInput, GraphScratch};
use math::{
    bvh::{Ray, TriangleBvh},
    orthonormal_basis, ray_triangle_intersect, Mat4, Vec2, Vec3,
};
use scene::{ObjectData, Scene};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectIdEntry {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectVisibilityStats {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_source: Option<String>,
    pub pixel_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox_px: Option<[u32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_range: Option<[f32; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PassFileDescriptor {
    pub name: String,
    pub path: String,
    pub format: String,
    pub dtype: String,
    pub channels: u32,
    pub width: u32,
    pub height: u32,
    pub byte_length: u64,
    pub layout: String,
    pub units: String,
    pub missing_value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraManifest {
    pub projection: String,
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub fov_deg: f32,
    pub near: f32,
    pub far: f32,
    pub matrix_order: String,
    pub clip_space: String,
    pub view_matrix: [f32; 16],
    pub projection_matrix: [f32; 16],
    pub view_proj_matrix: [f32; 16],
}

impl CameraManifest {
    pub(crate) fn from_resolved(cam: &ResolvedCamera) -> Self {
        Self {
            projection: if cam.is_ortho {
                "orthographic".into()
            } else {
                "perspective".into()
            },
            eye: cam.eye.to_array(),
            forward: cam.forward.to_array(),
            right: cam.right.to_array(),
            up: cam.up.to_array(),
            fov_deg: cam.fov_deg,
            near: cam.near,
            far: cam.far,
            matrix_order: "column_major".into(),
            clip_space: "opengl_neg1_to_pos1_y_up_top_left_pixels".into(),
            view_matrix: flatten_mat4(cam.view_matrix),
            projection_matrix: flatten_mat4(cam.projection_matrix),
            view_proj_matrix: flatten_mat4(cam.view_proj),
        }
    }

    /// Reconstructs the 3D world-space position from a pixel coordinate `(px, py)` (top-left origin,
    /// pixel center at `(x + 0.5, y + 0.5)`) and camera-forward `depth` in scene units.
    pub fn reconstruct_world_point(
        &self,
        width: u32,
        height: u32,
        px: f32,
        py: f32,
        depth: f32,
    ) -> Option<Vec3> {
        if depth <= 0.0 || !depth.is_finite() || width == 0 || height == 0 {
            return None;
        }
        let vp = unflatten_mat4(self.view_proj_matrix);
        let inv = vp.inverse()?;
        let nx = 2.0 * px / width as f32 - 1.0;
        let ny = 1.0 - 2.0 * py / height as f32;
        let near = inv.transform_point(Vec3::new(nx, ny, -1.0));
        let far = inv.transform_point(Vec3::new(nx, ny, 1.0));
        let dir = (far - near).normalized_or(Vec3::from_array(self.forward));
        let forward = Vec3::from_array(self.forward);
        let eye = Vec3::from_array(self.eye);
        let denom = dir.dot(forward);
        if denom.abs() < 1e-6 {
            return None;
        }
        // Solve ((near + t * dir) - eye) . forward = depth
        let t = (depth - (near - eye).dot(forward)) / denom;
        Some(near + dir * t)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StillManifest {
    pub schema_version: u32,
    pub frame: f32,
    pub width: u32,
    pub height: u32,
    pub seed: u32,
    pub beauty_backend: String,
    pub diagnostic_backend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    pub sampling_policy: String,
    pub camera: CameraManifest,
    pub objects: Vec<ObjectIdEntry>,
    pub passes: Vec<PassFileDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_stats: Option<Vec<ObjectVisibilityStats>>,
}

#[derive(Debug, Clone)]
pub struct DiagnosticBuffers {
    pub width: u32,
    pub height: u32,
    pub frame: f32,
    pub camera: CameraManifest,
    pub objects: Vec<ObjectIdEntry>,
    pub object_id: Option<Vec<u32>>,
    pub depth: Option<Vec<f32>>,
    pub normal: Option<Vec<[f32; 3]>>,
    pub albedo: Option<Vec<[f32; 3]>>,
    pub roughness: Option<Vec<f32>>,
    pub uv: Option<Vec<[f32; 2]>>,
    pub coverage: Option<Vec<u8>>,
    pub uv_valid: Option<Vec<u8>>,
}

/// Resolves the camera manifest (view/projection matrices, clip planes, FOV) for a single view.
pub fn resolve_camera_manifest(scene: &Scene, view: &RenderOptions) -> CameraManifest {
    let mut clamped = view.clone();
    clamped.width = clamped.width.clamp(128, 2048);
    clamped.height = clamped.height.clamp(128, 2048);
    let cam = resolve_viewport_camera(scene, &clamped);
    CameraManifest::from_resolved(&cam)
}

/// Assigns deterministic positive `u32` IDs (`1..=N`) in sorted object-name order
/// BEFORE visibility filtering so IDs remain stable across visibility or camera changes.
pub fn build_object_id_table(scene: &Scene) -> Vec<ObjectIdEntry> {
    let mut entries: Vec<(&str, Option<String>)> = scene
        .data
        .objects
        .iter()
        .map(|obj| {
            let instance_source = match &obj.data {
                ObjectData::Instance { source } => Some(source.clone()),
                _ => None,
            };
            (obj.name.as_str(), instance_source)
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries
        .into_iter()
        .enumerate()
        .map(|(i, (name, instance_source))| ObjectIdEntry {
            id: (i + 1) as u32,
            name: name.to_string(),
            instance_source,
        })
        .collect()
}

/// Normalizes a pass list: deduplicates, preserves `beauty` first, and returns whether any
/// diagnostic pass is requested.
pub fn normalize_passes(passes: &[RenderPass]) -> (Vec<RenderPass>, bool) {
    let mut seen = BTreeSet::new();
    let mut has_diag = false;
    for &p in passes {
        if p.is_diagnostic() {
            has_diag = true;
            seen.insert(p);
        }
    }
    let mut out = Vec::with_capacity(1 + seen.len());
    out.push(RenderPass::Beauty);
    out.extend(seen);
    (out, has_diag)
}

struct DiagTriangle<'a> {
    positions: [Vec3; 3],
    local_positions: [Vec3; 3],
    normals: [Vec3; 3],
    uvs: [Vec2; 3],
    curvatures: [f32; 3],
    geom_normal: Vec3,
    material: &'a Material,
    graph_index: Option<usize>,
    object_id: u32,
    has_uvs: bool,
}

/// Renders the requested diagnostic passes deterministically on CPU using one pixel-center
/// pinhole/orthographic ray per pixel against evaluated triangles.
pub fn render_diagnostic_passes(
    scene: &Scene,
    view: &RenderOptions,
    requested_passes: &[RenderPass],
    id_table_override: Option<&[ObjectIdEntry]>,
) -> Result<DiagnosticBuffers, String> {
    render_diagnostic_passes_cancellable(scene, view, requested_passes, id_table_override, None)
}

pub fn render_diagnostic_passes_cancellable(
    scene: &Scene,
    view: &RenderOptions,
    requested_passes: &[RenderPass],
    id_table_override: Option<&[ObjectIdEntry]>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<DiagnosticBuffers, String> {
    if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err("Render cancelled".into());
    }
    scene.check_procedural_errors()?;
    if view.view == CameraView::Quad {
        return Err(
            "Diagnostic passes are not supported for quad views; request a single view".into(),
        );
    }

    let mut view = view.clone();
    view.width = view.width.clamp(128, 2048);
    view.height = view.height.clamp(128, 2048);
    let w = view.width;
    let h = view.height;
    let pixel_count = w * h;

    let want_id = requested_passes.contains(&RenderPass::ObjectId);
    let want_depth = requested_passes.contains(&RenderPass::Depth);
    let want_normal = requested_passes.contains(&RenderPass::Normal);
    let want_albedo = requested_passes.contains(&RenderPass::Albedo);
    let want_roughness = requested_passes.contains(&RenderPass::Roughness);
    let want_uv = requested_passes.contains(&RenderPass::Uv);
    let want_coverage = !want_id && !want_depth;

    let camera = resolve_viewport_camera(scene, &view);
    let inv_vp = camera
        .view_proj
        .inverse()
        .ok_or("Invalid camera for diagnostic render")?;
    let camera_manifest = CameraManifest::from_resolved(&camera);

    let objects = match id_table_override {
        Some(table) => table.to_vec(),
        None => build_object_id_table(scene),
    };
    let name_to_id: HashMap<&str, u32> = objects
        .iter()
        .map(|entry| (entry.name.as_str(), entry.id))
        .collect();

    static DEFAULT_MAT: std::sync::LazyLock<Material> = std::sync::LazyLock::new(Material::default);
    let mut compiled_graphs: Vec<CompiledGraph> = Vec::new();
    let mut graph_cache: HashMap<*const Material, Option<usize>> = HashMap::new();
    let mut triangles: Vec<DiagTriangle<'_>> = Vec::new();

    for obj in &scene.data.objects {
        if !scene.is_object_visible(&obj.name) {
            continue;
        }
        let Some(&object_id) = name_to_id.get(obj.name.as_str()) else {
            continue;
        };
        let host_world = scene.object_world_matrix(&obj.name);
        let mut draw_items: Vec<(std::sync::Arc<mesh::bmesh::RenderMesh>, Mat4, Vec<String>)> =
            Vec::new();
        let host_mats = scene.evaluated_materials(&obj.name);
        if let Some(mesh) = scene.render_mesh(&obj.name) {
            if !mesh.indices.is_empty() {
                draw_items.push((mesh, host_world, host_mats.clone()));
            }
        }
        for inst in scene.generated_instances(&obj.name) {
            if let Some(inst_mesh) = scene.render_mesh(&inst.source) {
                let mut inst_mats = scene.evaluated_materials(&inst.source);
                if inst_mats.is_empty() {
                    inst_mats = host_mats.clone();
                }
                draw_items.push((inst_mesh, host_world * inst.matrix(), inst_mats));
            }
        }
        for (mesh, matrix, mat_names) in draw_items {
            let mats: Vec<&Material> = mat_names
                .iter()
                .map(|mn| scene.data.materials.get(mn).unwrap_or(&DEFAULT_MAT))
                .collect();
            let orientation = matrix
                .transform_vector(Vec3::X)
                .cross(matrix.transform_vector(Vec3::Y))
                .dot(matrix.transform_vector(Vec3::Z))
                .signum();

            for (face, indices) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
                let indices = indices.map(|i| i as usize);
                let local_positions = indices.map(|i| Vec3::from_array(mesh.positions[i]));
                let positions = local_positions.map(|p| matrix.transform_point(p));
                let [a, b, c] = positions;
                let raw_n = (b - a).cross(c - a);
                let area2 = raw_n.length();
                if !area2.is_finite() || area2 <= 1e-12 {
                    continue;
                }
                let material = mats
                    .get(mesh.material_indices.get(face).copied().unwrap_or(0))
                    .copied()
                    .unwrap_or(&DEFAULT_MAT);
                let graph_index = *graph_cache
                    .entry(std::ptr::from_ref(material))
                    .or_insert_with(|| {
                        material.compile_graph().ok().flatten().map(|g| {
                            let idx = compiled_graphs.len();
                            compiled_graphs.push(g);
                            idx
                        })
                    });
                triangles.push(DiagTriangle {
                    positions,
                    local_positions,
                    normals: indices
                        .map(|i| matrix.transform_normal(Vec3::from_array(mesh.normals[i]))),
                    uvs: indices.map(|i| {
                        mesh.uvs
                            .get(i)
                            .map_or(Vec2::ZERO, |uv| Vec2::new(uv[0], uv[1]))
                    }),
                    curvatures: indices.map(|i| mesh.curvatures.get(i).copied().unwrap_or(0.0)),
                    geom_normal: raw_n * (orientation / area2),
                    material,
                    graph_index,
                    object_id,
                    has_uvs: mesh.face_has_uv.get(face).copied().unwrap_or_else(|| {
                        indices.iter().any(|&i| {
                            mesh.uvs
                                .get(i)
                                .is_some_and(|uv| uv[0].abs() > 1e-7 || uv[1].abs() > 1e-7)
                        })
                    }),
                });
            }
        }
    }

    let bvh = TriangleBvh::build_by(&mut triangles, |t| t.positions);

    let mut out_id = want_id.then(|| vec![0u32; pixel_count]);
    let mut out_depth = want_depth.then(|| vec![0.0f32; pixel_count]);
    let mut out_normal = want_normal.then(|| vec![[0.0f32; 3]; pixel_count]);
    let mut out_albedo = want_albedo.then(|| vec![[0.0f32; 3]; pixel_count]);
    let mut out_roughness = want_roughness.then(|| vec![0.0f32; pixel_count]);
    let mut out_uv = want_uv.then(|| vec![[0.0f32; 2]; pixel_count]);
    let mut out_coverage = want_coverage.then(|| vec![0u8; pixel_count]);
    let mut out_uv_valid = want_uv.then(|| vec![0u8; pixel_count]);

    let mut scratch = GraphScratch::new();
    let wf = w as f32;
    let hf = h as f32;

    for y in 0..h {
        if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err("Render cancelled".into());
        }
        let ny = 1.0 - 2.0 * (y as f32 + 0.5) / hf;
        for x in 0..w {
            let nx = 2.0 * (x as f32 + 0.5) / wf - 1.0;
            let near = inv_vp.transform_point(Vec3::new(nx, ny, -1.0));
            let far = inv_vp.transform_point(Vec3::new(nx, ny, 1.0));
            let delta = far - near;
            let mut remaining = delta.length();
            let dir = delta / remaining.max(1e-8);
            let mut ray = Ray {
                origin: near,
                direction: dir,
            };

            let mut skips = 0usize;
            let hit = loop {
                let mut best: Option<(usize, f32, [f32; 3], Vec3)> = None;
                let mut limit = remaining;
                bvh.traverse(&ray, &mut limit, &mut |range, far_lim| {
                    for i in range {
                        let tri = &triangles[i];
                        let [a, b, c] = tri.positions;
                        if let Some((dist, u, v)) =
                            ray_triangle_intersect(ray.origin, ray.direction, a, b, c)
                        {
                            if dist > 0.0 && dist < *far_lim {
                                *far_lim = dist;
                                let point = ray.origin + ray.direction * dist;
                                best = Some((i, dist, [1.0 - u - v, u, v], point));
                            }
                        }
                    }
                    false
                });

                let Some((tri_idx, dist, bary, point)) = best else {
                    break None;
                };
                let tri = &triangles[tri_idx];
                let uv = tri.uvs[0] * bary[0] + tri.uvs[1] * bary[1] + tri.uvs[2] * bary[2];
                let front = ray.direction.dot(tri.geom_normal) < 0.0;
                let geom = if front {
                    tri.geom_normal
                } else {
                    -tri.geom_normal
                };
                let mut smooth_n = (tri.normals[0] * bary[0]
                    + tri.normals[1] * bary[1]
                    + tri.normals[2] * bary[2])
                    .normalized_or(geom);
                if smooth_n.dot(geom) < 0.0 {
                    smooth_n = -smooth_n;
                }
                let local_pos = tri.local_positions[0] * bary[0]
                    + tri.local_positions[1] * bary[1]
                    + tri.local_positions[2] * bary[2];
                let curv = tri.curvatures[0] * bary[0]
                    + tri.curvatures[1] * bary[1]
                    + tri.curvatures[2] * bary[2];
                let compiled = tri.graph_index.and_then(|gi| compiled_graphs.get(gi));
                let surface = if compiled.is_some() {
                    let input = GraphEvalInput {
                        uv: [uv.x, uv.y],
                        object_position: local_pos,
                        normal: smooth_n,
                        view: -ray.direction,
                        curvature: curv,
                    };
                    tri.material
                        .evaluate_surface(compiled, &input, &mut scratch)
                } else {
                    tri.material.sample_surface(uv.x, uv.y)
                };

                // Apply alpha-mask cutoffs and skip fully transparent surfaces; keep glass/transmissive surfaces.
                let alpha = surface.base_color[3].clamp(0.0, 1.0);
                let skip = match tri.material.alpha_mode {
                    AlphaMode::Mask { cutoff } => alpha < cutoff,
                    AlphaMode::Blend => alpha <= 1e-4 && tri.material.transmission <= 1e-4,
                    AlphaMode::Opaque => {
                        tri.material.base_color[3] < 0.999
                            && alpha <= 1e-4
                            && tri.material.transmission <= 1e-4
                    }
                };
                if skip && skips < 64 {
                    skips += 1;
                    let eps = (8.0 * f32::EPSILON * point.length().max(1.0)).max(2e-6);
                    let advance = dist + eps;
                    ray.origin += ray.direction * advance;
                    remaining -= advance;
                    if remaining <= 0.0 {
                        break None;
                    }
                    continue;
                }
                break Some((tri, point, uv, geom, smooth_n, surface));
            };

            let idx = y * w + x;
            let Some((tri, point, uv, geom, smooth_n, surface)) = hit else {
                continue;
            };

            if let Some(buf) = out_id.as_mut() {
                buf[idx] = tri.object_id;
            }
            if let Some(buf) = out_depth.as_mut() {
                buf[idx] = (point - camera.eye).dot(camera.forward).max(0.0);
            }
            if let Some(buf) = out_normal.as_mut() {
                let mut n = apply_tangent_normal(tri, smooth_n, geom, surface.normal_tangent);
                if n.dot(-ray.direction) < 0.0 {
                    n = -n;
                }
                buf[idx] = n.normalized_or(geom).to_array();
            }
            if let Some(buf) = out_albedo.as_mut() {
                buf[idx] = [
                    surface.base_color[0].clamp(0.0, 1.0),
                    surface.base_color[1].clamp(0.0, 1.0),
                    surface.base_color[2].clamp(0.0, 1.0),
                ];
            }
            if let Some(buf) = out_roughness.as_mut() {
                buf[idx] = surface.roughness.clamp(0.0, 1.0);
            }
            if let Some(buf) = out_uv.as_mut() {
                buf[idx] = [uv.x, uv.y];
            }
            if let Some(buf) = out_uv_valid.as_mut() {
                buf[idx] = u8::from(tri.has_uvs);
            }
            if let Some(buf) = out_coverage.as_mut() {
                buf[idx] = 1;
            }
        }
    }

    Ok(DiagnosticBuffers {
        width: w as u32,
        height: h as u32,
        frame: scene.data.animation.current_frame,
        camera: camera_manifest,
        objects,
        object_id: out_id,
        depth: out_depth,
        normal: out_normal,
        albedo: out_albedo,
        roughness: out_roughness,
        uv: out_uv,
        coverage: out_coverage,
        uv_valid: out_uv_valid,
    })
}

fn apply_tangent_normal(
    tri: &DiagTriangle<'_>,
    smooth_n: Vec3,
    geom: Vec3,
    tangent_normal: Option<Vec3>,
) -> Vec3 {
    let Some(tn) = tangent_normal else {
        return smooth_n;
    };
    let [a, b, c] = tri.positions;
    let [u, v, w] = tri.uvs;
    let du = v - u;
    let dv = w - u;
    let det = du.perp_dot(dv);
    let (t, bitangent) = if det.abs() > 1e-8 {
        let t = ((b - a) * dv.y - (c - a) * du.y) / det;
        let bit = ((c - a) * du.x - (b - a) * dv.x) / det;
        let t = (t - smooth_n * smooth_n.dot(t)).normalized_or(orthonormal_basis(smooth_n).0);
        let cross = smooth_n.cross(t);
        (t, cross * cross.dot(bit).signum())
    } else {
        orthonormal_basis(smooth_n)
    };
    let perturbed = (t * tn.x + bitangent * tn.y + smooth_n * tn.z).normalized_or(smooth_n);
    if perturbed.dot(geom) > 0.0 {
        perturbed
    } else {
        smooth_n
    }
}

/// Computes per-object visible pixel counts, 2D pixel bounding boxes, and depth ranges
/// from diagnostic buffers. Fully occluded objects are included with `pixel_count: 0`.
pub fn compute_object_stats(buffers: &DiagnosticBuffers) -> Option<Vec<ObjectVisibilityStats>> {
    let ids = buffers.object_id.as_ref()?;
    let depths = buffers.depth.as_ref();
    let w = buffers.width as usize;
    let mut stats: Vec<ObjectVisibilityStats> = buffers
        .objects
        .iter()
        .map(|entry| ObjectVisibilityStats {
            id: entry.id,
            name: entry.name.clone(),
            instance_source: entry.instance_source.clone(),
            pixel_count: 0,
            bbox_px: None,
            depth_range: None,
        })
        .collect();
    let id_to_pos: HashMap<u32, usize> = stats.iter().enumerate().map(|(i, s)| (s.id, i)).collect();

    for (idx, &obj_id) in ids.iter().enumerate() {
        if obj_id == 0 {
            continue;
        }
        let Some(&pos) = id_to_pos.get(&obj_id) else {
            continue;
        };
        let x = (idx % w) as u32;
        let y = (idx / w) as u32;
        let entry = &mut stats[pos];
        entry.pixel_count += 1;
        entry.bbox_px = Some(match entry.bbox_px {
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
            None => [x, y, x, y],
        });
        if let Some(d_buf) = depths {
            let d = d_buf[idx];
            if d > 0.0 && d.is_finite() {
                entry.depth_range = Some(match entry.depth_range {
                    Some([d0, d1]) => [d0.min(d), d1.max(d)],
                    None => [d, d],
                });
            }
        }
    }
    Some(stats)
}

/// Atomically writes a file by writing to a temporary sibling and renaming it into place.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    static ATOMIC_TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_name = format!(
        ".{}.tmp.{}.{seq}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("artifact"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    std::fs::write(&tmp_path, bytes).map_err(|e| e.to_string())?;
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    Ok(())
}

fn encode_u32_le(values: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn encode_f32_le(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn encode_f32_n_le<const N: usize>(values: &[[f32; N]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * N * 4);
    for row in values {
        for &v in row {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// Writes beauty PNG + requested numeric binary sidecars + `manifest.json` into `output_dir`.
#[allow(clippy::too_many_arguments)]
pub fn write_diagnostic_bundle(
    output_dir: &Path,
    prefix: &str,
    beauty_png: &[u8],
    buffers: &DiagnosticBuffers,
    seed: u32,
    beauty_backend: &str,
    fallback: Option<String>,
    include_stats: bool,
) -> Result<StillManifest, String> {
    std::fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;
    let mut passes = Vec::new();
    let beauty_name = if prefix.is_empty() {
        "beauty.png".to_string()
    } else {
        format!("{prefix}_beauty.png")
    };
    write_atomic(&output_dir.join(&beauty_name), beauty_png)?;
    passes.push(PassFileDescriptor {
        name: "beauty".into(),
        path: beauty_name,
        format: "png".into(),
        dtype: "u8".into(),
        channels: 4,
        width: buffers.width,
        height: buffers.height,
        byte_length: beauty_png.len() as u64,
        layout: "row_major_top_left_interleaved".into(),
        units: "display_srgb".into(),
        missing_value: "background".into(),
    });

    let fname = |stem: &str, ext: &str| {
        if prefix.is_empty() {
            format!("{stem}.{ext}")
        } else {
            format!("{prefix}_{stem}.{ext}")
        }
    };

    if let Some(ref data) = buffers.object_id {
        let bytes = encode_u32_le(data);
        let rel = fname("object_id", "u32");
        write_atomic(&output_dir.join(&rel), &bytes)?;
        passes.push(PassFileDescriptor {
            name: "object_id".into(),
            path: rel,
            format: "raw_le".into(),
            dtype: "u32".into(),
            channels: 1,
            width: buffers.width,
            height: buffers.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "object_id".into(),
            missing_value: "0".into(),
        });
    }
    if let Some(ref data) = buffers.depth {
        let bytes = encode_f32_le(data);
        let rel = fname("depth", "f32");
        write_atomic(&output_dir.join(&rel), &bytes)?;
        passes.push(PassFileDescriptor {
            name: "depth".into(),
            path: rel,
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 1,
            width: buffers.width,
            height: buffers.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "scene_units_camera_forward".into(),
            missing_value: "0.0".into(),
        });
    }
    if let Some(ref data) = buffers.normal {
        let bytes = encode_f32_n_le(data);
        let rel = fname("normal", "f32");
        write_atomic(&output_dir.join(&rel), &bytes)?;
        passes.push(PassFileDescriptor {
            name: "normal".into(),
            path: rel,
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 3,
            width: buffers.width,
            height: buffers.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "unit_world_normal".into(),
            missing_value: "[0.0,0.0,0.0]".into(),
        });
    }
    if let Some(ref data) = buffers.albedo {
        let bytes = encode_f32_n_le(data);
        let rel = fname("albedo", "f32");
        write_atomic(&output_dir.join(&rel), &bytes)?;
        passes.push(PassFileDescriptor {
            name: "albedo".into(),
            path: rel,
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 3,
            width: buffers.width,
            height: buffers.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "linear_rgb".into(),
            missing_value: "[0.0,0.0,0.0]".into(),
        });
    }
    if let Some(ref data) = buffers.roughness {
        let bytes = encode_f32_le(data);
        let rel = fname("roughness", "f32");
        write_atomic(&output_dir.join(&rel), &bytes)?;
        passes.push(PassFileDescriptor {
            name: "roughness".into(),
            path: rel,
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 1,
            width: buffers.width,
            height: buffers.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "scalar_0_to_1".into(),
            missing_value: "0.0".into(),
        });
    }
    if let Some(ref data) = buffers.uv {
        let bytes = encode_f32_n_le(data);
        let rel = fname("uv", "f32");
        write_atomic(&output_dir.join(&rel), &bytes)?;
        passes.push(PassFileDescriptor {
            name: "uv".into(),
            path: rel,
            format: "raw_le".into(),
            dtype: "f32".into(),
            channels: 2,
            width: buffers.width,
            height: buffers.height,
            byte_length: bytes.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "mesh_uv".into(),
            missing_value: "[0.0,0.0]_see_uv_valid".into(),
        });
    }
    if let Some(ref data) = buffers.uv_valid {
        let rel = fname("uv_valid", "u8");
        write_atomic(&output_dir.join(&rel), data)?;
        passes.push(PassFileDescriptor {
            name: "uv_valid".into(),
            path: rel,
            format: "raw_le".into(),
            dtype: "u8".into(),
            channels: 1,
            width: buffers.width,
            height: buffers.height,
            byte_length: data.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "boolean_0_or_1".into(),
            missing_value: "0".into(),
        });
    }
    if let Some(ref data) = buffers.coverage {
        let rel = fname("coverage", "u8");
        write_atomic(&output_dir.join(&rel), data)?;
        passes.push(PassFileDescriptor {
            name: "coverage".into(),
            path: rel,
            format: "raw_le".into(),
            dtype: "u8".into(),
            channels: 1,
            width: buffers.width,
            height: buffers.height,
            byte_length: data.len() as u64,
            layout: "row_major_top_left_interleaved".into(),
            units: "boolean_0_or_1".into(),
            missing_value: "0".into(),
        });
    }

    let object_stats = if include_stats {
        compute_object_stats(buffers)
    } else {
        None
    };

    let manifest = StillManifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        frame: buffers.frame,
        width: buffers.width,
        height: buffers.height,
        seed,
        beauty_backend: beauty_backend.to_string(),
        diagnostic_backend: "cpu_visibility".into(),
        fallback,
        sampling_policy: "pixel_center_pinhole_shutter_center".into(),
        camera: buffers.camera.clone(),
        objects: buffers.objects.clone(),
        passes,
        object_stats,
    };
    let manifest_name = if prefix.is_empty() {
        "manifest.json".to_string()
    } else {
        format!("{prefix}_manifest.json")
    };
    let manifest_json =
        serde_json::to_string_pretty(&manifest).map_err(|e| format!("Manifest JSON: {e}"))?;
    write_atomic(&output_dir.join(&manifest_name), manifest_json.as_bytes())?;
    Ok(manifest)
}

fn flatten_mat4(m: Mat4) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = m.cols[c][r];
        }
    }
    out
}

fn unflatten_mat4(m: [f32; 16]) -> Mat4 {
    Mat4::from_cols(
        [m[0], m[1], m[2], m[3]],
        [m[4], m[5], m[6], m[7]],
        [m[8], m[9], m[10], m[11]],
        [m[12], m[13], m[14], m[15]],
    )
}
