use super::*;
pub(super) fn project_point(vp: &Mat4, p: Vec3, w: usize, h: usize) -> Option<(i32, i32, f32)> {
    let clip = *vp * math::Vec4::new(p.x, p.y, p.z, 1.0);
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

pub(super) fn project_float(vp: &Mat4, p: Vec3, w: usize, h: usize) -> Option<(f32, f32, f32)> {
    let clip = *vp * math::Vec4::new(p.x, p.y, p.z, 1.0);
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

pub(super) fn draw_line_3d(
    fb: &mut Framebuffer,
    vp: &Mat4,
    a: Vec3,
    b: Vec3,
    col: [u8; 4],
    depth_bias: f32,
) {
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
pub(super) fn mul3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn rasterize_triangle(
    fb: &mut Framebuffer,
    vp: &Mat4,
    pts: [Vec3; 3],
    local_pts: [Vec3; 3],
    norms: [Vec3; 3],
    uvs: [Vec2; 3],
    masks: [f32; 3],
    curvs: [f32; 3],
    mat: &Material,
    compiled_graph: Option<&assets::shader_graph::CompiledGraph>,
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
    let inverse_w = pts.map(|p| 1.0 / (*vp * math::Vec4::new(p.x, p.y, p.z, 1.0)).w);

    let mut graph_scratch = assets::shader_graph::GraphScratch::new();
    // Per-triangle tangent/bitangent basis for normal & bump mapping
    let has_normal_detail =
        mat.normal_map.is_some() || mat.bump_map.is_some() || compiled_graph.is_some();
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
            let ref_axis = if face_n.z.abs() < 0.9 {
                Vec3::Z
            } else {
                Vec3::X
            };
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
            let surface = if let Some(graph) = compiled_graph {
                let interp_pos = local_pts[0] * w0 + local_pts[1] * w1 + local_pts[2] * w2;
                let interp_n =
                    (norms[0] * w0 + norms[1] * w1 + norms[2] * w2).normalized_or(Vec3::Z);
                let interp_curv = curvs[0] * w0 + curvs[1] * w1 + curvs[2] * w2;
                let input = assets::shader_graph::GraphEvalInput {
                    uv: [u, v],
                    object_position: interp_pos,
                    normal: interp_n,
                    view: -cam_dir,
                    curvature: interp_curv,
                };
                mat.evaluate_surface(Some(graph), &input, &mut graph_scratch)
            } else {
                mat.sample_surface(u, v)
            };
            let rgba = surface.base_color;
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
                if let Some(tn) = surface.normal_tangent {
                    let t = (tri_t - n * n.dot(tri_t)).normalized_or(Vec3::X);
                    let mut b = n.cross(t).normalized_or(Vec3::Y);
                    if b.dot(tri_b) < 0.0 {
                        b = -b;
                    }
                    n = (t * tn.x + b * tn.y + n * tn.z).normalized_or(n);
                }
            }

            let hemi = (0.22 + 0.14 * (n.z * 0.5 + 0.5)) * surface.ao;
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
                    let f0 = Vec3::new(0.04, 0.04, 0.04) * (1.0 - surface.metallic)
                        + base * surface.metallic;
                    let fresnel = f0 + (Vec3::new(1.0, 1.0, 1.0) - f0) * (1.0 - ndotv).powf(5.0);
                    let kd_ibl = (1.0 - surface.metallic) * (1.0 - mat.transmission).max(0.0);
                    let spec_att = (1.0 - surface.roughness * 0.75).clamp(0.1, 1.0);
                    mul3(base, irr) * (0.45 * kd_ibl * surface.ao)
                        + mul3(env_spec, fresnel) * (spec_att * surface.ao)
                } else {
                    base * ((0.28 + 0.1 * n.z) * surface.ao)
                };
                if lighting {
                    for source in lights {
                        acc += source.shade_material(
                            position,
                            n,
                            view,
                            base,
                            surface.metallic,
                            surface.roughness,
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

            rgb += Vec3::from_array(surface.emissive);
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
