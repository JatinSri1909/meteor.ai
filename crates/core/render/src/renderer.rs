use crate::studio::{aces_tonemap, HdrEnvironment};
use assets::material::{AlphaMode, Material};
pub use assets::png::encode_rgba_png;
use math::{Aabb, Mat4, Vec2, Vec3};
use mesh::surface::{build_triangle_soup, ray_triangle_intersect};
use scene::{InteractionMode, ObjectData, Scene};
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
    #[serde(default)]
    pub fov_deg: Option<f32>,
    #[serde(default)]
    pub ortho_height: Option<f32>,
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
            fov_deg: None,
            ortho_height: None,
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

pub fn render_scene_png_checked(scene: &Scene, opts: &RenderOptions) -> Result<Vec<u8>, String> {
    scene.check_procedural_errors()?;
    Ok(render_scene_png(scene, opts))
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
        std::thread::scope(|scope| {
            let jobs = views.map(|(ox, oy, v, label)| {
                scope.spawn(move || {
                    let mut sub_opts = opts.clone();
                    sub_opts.view = v;
                    sub_opts.width = hw;
                    sub_opts.height = hh;
                    sub_opts.eye = None;
                    sub_opts.camera_object = None;
                    let mut sub = render_single_view(scene, &sub_opts);
                    draw_text(&mut sub, 8, 8, label, [225, 228, 234, 255]);
                    (ox, oy, sub)
                })
            });
            for job in jobs {
                let (ox, oy, sub) = job.join().unwrap();
                quad.blit_sub(ox, oy, &sub);
            }
        });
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

struct TransparentTri<'a> {
    depth: f32,
    pts: [Vec3; 3],
    local_pts: [Vec3; 3],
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
    let compiled_graphs: std::collections::HashMap<
        *const Material,
        Option<assets::shader_graph::CompiledGraph>,
    > = scene
        .data
        .materials
        .values()
        .map(|m| (std::ptr::from_ref(m), m.compile_graph().ok().flatten()))
        .collect();

    for obj in scene
        .data
        .objects
        .iter()
        .filter(|o| scene.is_object_visible(&o.name))
    {
        let host_wm = scene.object_world_matrix(&obj.name);
        let mut draw_items: Vec<(
            std::sync::Arc<mesh::bmesh::RenderMesh>,
            Mat4,
            Vec<String>,
            bool,
        )> = Vec::new();
        if let Some(rm) = scene.render_mesh(&obj.name) {
            if !rm.indices.is_empty() {
                draw_items.push((rm, host_wm, scene.evaluated_materials(&obj.name), true));
            }
        }
        for inst in scene.generated_instances(&obj.name) {
            if let Some(inst_rm) = scene.render_mesh(&inst.source) {
                let mut inst_mats = scene.evaluated_materials(&inst.source);
                if inst_mats.is_empty() {
                    inst_mats = scene.evaluated_materials(&obj.name);
                }
                draw_items.push((inst_rm, host_wm * inst.matrix(), inst_mats, false));
            }
        }
        for (rm, wm, mat_names, is_primary) in draw_items {
            let is_edit_obj = is_primary
                && scene.data.mode == InteractionMode::Edit
                && scene.data.active_object.as_deref() == Some(obj.name.as_str());
            let is_active_obj = scene.data.active_object.as_deref() == Some(obj.name.as_str());

            let mats: Vec<&Material> = mat_names
                .iter()
                .map(|mn| scene.data.materials.get(mn).unwrap_or(&default_mat))
                .collect();

            if opts.shading != ShadingMode::Wireframe {
                let tri_count = rm.indices.len() / 3;
                for t in 0..tri_count {
                    let i0 = rm.indices[t * 3] as usize;
                    let i1 = rm.indices[t * 3 + 1] as usize;
                    let i2 = rm.indices[t * 3 + 2] as usize;

                    let lp0 = Vec3::from_array(rm.positions[i0]);
                    let lp1 = Vec3::from_array(rm.positions[i1]);
                    let lp2 = Vec3::from_array(rm.positions[i2]);
                    let p0 = wm.transform_point(lp0);
                    let p1 = wm.transform_point(lp1);
                    let p2 = wm.transform_point(lp2);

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
                        let clip = vp * math::Vec4::new(centroid.x, centroid.y, centroid.z, 1.0);
                        let depth = if clip.w > 1e-4 { clip.z / clip.w } else { 1.0 };
                        transparent_tris.push(TransparentTri {
                            depth,
                            pts: [p0, p1, p2],
                            local_pts: [lp0, lp1, lp2],
                            norms: [n0, n1, n2],
                            uvs: [uv0, uv1, uv2],
                            masks: [m0, m1, m2],
                            curvs: [c0, c1, c2],
                            mat,
                            sel,
                        });
                    } else {
                        let compiled = compiled_graphs
                            .get(&std::ptr::from_ref(mat))
                            .and_then(|g| g.as_ref());
                        rasterize_triangle(
                            &mut fb,
                            &vp,
                            [p0, p1, p2],
                            [lp0, lp1, lp2],
                            [n0, n1, n2],
                            [uv0, uv1, uv2],
                            [m0, m1, m2],
                            [c0, c1, c2],
                            mat,
                            compiled,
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
                    let a =
                        wm.transform_point(Vec3::from_array(rm.wire_positions[edge[0] as usize]));
                    let b =
                        wm.transform_point(Vec3::from_array(rm.wire_positions[edge[1] as usize]));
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
    }

    // Pass 2: Transparent / transmissive triangles sorted back-to-front

    if !transparent_tris.is_empty() {
        transparent_tris.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        for tri in transparent_tris {
            let compiled = compiled_graphs
                .get(&std::ptr::from_ref(tri.mat))
                .and_then(|g| g.as_ref());
            rasterize_triangle(
                &mut fb,
                &vp,
                tri.pts,
                tri.local_pts,
                tri.norms,
                tri.uvs,
                tri.masks,
                tri.curvs,
                tri.mat,
                compiled,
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
        if !scene.is_object_visible(&obj.name) {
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

    crate::postfx::finish(studio, &mut fb.color, &fb.depth, w, h);
    fb
}

fn glyph_rows(ch: char) -> [u8; 7] {
    match ch {
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '+' => [
            0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        '(' => [
            0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
        ],
        ')' => [
            0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
        ],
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

#[path = "rasterizer.rs"]
mod rasterizer;
use rasterizer::*;

#[path = "viewport.rs"]
pub(crate) mod viewport;
pub use viewport::*;

#[path = "path_tracer/mod.rs"]
mod path_tracer;
pub use path_tracer::{
    henyey_greenstein_phase, render_path_traced, render_path_traced_cancellable,
    render_path_traced_png, GpuTimings, PathTraceBackend, PathTraceOptions, PathTraceOutput,
};
