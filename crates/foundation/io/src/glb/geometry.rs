use super::*;
pub(super) fn push_f32_accessor(
    values: &[f32],
    acc_type: &str,
    min_max: Option<(&[f32], &[f32])>,
    target: Option<u32>,
    bin: &mut Vec<u8>,
    buffer_views: &mut Vec<serde_json::Value>,
    accessors: &mut Vec<serde_json::Value>,
) -> usize {
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let offset = bin.len();
    for &v in values {
        bin.extend_from_slice(&v.to_le_bytes());
    }
    let byte_len = bin.len() - offset;
    let mut bv = json!({
        "buffer": 0,
        "byteOffset": offset,
        "byteLength": byte_len
    });
    if let Some(t) = target {
        bv["target"] = json!(t);
    }
    let bv_idx = buffer_views.len();
    buffer_views.push(bv);
    let comps = match acc_type {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => 1,
    };
    let mut acc = json!({
        "bufferView": bv_idx,
        "componentType": 5126,
        "count": values.len() / comps,
        "type": acc_type
    });
    if let Some((mn, mx)) = min_max {
        acc["min"] = json!(mn);
        acc["max"] = json!(mx);
    }
    let acc_idx = accessors.len();
    accessors.push(acc);
    acc_idx
}
