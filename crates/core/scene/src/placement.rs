use crate::geometry_graph::{evaluate_geometry_graph, EvalContext, ParamValue};
use crate::{ObjectData, Scene, SceneObject};
use math::Vec3;
use std::collections::{BTreeMap, HashSet};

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
        geometry_graph: None,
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
    #[serde(default)]
    pub field_graph: Option<String>,
    #[serde(default)]
    pub field_parameters: Option<BTreeMap<String, ParamValue>>,
    #[serde(default)]
    pub allow_partial: Option<bool>,
}
pub fn scatter(scene: &Scene, params: Scatter) -> Result<Vec<SceneObject>, String> {
    if let Some(ref graph_name) = params.field_graph {
        let def = scene
            .data
            .geometry_graphs
            .get(graph_name)
            .ok_or_else(|| format!("Field graph '{graph_name}' not found"))?;
        let compiled = def.validate_and_compile(graph_name)?;
        let base_mesh = scene
            .evaluated_mesh(&params.target)
            .ok_or("Missing scatter surface")?;
        let mut stack = HashSet::new();
        stack.insert(params.target.clone());
        let mut ctx = EvalContext::new(scene, &params.target, stack);
        let overrides = params.field_parameters.clone().unwrap_or_default();
        let eval =
            evaluate_geometry_graph(&mut ctx, graph_name, def, &compiled, &base_mesh, &overrides)?;
        let target_world = scene.object_world_matrix(&params.target);
        let unique = params.use_instances == Some(false);
        let mut out = Vec::with_capacity(eval.instances.len());
        for inst in &eval.instances {
            let mut o = if unique {
                scene
                    .find_object(&inst.source)
                    .ok_or("Missing instance source")?
                    .clone()
            } else {
                instance(scene, &inst.source)?
            };
            let world_m = target_world * inst.matrix();
            let loc = Vec3::new(world_m.cols[3][0], world_m.cols[3][1], world_m.cols[3][2]);
            let sx = Vec3::new(world_m.cols[0][0], world_m.cols[0][1], world_m.cols[0][2])
                .length()
                .max(1e-6);
            let sy = Vec3::new(world_m.cols[1][0], world_m.cols[1][1], world_m.cols[1][2])
                .length()
                .max(1e-6);
            let sz = Vec3::new(world_m.cols[2][0], world_m.cols[2][1], world_m.cols[2][2])
                .length()
                .max(1e-6);
            let rx = Vec3::new(world_m.cols[0][0], world_m.cols[0][1], world_m.cols[0][2]) / sx;
            let ry = Vec3::new(world_m.cols[1][0], world_m.cols[1][1], world_m.cols[1][2]) / sy;
            let rz = Vec3::new(world_m.cols[2][0], world_m.cols[2][1], world_m.cols[2][2]) / sz;
            let pitch = (-rx.z).clamp(-1.0, 1.0).asin();
            let (roll, yaw) = if pitch.cos().abs() > 1e-5 {
                (ry.z.atan2(rz.z), rx.y.atan2(rx.x))
            } else {
                (0.0, (-ry.x).atan2(ry.y))
            };
            o.parent = None;
            o.visible = true;
            o.location = loc.to_array();
            o.rotation_deg = [roll.to_degrees(), pitch.to_degrees(), yaw.to_degrees()];
            o.scale = [sx, sy, sz];
            out.push(o);
        }
        if out.is_empty() && params.allow_partial != Some(true) {
            return Err("Field scatter produced 0 accepted placements".into());
        }
        return Ok(out);
    }
    let prototype = instance(scene, &params.source)?;
    let [min, max] = params.scale_range.unwrap_or([1., 1.]);
    if !(1..=10000).contains(&params.count) || min <= 0. || max < min {
        return Err("Use 1..10000 placements and increasing positive scale_range".into());
    }
    let surface = scene
        .render_mesh(&params.target)
        .ok_or("Missing scatter surface")?;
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

pub fn sample_surface_instance(
    scene: &Scene,
    source: &str,
    target: &str,
    triangle_index: usize,
    bary: [f32; 2],
    offset: f32,
    scale: [f32; 3],
    align_normal: bool,
) -> Result<SceneObject, String> {
    let mut obj = instance(scene, source)?;
    let surface = scene.render_mesh(target).ok_or("Missing target surface")?;
    let tris = surface.indices.as_chunks::<3>().0;
    let t = tris.get(triangle_index).ok_or_else(|| {
        format!(
            "Triangle index {triangle_index} out of range (0..{})",
            tris.len()
        )
    })?;
    let world = scene.object_world_matrix(target);
    let [a, b, c] = std::array::from_fn(|i| {
        world.transform_point(Vec3::from_array(surface.positions[t[i] as usize]))
    });
    let u = bary[0].clamp(0.0, 1.0);
    let v = bary[1].clamp(0.0, 1.0 - u);
    let w = (1.0 - u - v).max(0.0);
    let pos = a * w + b * u + c * v;
    let normal = (b - a).cross(c - a).normalized_or(Vec3::Z);
    obj.location = (pos + normal * offset).to_array();
    obj.scale = scale;
    if align_normal {
        let up = if normal.z.abs() < 0.99 {
            Vec3::Z
        } else {
            Vec3::X
        };
        let rx = up.cross(normal).normalized_or(Vec3::X);
        let ry = normal.cross(rx).normalized_or(Vec3::Y);
        let pitch = (-rx.z).clamp(-1.0, 1.0).asin();
        let (roll, yaw) = if pitch.cos().abs() > 1e-5 {
            (ry.z.atan2(normal.z), rx.y.atan2(rx.x))
        } else {
            (0.0, (-ry.x).atan2(ry.y))
        };
        obj.rotation_deg = [roll.to_degrees(), pitch.to_degrees(), yaw.to_degrees()];
    }
    Ok(obj)
}
