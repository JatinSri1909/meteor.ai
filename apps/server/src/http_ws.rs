use crate::base64::{encode_base64, sha1};
use crate::tools::{mcp_tool_definitions, EngineState};
use meteor::export::{export_glb_bytes, export_obj_string_checked};
use meteor::renderer::{render_scene_png_checked, CameraView, RenderOptions, ShadingMode};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;

include!(concat!(env!("OUT_DIR"), "/embedded_web.rs"));

fn content_type_for(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".webp") {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

fn is_safe_rel_path(rel: &str) -> bool {
    !rel.is_empty()
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

fn load_static_web_asset(
    web_dir: &Option<PathBuf>,
    req_path: &str,
) -> Option<(&'static str, Vec<u8>)> {
    let rel = req_path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    if !is_safe_rel_path(rel) {
        return None;
    }

    if let Some(dir) = web_dir {
        let disk_path = dir.join(rel);
        if let Ok(bytes) = std::fs::read(&disk_path) {
            return Some((content_type_for(rel), bytes));
        }
    }

    embedded_web_asset(rel).map(|(mime, bytes)| (mime, bytes.to_vec()))
}

pub fn start_http_ws_server(
    state: Arc<EngineState>,
    addr: &str,
    web_dir: Option<PathBuf>,
) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr)?;
    for stream_res in listener.incoming() {
        let Ok(stream) = stream_res else { continue };
        let st = Arc::clone(&state);
        let wd = web_dir.clone();
        thread::spawn(move || {
            let _ = handle_connection(stream, st, wd);
        });
    }
    Ok(())
}

fn handle_connection(
    mut stream: TcpStream,
    state: Arc<EngineState>,
    web_dir: Option<PathBuf>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let raw_target = parts[1];

    let mut headers: HashMap<String, String> = HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let t = line.trim();
        if t.is_empty() {
            break;
        }
        if let Some((k, v)) = t.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    // WebSocket upgrade check
    if matches!(raw_target, "/ws" | "/ws?mesh=1")
        && headers
            .get("upgrade")
            .map(|v| v.eq_ignore_ascii_case("websocket"))
            .unwrap_or(false)
    {
        if let Some(ws_key) = headers.get("sec-websocket-key") {
            return handle_websocket(
                stream,
                reader,
                ws_key,
                raw_target.ends_with("?mesh=1"),
                state,
            );
        }
    }

    let (path, query_str) = raw_target.split_once('?').unwrap_or((raw_target, ""));
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let limit = if path == "/api/import" { 256 } else { 16 } * 1024 * 1024;
    if content_len > limit {
        return write_http_response(
            &mut stream,
            "413 Payload Too Large",
            "application/json",
            br#"{"ok":false,"error":"File exceeds the upload size limit"}"#,
        );
    }
    let mut body = vec![0u8; content_len];
    reader.read_exact(&mut body)?;

    if method == "OPTIONS" {
        return write_http_response(&mut stream, "204 No Content", "text/plain", &[]);
    }

    match (method, path) {
        ("GET", p) if !p.starts_with("/api/") => {
            if let Some((mime, bytes)) = load_static_web_asset(&web_dir, p) {
                write_http_response(&mut stream, "200 OK", mime, &bytes)
            } else {
                write_http_response(&mut stream, "404 Not Found", "text/plain", b"Not Found")
            }
        }
        ("GET", p) if p.starts_with("/api/mesh/") => match state.mesh_bytes(&p[10..]) {
            Some(bytes) => {
                write_http_response(&mut stream, "200 OK", "application/octet-stream", &bytes)
            }
            None => write_http_response(
                &mut stream,
                "404 Not Found",
                "text/plain",
                b"Unknown mesh revision",
            ),
        },
        ("POST", "/api/meshes") => {
            let paths = serde_json::from_slice::<Vec<String>>(&body).unwrap_or_default();
            if paths.is_empty() || paths.len() > 32 {
                return write_result(
                    &mut stream,
                    Err("Expected between 1 and 32 mesh revisions".into()),
                );
            }
            let mut output = Vec::new();
            for path in paths {
                if let Some(bytes) = state.mesh_bytes(&path) {
                    output.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                    output.extend_from_slice(&bytes);
                } else {
                    output.extend_from_slice(&0_u32.to_le_bytes());
                }
            }
            write_http_response(&mut stream, "200 OK", "application/octet-stream", &output)
        }
        ("POST", "/api/preview") => {
            let result = serde_json::from_slice::<Value>(&body)
                .map_err(|e| e.to_string())
                .and_then(|args| {
                    state.preview_geometry(
                        args["name"].as_str().unwrap_or(""),
                        args["arguments"].clone(),
                    )
                });
            match result {
                Ok(bytes) => {
                    write_http_response(&mut stream, "200 OK", "application/octet-stream", &bytes)
                }
                Err(error) => write_result(&mut stream, Err(error)),
            }
        }
        ("GET", path) if path.starts_with("/api/project-thumbnail/") => {
            match crate::projects::thumbnail(&path["/api/project-thumbnail/".len()..]) {
                Some(bytes) => write_http_response(&mut stream, "200 OK", "image/webp", &bytes),
                None => write_http_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain",
                    b"Thumbnail not found",
                ),
            }
        }
        ("GET" | "POST", "/api/projects") => {
            let result = if method == "GET" {
                crate::projects::request(&state, &json!({}))
            } else if !has_media_type(&headers, "application/json") {
                Err("Expected application/json".into())
            } else {
                serde_json::from_slice(&body)
                    .map_err(|e| e.to_string())
                    .and_then(|args| crate::projects::request(&state, &args))
            };
            write_result(&mut stream, result)
        }
        ("POST", "/api/import") => {
            if !has_media_type(&headers, "application/octet-stream") {
                return write_result(&mut stream, Err("Expected a binary file upload".into()));
            }
            let params = parse_query(query_str);
            let format = params.get("format").map(String::as_str).unwrap_or("");
            let result = if format == "json" || params.get("replace").is_some_and(|v| v == "true") {
                crate::projects::open_upload(
                    &state,
                    format,
                    &body,
                    params.get("discard").is_some_and(|v| v == "true"),
                )
            } else {
                state
                    .import_upload(format, &body)
                    .map(|out| json!({"text":out.text, "data":out.data}))
            };
            write_result(&mut stream, result)
        }
        ("GET", "/api/scene") => {
            let snap = state.viewport_snapshot_json();
            write_http_response(&mut stream, "200 OK", "application/json", snap.as_bytes())
        }
        ("GET", "/api/media-capabilities") => {
            let caps = serde_json::to_vec(&crate::tools::render_jobs::media_capabilities_json())
                .unwrap_or_default();
            write_http_response(&mut stream, "200 OK", "application/json", &caps)
        }
        ("GET", p) if p.starts_with("/api/renders/") => {
            let rest = &p["/api/renders/".len()..];
            let served = rest.split_once('/').and_then(|(render_id, artifact)| {
                let decoded = url_decode(artifact);
                state.render_artifact(render_id, &decoded)
            });
            match served {
                Some((mime, bytes)) => write_http_response(&mut stream, "200 OK", mime, &bytes),
                None => write_http_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain",
                    b"Render artifact not found",
                ),
            }
        }
        ("GET", "/api/tools") => {
            let defs = serde_json::to_string(&mcp_tool_definitions()).unwrap_or_default();
            write_http_response(&mut stream, "200 OK", "application/json", defs.as_bytes())
        }
        ("POST", "/api/tool") => {
            let req_json: Value = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(e) => {
                    let err = json!({ "ok": false, "error": format!("Invalid JSON: {}", e) });
                    return write_http_response(
                        &mut stream,
                        "400 Bad Request",
                        "application/json",
                        err.to_string().as_bytes(),
                    );
                }
            };
            let tool_name = req_json.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = req_json
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            match state.execute_tool(tool_name, args) {
                Ok(out) => {
                    let mut resp = json!({
                        "ok": true,
                        "text": out.text,
                        "data": out.data,
                    });
                    if let Some(png) = out.image_png {
                        resp["image_base64"] = json!(encode_base64(&png));
                    }
                    write_http_response(
                        &mut stream,
                        "200 OK",
                        "application/json",
                        resp.to_string().as_bytes(),
                    )
                }
                Err(e) => {
                    let resp = json!({ "ok": false, "error": e });
                    write_http_response(
                        &mut stream,
                        "400 Bad Request",
                        "application/json",
                        resp.to_string().as_bytes(),
                    )
                }
            }
        }
        ("POST", "/api/render.png") => {
            let args = serde_json::from_slice(&body).map_err(|err| err.to_string());
            write_render(&mut stream, &state, args)
        }
        ("GET", "/api/render.png") => {
            let params = parse_query(query_str);
            if params.contains_key("engine") {
                let args = render_query(&params);
                return write_render(&mut stream, &state, args);
            }
            let mut opts = RenderOptions::default();
            if let Some(v) = params.get("view") {
                opts.view = match v.as_str() {
                    "camera" => CameraView::Camera,
                    "perspective" => CameraView::Perspective,
                    "front" => CameraView::Front,
                    "back" => CameraView::Back,
                    "right" => CameraView::Right,
                    "left" => CameraView::Left,
                    "top" => CameraView::Top,
                    "bottom" => CameraView::Bottom,
                    "iso" => CameraView::Iso,
                    _ => CameraView::Quad,
                };
            }
            if let Some(s) = params.get("shading") {
                opts.shading = match s.as_str() {
                    "solid" => ShadingMode::Solid,
                    "wireframe" => ShadingMode::Wireframe,
                    _ => ShadingMode::SolidWireframe,
                };
            }
            if let Some(w) = params.get("width").and_then(|x| x.parse().ok()) {
                opts.width = w;
            }
            if let Some(h) = params.get("height").and_then(|x| x.parse().ok()) {
                opts.height = h;
            }
            let png = {
                let scene = state.scene.lock().unwrap();
                render_scene_png_checked(&scene, &opts)
            };
            match png {
                Ok(bytes) => write_http_response(&mut stream, "200 OK", "image/png", &bytes),
                Err(e) => write_http_response(
                    &mut stream,
                    "500 Internal Server Error",
                    "text/plain",
                    e.as_bytes(),
                ),
            }
        }
        ("GET", "/api/export.glb") => {
            let bytes = {
                let scene = state.scene.lock().unwrap();
                export_glb_bytes(&scene)
            };
            match bytes {
                Ok(b) => write_http_response_with_disposition(
                    &mut stream,
                    "200 OK",
                    "model/gltf-binary",
                    "attachment; filename=\"model.glb\"",
                    &b,
                ),
                Err(e) => write_http_response(
                    &mut stream,
                    "500 Internal Server Error",
                    "text/plain",
                    e.as_bytes(),
                ),
            }
        }
        ("GET", "/api/export.json") => {
            let data = state.scene.lock().unwrap().data.clone();
            match serde_json::to_vec(&data) {
                Ok(bytes) => write_http_response(&mut stream, "200 OK", "application/json", &bytes),
                Err(error) => write_result(&mut stream, Err(error.to_string())),
            }
        }
        ("GET", "/api/export.obj") => {
            let txt = {
                let scene = state.scene.lock().unwrap();
                export_obj_string_checked(&scene)
            };
            match txt {
                Ok(t) => write_http_response_with_disposition(
                    &mut stream,
                    "200 OK",
                    "text/plain; charset=utf-8",
                    "attachment; filename=\"model.obj\"",
                    t.as_bytes(),
                ),
                Err(e) => write_http_response(
                    &mut stream,
                    "500 Internal Server Error",
                    "text/plain",
                    e.as_bytes(),
                ),
            }
        }
        _ => write_http_response(&mut stream, "404 Not Found", "text/plain", b"Not Found"),
    }
}

fn write_render(
    stream: &mut TcpStream,
    state: &EngineState,
    args: Result<Value, String>,
) -> std::io::Result<()> {
    let result = args.and_then(|args| {
        let mut snapshot = meteor::scene::Scene::new();
        snapshot.data = state.scene.lock().unwrap().data.clone();
        crate::tools::output::render_request(&snapshot, &args)
    });
    match result {
        Ok((_, png, metadata)) => {
            use meteor::renderer::PathTraceBackend;
            let backend = match metadata.backend {
                Some(PathTraceBackend::Gpu) => "gpu",
                Some(_) => "cpu",
                None => "raster",
            };
            let fallback: String = metadata
                .fallback
                .unwrap_or_default()
                .chars()
                .map(|c| {
                    if c.is_ascii_graphic() || c == ' ' {
                        c
                    } else {
                        ' '
                    }
                })
                .take(512)
                .collect();
            let mut timings = format!(
                "scene;dur={:.3}, png;dur={:.3}",
                metadata.preparation_ms, metadata.png_ms
            );
            let mut adapter = String::new();
            if let Some(gpu) = metadata.gpu_timings {
                adapter = gpu
                    .adapter
                    .chars()
                    .filter(|c| c.is_ascii_graphic() || *c == ' ')
                    .take(128)
                    .collect();
                timings.push_str(&format!(
                    ", pack;dur={:.3}, gpu_wait;dur={:.3}",
                    gpu.pack_ms, gpu.wait_ms
                ));
                for (name, value) in [
                    ("trace", gpu.trace_ms),
                    ("denoise", gpu.filter_ms),
                    ("finish", gpu.finish_ms),
                ] {
                    if let Some(value) = value {
                        timings.push_str(&format!(", {name};dur={value:.3}"));
                    }
                }
            }
            let eff_samples = metadata
                .effective_samples
                .map(|v| v.to_string())
                .unwrap_or_default();
            let motion_steps = metadata
                .motion_time_samples
                .map(|v| v.to_string())
                .unwrap_or_default();
            let fog_limited = if metadata.fog_step_limited {
                "true"
            } else {
                "false"
            };
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Meteor-Render-Backend: {backend}\r\nX-Meteor-Render-Fallback: {fallback}\r\nX-Meteor-Render-Adapter: {adapter}\r\nX-Meteor-Effective-Samples: {eff_samples}\r\nX-Meteor-Motion-Time-Samples: {motion_steps}\r\nX-Meteor-Fog-Step-Limited: {fog_limited}\r\nServer-Timing: {timings}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Expose-Headers: X-Meteor-Render-Backend, X-Meteor-Render-Fallback, X-Meteor-Render-Adapter, X-Meteor-Effective-Samples, X-Meteor-Motion-Time-Samples, X-Meteor-Fog-Step-Limited, Server-Timing\r\nConnection: close\r\n\r\n", png.len())?;
            stream.write_all(&png)?;
            stream.flush()
        }
        Err(error) => write_result(stream, Err(error)),
    }
}

fn render_query(params: &HashMap<String, String>) -> Result<Value, String> {
    let mut args = serde_json::Map::new();
    for (key, value) in params {
        let parsed = match key.as_str() {
            "engine" | "view" | "shading" | "backend" => json!(value),
            "denoise" => json!(value
                .parse::<bool>()
                .map_err(|_| "denoise must be true or false")?),
            "width" | "height" | "samples" | "max_bounces" | "seed" => {
                json!(value
                    .parse::<u32>()
                    .map_err(|_| format!("{key} must be an unsigned integer"))?)
            }
            _ => continue,
        };
        args.insert(key.clone(), parsed);
    }
    Ok(Value::Object(args))
}

fn has_media_type(headers: &HashMap<String, String>, expected: &str) -> bool {
    headers
        .get("content-type")
        .and_then(|v| v.split(';').next())
        .map(str::trim)
        .is_some_and(|mt| mt.eq_ignore_ascii_case(expected))
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| -> Option<u8> {
                    match b {
                        b'0'..=b'9' => Some(b - b'0'),
                        b'a'..=b'f' => Some(b - b'a' + 10),
                        b'A'..=b'F' => Some(b - b'A' + 10),
                        _ => None,
                    }
                };
                if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(url_decode(k), url_decode(v));
        }
    }
    map
}

fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n\r\n",
        status,
        content_type,
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn write_http_response_with_disposition(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    disposition: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Disposition: {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        status,
        content_type,
        disposition,
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn handle_websocket(
    mut stream: TcpStream,
    mut reader: BufReader<TcpStream>,
    ws_key: &str,
    binary: bool,
    state: Arc<EngineState>,
) -> std::io::Result<()> {
    const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let mut key_concat = String::with_capacity(ws_key.len() + WS_GUID.len());
    key_concat.push_str(ws_key.trim());
    key_concat.push_str(WS_GUID);
    let accept = encode_base64(&sha1(key_concat.as_bytes()));

    let handshake = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept
    );
    stream.write_all(handshake.as_bytes())?;
    stream.flush()?;

    let (tx, rx) = mpsc::channel::<String>();
    let initial = state.register_ws(tx, binary);
    let write_stream = Arc::new(std::sync::Mutex::new(stream));
    let writer_handle = Arc::clone(&write_stream);

    // Writer thread pushes scene updates to client under mutex so Pongs never interleave mid-frame
    thread::spawn(move || {
        if let Ok(mut guard) = writer_handle.lock() {
            if write_ws_frame(&mut guard, 0x1, initial.as_bytes()).is_err() {
                return;
            }
        }
        while let Ok(msg) = rx.recv() {
            let ok = writer_handle
                .lock()
                .ok()
                .and_then(|mut guard| write_ws_frame(&mut guard, 0x1, msg.as_bytes()).ok())
                .is_some();
            if !ok {
                break;
            }
        }
    });

    // Reader loop processes client pings / tool requests
    while let Ok(Some((opcode, payload))) = read_ws_frame(&mut reader) {
        match opcode {
            0x8 => break, // Close
            0x9 => {
                if let Ok(mut guard) = write_stream.lock() {
                    let _ = write_ws_frame(&mut guard, 0xA, &payload);
                }
            }
            0x1 => {
                if let Ok(msg) = serde_json::from_slice::<Value>(&payload) {
                    if msg.get("type").and_then(|v| v.as_str()) == Some("tool_call") {
                        let name = msg.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let args = msg.get("arguments").cloned().unwrap_or_else(|| json!({}));
                        let _ = state.execute_tool(name, args);
                    }
                }
            }
            _ => {}
        }
    }

    Ok(())
}

fn write_ws_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let len = payload.len();
    let mut frame = Vec::with_capacity(10 + len);
    frame.push(0x80 | (opcode & 0x0F));
    if len < 126 {
        frame.push(len as u8);
    } else if len <= 65535 {
        frame.push(126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)?;
    stream.flush()
}

fn read_ws_frame<R: Read>(r: &mut R) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut hdr = [0u8; 2];
    if r.read_exact(&mut hdr).is_err() {
        return Ok(None);
    }
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7F) as u64;
    if len == 126 {
        let mut b = [0u8; 2];
        r.read_exact(&mut b)?;
        len = u16::from_be_bytes(b) as u64;
    } else if len == 127 {
        let mut b = [0u8; 8];
        r.read_exact(&mut b)?;
        len = u64::from_be_bytes(b);
    }
    if len > 32 * 1024 * 1024 {
        return Ok(None);
    }
    let mut mask = [0u8; 4];
    if masked {
        r.read_exact(&mut mask)?;
    }
    let mut payload = vec![0u8; len as usize];
    if !payload.is_empty() {
        r.read_exact(&mut payload)?;
    }
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    Ok(Some((opcode, payload)))
}

fn write_result(stream: &mut TcpStream, result: Result<Value, String>) -> std::io::Result<()> {
    let (status, body) = match result {
        Ok(data) => ("200 OK", json!({"ok": true, "data": data})),
        Err(error) => ("400 Bad Request", json!({"ok": false, "error": error})),
    };
    write_http_response(
        stream,
        status,
        "application/json",
        body.to_string().as_bytes(),
    )
}
