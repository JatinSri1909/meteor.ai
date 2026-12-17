use super::*;
use image::{Rgba, RgbaImage};
fn shape(view: &str, kind: &str) -> Input {
    let image = RgbaImage::from_fn(128, 128, |x, y| {
        let a = x as f32 - 63.5;
        let b = y as f32 - 63.5;
        let mask = match kind {
            "sphere" => a * a + b * b < 2500.,
            "bottle" => b.abs() < 50. && a.abs() < if b < -22. { 12. } else { 32. },
            "chair" => {
                (a.abs() < 42. && b.abs() < 6.)
                    || ((a.abs() - 35.).abs() < 6. && b > 0. && b < 50.)
                    || (b < 0.
                        && b > -50.
                        && if view == "right" {
                            a > 30. && a < 41.
                        } else {
                            a.abs() < 41.
                        })
            }
            _ => a.abs() < 50. && b.abs() < 50.,
        };
        Rgba([230, 90, 20, if mask { 255 } else { 0 }])
    });
    Input {
        view: view.into(),
        angle: 0.,
        elevation: 0.,
        offset: [0.; 2],
        zoom: None,
        threshold: None,
        crop: None,
        holdout: false,
        strokes: vec![],
        landmarks: vec![],
        features: Default::default(),
        image: image.into(),
    }
}
#[test]
fn fits_known_landmarks() {
    let mut front = shape("front", "cube");
    front.landmarks = vec![[-0.5, 0., 0.5, 14., 14.], [0.5, 0., -0.5, 114., 114.]];
    let result = prepare(&[front], 128).unwrap();
    assert!(result[0].landmark_rmse_px.unwrap() < 0.001);
    assert!((result[0].camera.scale - 108.8).abs() < 0.001);
}
#[test]
fn auto_recovers_angle_from_non_coplanar_landmarks() {
    let mut v = shape("auto", "cube");
    let [az, el] = [37_f32.to_radians(), 21_f32.to_radians()];
    let eye = Vec3::new(az.sin() * el.cos(), -az.cos() * el.cos(), el.sin());
    let right = Vec3::new(az.cos(), az.sin(), 0.);
    let down = right.cross(eye);
    v.landmarks = [
        [0.2, 0.1, 0.3],
        [-0.3, 0.1, 0.2],
        [0.1, -0.4, -0.2],
        [-0.1, 0.3, -0.4],
        [0.3, 0.2, -0.1],
    ]
    .into_iter()
    .map(|[x, y, z]| {
        let p = Vec3::new(x, y, z);
        [x, y, z, 64. + 100. * p.dot(right), 64. + 100. * p.dot(down)]
    })
    .collect();
    let view = prepare(&[v], 128).unwrap().remove(0);
    assert!(view.camera.eye.dot(eye) > 0.99999);
    assert!(view.landmark_rmse_px.unwrap() < 0.08);
}

#[test]
fn matched_views_move_surface_inside_a_correct_outline() {
    let inputs = ["front", "right", "back"].map(|name| shape(name, "cube"));
    let mut views = prepare(&inputs, 128).unwrap();
    let target = Vec3::new(0.4, -0.4, 0.11);
    for v in &mut views[..2] {
        let p = v.camera.project(target);
        v.features
            .insert("indent".into(), math::Vec2::new(p.x, p.y));
    }
    let points = surface_features(&views);
    assert_eq!(points.len(), 1);
    assert!(Vec3::from_array(points[0].position).distance(target) < 1e-5);
    let mut m = hull(&views, 48, 20000, false, &|| Ok(())).unwrap();
    let before = evaluate(&m.mesh, &views);
    refine(&mut m, &views, 15, |_, _, _| Ok(())).unwrap();
    let after = evaluate(&m.mesh, &views);
    assert!(after.feature_rmse.unwrap() < before.feature_rmse.unwrap() * 0.75);
    assert!(after.scores.iter().all(|score| score.iou > 0.98));
}
#[test]
fn unseen_diagonal_and_manual_mask() {
    let mut diagonal = shape("custom", "sphere");
    diagonal.angle = 45.;
    diagonal.holdout = true;
    let inputs = [shape("front", "sphere"), shape("left", "sphere"), diagonal];
    let views = prepare(&inputs, 128).unwrap();
    let m = hull(&views, 48, 20000, true, &|| Ok(())).unwrap();
    let scores = evaluate(&m.mesh, &views).scores;
    assert!(scores[2].holdout && scores[2].iou > 0.95);
    let mut edited = inputs[0].clone();
    edited.strokes.push([0.5, 0.5, -0.04]);
    let v = prepare(&[edited], 128).unwrap();
    assert!(v[0].field[64 * 128 + 64] > 0.);
}
fn views(kind: &str) -> Vec<View> {
    prepare(
        &[
            shape("front", kind),
            shape("right", kind),
            shape("back", kind),
        ],
        128,
    )
    .unwrap()
}
#[test]
fn shapes_fit_and_bake() {
    for kind in ["cube", "sphere", "bottle", "chair"] {
        let v = views(kind);
        let mut m = hull(&v, 48, 30000, false, &|| Ok(())).unwrap();
        let result = evaluate(&m.mesh, &v);
        eprintln!(
            "{kind} IoU {:?}",
            result.scores.iter().map(|s| s.iou).collect::<Vec<_>>()
        );
        assert!(result
            .scores
            .iter()
            .all(|s| s.iou > if kind == "chair" { 0.84 } else { 0.95 }));
        assert_eq!(m.mesh.stats().boundary_edges, 0);
        bake(&mut m, &v, 256, false, &|| Ok(())).unwrap();
        for pass in [
            "depth",
            "normal",
            "uv",
            "object_id",
            "albedo",
            "overlay",
            "error",
            "color",
            "silhouette",
        ] {
            let (image, err) = diagnostic(&m, &v[0], pass).unwrap();
            assert_eq!(image.width(), 128);
            assert!(err.unwrap() < 0.15);
        }
    }
}
#[test]
fn improves_and_respects_holdouts() {
    for kind in ["sphere", "bottle", "chair"] {
        let mut v = views(kind);
        v[2].holdout = true;
        let mut m = hull(&v, 40, 10000, false, &|| Ok(())).unwrap();
        for p in m.mesh.verts.iter_mut().flatten() {
            p.pos.x *= 0.92;
        }
        let before = evaluate(&m.mesh, &v);
        refine(&mut m, &v, 8, |_, _, _| Ok(())).unwrap();
        let after = evaluate(&m.mesh, &v);
        eprintln!("{kind} loss {} -> {}", before.loss, after.loss);
        assert!(after.loss < before.loss);
        assert!(after.scores[2].holdout);
        assert!(after.scores[2].iou >= before.scores[2].iou);
        assert!(m.mesh.stats().faces <= 10000);
    }
}
#[test]
fn rejects_degenerate_views_and_cancel() {
    let v = views("cube");
    assert!(hull(&v[..1], 24, 1000, false, &|| Ok(())).is_err());
    assert!(hull(&v, 24, 1000, false, &|| Err("cancel".into())).is_err());
    let mut input = shape("front", "cube");
    input.crop = Some([127, 0, 10, 5]);
    assert!(prepare(&[input], 128).is_err());
}
