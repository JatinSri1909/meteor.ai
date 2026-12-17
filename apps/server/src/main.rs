mod base64;
mod http_ws;
mod mcp;
mod projects;
mod tools;

use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use tools::{mcp_tool_definitions, EngineState};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("serve");

    let state = Arc::new(EngineState::new());
    let web_dir = detect_web_dir();

    match cmd {
        "tools" => {
            let definitions = mcp_tool_definitions();
            if let Some(name) = args.get(1) {
                let Some(definition) = definitions
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|definition| definition["name"].as_str() == Some(name.as_str()))
                else {
                    eprintln!("Unknown tool '{name}'. Run 'meteor tools' to see available tools.");
                    std::process::exit(1);
                };
                println!("{}", serde_json::to_string_pretty(definition).unwrap());
            } else {
                println!("{}", serde_json::to_string_pretty(&definitions).unwrap());
            }
        }
        "mcp" => {
            let mut viewport_port: Option<u16> = None;
            let mut i = 1;
            while i < args.len() {
                if args[i] == "--viewport-port" {
                    if let Some(p) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                        viewport_port = Some(p);
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if let Some(port) = viewport_port {
                let st = Arc::clone(&state);
                let wd = web_dir.clone();
                let addr = format!("127.0.0.1:{}", port);
                eprintln!("[meteor] Live viewport on http://{}", addr);
                thread::spawn(move || {
                    if let Err(e) = http_ws::start_http_ws_server(st, &addr, wd) {
                        eprintln!("[meteor] Viewport server error: {}", e);
                    }
                });
            }
            if let Err(e) = mcp::run_mcp_stdio(state) {
                eprintln!("[meteor] MCP error: {}", e);
                std::process::exit(1);
            }
        }

        "serve" => {
            let mut port: u16 = 8765;
            let mut load_path: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--port" => {
                        if let Some(p) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                            port = p;
                        }
                        i += 2;
                    }
                    "--load" | "--file" | "--model" => {
                        if let Some(p) = args.get(i + 1) {
                            load_path = Some(p.clone());
                        } else {
                            eprintln!("Missing path after '{}'", args[i]);
                            std::process::exit(1);
                        }
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            if let Some(path) = load_path.as_deref() {
                if let Err(e) = load_into_scene(&state, path) {
                    eprintln!("Failed to load '{}': {}", path, e);
                    std::process::exit(1);
                }
            }
            let addr = format!("127.0.0.1:{}", port);
            println!("Meteor Viewport & API listening on http://{}", addr);
            println!("  Web UI:     http://{}/", addr);
            println!("  WebSocket:  ws://{}/ws", addr);
            println!("  Tool API:   POST http://{}/api/tool", addr);
            println!("  Render PNG: http://{}/api/render.png?view=quad", addr);
            println!("  Export GLB: http://{}/api/export.glb", addr);
            if let Err(e) = http_ws::start_http_ws_server(state, &addr, web_dir) {
                eprintln!("Server error: {}", e);
                std::process::exit(1);
            }
        }

        "exec" => {
            let json_output = args.iter().skip(1).any(|arg| arg == "--json");
            let fast = args.iter().skip(1).any(|arg| arg == "--fast");
            let Some(path) = args.iter().skip(1).find(|arg| !arg.starts_with("--")) else {
                exec_error(
                    json_output,
                    None,
                    "Usage: meteor exec <steps.json> [--json] [--fast]",
                );
            };
            let content = std::fs::read_to_string(path).unwrap_or_else(|err| {
                exec_error(
                    json_output,
                    None,
                    &format!("Could not read '{path}': {err}"),
                )
            });
            let steps: Vec<Value> = serde_json::from_str(&content).unwrap_or_else(|err| {
                exec_error(
                    json_output,
                    None,
                    &format!("Expected a JSON array in '{path}': {err}"),
                )
            });
            if fast {
                if steps
                    .iter()
                    .any(|step| matches!(step["name"].as_str(), Some("undo" | "redo")))
                {
                    exec_error(
                        json_output,
                        None,
                        "--fast requires a workflow without undo or redo",
                    );
                }
                state.scene.lock().unwrap().disable_history();
            }
            for (idx, step) in steps.into_iter().enumerate() {
                let name = step.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let arguments = step
                    .get("arguments")
                    .cloned()
                    .unwrap_or(Value::Object(Default::default()));
                match state.execute_tool_with_sync_sequences(name, arguments, true) {
                    Ok(out) if json_output => println!(
                        "{}",
                        serde_json::json!({
                            "step": idx + 1, "name": name, "message": out.text, "data": out.data
                        })
                    ),
                    Ok(out) => println!("[{}] {}: {}", idx + 1, name, out.text),
                    Err(err) => exec_error(json_output, Some((idx + 1, name)), &err),
                }
            }
        }

        _ => {
            eprintln!("Usage: meteor <tools [name] | serve [--port 8765] [--load <path>] | mcp [--viewport-port 8765] | exec <steps.json> [--json] [--fast]>");
            std::process::exit(1);
        }
    }
}

fn exec_error(json_output: bool, step: Option<(usize, &str)>, error: &str) -> ! {
    if json_output {
        let record = match step {
            Some((step, name)) => serde_json::json!({ "step": step, "name": name, "error": error }),
            None => serde_json::json!({ "error": error }),
        };
        println!("{record}");
    } else if let Some((step, name)) = step {
        eprintln!("[{step}] {name} FAILED: {error}");
    } else {
        eprintln!("{error}");
    }
    std::process::exit(1);
}

fn detect_web_dir() -> Option<PathBuf> {
    let p = PathBuf::from("web");
    if p.join("index.html").exists() {
        Some(p)
    } else {
        None
    }
}

fn load_into_scene(state: &EngineState, path: &str) -> Result<(), String> {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "obj" | "glb") {
        state
            .execute_tool(
                "import_file",
                serde_json::json!({ "format": ext, "path": path }),
            )
            .map(|_| ())
    } else {
        let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        if content.trim_start().starts_with('[') {
            let data = replay_for_editor(&content, true)?;
            state.scene.lock().unwrap().data = data;
            Ok(())
        } else {
            state
                .execute_tool(
                    "import_file",
                    serde_json::json!({ "format": "json", "path": path }),
                )
                .map(|_| ())
        }
    }
}

pub(crate) fn replay_for_editor(
    content: &str,
    allow_files: bool,
) -> Result<meteor::scene::SceneData, String> {
    let started = std::time::Instant::now();
    let steps: Vec<Value> = serde_json::from_str(content).map_err(|e| e.to_string())?;
    fn references_file(value: &Value) -> bool {
        match value {
            Value::Object(fields) => fields.iter().any(|(key, value)| {
                (matches!(key.as_str(), "path" | "hdr_path") && value.is_string())
                    || references_file(value)
            }),
            Value::Array(values) => values.iter().any(references_file),
            _ => false,
        }
    }

    let cacheable = !steps.iter().any(|step| {
        !matches!(
            step["name"].as_str(),
            Some("render_viewport" | "render_sequence" | "export_model")
        ) && (matches!(step["name"].as_str(), Some("execute_batch" | "import_file"))
            || references_file(step))
    });
    if !allow_files && !cacheable {
        return Err("Open recipes with external file references using meteor serve --load.".into());
    }

    // BMesh scene data clones share their backing storage. A disk JSON cache is much
    // larger than the recipe and was slower to deserialize than replaying it.
    static LAST_RECIPE: std::sync::Mutex<Option<(String, meteor::scene::SceneData)>> =
        std::sync::Mutex::new(None);
    if cacheable {
        if let Some((source, data)) = LAST_RECIPE.lock().unwrap().as_ref() {
            if source == content {
                eprintln!(
                    "Opened cached interactive recipe in {:.2?}",
                    started.elapsed()
                );
                return Ok(data.clone());
            }
        }
    }

    let mut scene = meteor::scene::Scene::new();
    if !steps.iter().any(|step| {
        matches!(
            step["name"].as_str(),
            Some("undo" | "redo" | "checkpoint" | "restore_checkpoint")
        )
    }) {
        scene.disable_history();
    }
    for (idx, step) in steps.into_iter().enumerate() {
        let name = step["name"].as_str().unwrap_or("");
        if matches!(
            name,
            "export_model" | "render_viewport" | "render_sequence" | "get_scene_info"
        ) {
            continue;
        }
        let args = step
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        tools::dispatch_tool(&mut scene, name, args)
            .map_err(|e| format!("step {} ({name}): {e}", idx + 1))?;
    }
    eprintln!("Built interactive recipe in {:.2?}", started.elapsed());
    if cacheable {
        *LAST_RECIPE.lock().unwrap() = Some((content.to_owned(), scene.data.clone()));
    }
    Ok(scene.data)
}
