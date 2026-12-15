use crate::math::Vec3;
use crate::scene::{ObjectData, Scene, SceneObject};

struct Random(u64);
impl Random {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 40) as f32 / 16777216.
    }
}

pub fn instance(scene: &Scene, source: &str) -> Result<SceneObject, String> {
    let original = scene.find_object(source).ok_or("Missing instance source")?;
    if !matches!(
        original.data,
        ObjectData::Mesh { .. } | ObjectData::Curve { .. } | ObjectData::Text { .. }
    ) {
        return Err("Use a mesh or curve as source".into());
    }
    Ok(SceneObject {
        name: String::new(),
        data: ObjectData::Instance {
            source: source.into(),
        },
        parent: None,
        visible: true,
        materials: original.materials.clone(),
        modifiers: vec![],
        location: original.location,
        rotation_deg: original.rotation_deg,
        scale: original.scale,
    })
}
#[derive(serde::Deserialize)]
pub struct Scatter {
    pub source: String,
    pub target: String,
    pub count: usize,
    #[serde(default)]
    pub seed: u64,
    pub scale_range: Option<[f32; 2]>,
    pub random_rotation: Option<bool>,
    pub min_normal_z: Option<f32>,
    pub offset: Option<f32>,
    pub use_instances: Option<bool>,
}
pub fn scatter(scene: &Scene, params: Scatter) -> Result<Vec<SceneObject>, String> {
    let prototype = instance(scene, &params.source)?;
    let [min, max] = params.scale_range.unwrap_or([1., 1.]);
    if !(1..=10000).contains(&params.count) || min <= 0. || max < min {
        return Err("Use 1..10000 placements and increasing positive scale_range".into());
    }
    let surface = scene
        .evaluated_mesh(&params.target)
        .ok_or("Missing scatter surface")?
        .to_render_mesh();
    let world = scene.object_world_matrix(&params.target);
    let mut faces = vec![];
    let mut area = 0.;
    for t in surface.indices.as_chunks::<3>().0 {
        let [a, b, c] = std::array::from_fn(|i| {
            world.transform_point(Vec3::from_array(surface.positions[t[i] as usize]))
        });
        let cross = (b - a).cross(c - a);
        let normal = cross.normalized_or(Vec3::Z);
        if cross.length() < 1e-9 || normal.z < params.min_normal_z.unwrap_or(-1.) {
            continue;
        }
        area += cross.length();
        faces.push((area, a, b, c, normal));
    }
    if faces.is_empty() {
        return Err("No eligible faces".into());
    }
    let mut rng = Random(params.seed);
    let mut result = Vec::new();
    let unique = params.use_instances == Some(false);
    let source = scene.find_object(&params.source).unwrap();
    for _ in 0..params.count {
        let sample = rng.next() * area;
        let (_, a, b, c, n) = faces[faces
            .partition_point(|f| f.0 <= sample)
            .min(faces.len() - 1)];
        let mut o = if unique {
            source.clone()
        } else {
            prototype.clone()
        };
        o.parent = None;
        o.visible = true;
        o.location = (a.lerp(b.lerp(c, rng.next()), rng.next().sqrt())
            + n * params.offset.unwrap_or(0.))
        .to_array();
        let scale = min + (max - min) * rng.next();
        o.scale = o.scale.map(|s| s * scale);
        if params.random_rotation.unwrap_or(true) {
            o.rotation_deg[2] += rng.next() * 360.;
        }
        result.push(o);
    }
    Ok(result)
}
