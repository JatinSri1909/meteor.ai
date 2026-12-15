use scene::SceneData;

pub fn encode(data: &SceneData) -> Result<String, String> {
    serde_json::to_string_pretty(data).map_err(|e| e.to_string())
}

pub fn decode(text: &str) -> Result<SceneData, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}
