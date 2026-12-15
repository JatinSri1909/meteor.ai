use meteor::{
    modifiers::{BooleanOp, Modifier},
    primitives::PrimitiveSpec,
    scene::{ObjectData, Scene},
};
use std::sync::Arc;

fn cubes() -> Scene {
    let mut scene = Scene::new();
    for name in ["A", "B"] {
        scene.add_primitive(
            Some(name),
            &PrimitiveSpec::Cube { size: 2.0 },
            [0.; 3],
            [0.; 3],
            [1.; 3],
        );
    }
    scene
}

#[test]
fn history_shares_storage_until_mutation() {
    let mut scene = cubes();
    let before = scene.data.clone();
    let ObjectData::Mesh { mesh: original } = &before.objects[0].data else {
        panic!()
    };
    let render = scene.render_mesh("A").unwrap();
    scene.push_undo("mask");
    let ObjectData::Mesh { mesh } = &mut scene.data.objects[0].data else {
        panic!()
    };
    assert!(mesh.shares_storage(original));
    mesh.verts[0].as_mut().unwrap().mask = 0.75;
    assert!(!mesh.shares_storage(original));
    assert_eq!(render.vert_masks[0], 0.);
    assert_eq!(scene.render_mesh("A").unwrap().vert_masks[0], 0.75);
    scene.undo().unwrap();
    assert_eq!(scene.render_mesh("A").unwrap().vert_masks[0], 0.);
    scene.redo().unwrap();
    assert_eq!(scene.render_mesh("A").unwrap().vert_masks[0], 0.75);
}

#[test]
fn transform_reuses_local_geometry_and_invalidates_boolean_dependents() {
    let mut scene = cubes();
    scene.find_object_mut("B").unwrap().location[0] = 1.;
    scene
        .find_object_mut("A")
        .unwrap()
        .modifiers
        .push(Modifier::Boolean {
            operation: BooleanOp::Difference,
            target_object: "B".into(),
            enabled: true,
        });
    let a = scene.render_mesh("A").unwrap();
    let b = scene.render_mesh("B").unwrap();
    scene.data.objects.swap(0, 1);
    scene.find_object_mut("B").unwrap().location[0] = 4.;
    assert!(Arc::ptr_eq(&b, &scene.render_mesh("B").unwrap()));
    assert!(!Arc::ptr_eq(&a, &scene.render_mesh("A").unwrap()));
    scene.find_object_mut("A").unwrap().modifiers.clear();
    assert_eq!(scene.render_mesh("A").unwrap().indices.len(), 36);
}

#[test]
fn accelerated_picks_match_single_rays() {
    use meteor::renderer::{pick_viewport_surface, CameraView, RenderOptions};
    let mut scene = Scene::new();
    scene.add_primitive(
        Some("Ball"),
        &PrimitiveSpec::UvSphere {
            segments: 32,
            rings: 24,
            radius: 1.0,
        },
        [0.; 3],
        [0.; 3],
        [1.; 3],
    );
    let opts = RenderOptions {
        view: CameraView::Front,
        width: 256,
        height: 256,
        ..Default::default()
    };
    let points: Vec<_> = (0..16).map(|i| [i as f32 * 16., 128.]).collect();
    let batch = pick_viewport_surface(&scene, "Ball", &opts, &points).unwrap();
    assert!(batch.iter().any(Option::is_some));
    for (p, hit) in points.iter().zip(batch) {
        let single = pick_viewport_surface(&scene, "Ball", &opts, &[*p]).unwrap();
        assert_eq!(single[0], hit);
    }
}
