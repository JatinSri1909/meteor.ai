use crate::base64::encode_base64;
use crate::tools::{mcp_tool_definitions, EngineState};
use meteor::renderer::{render_scene_png_checked, RenderOptions};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::Arc;

pub fn run_mcp_stdio(state: Arc<EngineState>) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = io::BufWriter::new(stdout.lock());

    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break; // EOF
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let (use_content_length, payload_str) =
            if trimmed.to_ascii_lowercase().starts_with("content-length:") {
                let len: usize = trimmed["content-length:".len()..]
                    .trim()
                    .parse()
                    .unwrap_or(0);
                // Read until blank line
                loop {
                    let mut hdr = String::new();
                    if reader.read_line(&mut hdr)? == 0 || hdr.trim().is_empty() {
                        break;
                    }
                }
                let mut buf = vec![0u8; len];
                reader.read_exact(&mut buf)?;
                (true, String::from_utf8_lossy(&buf).into_owned())
            } else {
                (false, trimmed.to_string())
            };

        let req: Value = match serde_json::from_str(&payload_str) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {}", e) }
                });
                write_msg(&mut writer, &err_resp, use_content_length)?;
                continue;
            }
        };

        // Notifications have no `id`
        let id_opt = req.get("id").cloned();
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(Value::Null);

        let resp_opt = handle_rpc(&state, method, params, id_opt);
        if let Some(resp) = resp_opt {
            write_msg(&mut writer, &resp, use_content_length)?;
        }
    }

    Ok(())
}

fn write_msg<W: Write>(w: &mut W, val: &Value, use_content_length: bool) -> io::Result<()> {
    let s = serde_json::to_string(val).unwrap_or_else(|_| "{}".to_string());
    if use_content_length {
        write!(w, "Content-Length: {}\r\n\r\n{}", s.len(), s)?;
    } else {
        writeln!(w, "{}", s)?;
    }
    w.flush()
}

fn handle_rpc(
    state: &Arc<EngineState>,
    method: &str,
    params: Value,
    id_opt: Option<Value>,
) -> Option<Value> {
    let id = id_opt?;

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false }
                },
                "serverInfo": {
                    "name": "meteor",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": "Use tools/list for schemas and get_scene_info for scene state. Model with native primitives, edit operations, modifiers and sculpt brushes. For organic blockouts use voxel_remesh with blend_iterations. Render a single view and pass its camera settings and feature pixels to pick_surface, then use the returned world-space points with sculpt_stroke. Re-render after changes and export with export_model. See AGENTS.md and docs/native-modeling.md for examples."
            }
        })),

        "ping" => Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),

        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": mcp_tool_definitions()
            }
        })),

        "tools/call" => {
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            match state.execute_tool(tool_name, args) {
                Ok(out) => {
                    let mut content = vec![json!({
                        "type": "text",
                        "text": format!("{}\n\n{}", out.text, serde_json::to_string_pretty(&out.data).unwrap_or_default())
                    })];
                    if let Some(png) = out.image_png {
                        content.push(json!({
                            "type": "image",
                            "data": encode_base64(&png),
                            "mimeType": "image/png"
                        }));
                    }
                    Some(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": content,
                            "isError": false
                        }
                    }))
                }
                Err(err) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": format!("Error: {}", err) }],
                        "isError": true
                    }
                })),
            }
        }

        "resources/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "resources": [
                    {
                        "uri": "scene://summary",
                        "name": "Current Scene Summary",
                        "mimeType": "application/json"
                    },
                    {
                        "uri": "scene://viewport.png",
                        "name": "Quad Viewport Snapshot",
                        "mimeType": "image/png"
                    }
                ]
            }
        })),

        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            match uri {
                "scene://summary" => {
                    let scene = state.scene.lock().unwrap();
                    let text = serde_json::to_string_pretty(&scene.summary()).unwrap_or_default();
                    Some(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": [{
                                "uri": uri,
                                "mimeType": "application/json",
                                "text": text
                            }]
                        }
                    }))
                }
                "scene://viewport.png" => {
                    let scene = state.scene.lock().unwrap();
                    match render_scene_png_checked(&scene, &RenderOptions::default()) {
                        Ok(png) => Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "contents": [{
                                    "uri": uri,
                                    "mimeType": "image/png",
                                    "blob": encode_base64(&png)
                                }]
                            }
                        })),
                        Err(e) => Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32000, "message": e }
                        })),
                    }
                }
                _ => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32602, "message": format!("Unknown resource '{}'", uri) }
                })),
            }
        }

        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method '{}' not found", method) }
        })),
    }
}
