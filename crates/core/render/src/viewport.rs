use super::*;
pub(crate) fn scene_world_aabb(scene: &Scene) -> Aabb {
    let mut b = Aabb::empty();
    for obj in &scene.data.objects {
        if !scene.is_object_visible(&obj.name) {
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

#[derive(Clone, Copy, Debug)]
pub(crate) struct ResolvedCamera {
    pub view_proj: Mat4,
    pub view_matrix: Mat4,
    pub projection_matrix: Mat4,
    pub eye: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub radius: f32,
    pub is_ortho: bool,
    pub fov_deg: f32,
    pub near: f32,
    pub far: f32,
    pub optics: Option<assets::hdr::CameraOptics>,
}

impl ResolvedCamera {
    pub fn thin_lens(&self) -> Option<(f32, f32)> {
        if self.is_ortho {
            return None;
        }
        let optics = self.optics?;
        let radius = optics.lens_radius(self.fov_deg)?;
        if radius > 0.0 && optics.focus_distance > 0.0 {
            Some((radius, optics.focus_distance))
        } else {
            None
        }
    }
}

pub(super) fn viewport_camera(scene: &Scene, opts: &RenderOptions) -> (Mat4, Vec3, f32) {
    let cam = resolve_viewport_camera(scene, opts);
    (cam.view_proj, cam.forward, cam.radius)
}

pub(crate) fn resolve_viewport_camera(scene: &Scene, opts: &RenderOptions) -> ResolvedCamera {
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
                    optics,
                } = &obj.data
                {
                    let wm = scene.object_world_matrix(&obj.name);
                    let eye = wm.transform_point(Vec3::ZERO);
                    let (aim, direction, up) = if let Some(t) = target {
                        let aim = Vec3::from_array(*t);
                        let dir = (aim - eye).normalized_or(Vec3::new(0.0, 1.0, 0.0));
                        let up = if dir.z.abs() > 0.999 {
                            Vec3::Y
                        } else {
                            Vec3::Z
                        };
                        (aim, dir, up)
                    } else {
                        let dir = (wm.transform_point(Vec3::new(0.0, 0.0, -1.0)) - eye)
                            .normalized_or(Vec3::new(0.0, 1.0, 0.0));
                        let up = (wm.transform_point(Vec3::Y) - eye).normalized_or(Vec3::Z);
                        (eye + dir, dir, up)
                    };
                    let right = direction.cross(up).normalized_or(Vec3::X);
                    let ortho_up = right.cross(direction).normalized_or(Vec3::Z);
                    let near_c = near.max(0.001);
                    let far_c = far
                        .max((eye - aabb.center()).length() + radius * 3.0)
                        .max(near_c + 1.0);
                    let projection = match ortho_height {
                        Some(h) => Mat4::orthographic_rh(h * aspect * 0.5, h * 0.5, near_c, far_c),
                        None => Mat4::perspective_rh(fov_deg.to_radians(), aspect, near_c, far_c),
                    };
                    let view_matrix = Mat4::look_at_rh(eye, aim, up);
                    return ResolvedCamera {
                        view_proj: projection * view_matrix,
                        view_matrix,
                        projection_matrix: projection,
                        eye,
                        forward: direction,
                        right,
                        up: ortho_up,
                        radius,
                        is_ortho: ortho_height.is_some(),
                        fov_deg: *fov_deg,
                        near: near_c,
                        far: far_c,
                        optics: *optics,
                    };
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
                let right = direction.cross(up).normalized_or(Vec3::X);
                let ortho_up = right.cross(direction).normalized_or(Vec3::Z);
                let view_matrix = Mat4::look_at_rh(eye, aim, up);
                return ResolvedCamera {
                    view_proj: projection * view_matrix,
                    view_matrix,
                    projection_matrix: projection,
                    eye,
                    forward: direction,
                    right,
                    up: ortho_up,
                    radius,
                    is_ortho: c.ortho_height.is_some(),
                    fov_deg: c.fov_deg,
                    near: if c.ortho_height.is_some() {
                        0.001
                    } else {
                        0.01
                    },
                    far,
                    optics: c.optics,
                };
            }
        }
    }

    let (eye, up, is_ortho) = match opts.view {
        CameraView::Camera | CameraView::Perspective | CameraView::Quad => {
            let e = opts.eye.map(Vec3::from_array).unwrap_or_else(|| {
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
    let effective_ortho = is_ortho || opts.ortho_height.is_some_and(|h| h.is_finite() && h > 0.0);
    let effective_fov = opts
        .fov_deg
        .filter(|f| f.is_finite() && (1.0..179.0).contains(f))
        .unwrap_or(45.0);
    let proj_mat = if effective_ortho {
        let half_h = opts
            .ortho_height
            .filter(|h| h.is_finite() && *h > 0.0)
            .map_or(radius * 1.35, |h| h * 0.5);
        let half_w = half_h * aspect;
        Mat4::orthographic_rh(half_w, half_h, 0.01, radius * 20.0)
    } else {
        Mat4::perspective_rh(effective_fov.to_radians(), aspect, 0.05, radius * 50.0)
    };
    let forward = (center - eye).normalized_or(Vec3::Y);
    let right = forward.cross(up).normalized_or(Vec3::X);
    let ortho_up = right.cross(forward).normalized_or(Vec3::Z);
    ResolvedCamera {
        view_proj: proj_mat * view_mat,
        view_matrix: view_mat,
        projection_matrix: proj_mat,
        eye,
        forward,
        right,
        up: ortho_up,
        radius,
        is_ortho: effective_ortho,
        fov_deg: effective_fov,
        near: if effective_ortho { 0.01 } else { 0.05 },
        far: if effective_ortho {
            radius * 20.0
        } else {
            radius * 50.0
        },
        optics: None,
    }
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
    let _obj = scene
        .find_object(object)
        .ok_or_else(|| format!("Object '{object}' not found"))?;
    if !scene.is_object_visible(object) {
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
    let mut triangles: Vec<_> = build_triangle_soup(&mesh)
        .into_iter()
        .map(|(vertices, _)| vertices.map(|vertex| world.transform_point(vertex)))
        .collect();
    let tree = (pixels.len() > 8 && triangles.len() > 256)
        .then(|| math::bvh::TriangleBvh::build(&mut triangles));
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
            let mut nearest = None;
            let mut test = |range: std::ops::Range<usize>| {
                for &[a, b, c] in &triangles[range] {
                    if let Some(t) = ray_triangle_intersect(near, direction, a, b, c) {
                        if t <= nearest.unwrap_or(length) {
                            nearest = Some(t)
                        }
                    }
                }
            };
            if let Some(tree) = &tree {
                tree.visit(
                    &math::bvh::Ray {
                        origin: near,
                        direction,
                    },
                    length,
                    &mut test,
                );
            } else {
                test(0..triangles.len())
            }
            nearest.map(|distance| (near + direction * distance).to_array())
        })
        .collect())
}
