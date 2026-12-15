use super::*;
// ============================================================================
// Sculpt Masking Utilities
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskOperation {
    Clear,
    Invert,
    Fill,
    Smooth,
}

pub fn apply_mask_operation(
    bm: &mut BMesh,
    op: MaskOperation,
    value: f32,
    iterations: usize,
) -> usize {
    let vids = bm.vert_ids();
    match op {
        MaskOperation::Clear => {
            for &vid in &vids {
                if let Some(v) = bm.vert_mut(vid) {
                    v.mask = 0.0;
                }
            }
        }
        MaskOperation::Invert => {
            for &vid in &vids {
                if let Some(v) = bm.vert_mut(vid) {
                    v.mask = (1.0 - v.mask).clamp(0.0, 1.0);
                }
            }
        }
        MaskOperation::Fill => {
            let val = value.clamp(0.0, 1.0);
            for &vid in &vids {
                if let Some(v) = bm.vert_mut(vid) {
                    v.mask = val;
                }
            }
        }
        MaskOperation::Smooth => {
            let iters = iterations.clamp(1, 20);
            for _ in 0..iters {
                let mut next_masks = Vec::with_capacity(vids.len());
                for &vid in &vids {
                    let v = bm.vert(vid).unwrap();
                    let mut sum = v.mask;
                    let mut cnt = 1usize;
                    for &eid in &v.edges {
                        if let Some(ov) = bm.edge(eid).and_then(|e| e.other_vert(vid)) {
                            if let Some(nb) = bm.vert(ov) {
                                sum += nb.mask;
                                cnt += 1;
                            }
                        }
                    }
                    next_masks.push((vid, (sum / cnt as f32).clamp(0.0, 1.0)));
                }
                for (vid, m) in next_masks {
                    if let Some(v) = bm.vert_mut(vid) {
                        v.mask = m;
                    }
                }
            }
        }
    }
    vids.len()
}

// ============================================================================
// Voxel Remesh (Spatial-Grid SDF + Surface Nets All-Quad Extraction)
// ============================================================================
