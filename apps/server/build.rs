use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn collect_files(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files(&path, root, out);
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                let web_path = rel.to_string_lossy().replace('\\', "/");
                out.push((web_path, path));
            }
        }
    }
}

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

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let web_dir = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .unwrap()
        .join("web");

    println!("cargo:rerun-if-changed={}", web_dir.display());

    let mut files = Vec::new();
    collect_files(&web_dir, &web_dir, &mut files);

    let mut code = String::from(
        "pub fn embedded_web_asset(path: &str) -> Option<(&'static str, &'static [u8])> {\n    match path {\n",
    );

    for (rel, abs) in &files {
        println!("cargo:rerun-if-changed={}", abs.display());
        let abs_str = abs.canonicalize().unwrap_or_else(|_| abs.clone());
        let lit_path = abs_str.to_string_lossy().replace('\\', "/");
        let mime = content_type_for(rel);
        code.push_str(&format!(
            "        {:?} => Some(({:?}, include_bytes!({:?}))),\n",
            rel, mime, lit_path
        ));
    }

    code.push_str("        _ => None,\n    }\n}\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::write(out_dir.join("embedded_web.rs"), code).unwrap();
}
