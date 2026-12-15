use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
fn default_one() -> f32 {
    1.0
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShapeKey {
    pub name: String,
    #[serde(default)]
    pub value: f32,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "default_one")]
    pub max: f32,
    /// Per-vertex position offsets keyed by `VertId.0`.
    #[serde(default, deserialize_with = "read_deltas")]
    pub deltas: BTreeMap<u32, [f32; 3]>,
}

impl ShapeKey {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: 0.0,
            min: 0.0,
            max: 1.0,
            deltas: BTreeMap::new(),
        }
    }
}

// Scene objects use internally tagged serde enums. Accept JSON object keys
// explicitly so buffered deserialization still reads vertex IDs.
fn read_deltas<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<u32, [f32; 3]>, D::Error> {
    BTreeMap::<String, [f32; 3]>::deserialize(deserializer)?
        .into_iter()
        .map(|(key, value)| {
            key.parse()
                .map(|id| (id, value))
                .map_err(serde::de::Error::custom)
        })
        .collect()
}
