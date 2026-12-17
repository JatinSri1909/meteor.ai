use crate::bmesh::{BMesh, VertId};
use math::Vec3;
/// Extract the zero surface of an x-major scalar field, with negative values inside.
pub fn surface_nets(
    sdf: &[f32],
    [nx, ny, nz]: [usize; 3],
    min: Vec3,
    vs: f32,
) -> Result<BMesh, String> {
    if nx.min(ny).min(nz) < 2
        || nx.checked_mul(ny).and_then(|n| n.checked_mul(nz)) != Some(sdf.len())
        || !vs.is_finite()
        || vs <= 0.
    {
        return Err("Invalid surface grid".into());
    }
    let sdf_at = |x: usize, y: usize, z: usize| -> f32 { sdf[(z * ny + y) * nx + x] };

    // Surface Nets: 1 vertex per active cell
    let cnx = nx - 1;
    let cny = ny - 1;
    let cnz = nz - 1;
    let mut cell_verts: Vec<Option<VertId>> = vec![None; cnx * cny * cnz];
    let mut new_bm = BMesh::new();

    const CUBE_EDGES: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    for cz in 0..cnz {
        for cy in 0..cny {
            for cx in 0..cnx {
                let mut corners = [Vec3::ZERO; 8];
                let mut vals = [0.0f32; 8];
                let mut mask = 0u8;
                for i in 0..8 {
                    let ox = i & 1;
                    let oy = (i >> 1) & 1;
                    let oz = (i >> 2) & 1;
                    let gx = cx + ox;
                    let gy = cy + oy;
                    let gz = cz + oz;
                    corners[i] = min + Vec3::new(gx as f32 * vs, gy as f32 * vs, gz as f32 * vs);
                    let v = sdf_at(gx, gy, gz);
                    vals[i] = v;
                    if v < 0.0 {
                        mask |= 1 << i;
                    }
                }
                if mask == 0 || mask == 0xFF {
                    continue;
                }

                let mut sum = Vec3::ZERO;
                let mut crossings = 0usize;
                for &(a, b) in &CUBE_EDGES {
                    if (vals[a] < 0.0) != (vals[b] < 0.0) {
                        let denom = vals[a] - vals[b];
                        let t = if denom.abs() > 1e-7 {
                            (vals[a] / denom).clamp(0.0, 1.0)
                        } else {
                            0.5
                        };
                        sum += corners[a].lerp(corners[b], t);
                        crossings += 1;
                    }
                }
                if crossings > 0 {
                    let vid = new_bm.add_vert(sum / crossings as f32);
                    cell_verts[(cz * cny + cy) * cnx + cx] = Some(vid);
                }
            }
        }
    }

    let cell_v =
        |x: usize, y: usize, z: usize| -> Option<VertId> { cell_verts[(z * cny + y) * cnx + x] };

    // Emit quads across sign-changing grid edges
    for cz in 1..cnz {
        for cy in 1..cny {
            for cx in 0..cnx {
                let d0 = sdf_at(cx, cy, cz);
                let d1 = sdf_at(cx + 1, cy, cz);
                if (d0 < 0.0) != (d1 < 0.0) {
                    if let (Some(v0), Some(v1), Some(v2), Some(v3)) = (
                        cell_v(cx, cy - 1, cz - 1),
                        cell_v(cx, cy, cz - 1),
                        cell_v(cx, cy, cz),
                        cell_v(cx, cy - 1, cz),
                    ) {
                        let quad = if d0 < 0.0 {
                            [v0, v1, v2, v3]
                        } else {
                            [v0, v3, v2, v1]
                        };
                        new_bm.add_face(&quad)?;
                    }
                }
            }
        }
    }
    for cz in 1..cnz {
        for cy in 0..cny {
            for cx in 1..cnx {
                let d0 = sdf_at(cx, cy, cz);
                let d1 = sdf_at(cx, cy + 1, cz);
                if (d0 < 0.0) != (d1 < 0.0) {
                    if let (Some(v0), Some(v1), Some(v2), Some(v3)) = (
                        cell_v(cx - 1, cy, cz - 1),
                        cell_v(cx - 1, cy, cz),
                        cell_v(cx, cy, cz),
                        cell_v(cx, cy, cz - 1),
                    ) {
                        let quad = if d0 < 0.0 {
                            [v0, v1, v2, v3]
                        } else {
                            [v0, v3, v2, v1]
                        };
                        new_bm.add_face(&quad)?;
                    }
                }
            }
        }
    }
    for cz in 0..cnz {
        for cy in 1..cny {
            for cx in 1..cnx {
                let d0 = sdf_at(cx, cy, cz);
                let d1 = sdf_at(cx, cy, cz + 1);
                if (d0 < 0.0) != (d1 < 0.0) {
                    if let (Some(v0), Some(v1), Some(v2), Some(v3)) = (
                        cell_v(cx - 1, cy - 1, cz),
                        cell_v(cx, cy - 1, cz),
                        cell_v(cx, cy, cz),
                        cell_v(cx - 1, cy, cz),
                    ) {
                        let quad = if d0 < 0.0 {
                            [v0, v1, v2, v3]
                        } else {
                            [v0, v3, v2, v1]
                        };
                        new_bm.add_face(&quad)?;
                    }
                }
            }
        }
    }

    Ok(new_bm)
}
