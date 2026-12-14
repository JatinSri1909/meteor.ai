use crate::bmesh::BMesh;
use crate::math::{Mat4, Vec3};
use crate::primitives::{create_primitive, PrimitiveSpec};
use font8x8::{UnicodeFonts, BASIC_FONTS};

fn append(target: &mut BMesh, source: &BMesh, transform: Mat4) -> Result<(), String> {
    let mut map = std::collections::HashMap::new();
    for id in source.vert_ids() {
        map.insert(
            id,
            target.add_vert(transform.transform_point(source.vert(id).unwrap().pos)),
        );
    }
    for id in source.face_ids() {
        let verts: Vec<_> = source.face_verts(id).iter().map(|v| map[v]).collect();
        target.add_face_with_uvs(
            &verts,
            &source.face_uvs(id),
            0,
            source.face(id).unwrap().smooth,
        )?;
    }
    Ok(())
}
pub fn text_mesh(text: &str, size: f32, depth: f32) -> Result<BMesh, String> {
    if text.trim().is_empty() || text.chars().count() > 256 || size <= 0. || depth <= 0. {
        return Err("Use 1–256 visible bitmap characters and positive size/depth".into());
    }
    let cube = create_primitive(&PrimitiveSpec::Cube { size: 1. });
    let mut mesh = BMesh::new();
    let unit = size / 8.;
    let width = (text.chars().count() * 8) as f32;
    for (index, ch) in text.chars().enumerate() {
        let glyph = BASIC_FONTS
            .get(ch)
            .ok_or_else(|| format!("Unsupported bitmap glyph {ch}"))?;
        for (row, bits) in glyph.iter().enumerate() {
            let mut x = 0;
            while x < 8 {
                if bits & (1 << x) == 0 {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < 8 && bits & (1 << x) != 0 {
                    x += 1;
                }
                let pos = Vec3::new(
                    (index as f32 * 8. + (start + x) as f32 * 0.5 - width * 0.5) * unit,
                    0.,
                    (3.5 - row as f32) * unit,
                );
                append(
                    &mut mesh,
                    &cube,
                    Mat4::translation(pos)
                        * Mat4::scale(Vec3::new((x - start) as f32 * unit, depth, unit)),
                )?;
            }
        }
    }
    if mesh.face_ids().is_empty() {
        return Err("Text produced no faces".into());
    }
    mesh.recompute_normals();
    Ok(mesh)
}
