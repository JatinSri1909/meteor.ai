use crate::bmesh::BMesh;
use crate::primitives::{create_primitive, PrimitiveSpec};
use font8x8::{UnicodeFonts, BASIC_FONTS};
use math::{Mat4, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontMode {
    #[default]
    Bitmap,
    Outline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextObject {
    pub text: String,
    #[serde(default = "default_size")]
    pub size: f32,
    #[serde(default = "default_depth")]
    pub depth: f32,
    #[serde(default)]
    pub font_mode: FontMode,
    #[serde(default = "default_stroke_width")]
    pub stroke_width: f32,
    #[serde(default)]
    pub letter_spacing: f32,
    #[serde(default = "default_true")]
    pub kerning: bool,
    #[serde(default)]
    pub align: TextAlign,
}

fn default_size() -> f32 {
    1.0
}
fn default_depth() -> f32 {
    0.1
}
fn default_stroke_width() -> f32 {
    0.12
}
fn default_true() -> bool {
    true
}

impl TextObject {
    pub fn to_bmesh(&self) -> Result<BMesh, String> {
        match self.font_mode {
            FontMode::Bitmap => text_mesh_bitmap(
                &self.text,
                self.size,
                self.depth,
                self.letter_spacing,
                self.align,
            ),
            FontMode::Outline => text_mesh_outline(
                &self.text,
                self.size,
                self.depth,
                self.stroke_width,
                self.letter_spacing,
                self.kerning,
                self.align,
            ),
        }
    }
}

fn append(target: &mut BMesh, source: &BMesh, transform: Mat4) -> Result<(), String> {
    let mut map = HashMap::new();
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

/// Backward-compatible bitmap lettering generator facing -Y.
pub fn text_mesh(text: &str, size: f32, depth: f32) -> Result<BMesh, String> {
    text_mesh_bitmap(text, size, depth, 0.0, TextAlign::Center)
}

pub fn text_mesh_bitmap(
    text: &str,
    size: f32,
    depth: f32,
    letter_spacing: f32,
    align: TextAlign,
) -> Result<BMesh, String> {
    if text.trim().is_empty() || text.chars().count() > 256 || size <= 0. || depth <= 0. {
        return Err("Use 1–256 visible bitmap characters and positive size/depth".into());
    }
    let cube = create_primitive(&PrimitiveSpec::Cube { size: 1. });
    let mut mesh = BMesh::new();
    let unit = size / 8.;
    let advance = 8.0 + letter_spacing * 8.0;
    let count = text.chars().count();
    let total_width = if count > 0 {
        (count - 1) as f32 * advance + 8.0
    } else {
        0.0
    };
    let origin_x = match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => -total_width * 0.5,
        TextAlign::Right => -total_width,
    };

    for (index, ch) in text.chars().enumerate() {
        let glyph = BASIC_FONTS
            .get(ch)
            .ok_or_else(|| format!("Unsupported bitmap glyph {ch}"))?;
        let base_x = origin_x + index as f32 * advance;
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
                    (base_x + (start + x) as f32 * 0.5) * unit,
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

// ============================================================================
// Vector Outline Font with Proportional Advance & Kerning Pairs
// ============================================================================

/// Returns kerning adjustment in em units (negative brings glyphs closer together).
pub fn kerning_offset(prev: char, next: char) -> f32 {
    match (prev, next) {
        ('A', 'V') | ('V', 'A') | ('A', 'W') | ('W', 'A') | ('A', 'Y') | ('Y', 'A') => -0.14,
        ('A', 'T') | ('T', 'A') | ('L', 'T') | ('L', 'V') | ('L', 'W') | ('L', 'Y') => -0.12,
        ('F', 'A') | ('P', 'A') | ('T', 'O') | ('T', 'o') | ('T', 'a') | ('T', 'e') => -0.10,
        ('V', 'o') | ('V', 'a') | ('V', 'e') | ('W', 'o') | ('W', 'a') | ('W', 'e') => -0.09,
        ('Y', 'o') | ('Y', 'a') | ('Y', 'e') | ('F', 'o') | ('F', 'a') | ('P', '.') => -0.09,
        ('T', '.') | ('T', ',') | ('V', '.') | ('V', ',') | ('W', '.') | ('Y', '.') => -0.14,
        ('K', 'O') | ('K', 'o') | ('R', 'O') | ('r', 'a') | ('r', 'o') | ('f', 'a') => -0.05,
        ('1', '1') | ('7', '4') | ('7', '.') => -0.07,
        _ => 0.0,
    }
}

struct OutlineGlyph {
    advance: f32,
    strokes: Vec<Vec<[f32; 2]>>,
}

fn outline_glyph(ch: char) -> OutlineGlyph {
    let up = ch.to_ascii_uppercase();
    let is_lower = ch.is_ascii_lowercase();
    let mut g = match up {
        ' ' => OutlineGlyph {
            advance: 0.42,
            strokes: vec![],
        },
        'A' => OutlineGlyph {
            advance: 0.72,
            strokes: vec![
                vec![[0.05, 0.0], [0.35, 1.0], [0.65, 0.0]],
                vec![[0.16, 0.34], [0.54, 0.34]],
            ],
        },
        'B' => OutlineGlyph {
            advance: 0.68,
            strokes: vec![
                vec![
                    [0.08, 0.0],
                    [0.08, 1.0],
                    [0.46, 1.0],
                    [0.58, 0.88],
                    [0.58, 0.62],
                    [0.46, 0.52],
                    [0.08, 0.52],
                ],
                vec![
                    [0.46, 0.52],
                    [0.62, 0.40],
                    [0.62, 0.14],
                    [0.48, 0.0],
                    [0.08, 0.0],
                ],
            ],
        },
        'C' => OutlineGlyph {
            advance: 0.68,
            strokes: vec![vec![
                [0.60, 0.84],
                [0.48, 1.0],
                [0.22, 1.0],
                [0.08, 0.82],
                [0.08, 0.18],
                [0.22, 0.0],
                [0.48, 0.0],
                [0.60, 0.16],
            ]],
        },
        'D' => OutlineGlyph {
            advance: 0.70,
            strokes: vec![vec![
                [0.08, 0.0],
                [0.08, 1.0],
                [0.42, 1.0],
                [0.62, 0.78],
                [0.62, 0.22],
                [0.42, 0.0],
                [0.08, 0.0],
            ]],
        },
        'E' => OutlineGlyph {
            advance: 0.62,
            strokes: vec![
                vec![[0.54, 1.0], [0.08, 1.0], [0.08, 0.0], [0.56, 0.0]],
                vec![[0.08, 0.52], [0.46, 0.52]],
            ],
        },
        'F' => OutlineGlyph {
            advance: 0.60,
            strokes: vec![
                vec![[0.54, 1.0], [0.08, 1.0], [0.08, 0.0]],
                vec![[0.08, 0.52], [0.46, 0.52]],
            ],
        },
        'G' => OutlineGlyph {
            advance: 0.72,
            strokes: vec![vec![
                [0.62, 0.84],
                [0.48, 1.0],
                [0.22, 1.0],
                [0.08, 0.80],
                [0.08, 0.20],
                [0.22, 0.0],
                [0.50, 0.0],
                [0.62, 0.16],
                [0.62, 0.46],
                [0.38, 0.46],
            ]],
        },
        'H' => OutlineGlyph {
            advance: 0.68,
            strokes: vec![
                vec![[0.08, 0.0], [0.08, 1.0]],
                vec![[0.60, 0.0], [0.60, 1.0]],
                vec![[0.08, 0.52], [0.60, 0.52]],
            ],
        },
        'I' => OutlineGlyph {
            advance: 0.32,
            strokes: vec![
                vec![[0.16, 0.0], [0.16, 1.0]],
                vec![[0.04, 1.0], [0.28, 1.0]],
                vec![[0.04, 0.0], [0.28, 0.0]],
            ],
        },
        'J' => OutlineGlyph {
            advance: 0.56,
            strokes: vec![vec![
                [0.48, 1.0],
                [0.48, 0.20],
                [0.36, 0.0],
                [0.18, 0.0],
                [0.06, 0.16],
            ]],
        },
        'K' => OutlineGlyph {
            advance: 0.68,
            strokes: vec![
                vec![[0.08, 0.0], [0.08, 1.0]],
                vec![[0.60, 1.0], [0.08, 0.46], [0.62, 0.0]],
            ],
        },
        'L' => OutlineGlyph {
            advance: 0.58,
            strokes: vec![vec![[0.08, 1.0], [0.08, 0.0], [0.54, 0.0]]],
        },
        'M' => OutlineGlyph {
            advance: 0.82,
            strokes: vec![vec![
                [0.08, 0.0],
                [0.08, 1.0],
                [0.41, 0.32],
                [0.74, 1.0],
                [0.74, 0.0],
            ]],
        },
        'N' => OutlineGlyph {
            advance: 0.70,
            strokes: vec![vec![[0.08, 0.0], [0.08, 1.0], [0.62, 0.0], [0.62, 1.0]]],
        },
        'O' => OutlineGlyph {
            advance: 0.74,
            strokes: vec![vec![
                [0.24, 1.0],
                [0.50, 1.0],
                [0.66, 0.80],
                [0.66, 0.20],
                [0.50, 0.0],
                [0.24, 0.0],
                [0.08, 0.20],
                [0.08, 0.80],
                [0.24, 1.0],
            ]],
        },
        'P' => OutlineGlyph {
            advance: 0.66,
            strokes: vec![vec![
                [0.08, 0.0],
                [0.08, 1.0],
                [0.46, 1.0],
                [0.60, 0.86],
                [0.60, 0.60],
                [0.46, 0.46],
                [0.08, 0.46],
            ]],
        },
        'Q' => OutlineGlyph {
            advance: 0.74,
            strokes: vec![
                vec![
                    [0.24, 1.0],
                    [0.50, 1.0],
                    [0.66, 0.80],
                    [0.66, 0.20],
                    [0.50, 0.0],
                    [0.24, 0.0],
                    [0.08, 0.20],
                    [0.08, 0.80],
                    [0.24, 1.0],
                ],
                vec![[0.44, 0.24], [0.68, -0.06]],
            ],
        },
        'R' => OutlineGlyph {
            advance: 0.68,
            strokes: vec![
                vec![
                    [0.08, 0.0],
                    [0.08, 1.0],
                    [0.46, 1.0],
                    [0.60, 0.86],
                    [0.60, 0.60],
                    [0.46, 0.48],
                    [0.08, 0.48],
                ],
                vec![[0.36, 0.48], [0.62, 0.0]],
            ],
        },
        'S' => OutlineGlyph {
            advance: 0.66,
            strokes: vec![vec![
                [0.58, 0.86],
                [0.46, 1.0],
                [0.20, 1.0],
                [0.08, 0.86],
                [0.08, 0.66],
                [0.22, 0.54],
                [0.46, 0.46],
                [0.60, 0.34],
                [0.60, 0.14],
                [0.46, 0.0],
                [0.20, 0.0],
                [0.06, 0.14],
            ]],
        },
        'T' => OutlineGlyph {
            advance: 0.66,
            strokes: vec![
                vec![[0.04, 1.0], [0.62, 1.0]],
                vec![[0.33, 1.0], [0.33, 0.0]],
            ],
        },
        'U' => OutlineGlyph {
            advance: 0.70,
            strokes: vec![vec![
                [0.08, 1.0],
                [0.08, 0.20],
                [0.22, 0.0],
                [0.48, 0.0],
                [0.62, 0.20],
                [0.62, 1.0],
            ]],
        },
        'V' => OutlineGlyph {
            advance: 0.70,
            strokes: vec![vec![[0.06, 1.0], [0.35, 0.0], [0.64, 1.0]]],
        },
        'W' => OutlineGlyph {
            advance: 0.88,
            strokes: vec![vec![
                [0.05, 1.0],
                [0.24, 0.0],
                [0.44, 0.66],
                [0.64, 0.0],
                [0.83, 1.0],
            ]],
        },
        'X' => OutlineGlyph {
            advance: 0.68,
            strokes: vec![
                vec![[0.06, 1.0], [0.62, 0.0]],
                vec![[0.62, 1.0], [0.06, 0.0]],
            ],
        },
        'Y' => OutlineGlyph {
            advance: 0.68,
            strokes: vec![
                vec![[0.06, 1.0], [0.34, 0.50], [0.62, 1.0]],
                vec![[0.34, 0.50], [0.34, 0.0]],
            ],
        },
        'Z' => OutlineGlyph {
            advance: 0.66,
            strokes: vec![vec![[0.08, 1.0], [0.58, 1.0], [0.08, 0.0], [0.58, 0.0]]],
        },
        '0' => OutlineGlyph {
            advance: 0.68,
            strokes: vec![
                vec![
                    [0.22, 1.0],
                    [0.46, 1.0],
                    [0.60, 0.80],
                    [0.60, 0.20],
                    [0.46, 0.0],
                    [0.22, 0.0],
                    [0.08, 0.20],
                    [0.08, 0.80],
                    [0.22, 1.0],
                ],
                vec![[0.14, 0.20], [0.54, 0.80]],
            ],
        },
        '1' => OutlineGlyph {
            advance: 0.46,
            strokes: vec![
                vec![[0.10, 0.80], [0.26, 1.0], [0.26, 0.0]],
                vec![[0.08, 0.0], [0.42, 0.0]],
            ],
        },
        '2' => OutlineGlyph {
            advance: 0.64,
            strokes: vec![vec![
                [0.08, 0.82],
                [0.22, 1.0],
                [0.44, 1.0],
                [0.58, 0.84],
                [0.58, 0.64],
                [0.08, 0.0],
                [0.58, 0.0],
            ]],
        },
        '3' => OutlineGlyph {
            advance: 0.64,
            strokes: vec![
                vec![
                    [0.08, 0.86],
                    [0.22, 1.0],
                    [0.44, 1.0],
                    [0.58, 0.84],
                    [0.58, 0.64],
                    [0.42, 0.52],
                    [0.24, 0.52],
                ],
                vec![
                    [0.42, 0.52],
                    [0.58, 0.38],
                    [0.58, 0.16],
                    [0.44, 0.0],
                    [0.20, 0.0],
                    [0.08, 0.14],
                ],
            ],
        },
        '4' => OutlineGlyph {
            advance: 0.66,
            strokes: vec![vec![[0.48, 0.0], [0.48, 1.0], [0.06, 0.34], [0.60, 0.34]]],
        },
        '5' => OutlineGlyph {
            advance: 0.64,
            strokes: vec![vec![
                [0.56, 1.0],
                [0.12, 1.0],
                [0.10, 0.54],
                [0.44, 0.54],
                [0.58, 0.40],
                [0.58, 0.16],
                [0.44, 0.0],
                [0.18, 0.0],
                [0.08, 0.14],
            ]],
        },
        '6' => OutlineGlyph {
            advance: 0.64,
            strokes: vec![vec![
                [0.54, 0.88],
                [0.42, 1.0],
                [0.22, 1.0],
                [0.08, 0.78],
                [0.08, 0.18],
                [0.22, 0.0],
                [0.46, 0.0],
                [0.58, 0.16],
                [0.58, 0.38],
                [0.46, 0.52],
                [0.08, 0.52],
            ]],
        },
        '7' => OutlineGlyph {
            advance: 0.62,
            strokes: vec![vec![[0.06, 1.0], [0.58, 1.0], [0.22, 0.0]]],
        },
        '8' => OutlineGlyph {
            advance: 0.64,
            strokes: vec![
                vec![
                    [0.22, 1.0],
                    [0.42, 1.0],
                    [0.56, 0.86],
                    [0.56, 0.66],
                    [0.42, 0.52],
                    [0.22, 0.52],
                    [0.08, 0.66],
                    [0.08, 0.86],
                    [0.22, 1.0],
                ],
                vec![
                    [0.22, 0.52],
                    [0.42, 0.52],
                    [0.58, 0.38],
                    [0.58, 0.14],
                    [0.44, 0.0],
                    [0.20, 0.0],
                    [0.06, 0.14],
                    [0.06, 0.38],
                    [0.22, 0.52],
                ],
            ],
        },
        '9' => OutlineGlyph {
            advance: 0.64,
            strokes: vec![vec![
                [0.58, 0.52],
                [0.20, 0.52],
                [0.08, 0.66],
                [0.08, 0.86],
                [0.22, 1.0],
                [0.44, 1.0],
                [0.58, 0.84],
                [0.58, 0.22],
                [0.44, 0.0],
                [0.22, 0.0],
                [0.10, 0.12],
            ]],
        },
        '.' => OutlineGlyph {
            advance: 0.26,
            strokes: vec![vec![
                [0.10, 0.0],
                [0.16, 0.0],
                [0.16, 0.08],
                [0.10, 0.08],
                [0.10, 0.0],
            ]],
        },
        ',' => OutlineGlyph {
            advance: 0.26,
            strokes: vec![vec![[0.14, 0.10], [0.12, -0.08]]],
        },
        '-' => OutlineGlyph {
            advance: 0.48,
            strokes: vec![vec![[0.08, 0.48], [0.40, 0.48]]],
        },
        '!' => OutlineGlyph {
            advance: 0.28,
            strokes: vec![
                vec![[0.14, 1.0], [0.14, 0.26]],
                vec![[0.14, 0.08], [0.14, 0.0]],
            ],
        },
        '?' => OutlineGlyph {
            advance: 0.60,
            strokes: vec![
                vec![
                    [0.10, 0.84],
                    [0.24, 1.0],
                    [0.44, 1.0],
                    [0.56, 0.84],
                    [0.56, 0.68],
                    [0.32, 0.48],
                    [0.32, 0.28],
                ],
                vec![[0.32, 0.08], [0.32, 0.0]],
            ],
        },
        ':' => OutlineGlyph {
            advance: 0.28,
            strokes: vec![
                vec![[0.14, 0.68], [0.14, 0.60]],
                vec![[0.14, 0.18], [0.14, 0.10]],
            ],
        },
        '/' => OutlineGlyph {
            advance: 0.50,
            strokes: vec![vec![[0.08, 0.0], [0.42, 1.0]]],
        },
        '+' => OutlineGlyph {
            advance: 0.56,
            strokes: vec![
                vec![[0.08, 0.50], [0.48, 0.50]],
                vec![[0.28, 0.26], [0.28, 0.74]],
            ],
        },
        _ => OutlineGlyph {
            advance: 0.60,
            strokes: vec![vec![
                [0.08, 0.0],
                [0.52, 0.0],
                [0.52, 1.0],
                [0.08, 1.0],
                [0.08, 0.0],
            ]],
        },
    };
    if is_lower {
        g.advance *= 0.82;
        for stroke in &mut g.strokes {
            for pt in stroke.iter_mut() {
                pt[0] *= 0.82;
                pt[1] *= 0.74;
            }
        }
    }
    g
}

/// Extrudes a thickened 2D stroke polyline in the XZ plane along Y (`-depth/2 .. +depth/2`).
fn append_extruded_stroke(bm: &mut BMesh, pts: &[Vec2], half_w: f32, depth: f32) {
    if pts.len() < 2 {
        return;
    }
    let hy = depth * 0.5;
    for seg in pts.windows(2) {
        let a = seg[0];
        let b = seg[1];
        let d = b - a;
        let len = d.length();
        let dir = if len > 1e-6 {
            Vec2::new(d.x / len, d.y / len)
        } else {
            Vec2::new(1.0, 0.0)
        };
        let perp = Vec2::new(-dir.y, dir.x) * half_w;
        // Extend segment slightly by half_w on both ends for clean miter/cap overlap
        let a_ext = a - dir * (half_w * 0.65);
        let b_ext = b + dir * (half_w * 0.65);

        let c0 = a_ext - perp;
        let c1 = b_ext - perp;
        let c2 = b_ext + perp;
        let c3 = a_ext + perp;

        // Front (-Y) and Back (+Y) quads
        let f0 = bm.add_vert(Vec3::new(c0.x, -hy, c0.y));
        let f1 = bm.add_vert(Vec3::new(c1.x, -hy, c1.y));
        let f2 = bm.add_vert(Vec3::new(c2.x, -hy, c2.y));
        let f3 = bm.add_vert(Vec3::new(c3.x, -hy, c3.y));

        let b0 = bm.add_vert(Vec3::new(c0.x, hy, c0.y));
        let b1 = bm.add_vert(Vec3::new(c1.x, hy, c1.y));
        let b2 = bm.add_vert(Vec3::new(c2.x, hy, c2.y));
        let b3 = bm.add_vert(Vec3::new(c3.x, hy, c3.y));

        let _ = bm.add_face(&[f0, f1, f2, f3]); // front (-Y)
        let _ = bm.add_face(&[b3, b2, b1, b0]); // back (+Y)
        let _ = bm.add_face(&[f0, b0, b1, f1]); // side 0
        let _ = bm.add_face(&[f1, b1, b2, f2]); // side 1
        let _ = bm.add_face(&[f2, b2, b3, f3]); // side 2
        let _ = bm.add_face(&[f3, b3, b0, f0]); // side 3
    }
}

/// Generates extruded vector outline lettering with proportional advance and kerning pairs.
pub fn text_mesh_outline(
    text: &str,
    size: f32,
    depth: f32,
    stroke_width: f32,
    letter_spacing: f32,
    kerning: bool,
    align: TextAlign,
) -> Result<BMesh, String> {
    if text.trim().is_empty() || text.chars().count() > 256 || size <= 0. || depth <= 0. {
        return Err("Use 1–256 visible characters and positive size/depth".into());
    }
    let chars: Vec<char> = text.chars().collect();
    let glyphs: Vec<OutlineGlyph> = chars.iter().map(|&c| outline_glyph(c)).collect();

    // Compute x cursor positions with proportional advance + kerning
    let mut x_positions = Vec::with_capacity(chars.len());
    let mut cursor = 0.0f32;
    for i in 0..chars.len() {
        if i > 0 && kerning {
            cursor += kerning_offset(chars[i - 1], chars[i]);
        }
        x_positions.push(cursor);
        cursor += glyphs[i].advance + letter_spacing;
    }
    let total_w = (cursor - letter_spacing).max(0.0);
    let offset_x = match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => -total_w * 0.5,
        TextAlign::Right => -total_w,
    };

    let mut bm = BMesh::new();
    let half_w = (stroke_width.clamp(0.03, 0.35) * size) * 0.5;
    for (i, g) in glyphs.iter().enumerate() {
        let gx = (offset_x + x_positions[i]) * size;
        for stroke in &g.strokes {
            let pts: Vec<Vec2> = stroke
                .iter()
                .map(|&[sx, sy]| Vec2::new(gx + sx * size, (sy - 0.5) * size))
                .collect();
            append_extruded_stroke(&mut bm, &pts, half_w, depth);
        }
    }

    if bm.face_ids().is_empty() {
        return Err("Outline text produced no faces".into());
    }
    bm.recalculate_normals(false);
    Ok(bm)
}
