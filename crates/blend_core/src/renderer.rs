use crate::material::{AlphaMode, Material};
use crate::math::{Aabb, Mat4, Vec2, Vec3};
use crate::scene::{InteractionMode, ObjectData, Scene};
use crate::sculpt::{build_triangle_soup, ray_triangle_intersect};
use crate::studio::{aces_tonemap, HdrEnvironment};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraView {
    Camera,
    Perspective,
    Front,
    Back,
    Right,
    Left,
    Top,
    Bottom,
    Iso,
    Quad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShadingMode {
    Solid,
    SolidWireframe,
    Wireframe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderOptions {
    #[serde(default = "default_view")]
    pub view: CameraView,
    #[serde(default = "default_shading")]
    pub shading: ShadingMode,
    #[serde(default = "default_w")]
    pub width: usize,
    #[serde(default = "default_h")]
    pub height: usize,
    #[serde(default)]
    pub eye: Option<[f32; 3]>,
    #[serde(default)]
    pub target: Option<[f32; 3]>,
    #[serde(default)]
    pub camera_object: Option<String>,
    #[serde(default = "default_true")]
    pub show_grid: bool,
    #[serde(default = "default_true")]
    pub show_axes: bool,
    #[serde(default = "default_true")]
    pub show_selection: bool,
    #[serde(default = "default_true")]
    pub cavity: bool,
    #[serde(default = "default_true")]
    pub rim_shading: bool,
}

fn default_view() -> CameraView {
    CameraView::Quad
}
fn default_shading() -> ShadingMode {
    ShadingMode::SolidWireframe
}
fn default_w() -> usize {
    768
}
fn default_h() -> usize {
    768
}
fn default_true() -> bool {
    true
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            view: CameraView::Quad,
            shading: ShadingMode::SolidWireframe,
            width: 768,
            height: 768,
            eye: None,
            target: None,
            camera_object: None,
            show_grid: true,
            show_axes: true,
            show_selection: true,
            cavity: true,
            rim_shading: true,
        }
    }
}

struct Framebuffer {
    width: usize,
    height: usize,
    color: Vec<u8>, // RGBA
    depth: Vec<f32>,
}

impl Framebuffer {
    fn new(width: usize, height: usize, bg: [u8; 4]) -> Self {
        let count = width * height;
        let mut color = Vec::with_capacity(count * 4);
        for _ in 0..count {
            color.extend_from_slice(&bg);
        }
        Self {
            width,
            height,
            color,
            depth: vec![1.0; count],
        }
    }

    #[inline]
    fn set_pixel(&mut self, x: i32, y: i32, z: f32, rgba: [u8; 4]) {
        if x < 0 || y < 0 {
            return;
        }
        let ux = x as usize;
        let uy = y as usize;
        if ux >= self.width || uy >= self.height {
            return;
        }
        let idx = uy * self.width + ux;
        if z <= self.depth[idx] {
            self.depth[idx] = z;
            let c = idx * 4;
            self.color[c] = rgba[0];
            self.color[c + 1] = rgba[1];
            self.color[c + 2] = rgba[2];
            self.color[c + 3] = rgba[3];
        }
    }

    #[inline]
    fn blend_pixel_no_depth(&mut self, x: i32, y: i32, rgba: [u8; 4]) {
        if x < 0 || y < 0 {
            return;
        }
        let ux = x as usize;
        let uy = y as usize;
        if ux >= self.width || uy >= self.height {
            return;
        }
        let c = (uy * self.width + ux) * 4;
        let a = rgba[3] as f32 / 255.0;
        let inv = 1.0 - a;
        self.color[c] = (self.color[c] as f32 * inv + rgba[0] as f32 * a) as u8;
        self.color[c + 1] = (self.color[c + 1] as f32 * inv + rgba[1] as f32 * a) as u8;
        self.color[c + 2] = (self.color[c + 2] as f32 * inv + rgba[2] as f32 * a) as u8;
    }

    fn blit_sub(&mut self, dst_x: usize, dst_y: usize, src: &Framebuffer) {
        for sy in 0..src.height {
            let dy = dst_y + sy;
            if dy >= self.height {
                break;
            }
            for sx in 0..src.width {
                let dx = dst_x + sx;
                if dx >= self.width {
                    break;
                }
                let s_off = (sy * src.width + sx) * 4;
                let d_off = (dy * self.width + dx) * 4;
                self.color[d_off..d_off + 4].copy_from_slice(&src.color[s_off..s_off + 4]);
            }
        }
    }
}

pub fn render_scene_png(scene: &Scene, opts: &RenderOptions) -> Vec<u8> {
    let w = opts.width.clamp(128, 2048);
    let h = opts.height.clamp(128, 2048);

    let fb = if opts.view == CameraView::Quad {
        let hw = w / 2;
        let hh = h / 2;
        let mut quad = Framebuffer::new(w, h, [32, 34, 38, 255]);
        let views = [
            (0, 0, CameraView::Top, "TOP (+Z)"),
            (hw, 0, CameraView::Perspective, "PERSP"),
            (0, hh, CameraView::Front, "FRONT (-Y)"),
            (hw, hh, CameraView::Right, "RIGHT (+X)"),
        ];
        for (ox, oy, v, label) in views {
            let mut sub_opts = opts.clone();
            sub_opts.view = v;
            sub_opts.width = hw;
            sub_opts.height = hh;
            sub_opts.eye = None;
            sub_opts.camera_object = None;
            let mut sub = render_single_view(scene, &sub_opts);
            draw_text(&mut sub, 8, 8, label, [225, 228, 234, 255]);
            quad.blit_sub(ox, oy, &sub);
        }
        // Crisp divider lines
        for x in 0..w {
            quad.blend_pixel_no_depth(x as i32, hh as i32, [75, 78, 86, 255]);
        }
        for y in 0..h {
            quad.blend_pixel_no_depth(hw as i32, y as i32, [75, 78, 86, 255]);
        }
        quad
    } else {
        let mut single_opts = opts.clone();
        single_opts.width = w;
        single_opts.height = h;
        let mut single = render_single_view(scene, &single_opts);
        let label = match opts.view {
            CameraView::Camera => "CAMERA",
            CameraView::Perspective => "PERSP",
            CameraView::Front => "FRONT (-Y)",
            CameraView::Back => "BACK (+Y)",
            CameraView::Right => "RIGHT (+X)",
            CameraView::Left => "LEFT (-X)",
            CameraView::Top => "TOP (+Z)",
            CameraView::Bottom => "BOTTOM (-Z)",
            CameraView::Iso => "ISO",
            CameraView::Quad => "QUAD",
        };
        if opts.view != CameraView::Camera && opts.camera_object.is_none() {
            draw_text(&mut single, 10, 10, label, [225, 228, 234, 255]);
        }
        single
    };

    encode_rgba_png(fb.width as u32, fb.height as u32, &fb.color)
}

fn scene_world_aabb(scene: &Scene) -> Aabb {
    let mut b = Aabb::empty();
    for obj in &scene.data.objects {
        if !obj.visible {
            continue;
        }
        if let Some(bm) = scene.evaluated_mesh(&obj.name) {
            let wm = scene.object_world_matrix(&obj.name);
            for v in bm.verts.iter().flatten() {
                b.expand_point(wm.transform_point(v.pos));
            }
        }
    }
    if !b.is_valid() {
        b.expand_point(Vec3::new(-1.0, -1.0, -1.0));
        b.expand_point(Vec3::new(1.0, 1.0, 1.0));
    }
    b
}

fn viewport_camera(scene: &Scene, opts: &RenderOptions) -> (Mat4, Vec3, f32) {
    let aabb = scene_world_aabb(scene);
    let center = opts
        .target
        .map(Vec3::from_array)
        .unwrap_or_else(|| aabb.center());
    let radius = (aabb.diagonal() * 0.5).max(0.75);
    let aspect = opts.width as f32 / opts.height as f32;

    if opts.view == CameraView::Camera || opts.camera_object.is_some() {
        let cam_name = opts
            .camera_object
            .as_deref()
            .or(scene.data.active_camera.as_deref());
        if let Some(name) = cam_name {
            if let Some(obj) = scene.find_object(name) {
                if let ObjectData::Camera {
                    fov_deg,
                    ortho_height,
                    near,
                    far,
                    target,
                } = &obj.data
                {
                    let wm = scene.object_world_matrix(&obj.name);
                    let eye = wm.transform_point(Vec3::ZERO);
                    let (aim, direction, up) = if let Some(t) = target {
                        let aim = Vec3::from_array(*t);
                        let dir = (aim - eye).normalized_or(Vec3::new(0.0, 1.0, 0.0));
                        let up = if dir.z.abs() > 0.999 { Vec3::Y } else { Vec3::Z };
                        (aim, dir, up)
                    } else {
                        let dir = (wm.transform_point(Vec3::new(0.0, 0.0, -1.0)) - eye)
                            .normalized_or(Vec3::new(0.0, 1.0, 0.0));
                        let up = (wm.transform_point(Vec3::Y) - eye).normalized_or(Vec3::Z);
                        (eye + dir, dir, up)
                    };
                    let near_c = near.max(0.001);
                    let far_c = far
                        .max((eye - aabb.center()).length() + radius * 3.0)
                        .max(near_c + 1.0);
                    let projection = match ortho_height {
                        Some(h) => Mat4::orthographic_rh(h * aspect * 0.5, h * 0.5, near_c, far_c),
                        None => Mat4::perspective_rh(fov_deg.to_radians(), aspect, near_c, far_c),
                    };
                    return (projection * Mat4::look_at_rh(eye, aim, up), direction, radius);
                }
            }
        }

        if opts.view == CameraView::Camera {
            if let Some(c) = &scene.data.render.camera {
                let eye = Vec3::from_array(c.eye);
                let aim = Vec3::from_array(c.target);
                let direction = (aim - eye).normalized();
                let up = if direction.z.abs() > 0.999 {
                    Vec3::Y
                } else {
                    Vec3::Z
                };
                let far = (eye - aabb.center()).length() + radius * 3.;
                let projection = match c.ortho_height {
                    Some(h) => Mat4::orthographic_rh(h * aspect * 0.5, h * 0.5, 0.001, far),
                    None => Mat4::perspective_rh(c.fov_deg.to_radians(), aspect, 0.01, far),
                };
                return (projection * Mat4::look_at_rh(eye, aim, up), direction, radius);
            }
        }
    }

    let (eye, up, is_ortho) = match opts.view {
        CameraView::Camera | CameraView::Perspective | CameraView::Quad => {
            let e = opts
                .eye
                .map(Vec3::from_array)
                .unwrap_or_else(|| {
                    center + Vec3::new(1.85, -2.15, 1.35).normalized() * (radius * 2.9)
                });
            (e, Vec3::Z, false)
        }
        CameraView::Iso => {
            let e = center + Vec3::new(1.0, -1.0, 0.85).normalized() * (radius * 3.0);
            (e, Vec3::Z, true)
        }
        CameraView::Front => (center + Vec3::new(0.0, -radius * 3.0, 0.0), Vec3::Z, true),
        CameraView::Back => (center + Vec3::new(0.0, radius * 3.0, 0.0), Vec3::Z, true),
        CameraView::Right => (center + Vec3::new(radius * 3.0, 0.0, 0.0), Vec3::Z, true),
        CameraView::Left => (center + Vec3::new(-radius * 3.0, 0.0, 0.0), Vec3::Z, true),
        CameraView::Top => (center + Vec3::new(0.0, 0.0, radius * 3.0), Vec3::Y, true),
        CameraView::Bottom => (
            center + Vec3::new(0.0, 0.0, -radius * 3.0),
            Vec3::new(0.0, -1.0, 0.0),
            true,
        ),
    };

    let view_mat = Mat4::look_at_rh(eye, center, up);
    let proj_mat = if is_ortho {
        let half_h = radius * 1.35;
        let half_w = half_h * aspect;
        Mat4::orthographic_rh(half_w, half_h, 0.01, radius * 20.0)
    } else {
        Mat4::perspective_rh(45.0f32.to_radians(), aspect, 0.05, radius * 50.0)
    };
    (proj_mat * view_mat, (center - eye).normalized(), radius)
}

/// Project pixels from a single viewport onto an evaluated object mesh.
/// Returns world-space hits in input order, with None for background pixels.
pub fn pick_viewport_surface(
    scene: &Scene,
    object: &str,
    opts: &RenderOptions,
    pixels: &[[f32; 2]],
) -> Result<Vec<Option<[f32; 3]>>, String> {
    if opts.view == CameraView::Quad {
        return Err("Surface picking requires a single view".into());
    }
    let obj = scene
        .find_object(object)
        .ok_or_else(|| format!("Object '{object}' not found"))?;
    if !obj.visible {
        return Err(format!("Object '{object}' is hidden"));
    }
    let mesh = scene
        .evaluated_mesh(object)
        .ok_or_else(|| format!("Object '{object}' is not a mesh"))?;
    let mut opts = opts.clone();
    opts.width = opts.width.clamp(128, 2048);
    opts.height = opts.height.clamp(128, 2048);
    for &[x, y] in pixels {
        if !(0.0..opts.width as f32).contains(&x) || !(0.0..opts.height as f32).contains(&y) {
            return Err(format!("Pixel [{x}, {y}] is outside the viewport"));
        }
    }
    let (vp, _, _) = viewport_camera(scene, &opts);
    let inverse = vp.inverse().ok_or("Invalid viewport camera")?;
    let world = scene.object_world_matrix(object);
    let triangles: Vec<_> = build_triangle_soup(&mesh)
        .into_iter()
        .map(|(vertices, _)| vertices.map(|vertex| world.transform_point(vertex)))
        .collect();
    Ok(pixels
        .iter()
        .map(|&[x, y]| {
            let x_ndc = 2.0 * (x + 0.5) / opts.width as f32 - 1.0;
            let y_ndc = 1.0 - 2.0 * (y + 0.5) / opts.height as f32;
            let near = inverse.transform_point(Vec3::new(x_ndc, y_ndc, -1.0));
            let far = inverse.transform_point(Vec3::new(x_ndc, y_ndc, 1.0));
            let ray = far - near;
            let direction = ray.normalized();
            let length = ray.length();
            triangles
                .iter()
                .filter_map(|&[a, b, c]| ray_triangle_intersect(near, direction, a, b, c))
                .filter(|&distance| distance <= length)
                .min_by(f32::total_cmp)
                .map(|distance| (near + direction * distance).to_array())
        })
        .collect())
}

struct TransparentTri<'a> {
    depth: f32,
    pts: [Vec3; 3],
    norms: [Vec3; 3],
    uvs: [Vec2; 3],
    masks: [f32; 3],
    curvs: [f32; 3],
    mat: &'a Material,
    sel: bool,
}

fn render_single_view(scene: &Scene, opts: &RenderOptions) -> Framebuffer {
    let w = opts.width;
    let h = opts.height;
    let mut fb = Framebuffer::new(w, h, [42, 44, 48, 255]);
    let (vp, cam_dir, radius) = viewport_camera(scene, opts);
    let studio = &scene.data.render;
    studio.background_fill_with_camera(&mut fb.color, w, h, vp.inverse());
    let mut lights = crate::studio::Light::collect(scene);
    if studio.shadows && !lights.is_empty() {
        crate::studio::Light::build_shadows(
            &mut lights,
            scene,
            scene_world_aabb(scene).center(),
            radius,
        );
    }

    // 1. Ground Grid & Axes
    if opts.show_grid {
        let extent = (radius * 2.2).ceil().clamp(4.0, 20.0) as i32;
        for i in -extent..=extent {
            let f = i as f32;
            let col = if i == 0 {
                [82, 85, 92, 255]
            } else if i % 5 == 0 {
                [66, 69, 75, 255]
            } else {
                [53, 55, 60, 255]
            };
            draw_line_3d(
                &mut fb,
                &vp,
                Vec3::new(-extent as f32, f, 0.0),
                Vec3::new(extent as f32, f, 0.0),
                col,
                0.0,
            );
            draw_line_3d(
                &mut fb,
                &vp,
                Vec3::new(f, -extent as f32, 0.0),
                Vec3::new(f, extent as f32, 0.0),
                col,
                0.0,
            );
        }
    }
    if opts.show_axes {
        let ax_len = (radius * 1.8).max(1.5);
        draw_line_3d(
            &mut fb,
            &vp,
            Vec3::ZERO,
            Vec3::new(ax_len, 0.0, 0.0),
            [215, 68, 68, 255],
            -0.0001,
        );
        draw_line_3d(
            &mut fb,
            &vp,
            Vec3::ZERO,
            Vec3::new(0.0, ax_len, 0.0),
            [82, 195, 82, 255],
            -0.0001,
        );
        draw_line_3d(
            &mut fb,
            &vp,
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, ax_len),
            [72, 130, 230, 255],
            -0.0001,
        );
    }

    // 2. Render each visible mesh object (pass 1: opaque, pass 2: sorted transparent/transmissive)
    let key_light = Vec3::new(0.6, -0.5, 0.85).normalized();
    let fill_light = Vec3::new(-0.7, 0.3, 0.4).normalized();
    let rim_light = Vec3::new(0.1, 0.8, 0.3).normalized();
    let default_mat = Material::default();
    let hdr_env = studio.hdr_environment.as_ref();
    let mut transparent_tris: Vec<TransparentTri<'_>> = Vec::new();

    let mut cache = std::collections::HashMap::new();
    for obj in &scene.data.objects {
        if !obj.visible {
            continue;
        }
        let owned;
        let rm = match &obj.data {
            ObjectData::Instance { source } if obj.modifiers.is_empty() => {
                let entry = cache
                    .entry(source)
                    .or_insert_with(|| scene.evaluated_mesh(source).map(|m| m.to_render_mesh()));
                let Some(mesh) = entry.as_ref() else {
                    continue;
                };
                mesh
            }
            _ => {
                let Some(eval_bm) = scene.evaluated_mesh(&obj.name) else {
                    continue;
                };
                owned = eval_bm.to_render_mesh();
                &owned
            }
        };
        let wm = scene.object_world_matrix(&obj.name);
        let is_edit_obj = scene.data.mode == InteractionMode::Edit
            && scene.data.active_object.as_deref() == Some(obj.name.as_str());
        let is_active_obj = scene.data.active_object.as_deref() == Some(obj.name.as_str());

        let mats: Vec<&Material> = obj
            .materials
            .iter()
            .map(|mn| scene.data.materials.get(mn).unwrap_or(&default_mat))
            .collect();

        if opts.shading != ShadingMode::Wireframe {
            let tri_count = rm.indices.len() / 3;
            for t in 0..tri_count {
                let i0 = rm.indices[t * 3] as usize;
                let i1 = rm.indices[t * 3 + 1] as usize;
                let i2 = rm.indices[t * 3 + 2] as usize;

                let p0 = wm.transform_point(Vec3::from_array(rm.positions[i0]));
                let p1 = wm.transform_point(Vec3::from_array(rm.positions[i1]));
                let p2 = wm.transform_point(Vec3::from_array(rm.positions[i2]));

                let n0 = wm.transform_normal(Vec3::from_array(rm.normals[i0]));
                let n1 = wm.transform_normal(Vec3::from_array(rm.normals[i1]));
                let n2 = wm.transform_normal(Vec3::from_array(rm.normals[i2]));
                let uv0 = Vec2::new(rm.uvs[i0][0], rm.uvs[i0][1]);
                let uv1 = Vec2::new(rm.uvs[i1][0], rm.uvs[i1][1]);
                let uv2 = Vec2::new(rm.uvs[i2][0], rm.uvs[i2][1]);
                let m0 = rm.masks.get(i0).copied().unwrap_or(0.0);
                let m1 = rm.masks.get(i1).copied().unwrap_or(0.0);
                let m2 = rm.masks.get(i2).copied().unwrap_or(0.0);
                let c0 = rm.curvatures.get(i0).copied().unwrap_or(0.0);
                let c1 = rm.curvatures.get(i1).copied().unwrap_or(0.0);
                let c2 = rm.curvatures.get(i2).copied().unwrap_or(0.0);

                let mat_idx = rm.material_indices.get(t).copied().unwrap_or(0);
                let mat = mats.get(mat_idx).copied().unwrap_or(&default_mat);
                let sel = opts.show_selection
                    && is_edit_obj
                    && rm.face_selected.get(t).copied().unwrap_or(false);

                if mat.is_transparent() {
                    let centroid = (p0 + p1 + p2) * (1.0 / 3.0);
                    let clip = vp * crate::math::Vec4::new(centroid.x, centroid.y, centroid.z, 1.0);
                    let depth = if clip.w > 1e-4 { clip.z / clip.w } else { 1.0 };
                    transparent_tris.push(TransparentTri {
                        depth,
                        pts: [p0, p1, p2],
                        norms: [n0, n1, n2],
                        uvs: [uv0, uv1, uv2],
                        masks: [m0, m1, m2],
                        curvs: [c0, c1, c2],
                        mat,
                        sel,
                    });
                } else {
                    rasterize_triangle(
                        &mut fb,
                        &vp,
                        [p0, p1, p2],
                        [n0, n1, n2],
                        [uv0, uv1, uv2],
                        [m0, m1, m2],
                        [c0, c1, c2],
                        mat,
                        sel,
                        opts.cavity,
                        opts.rim_shading,
                        key_light,
                        fill_light,
                        rim_light,
                        cam_dir,
                        &lights,
                        studio.lighting,
                        hdr_env,
                        false,
                    );
                }
            }
        }

        if opts.shading != ShadingMode::Solid {
            for (ei, edge) in rm.wire_edges.iter().enumerate() {
                let a = wm.transform_point(Vec3::from_array(rm.wire_positions[edge[0] as usize]));
                let b = wm.transform_point(Vec3::from_array(rm.wire_positions[edge[1] as usize]));
                let edge_sel = opts.show_selection
                    && is_edit_obj
                    && rm.wire_selected.get(ei).copied().unwrap_or(false);
                let col = if edge_sel {
                    [255, 165, 40, 255]
                } else if is_active_obj && opts.shading == ShadingMode::Wireframe {
                    [235, 165, 85, 255]
                } else if opts.shading == ShadingMode::Wireframe {
                    [175, 182, 195, 255]
                } else {
                    [28, 30, 34, 255]
                };
                draw_line_3d(&mut fb, &vp, a, b, col, -0.0005);
            }
        }

        // Highlight selected vertices in Edit mode
        if opts.show_selection && is_edit_obj {
            for (vi, &vpos) in rm.vert_positions.iter().enumerate() {
                if rm.vert_selected.get(vi).copied().unwrap_or(false) {
                    let wp = wm.transform_point(Vec3::from_array(vpos));
                    if let Some((sx, sy, sz)) = project_point(&vp, wp, w, h) {
                        for dy in -2..=2 {
                            for dx in -2..=2 {
                                fb.set_pixel(sx + dx, sy + dy, sz - 0.001, [255, 195, 50, 255]);
                            }
                        }
                    }
                }
            }
        }
    }

    // Pass 2: Transparent / transmissive triangles sorted back-to-front
    if !transparent_tris.is_empty() {
        transparent_tris.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        for tri in transparent_tris {
            rasterize_triangle(
                &mut fb,
                &vp,
                tri.pts,
                tri.norms,
                tri.uvs,
                tri.masks,
                tri.curvs,
                tri.mat,
                tri.sel,
                opts.cavity,
                opts.rim_shading,
                key_light,
                fill_light,
                rim_light,
                cam_dir,
                &lights,
                studio.lighting,
                hdr_env,
                true,
            );
        }
    }

    // Draw visible Armature skeletons as 3D wireframe overlays
    for obj in &scene.data.objects {
        if !obj.visible {
            continue;
        }
        if let ObjectData::Armature { armature } = &obj.data {
            let wm = scene.object_world_matrix(&obj.name);
            let is_active = scene.data.active_object.as_deref() == Some(obj.name.as_str());
            let bone_col = if is_active {
                [90, 220, 255, 255]
            } else {
                [210, 225, 240, 255]
            };
            for eb in armature.evaluated_bones() {
                let head = wm.transform_point(Vec3::from_array(eb.head));
                let tail = wm.transform_point(Vec3::from_array(eb.tail));
                draw_line_3d(&mut fb, &vp, head, tail, bone_col, -0.002);
                if let Some((sx, sy, sz)) = project_point(&vp, head, w, h) {
                    for dy in -2..=2 {
                        for dx in -2..=2 {
                            fb.set_pixel(sx + dx, sy + dy, sz - 0.003, [255, 195, 60, 255]);
                        }
                    }
                }
            }
        }
    }

    studio.finish(&mut fb.color, &fb.depth, w, h);
    fb
}

fn project_point(vp: &Mat4, p: Vec3, w: usize, h: usize) -> Option<(i32, i32, f32)> {
    let clip = *vp * crate::math::Vec4::new(p.x, p.y, p.z, 1.0);
    if clip.w <= 1e-4 {
        return None;
    }
    let ndc_x = clip.x / clip.w;
    let ndc_y = clip.y / clip.w;
    let ndc_z = clip.z / clip.w;
    if !(-1.0..=1.0).contains(&ndc_z) {
        return None;
    }
    let sx = ((ndc_x * 0.5 + 0.5) * (w as f32)).round() as i32;
    let sy = ((0.5 - ndc_y * 0.5) * (h as f32)).round() as i32;
    let depth = (ndc_z + 1.0) * 0.5;
    Some((sx, sy, depth))
}

fn project_float(vp: &Mat4, p: Vec3, w: usize, h: usize) -> Option<(f32, f32, f32)> {
    let clip = *vp * crate::math::Vec4::new(p.x, p.y, p.z, 1.0);
    if clip.w <= 1e-4 {
        return None;
    }
    let ndc_x = clip.x / clip.w;
    let ndc_y = clip.y / clip.w;
    let ndc_z = clip.z / clip.w;
    let sx = (ndc_x * 0.5 + 0.5) * (w as f32);
    let sy = (0.5 - ndc_y * 0.5) * (h as f32);
    let depth = (ndc_z + 1.0) * 0.5;
    Some((sx, sy, depth))
}

fn draw_line_3d(fb: &mut Framebuffer, vp: &Mat4, a: Vec3, b: Vec3, col: [u8; 4], depth_bias: f32) {
    let Some((x0, y0, z0)) = project_float(vp, a, fb.width, fb.height) else {
        return;
    };
    let Some((x1, y1, z1)) = project_float(vp, b, fb.width, fb.height) else {
        return;
    };
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.abs().max(dy.abs()).ceil() as i32;
    if steps <= 0 {
        fb.set_pixel(x0.round() as i32, y0.round() as i32, z0 + depth_bias, col);
        return;
    }
    let steps = steps.min(4096);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = (x0 + dx * t).round() as i32;
        let y = (y0 + dy * t).round() as i32;
        let z = z0 + (z1 - z0) * t + depth_bias;
        fb.set_pixel(x, y, z, col);
    }
}

#[inline]
fn mul3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

#[allow(clippy::too_many_arguments)]
fn rasterize_triangle(
    fb: &mut Framebuffer,
    vp: &Mat4,
    pts: [Vec3; 3],
    norms: [Vec3; 3],
    uvs: [Vec2; 3],
    masks: [f32; 3],
    curvs: [f32; 3],
    mat: &Material,
    selected: bool,
    cavity_enabled: bool,
    rim_enabled: bool,
    key_l: Vec3,
    fill_l: Vec3,
    rim_l: Vec3,
    cam_dir: Vec3,
    lights: &[crate::studio::Light],
    lighting: bool,
    hdr_env: Option<&HdrEnvironment>,
    transparent_pass: bool,
) {
    let Some(s0) = project_float(vp, pts[0], fb.width, fb.height) else {
        return;
    };
    let Some(s1) = project_float(vp, pts[1], fb.width, fb.height) else {
        return;
    };
    let Some(s2) = project_float(vp, pts[2], fb.width, fb.height) else {
        return;
    };

    let min_x = s0.0.min(s1.0).min(s2.0).floor().max(0.0) as i32;
    let max_x = s0.0.max(s1.0).max(s2.0).ceil().min((fb.width - 1) as f32) as i32;
    let min_y = s0.1.min(s1.1).min(s2.1).floor().max(0.0) as i32;
    let max_y = s0.1.max(s1.1).max(s2.1).ceil().min((fb.height - 1) as f32) as i32;

    if min_x > max_x || min_y > max_y {
        return;
    }

    let area = (s1.0 - s0.0) * (s2.1 - s0.1) - (s1.1 - s0.1) * (s2.0 - s0.0);
    if area.abs() < 1e-4 {
        return;
    }
    let inv_area = 1.0 / area;
    let inverse_w = pts.map(|p| 1.0 / (*vp * crate::math::Vec4::new(p.x, p.y, p.z, 1.0)).w);

    // Per-triangle tangent/bitangent basis for normal & bump mapping
    let has_normal_detail = mat.normal_map.is_some() || mat.bump_map.is_some();
    let (tri_t, tri_b) = if has_normal_detail {
        let e1 = pts[1] - pts[0];
        let e2 = pts[2] - pts[0];
        let duv1 = Vec2::new(uvs[1].x - uvs[0].x, uvs[1].y - uvs[0].y);
        let duv2 = Vec2::new(uvs[2].x - uvs[0].x, uvs[2].y - uvs[0].y);
        let det = duv1.x * duv2.y - duv2.x * duv1.y;
        if det.abs() > 1e-6 {
            let inv = 1.0 / det;
            (
                (e1 * duv2.y - e2 * duv1.y) * inv,
                (e2 * duv1.x - e1 * duv2.x) * inv,
            )
        } else {
            let face_n = e1.cross(e2).normalized_or(Vec3::Z);
            let ref_axis = if face_n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
            let t = ref_axis.cross(face_n).normalized_or(Vec3::X);
            let b = face_n.cross(t).normalized_or(Vec3::Y);
            (t, b)
        }
    } else {
        (Vec3::X, Vec3::Y)
    };

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let w0 = ((s1.0 - px) * (s2.1 - py) - (s1.1 - py) * (s2.0 - px)) * inv_area;
            let w1 = ((s2.0 - px) * (s0.1 - py) - (s2.1 - py) * (s0.0 - px)) * inv_area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                continue;
            }
            let z = w0 * s0.2 + w1 * s1.2 + w2 * s2.2;
            if !(0.0..=1.0).contains(&z) {
                continue;
            }

            let idx = (y as usize) * fb.width + (x as usize);
            if z > fb.depth[idx] {
                continue;
            }

            // Perspective-correct interpolation of world positions, normals and UVs.
            let weights = [w0 * inverse_w[0], w1 * inverse_w[1], w2 * inverse_w[2]];
            let sum = weights.iter().sum::<f32>();
            let [w0, w1, w2] = weights.map(|v| v / sum);
            let u = uvs[0].x * w0 + uvs[1].x * w1 + uvs[2].x * w2;
            let v = uvs[0].y * w0 + uvs[1].y * w1 + uvs[2].y * w2;
            let rgba = mat.sample_rgba(u, v);
            let alpha = rgba[3].clamp(0.0, 1.0);
            if let AlphaMode::Mask { cutoff } = mat.alpha_mode {
                if alpha < cutoff {
                    continue;
                }
            }
            let mut base_rgb = [rgba[0], rgba[1], rgba[2]];

            let mask = (masks[0] * w0 + masks[1] * w1 + masks[2] * w2).clamp(0.0, 1.0);
            if mask > 0.005 {
                let mt = mask * 0.65;
                base_rgb = [
                    base_rgb[0] * (1.0 - mt) + 0.14 * mt,
                    base_rgb[1] * (1.0 - mt) + 0.11 * mt,
                    base_rgb[2] * (1.0 - mt) + 0.18 * mt,
                ];
            }
            if selected {
                base_rgb = [
                    base_rgb[0] * 0.45 + 1.0 * 0.55,
                    base_rgb[1] * 0.45 + 0.52 * 0.55,
                    base_rgb[2] * 0.45 + 0.08 * 0.55,
                ];
            }

            let mut n = (norms[0] * w0 + norms[1] * w1 + norms[2] * w2).normalized_or(Vec3::Z);
            if n.dot(-cam_dir) < 0.0 {
                n = -n;
            }
            if has_normal_detail {
                if let Some(tn) = mat.sample_normal_tangent(u, v) {
                    let t = (tri_t - n * n.dot(tri_t)).normalized_or(Vec3::X);
                    let mut b = n.cross(t).normalized_or(Vec3::Y);
                    if b.dot(tri_b) < 0.0 {
                        b = -b;
                    }
                    n = (t * tn.x + b * tn.y + n * tn.z).normalized_or(n);
                }
            }

            let hemi = 0.22 + 0.14 * (n.z * 0.5 + 0.5);
            let kd = n.dot(key_l).max(0.0) * 0.72;
            let fd = n.dot(fill_l).max(0.0) * 0.28;
            let rd = n.dot(rim_l).max(0.0) * 0.22;
            let half_vec = (key_l - cam_dir).normalized();
            let spec = n.dot(half_vec).max(0.0).powf(24.0) * 0.18;

            let mut light = hemi + kd + fd + rd;
            if cavity_enabled {
                let curv = (curvs[0] * w0 + curvs[1] * w1 + curvs[2] * w2).clamp(-1.0, 1.0);
                let valley = curv.max(0.0);
                let ridge = (-curv).max(0.0);
                light = light * (1.0 - valley * 0.42) + ridge * 0.22;
            }
            let (rim_r, rim_g, rim_b) = if rim_enabled {
                let ndotv = n.dot(-cam_dir).abs().clamp(0.0, 1.0);
                let fresnel = (1.0 - ndotv).powf(2.8) * 0.30;
                (fresnel * 0.85, fresnel * 0.92, fresnel * 1.0)
            } else {
                (0.0, 0.0, 0.0)
            };

            let base = Vec3::from_array(base_rgb);
            let view = -cam_dir;
            let sss_color = Vec3::from_array(mat.subsurface_color);

            let mut rgb = if lighting || hdr_env.is_some() {
                let position = pts[0] * w0 + pts[1] * w1 + pts[2] * w2;
                let mut acc = if let Some(env) = hdr_env {
                    let irr = env.sample(n);
                    let refl_dir = (cam_dir - n * (2.0 * cam_dir.dot(n))).normalized_or(n);
                    let env_spec = env.sample(refl_dir);
                    let ndotv = n.dot(view).clamp(0.0, 1.0);
                    let f0 = Vec3::new(0.04, 0.04, 0.04) * (1.0 - mat.metallic) + base * mat.metallic;
                    let fresnel = f0 + (Vec3::new(1.0, 1.0, 1.0) - f0) * (1.0 - ndotv).powf(5.0);
                    let kd_ibl = (1.0 - mat.metallic) * (1.0 - mat.transmission).max(0.0);
                    let spec_att = (1.0 - mat.roughness * 0.75).clamp(0.1, 1.0);
                    mul3(base, irr) * (0.45 * kd_ibl) + mul3(env_spec, fresnel) * spec_att
                } else {
                    base * (0.28 + 0.1 * n.z)
                };
                if lighting {
                    for source in lights {
                        acc += source.shade_material(
                            position,
                            n,
                            view,
                            base,
                            mat.metallic,
                            mat.roughness,
                            mat.subsurface,
                            sss_color,
                        );
                    }
                    if lights.is_empty() && hdr_env.is_none() {
                        acc += base * (light * 0.67);
                    }
                }
                acc
            } else {
                let mut acc = base * light + Vec3::new(rim_r + spec, rim_g + spec, rim_b + spec);
                if mat.subsurface > 0.001 {
                    let wrap = ((n.dot(key_l) + 0.5) / 1.5).clamp(0.0, 1.0);
                    acc += mul3(base, sss_color) * (wrap * mat.subsurface * 0.45);
                }
                acc
            };

            rgb += Vec3::from_array(mat.emissive);
            if let Some(env) = hdr_env {
                rgb = aces_tonemap(rgb, env.exposure);
            } else {
                rgb = Vec3::new(
                    rgb.x.clamp(0.0, 1.0),
                    rgb.y.clamp(0.0, 1.0),
                    rgb.z.clamp(0.0, 1.0),
                );
            }

            let c = idx * 4;
            if transparent_pass {
                let bg = Vec3::new(
                    fb.color[c] as f32 / 255.0,
                    fb.color[c + 1] as f32 / 255.0,
                    fb.color[c + 2] as f32 / 255.0,
                );
                if mat.transmission > 0.001 {
                    let r0 = ((1.0 - mat.ior) / (1.0 + mat.ior)).powi(2);
                    let ndotv = n.dot(view).clamp(0.0, 1.0);
                    let fresnel = (r0 + (1.0 - r0) * (1.0 - ndotv).powf(5.0)).clamp(0.0, 1.0);
                    let refracted = mul3(bg, Vec3::new(0.35, 0.35, 0.35) + base * 0.65);
                    let trans_factor = mat.transmission.clamp(0.0, 1.0) * (1.0 - fresnel * 0.85);
                    rgb = refracted * trans_factor + rgb * (1.0 - trans_factor * 0.75);
                }
                let eff_alpha = if matches!(mat.alpha_mode, AlphaMode::Blend) {
                    alpha
                } else if mat.transmission > 0.001 {
                    1.0
                } else {
                    alpha
                };
                let out_rgb = bg * (1.0 - eff_alpha) + rgb * eff_alpha;
                let [r, g, b] = out_rgb
                    .to_array()
                    .map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
                fb.color[c] = r;
                fb.color[c + 1] = g;
                fb.color[c + 2] = b;
                fb.color[c + 3] = 255;
            } else {
                let [r, g, b] = rgb.to_array().map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
                fb.depth[idx] = z;
                fb.color[c] = r;
                fb.color[c + 1] = g;
                fb.color[c + 2] = b;
                fb.color[c + 3] = 255;
            }
        }
    }
}

// ============================================================================
// Minimal 5x7 Bitmap HUD Font
// ============================================================================

fn glyph_rows(ch: char) -> [u8; 7] {
    match ch {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        _ => [0; 7],
    }
}

fn draw_text(fb: &mut Framebuffer, x: i32, y: i32, text: &str, rgba: [u8; 4]) {
    let mut cx = x;
    for ch in text.chars() {
        let rows = glyph_rows(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    fb.blend_pixel_no_depth(cx + rx, y + ry as i32, rgba);
                }
            }
        }
        cx += 6;
    }
}

// ============================================================================
// Pure-Rust PNG Encoder (Zlib Stored Blocks + CRC32 + Adler32)
// ============================================================================

pub fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let stride = (width as usize) * 4;
    let mut raw = Vec::with_capacity((stride + 1) * (height as usize));
    for y in 0..(height as usize) {
        raw.push(0); // filter type 0 (None)
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }

    // Wrap raw scanlines in zlib stored blocks
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.push(0x78); // CMF
    zlib.push(0x01); // FLG
    let mut pos = 0;
    while pos < raw.len() {
        let chunk_len = (raw.len() - pos).min(65535);
        let is_final = if pos + chunk_len >= raw.len() { 1u8 } else { 0u8 };
        zlib.push(is_final);
        let len_u16 = chunk_len as u16;
        zlib.extend_from_slice(&len_u16.to_le_bytes());
        zlib.extend_from_slice(&(!len_u16).to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
    }
    let adler = adler32(&raw);
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]); // PNG signature

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // color type RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut out, b"IHDR", &ihdr);
    write_png_chunk(&mut out, b"IDAT", &zlib);
    write_png_chunk(&mut out, b"IEND", &[]);
    out
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc_buf = Vec::with_capacity(4 + data.len());
    crc_buf.extend_from_slice(tag);
    crc_buf.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
