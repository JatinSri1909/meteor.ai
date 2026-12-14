mod base64;
mod http_ws;
mod mcp;
mod tools;

use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use tools::EngineState;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("serve");

    let state = Arc::new(EngineState::new());
    let web_dir = detect_web_dir();

    match cmd {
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
                eprintln!("[ai-native-blender] Live viewport on http://{}", addr);
                thread::spawn(move || {
                    if let Err(e) = http_ws::start_http_ws_server(st, &addr, wd) {
                        eprintln!("[ai-native-blender] Viewport server error: {}", e);
                    }
                });
            }
            if let Err(e) = mcp::run_mcp_stdio(state) {
                eprintln!("[ai-native-blender] MCP error: {}", e);
                std::process::exit(1);
            }
        }

        "serve" => {
            let mut port: u16 = 8765;
            let mut load_demo = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--port" => {
                        if let Some(p) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                            port = p;
                        }
                        i += 2;
                    }
                    "--demo" => {
                        load_demo = true;
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
            if load_demo {
                seed_demo_face(&state);
            }
            let addr = format!("127.0.0.1:{}", port);
            println!("AI-Native Blender Viewport & API listening on http://{}", addr);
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
            let Some(path) = args.get(1) else {
                eprintln!("Usage: blend_server exec <steps.json>");
                std::process::exit(1);
            };
            let content = std::fs::read_to_string(path).expect("Failed to read script");
            let steps: Vec<Value> = serde_json::from_str(&content).expect("Invalid JSON array");
            for (idx, step) in steps.into_iter().enumerate() {
                let name = step.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let arguments = step.get("arguments").cloned().unwrap_or(Value::Object(Default::default()));
                match state.execute_tool(name, arguments) {
                    Ok(out) => println!("[{}] {}: {}", idx + 1, name, out.text),
                    Err(err) => {
                        eprintln!("[{}] {} FAILED: {}", idx + 1, name, err);
                        std::process::exit(1);
                    }
                }
            }
        }

        _ => {
            eprintln!("Usage: blend_server <serve [--port 8765] [--demo] | mcp [--viewport-port 8765] | exec <steps.json>>");
            std::process::exit(1);
        }
    }
}

fn detect_web_dir() -> Option<PathBuf> {
    let p = PathBuf::from("web");
    if p.join("index.html").exists() {
        Some(p)
    } else {
        None
    }
}

fn seed_demo_face(state: &EngineState) {
    let steps: Vec<Value> = serde_json::from_str(include_str!("../../../examples/stylized_face.json"))
        .expect("Valid stylized_face.json");
    for step in steps {
        let name = step.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let args = step.get("arguments").cloned().unwrap_or(Value::Object(Default::default()));
        let _ = state.execute_tool(name, args);
    }
}
