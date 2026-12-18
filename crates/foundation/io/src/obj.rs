use math::{Vec2, Vec3};
use mesh::bmesh::{BMesh, VertId};
use scene::{ObjectData, Scene, SceneObject};
use std::collections::HashMap;
pub fn export_obj_string(scene: &Scene) -> String {
    export_obj_string_checked(scene).unwrap_or_else(|_| String::from("# Exported by Meteor\n"))
}

pub fn export_obj_string_checked(scene: &Scene) -> Result<String, String> {
    scene.check_procedural_errors()?;
    let mut out = String::from("# Exported by Meteor\n");
    let mut v_offset = 1usize;
    let mut vt_offset = 1usize;
    let mut vn_offset = 1usize;

    for obj in &scene.data.objects {
        if !scene.is_object_visible(&obj.name) {
            continue;
        }
        let Some(eval_geo) = scene.evaluated_geometry(&obj.name) else {
            continue;
        };
        if let Some(err) = eval_geo.error {
            return Err(err);
        }
        let base_mats = if !eval_geo.materials.is_empty() {
            eval_geo.materials.clone()
        } else {
            obj.materials.clone()
        };
        let (eval_bm, _mats) = if eval_geo.instances.is_empty() {
            (eval_geo.mesh, base_mats)
        } else {
            scene::geometry_graph::realize_instances_into_mesh(
                &eval_geo.mesh,
                &base_mats,
                &eval_geo.instances,
                |source| {
                    let src_eval = scene.evaluated_geometry_checked(source)?;
                    let src_mats = if !src_eval.materials.is_empty() {
                        src_eval.materials
                    } else {
                        scene
                            .find_object(source)
                            .map(|o| o.materials.clone())
                            .unwrap_or_default()
                    };
                    Ok((src_eval.mesh, src_mats))
                },
            )?
        };
        if eval_bm.faces.is_empty() {
            continue;
        }
        let world_mat = scene.object_world_matrix(&obj.name);
        out.push_str(&format!("o {}\n", obj.name));

        let mut vert_map: HashMap<VertId, usize> = HashMap::new();
        for vid in eval_bm.vert_ids() {
            let p = world_mat.transform_point(eval_bm.vert(vid).unwrap().pos);
            out.push_str(&format!("v {:.6} {:.6} {:.6}\n", p.x, p.y, p.z));
            vert_map.insert(vid, v_offset);
            v_offset += 1;
        }

        for fid in eval_bm.face_ids() {
            let f = eval_bm.face(fid).unwrap();
            let fv = eval_bm.face_verts(fid);
            let fuv = eval_bm.face_uvs(fid);
            let fn_w = world_mat.transform_normal(f.normal);

            for uv in &fuv {
                out.push_str(&format!("vt {:.6} {:.6}\n", uv.x, uv.y));
            }
            if f.smooth {
                for &vid in &fv {
                    let vn = world_mat.transform_normal(eval_bm.vert(vid).unwrap().normal);
                    out.push_str(&format!("vn {:.6} {:.6} {:.6}\n", vn.x, vn.y, vn.z));
                }
            } else {
                out.push_str(&format!("vn {:.6} {:.6} {:.6}\n", fn_w.x, fn_w.y, fn_w.z));
            }

            out.push('f');
            for (i, &vid) in fv.iter().enumerate() {
                let vi = vert_map[&vid];
                let vti = vt_offset + i;
                let vni = if f.smooth { vn_offset + i } else { vn_offset };
                out.push_str(&format!(" {}/{}/{}", vi, vti, vni));
            }
            out.push('\n');
            vt_offset += fv.len();
            vn_offset += if f.smooth { fv.len() } else { 1 };
        }
    }
    Ok(out)
}

pub fn import_obj_into_scene(
    scene: &mut Scene,
    obj_text: &str,
    default_name: &str,
) -> Result<Vec<String>, String> {
    scene.push_undo("import_obj");
    let mut positions: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<Vec2> = Vec::new();
    let mut current_name = default_name.to_string();
    let mut current_bm = BMesh::new();
    let mut v_remap: HashMap<usize, VertId> = HashMap::new();
    let mut created = Vec::new();

    let flush_obj = |scene: &mut Scene,
                     name: &str,
                     bm: &mut BMesh,
                     remap: &mut HashMap<usize, VertId>,
                     created: &mut Vec<String>| {
        if !bm.face_ids().is_empty() || !bm.vert_ids().is_empty() {
            bm.recompute_normals();
            let uname = scene.unique_name(name);
            scene.data.objects.push(SceneObject {
                name: uname.clone(),
                data: ObjectData::Mesh {
                    mesh: std::mem::take(bm),
                },
                parent: None,
                location: [0.0, 0.0, 0.0],
                rotation_deg: [0.0, 0.0, 0.0],
                scale: [1.0, 1.0, 1.0],
                visible: true,
                modifiers: Vec::new(),
                materials: vec!["DefaultMat".to_string()],
                geometry_graph: None,
            });
            remap.clear();
            created.push(uname);
        }
    };

    for raw_line in obj_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else { continue };
        match tag {
            "o" | "g" => {
                if !current_bm.face_ids().is_empty() {
                    flush_obj(
                        scene,
                        &current_name,
                        &mut current_bm,
                        &mut v_remap,
                        &mut created,
                    );
                }
                if let Some(n) = parts.next() {
                    current_name = n.to_string();
                }
            }
            "v" => {
                let coords: Vec<f32> = parts.filter_map(|s| s.parse::<f32>().ok()).collect();
                if coords.len() >= 3 {
                    positions.push(Vec3::new(coords[0], coords[1], coords[2]));
                }
            }
            "vt" => {
                let coords: Vec<f32> = parts.filter_map(|s| s.parse::<f32>().ok()).collect();
                if coords.len() >= 2 {
                    uvs.push(Vec2::new(coords[0], coords[1]));
                }
            }
            "f" => {
                let mut f_verts = Vec::new();
                let mut f_uvs = Vec::new();
                let mut face_has_uv = true;
                for tok in parts {
                    let comps: Vec<&str> = tok.split('/').collect();
                    if let Ok(vi_raw) = comps[0].parse::<isize>() {
                        let vi = if vi_raw > 0 {
                            (vi_raw - 1) as usize
                        } else {
                            (positions.len() as isize + vi_raw) as usize
                        };
                        if let Some(&pos) = positions.get(vi) {
                            let bmv = *v_remap
                                .entry(vi)
                                .or_insert_with(|| current_bm.add_vert(pos));
                            f_verts.push(bmv);

                            let uv_opt = comps
                                .get(1)
                                .and_then(|s| s.parse::<isize>().ok())
                                .and_then(|ti_raw| {
                                    let ti = if ti_raw > 0 {
                                        (ti_raw - 1) as usize
                                    } else {
                                        (uvs.len() as isize + ti_raw) as usize
                                    };
                                    uvs.get(ti).copied()
                                });
                            if let Some(uv) = uv_opt {
                                f_uvs.push(uv);
                            } else {
                                face_has_uv = false;
                                f_uvs.push(Vec2::ZERO);
                            }
                        }
                    }
                }
                if f_verts.len() >= 3 {
                    let _ = current_bm.add_face_with_optional_uvs(
                        &f_verts,
                        face_has_uv.then_some(f_uvs.as_slice()),
                        0,
                        false,
                    );
                }
            }
            _ => {}
        }
    }

    flush_obj(
        scene,
        &current_name,
        &mut current_bm,
        &mut v_remap,
        &mut created,
    );
    if let Some(last) = created.last() {
        scene.data.active_object = Some(last.clone());
    }
    Ok(created)
}
