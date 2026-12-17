use crate::View;
use math::Vec3;
use std::collections::BTreeMap;

pub(crate) struct Constraint {
    pub name: String,
    pub position: Vec3,
    pub views: Vec<usize>,
    pub image_error: f32,
}

/// Intersect orthographic viewing rays by least squares. Observations must
/// match within a small fraction of the calibrated frame.
pub(crate) fn triangulate(views: &[View]) -> Vec<Constraint> {
    let mut groups = BTreeMap::<&str, Vec<usize>>::new();
    for (index, view) in views.iter().enumerate().filter(|(_, view)| !view.holdout) {
        for name in view.features.keys() {
            groups.entry(name).or_default().push(index);
        }
    }
    groups
        .into_iter()
        .filter_map(|(name, indices)| {
            if !indices.iter().any(|&a| {
                indices
                    .iter()
                    .any(|&b| views[a].camera.eye.dot(views[b].camera.eye).abs() < 0.95)
            }) {
                return None;
            }
            let mut columns = [Vec3::ZERO; 3];
            let mut rhs = Vec3::ZERO;
            for &i in &indices {
                let view = &views[i];
                let uv = view.features[name];
                let p = view.camera.point(uv.x, uv.y, 0.);
                let e = view.camera.eye;
                for (axis, col) in columns.iter_mut().enumerate() {
                    let basis = match axis {
                        0 => Vec3::X,
                        1 => Vec3::Y,
                        _ => Vec3::Z,
                    };
                    *col += basis - e * e.dot(basis);
                }
                rhs += p;
            }
            let [x, y, z] = columns;
            let det = x.dot(y.cross(z));
            if det.abs() < 1e-6 {
                return None;
            }
            let position = Vec3::new(
                rhs.dot(y.cross(z)),
                x.dot(rhs.cross(z)),
                x.dot(y.cross(rhs)),
            ) / det;
            let mut squared_error = 0.;
            for &index in &indices {
                let view = &views[index];
                let target = view.features[name];
                let p = view.camera.project(position);
                let error = (p.x - target.x).hypot(p.y - target.y) / view.img.width() as f32;
                if error > 0.025 || view.sample(p) > 3. {
                    return None;
                }
                squared_error += error * error;
            }
            let image_error = (squared_error / indices.len() as f32).sqrt();
            Some(Constraint {
                name: name.into(),
                position,
                views: indices,
                image_error,
            })
        })
        .collect()
}

pub fn surface_features(views: &[View]) -> Vec<SurfaceFeature> {
    triangulate(views)
        .into_iter()
        .map(|c| SurfaceFeature {
            name: c.name,
            position: c.position.to_array(),
            views: c.views,
            reprojection_error: c.image_error,
        })
        .collect()
}

pub(crate) fn add_local_displacement(
    mesh: &mesh::bmesh::BMesh,
    face: mesh::bmesh::FaceId,
    center: Vec3,
    shift: Vec3,
    delta: &mut [Vec3],
    weights: &mut [f32],
) {
    let radius = 0.045;
    let mut pending = mesh.face_verts(face);
    let mut seen = std::collections::HashSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(vertex) = mesh.vert(id) else {
            continue;
        };
        let offset = vertex.pos - center;
        let squared = offset.dot(offset) / (radius * radius);
        if squared >= 1. {
            continue;
        }
        let weight = 2. * (1. - squared).powi(2);
        delta[id.0 as usize] += shift * weight;
        weights[id.0 as usize] += weight;
        pending.extend(
            vertex
                .edges
                .iter()
                .filter_map(|&e| mesh.edge(e)?.other_vert(id)),
        );
    }
}

#[derive(serde::Serialize)]
pub struct SurfaceFeature {
    pub name: String,
    pub position: [f32; 3],
    pub views: Vec<usize>,
    pub reprojection_error: f32,
}
