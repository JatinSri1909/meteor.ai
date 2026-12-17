use super::*;

fn setup() -> EngineState {
    let state = EngineState::new();
    let image = image::RgbaImage::from_fn(48, 48, |x, y| {
        image::Rgba([
            70,
            180,
            210,
            if (5..43).contains(&x) && (4..44).contains(&y) {
                255
            } else {
                0
            },
        ])
    });
    let png = meteor::renderer::encode_rgba_png(48, 48, image.as_raw());
    for view in ["front", "right"] {
        state
            .execute_tool(
                "reference_ops",
                json!({"operation":"add","view":view,"base64":encode_base64(&png)}),
            )
            .unwrap();
    }
    state
}

#[test]
fn tools_reuse_static_source_and_restore_checkpoint() {
    let state = setup();
    state
        .execute_tool("add_primitive", json!({"type":"cube","name":"Seed"}))
        .unwrap();
    let result = state
        .execute_tool(
            "reconstruct_model",
            json!({"object":"Seed","texture":false,"iterations":1}),
        )
        .unwrap();
    assert_eq!(result.data["faces"], 6);
    state
        .execute_tool("refine_model", json!({"texture":false,"iterations":2}))
        .unwrap();
    let old = state
        .execute_tool("reconstruction_control", json!({"operation":"restore"}))
        .unwrap();
    assert_eq!(old.data["scores"], result.data["scores"]);
    state
        .execute_tool(
            "reconstruction_control",
            json!({"operation":"accept","height":3.0}),
        )
        .unwrap();
    let scene = state.scene.lock().unwrap();
    assert_eq!(scene.data.objects.len(), 2);
    assert_eq!(
        scene.data.objects[0].materials,
        scene.data.objects[1].materials
    );
}
#[test]
fn preview_commit_roundtrip() {
    let s = setup();
    let result = s
        .execute_tool("reconstruct_model", json!({"budget":3000,"iterations":2}))
        .unwrap();
    assert_eq!(result.data["phase"], "ready");
    assert!(s.scene.lock().unwrap().data.objects.is_empty());
    assert!(s
        .execute_tool("compare_reference", json!({"pass":"error"}))
        .unwrap()
        .image_png
        .is_some());
    s.execute_tool("reconstruction_control", json!({"operation":"accept"}))
        .unwrap();
    {
        let scene = s.scene.lock().unwrap();
        assert_eq!(scene.summary().undo_depth, 1);
        assert!(meteor::io::export_glb_bytes(&scene).unwrap().len() > 1000);
        let data = serde_json::to_string(&scene.data).unwrap();
        assert_eq!(
            meteor::io::json_scene::decode(&data).unwrap().objects.len(),
            1
        );
    }
    s.execute_tool("undo", json!({})).unwrap();
    assert!(s.scene.lock().unwrap().data.objects.is_empty());
    s.execute_tool("redo", json!({})).unwrap();
    assert_eq!(s.scene.lock().unwrap().data.objects.len(), 1);
    assert!(s
        .execute_tool("reconstruction_control", json!({"operation":"accept"}))
        .is_err());
}
#[test]
fn background_cancel() {
    let s = setup();
    s.execute_tool(
        "reconstruct_model",
        json!({"background":true,"quality":"balanced"}),
    )
    .unwrap();
    for operation in ["pause", "resume", "cancel"] {
        s.execute_tool("reconstruction_control", json!({"operation":operation}))
            .unwrap();
    }
    for _ in 0..200 {
        let data = s
            .execute_tool("reconstruction_status", json!({}))
            .unwrap()
            .data;
        if !data["running"].as_bool().unwrap() {
            assert_eq!(data["phase"], "cancelled");
            assert_eq!(s.scene.lock().unwrap().summary().undo_depth, 0);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20))
    }
    panic!("worker failed to cancel")
}
