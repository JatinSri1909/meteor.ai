mod base64;
mod http_ws;
mod mcp;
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
            let Some(path) = args.get(1).filter(|arg| arg.as_str() != "--json") else {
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
            if args.iter().skip(2).any(|arg| arg == "--fast") {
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
                match state.execute_tool(name, arguments) {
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
    if path.to_ascii_lowercase().ends_with(".obj") {
        state
            .execute_tool(
                "import_file",
                serde_json::json!({ "format": "obj", "path": path }),
            )
            .map(|_| ())
    } else {
        let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        if content.trim_start().starts_with('[') {
            let steps: Vec<Value> = serde_json::from_str(&content).map_err(|e| e.to_string())?;
            // Startup replay has no connected clients. Keep normal history semantics for
            // recipes that address undo, redo or checkpoints.
            let mut startup = EngineState::new();
            if !steps
                .iter()
                .any(|step| matches!(step["name"].as_str(), Some("undo" | "redo" | "checkpoint")))
            {
                startup.scene.get_mut().unwrap().disable_history();
            }
            for (idx, step) in steps.into_iter().enumerate() {
                let name = step.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = step
                    .get("arguments")
                    .cloned()
                    .unwrap_or(Value::Object(Default::default()));
                startup
                    .execute_tool(name, args)
                    .map_err(|e| format!("step {} ({}): {}", idx + 1, name, e))?;
            }
            state.scene.lock().unwrap().data = startup.scene.into_inner().unwrap().data;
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
