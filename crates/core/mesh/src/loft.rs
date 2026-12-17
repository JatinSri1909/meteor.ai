//! Connect closed section curves with smooth quads. Coordinates at UV seams
//! belong to the face corners, so a seam doesn't split the underlying mesh.
use crate::bmesh::BMesh;
use math::{Vec2, Vec3};

/// Rings must have equal lengths and wind counterclockwise looking down the
/// sweep toward the first section. The UV callback receives the side index,
/// section index and corner index in that section. At the closing edge the
/// last corner index equals the ring length, allowing a full 0..1 UV span.
pub fn loft(
    rings: &[Vec<Vec3>],
    capped: bool,
    uv: impl Fn(usize, usize, usize) -> Vec2,
) -> Result<BMesh, String> {
    let n = rings.first().map_or(0, Vec::len);
    if n < 3 || rings.len() < 2 || rings.iter().any(|r| r.len() != n) {
        return Err("Expected two or more equal rings of at least three points".into());
    }
    let mut bm = BMesh::new();
    let mut rows = Vec::new();
    for ring in rings {
        let mut ids = Vec::with_capacity(n);
        for &p in ring {
            if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
                return Err("Invalid loft point".into());
            }
            ids.push(bm.add_vert(p));
        }
        rows.push(ids);
    }
    for (i, pair) in rows.windows(2).enumerate() {
        for j in 0..n {
            let k = (j + 1) % n;
            bm.add_face_with_uvs(
                &[pair[0][j], pair[0][k], pair[1][k], pair[1][j]],
                &[
                    uv(j, i, j),
                    uv(j, i, j + 1),
                    uv(j, i + 1, j + 1),
                    uv(j, i + 1, j),
                ],
                0,
                true,
            )?;
        }
    }
    if capped {
        for i in [0, rows.len() - 1] {
            let mut coords: Vec<_> = (0..n).map(|j| uv(j, i, j)).collect();
            if i == 0 {
                rows[i].reverse();
                coords.reverse();
            }
            bm.add_face_with_uvs(&rows[i], &coords, 0, false)?;
        }
    }
    bm.recompute_normals();
    Ok(bm)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seam_is_shared_and_uvs_are_distinct() {
        let rings: Vec<_> = [0., 1.]
            .into_iter()
            .map(|z| {
                vec![
                    Vec3::new(0., 0., z),
                    Vec3::new(1., 0., z),
                    Vec3::new(0., 1., z),
                ]
            })
            .collect();
        let mesh = loft(&rings, true, |_, i, j| Vec2::new(j as f32 / 3., i as f32)).unwrap();
        assert_eq!(mesh.verts.len(), 6);
        assert_eq!(mesh.face_ids().len(), 5);
        let seam: Vec<_> = mesh
            .loops
            .iter()
            .flatten()
            .filter(|l| l.vert.0 == 0)
            .map(|l| l.uv.x)
            .collect();
        assert!(seam.contains(&0.) && seam.contains(&1.));
        assert!(loft(&rings[..1], false, |_, _, _| Vec2::new(0., 0.)).is_err());
    }
}
