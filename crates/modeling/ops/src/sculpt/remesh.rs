use super::*;
pub fn voxel_remesh(
    bm: &mut BMesh,
    voxel_size: f32,
    smooth_iterations: usize,
) -> Result<(usize, usize), String> {
    voxel_remesh_with_options(bm, voxel_size, smooth_iterations, 0, 256)
}

pub fn voxel_remesh_with_blending(
    bm: &mut BMesh,
    voxel_size: f32,
    smooth_iterations: usize,
    blend_iterations: usize,
) -> Result<(usize, usize), String> {
    voxel_remesh_with_options(bm, voxel_size, smooth_iterations, blend_iterations, 256)
}

pub fn voxel_remesh_with_options(
    bm: &mut BMesh,
    voxel_size: f32,
    smooth_iterations: usize,
    blend_iterations: usize,
    max_resolution: usize,
) -> Result<(usize, usize), String> {
    let tris = build_triangle_soup(bm);
    if tris.is_empty() {
        return Err("Cannot voxel remesh an empty mesh".into());
    }
    let aabb = bm.aabb();
    if !aabb.is_valid() {
        return Err("Invalid mesh bounding box".into());
    }
    let max_res = max_resolution.clamp(16, 256);
    let diag = aabb.diagonal().max(1e-4);
    let aabb_extent = aabb.max - aabb.min;
    let max_dim = aabb_extent
        .x
        .max(aabb_extent.y)
        .max(aabb_extent.z)
        .max(1e-4);
    let pad_mult = if blend_iterations > 0 { 4.5 } else { 2.5 };
    // Ensure padded bounds fit within `max_res` grid points (`max_res - 1` cells) so
    // clamping `nx/ny/nz` to `max_res` never truncates the mesh.
    let interior_cells = ((max_res as f32) - 1.0 - 2.0 * pad_mult - 0.05).max(2.0);
    let min_vs = (diag / ((max_res as f32) - 12.0).max(16.0)).max(max_dim / interior_cells);
    let vs = voxel_size.max(min_vs).max(1e-4);
    let pad = vs * pad_mult;
    let min = aabb.min - Vec3::new(pad, pad, pad);
    let max = aabb.max + Vec3::new(pad, pad, pad);
    let extent = max - min;

    let nx = ((extent.x / vs).ceil() as usize + 1).clamp(4, max_res);
    let ny = ((extent.y / vs).ceil() as usize + 1).clamp(4, max_res);
    let nz = ((extent.z / vs).ceil() as usize + 1).clamp(4, max_res);
    let max_axis = nx.max(ny).max(nz);

    // Narrow-band mask: exact closest-point SDF is only needed near the surface (plus blend radius)
    let band_voxels = (3 + blend_iterations.min(8)) as isize;
    let far_dist = (band_voxels as f32 + 2.0) * vs;
    let mut near_surface = vec![false; nx * ny * nz];

    // Build 2D (Y, Z) triangle acceleration grid for +X ray parity
    let mut yz_buckets: Vec<Vec<usize>> = vec![Vec::new(); ny * nz];
    // Build dynamic coarse 3D grid (12..=32) for fast narrow-band closest-point queries
    let cdim = (max_axis / 6).clamp(12, 32);
    let csize = Vec3::new(
        (extent.x / cdim as f32).max(1e-5),
        (extent.y / cdim as f32).max(1e-5),
        (extent.z / cdim as f32).max(1e-5),
    );
    let mut coarse_cells: Vec<Vec<usize>> = vec![Vec::new(); cdim * cdim * cdim];

    for (ti, (tri, _)) in tris.iter().enumerate() {
        let tmin = Vec3::new(
            tri[0].x.min(tri[1].x).min(tri[2].x),
            tri[0].y.min(tri[1].y).min(tri[2].y),
            tri[0].z.min(tri[1].z).min(tri[2].z),
        );
        let tmax = Vec3::new(
            tri[0].x.max(tri[1].x).max(tri[2].x),
            tri[0].y.max(tri[1].y).max(tri[2].y),
            tri[0].z.max(tri[1].z).max(tri[2].z),
        );

        let iy0 = (((tmin.y - min.y) / vs).floor() as isize - 1).clamp(0, ny as isize - 1) as usize;
        let iy1 = (((tmax.y - min.y) / vs).ceil() as isize + 1).clamp(0, ny as isize - 1) as usize;
        let iz0 = (((tmin.z - min.z) / vs).floor() as isize - 1).clamp(0, nz as isize - 1) as usize;
        let iz1 = (((tmax.z - min.z) / vs).ceil() as isize + 1).clamp(0, nz as isize - 1) as usize;
        for iz in iz0..=iz1 {
            for iy in iy0..=iy1 {
                yz_buckets[iz * ny + iy].push(ti);
            }
        }

        let bx0 = (((tmin.x - min.x) / vs).floor() as isize - band_voxels).clamp(0, nx as isize - 1)
            as usize;
        let bx1 = (((tmax.x - min.x) / vs).ceil() as isize + band_voxels).clamp(0, nx as isize - 1)
            as usize;
        let by0 = (((tmin.y - min.y) / vs).floor() as isize - band_voxels).clamp(0, ny as isize - 1)
            as usize;
        let by1 = (((tmax.y - min.y) / vs).ceil() as isize + band_voxels).clamp(0, ny as isize - 1)
            as usize;
        let bz0 = (((tmin.z - min.z) / vs).floor() as isize - band_voxels).clamp(0, nz as isize - 1)
            as usize;
        let bz1 = (((tmax.z - min.z) / vs).ceil() as isize + band_voxels).clamp(0, nz as isize - 1)
            as usize;
        for bz in bz0..=bz1 {
            let z_off = bz * ny;
            for by in by0..=by1 {
                let row_off = (z_off + by) * nx;
                for bx in bx0..=bx1 {
                    near_surface[row_off + bx] = true;
                }
            }
        }

        let cx0 =
            (((tmin.x - min.x) / csize.x).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cx1 =
            (((tmax.x - min.x) / csize.x).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cy0 =
            (((tmin.y - min.y) / csize.y).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cy1 =
            (((tmax.y - min.y) / csize.y).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cz0 =
            (((tmin.z - min.z) / csize.z).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        let cz1 =
            (((tmax.z - min.z) / csize.z).floor() as isize).clamp(0, cdim as isize - 1) as usize;
        for cz in cz0..=cz1 {
            for cy in cy0..=cy1 {
                for cx in cx0..=cx1 {
                    coarse_cells[(cz * cdim + cy) * cdim + cx].push(ti);
                }
            }
        }
    }

    let ray_dir = Vec3::new(1.0, 0.00137, 0.00291).normalized();
    let mut sdf = vec![far_dist; nx * ny * nz];
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    let planes = nz.div_ceil(workers);
    let fill = |start: usize, slab: &mut [f32]| {
        let mut checked = vec![0u32; tris.len()];
        let mut stamp = 1u32;

        for iz in start..start + slab.len() / (nx * ny) {
            let pz = min.z + iz as f32 * vs;
            let cz =
                (((pz - min.z) / csize.z).floor() as isize).clamp(0, cdim as isize - 1) as usize;
            for iy in 0..ny {
                let py = min.y + iy as f32 * vs;
                let cy = (((py - min.y) / csize.y).floor() as isize).clamp(0, cdim as isize - 1)
                    as usize;
                let bucket = &yz_buckets[iz * ny + iy];
                let row_off = (iz * ny + iy) * nx;

                for ix in 0..nx {
                    let idx = row_off + ix;
                    let is_near = near_surface[idx];
                    if !is_near && bucket.is_empty() {
                        // Fast O(1) skip for empty exterior space
                        continue;
                    }

                    let px = min.x + ix as f32 * vs;
                    let p = Vec3::new(px, py, pz);

                    // Inside/outside via normal-signed +X ray winding (solid union on overlapping shells)
                    let mut winding = 0i32;
                    for &ti in bucket {
                        let (tri, tri_n) = &tris[ti];
                        if ray_triangle_intersect(p, ray_dir, tri[0], tri[1], tri[2]).is_some() {
                            if tri_n.dot(ray_dir) >= 0.0 {
                                winding += 1;
                            } else {
                                winding -= 1;
                            }
                        }
                    }
                    let inside = winding > 0;

                    if !is_near {
                        slab[idx - start * nx * ny] = if inside { -far_dist } else { far_dist };
                        continue;
                    }

                    // Closest distance using coarse 3D neighborhood
                    let cx = (((px - min.x) / csize.x).floor() as isize).clamp(0, cdim as isize - 1)
                        as usize;
                    let mut best_d2 = f32::INFINITY;
                    stamp = stamp.wrapping_add(1).max(1);
                    for dz in -1isize..=1 {
                        let ncz = cz as isize + dz;
                        if ncz < 0 || ncz >= cdim as isize {
                            continue;
                        }
                        for dy in -1isize..=1 {
                            let ncy = cy as isize + dy;
                            if ncy < 0 || ncy >= cdim as isize {
                                continue;
                            }
                            for dx in -1isize..=1 {
                                let ncx = cx as isize + dx;
                                if ncx < 0 || ncx >= cdim as isize {
                                    continue;
                                }
                                for &ti in &coarse_cells[((ncz as usize) * cdim + (ncy as usize))
                                    * cdim
                                    + (ncx as usize)]
                                {
                                    if checked[ti] == stamp {
                                        continue;
                                    }
                                    checked[ti] = stamp;
                                    let tri = &tris[ti].0;
                                    let cp = closest_point_on_triangle(p, tri[0], tri[1], tri[2]);
                                    let d2 = cp.distance_sq(p);
                                    if d2 < best_d2 {
                                        best_d2 = d2;
                                    }
                                }
                            }
                        }
                    }
                    let dist = if best_d2.is_finite() {
                        best_d2.sqrt()
                    } else {
                        far_dist
                    };
                    slab[idx - start * nx * ny] = if inside { -dist } else { dist };
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for (i, slab) in sdf.chunks_mut(planes * ny * nx).enumerate() {
            let fill = &fill;
            scope.spawn(move || fill(i * planes, slab));
        }
    });

    // Blend the implicit surface before extraction so seams between overlapping
    // pieces round over. Taubin smoothing after extraction preserves more volume.
    if blend_iterations > 0 {
        let mut scratch = vec![0.0; sdf.len()];
        for _ in 0..blend_iterations.min(8) {
            for (stride, count) in [(1, nx), (nx, ny), (nx * ny, nz)] {
                for (index, value) in scratch.iter_mut().enumerate() {
                    let axis_position = index / stride % count;
                    let prev = if axis_position > 0 {
                        index - stride
                    } else {
                        index
                    };
                    let next = if axis_position + 1 < count {
                        index + stride
                    } else {
                        index
                    };
                    *value = (sdf[prev] + 2.0 * sdf[index] + sdf[next]) * 0.25;
                }
                std::mem::swap(&mut sdf, &mut scratch);
            }
        }
    }
    let sdf_at = |x: usize, y: usize, z: usize| -> f32 { sdf[(z * ny + y) * nx + x] };

    // Surface Nets: 1 vertex per active cell
    let cnx = nx - 1;
    let cny = ny - 1;
    let cnz = nz - 1;
    let mut cell_verts: Vec<Option<VertId>> = vec![None; cnx * cny * cnz];
    let mut new_bm = BMesh::new();
    new_bm.select_mode = bm.select_mode;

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
                        let _ = new_bm.add_face(&quad);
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
                        let _ = new_bm.add_face(&quad);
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
                        let _ = new_bm.add_face(&quad);
                    }
                }
            }
        }
    }

    // Optional Taubin smoothing to remove subtle voxel stepping while preserving volume
    let iters = smooth_iterations.min(10);
    for _ in 0..iters {
        taubin_step(&mut new_bm, 0.45);
        taubin_step(&mut new_bm, -0.47);
    }

    // Preserve smooth shading if original mesh was mostly smooth
    let was_smooth = bm.faces.iter().flatten().any(|f| f.smooth);
    if was_smooth {
        for f in new_bm.faces.iter_mut().flatten() {
            f.smooth = true;
        }
    }

    let stats = new_bm.stats();
    if stats.faces == 0 {
        return Err(
            "Voxel remesh produced an empty mesh; try a smaller voxel_size or a closed mesh".into(),
        );
    }
    new_bm.recompute_normals();
    *bm = new_bm;
    Ok((stats.vertices, stats.faces))
}

pub(super) fn taubin_step(bm: &mut BMesh, factor: f32) {
    let vids = bm.vert_ids();
    let mut updates = Vec::with_capacity(vids.len());
    for &vid in &vids {
        let Some(v) = bm.vert(vid) else { continue };
        let mut sum = Vec3::ZERO;
        let mut cnt = 0usize;
        let mut seen = HashSet::new();
        for &eid in &v.edges {
            if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                if seen.insert(ov) {
                    if let Some(nb) = bm.vert(ov) {
                        sum += nb.pos;
                        cnt += 1;
                    }
                }
            }
        }
        if cnt > 0 {
            let avg = sum / cnt as f32;
            updates.push((vid, v.pos + (avg - v.pos) * factor));
        }
    }
    for (vid, np) in updates {
        if let Some(v) = bm.vert_mut(vid) {
            v.pos = np;
        }
    }
}
