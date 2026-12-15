use scene::{ObjectData, Scene};
use serde_json::{json, Value};

#[test]
fn imports_skin_morph_and_two_clips_and_preserves_them_after_scene_reload() {
    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut floats = |values: &[f32], kind: &str, width: usize| {
        let offset = bin.len();
        for value in values {
            bin.extend(value.to_le_bytes());
        }
        let id = accessors.len();
        views.push(json!({"buffer":0,"byteOffset":offset,"byteLength":values.len()*4}));
        let mut accessor =
            json!({"bufferView":id,"componentType":5126,"count":values.len()/width,"type":kind});
        if kind == "SCALAR" && values == [0.0, 1.0] {
            accessor["min"] = json!([0.0]);
            accessor["max"] = json!([1.0]);
        }
        accessors.push(accessor);
        id
    };
    let position = floats(&[0., 0., 0., 1., 0., 0., 0., 1., 0.], "VEC3", 3);
    let weight = floats(&[1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.], "VEC4", 4);
    let bind = floats(
        &[
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ],
        "MAT4",
        16,
    );
    let times = floats(&[0., 1.], "SCALAR", 1);
    let movement = floats(&[0., 0., 0., 2., 0., 0.], "VEC3", 3);
    let delta = floats(&[0., 2., 0., 0., 0., 0.], "VEC3", 3);
    let morph = floats(&[0., 0., 0., 0., 0., 0., 0., 1., 0.], "VEC3", 3);
    let weight_cubic = floats(&[0., 0., 2., 0., 1., 0.], "SCALAR", 1);
    let joint = accessors.len();
    views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":12}));
    accessors.push(json!({"bufferView":joint,"componentType":5121,"count":3,"type":"VEC4"}));
    bin.extend([0; 12]);
    accessors[position]["min"] = json!([0, 0, 0]);
    accessors[position]["max"] = json!([1, 1, 0]);
    let mut document = serde_json::to_vec(&json!({
        "asset":{"version":"2.0"}, "scene":0, "scenes":[{"nodes":[0,1]}],
        "nodes":[{"name":"Triangle","mesh":0,"skin":0},{"name":"Joint"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":position,"JOINTS_0":joint,"WEIGHTS_0":weight},
            "targets":[{"POSITION":morph}]}]}],
        "skins":[{"joints":[1],"inverseBindMatrices":bind}],
        "animations":[
            {"name":"Slide","samplers":[{"input":times,"output":movement},{"input":times,"output":weight_cubic,"interpolation":"CUBICSPLINE"}],
             "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}},{"sampler":1,"target":{"node":0,"path":"weights"}}]},
            {"name":"Hold","samplers":[{"input":times,"output":delta,"interpolation":"STEP"}],
             "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]}],
        "buffers":[{"byteLength":bin.len()}], "bufferViews":views, "accessors":accessors
    })).unwrap();
    while document.len() % 4 != 0 {
        document.push(b' ');
    }
    let total = (28 + document.len() + bin.len()) as u32;
    let mut glb = b"glTF".to_vec();
    for word in [2, total, document.len() as u32, 0x4e4f534a] {
        glb.extend(word.to_le_bytes());
    }
    glb.extend(document);
    for word in [bin.len() as u32, 0x004e4942] {
        glb.extend(word.to_le_bytes());
    }
    glb.extend(bin);

    let mut scene = Scene::new();
    io::import_glb_into_scene(&mut scene, &glb).unwrap();
    assert_eq!(
        scene
            .data
            .animation
            .clips
            .iter()
            .map(|clip| clip.name.as_str())
            .collect::<Vec<_>>(),
        ["Slide", "Hold"]
    );
    assert!(scene
        .data
        .objects
        .iter()
        .any(|object| matches!(object.data, ObjectData::Armature { .. })));
    let encoded = serde_json::to_vec(&scene.data).unwrap();
    let mut restored = Scene::new();
    restored.data = serde_json::from_slice(&encoded).unwrap();
    for candidate in [&mut scene, &mut restored] {
        let clips = candidate.data.animation.clips.clone();
        candidate.set_frame((clips[0].start + clips[0].end) / 2.0);
        let mesh = candidate.evaluated_mesh("Triangle").unwrap();
        let points: Vec<_> = mesh
            .vert_ids()
            .into_iter()
            .map(|id| mesh.vert(id).unwrap().pos)
            .collect();
        assert!((points[0].x - 1.0).abs() < 1e-4);
        assert!((points[2].z - 1.75).abs() < 1e-4);
        candidate.set_frame((clips[1].start + clips[1].end) / 2.0);
        let mesh = candidate.evaluated_mesh("Triangle").unwrap();
        assert!((mesh.vert(mesh.vert_ids()[0]).unwrap().pos.z - 2.0).abs() < 1e-4);
    }
    let exported = io::export_glb_bytes(&restored).unwrap();
    let json_length = u32::from_le_bytes(exported[12..16].try_into().unwrap()) as usize;
    let exported_json: Value = serde_json::from_slice(&exported[20..20 + json_length]).unwrap();
    assert_eq!(exported_json["animations"][0]["name"], "Slide");
    assert_eq!(exported_json["animations"][1]["name"], "Hold");
    let mut roundtrip = Scene::new();
    io::import_glb_into_scene(&mut roundtrip, &exported).unwrap();
    let clip = roundtrip.data.animation.clips[0].clone();
    roundtrip.set_frame((clip.start + clip.end) / 2.0);
    let mesh = roundtrip.evaluated_mesh("Triangle").unwrap();
    assert!((mesh.vert(mesh.vert_ids()[0]).unwrap().pos.x - 1.0).abs() < 1e-3);
}
