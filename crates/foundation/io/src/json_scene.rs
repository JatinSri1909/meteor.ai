use scene::SceneData;

pub fn encode(data: &SceneData) -> Result<String, String> {
    serde_json::to_string_pretty(data).map_err(|e| e.to_string())
}

pub fn decode(text: &str) -> Result<SceneData, String> {
    let data: SceneData = serde_json::from_str(text).map_err(|e| e.to_string())?;
    for (name, mat) in &data.materials {
        for (slot, cfg) in &mat.slot_configs {
            cfg.validate()
                .map_err(|e| format!("Material '{name}' slot '{}': {e}", slot.as_str()))?;
        }
        if let Some(graph) = &mat.graph {
            graph
                .validate_and_compile()
                .map_err(|e| format!("Material '{name}' shader graph: {e}"))?;
        }
    }
    Ok(data)
}
