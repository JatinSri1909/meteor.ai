use crate::tools::EngineState;
use meteor::scene::{Scene, SceneData};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

pub(crate) struct Library {
    active: Option<String>,
    saved_revision: u64,
    recovery_revision: Option<u64>,
    recent: Vec<String>,
}

impl Default for Library {
    fn default() -> Self {
        let recent = fs::read(root().join(".recent.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            active: None,
            saved_revision: 0,
            recovery_revision: None,
            recent,
        }
    }
}

fn root() -> PathBuf {
    std::env::var_os("METEOR_PROJECT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("projects"))
}

fn name(args: &Value) -> Result<&str, String> {
    let name = args["name"].as_str().unwrap_or("").trim();
    if name.is_empty()
        || name.len() > 80
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-' || c == '_')
        || matches!(
            name.to_ascii_uppercase().as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    {
        return Err(
            "Use 1?80 letters, digits, spaces, hyphens or underscores for the project name.".into(),
        );
    }
    Ok(name)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    fs::rename(temp, path).map_err(|e| e.to_string())
}

fn save(path: &Path, data: &SceneData) -> Result<(), String> {
    let bytes = serde_json::to_vec(data).map_err(|e| e.to_string())?;
    atomic_write(path, &bytes)
}

pub(crate) fn request(state: &EngineState, args: &Value) -> Result<Value, String> {
    let mut library = state.projects.lock().unwrap();
    let dir = root();
    let recovery = dir.join(".recovery.json");
    let op = args["action"].as_str().unwrap_or("list");
    let mut replaced = false;
    let mut scene = state.scene.lock().unwrap();
    let revision = state.revision.load(Ordering::Relaxed);
    if matches!(op, "new" | "open" | "recover")
        && !scene.data.objects.is_empty()
        && revision != library.saved_revision
        && args["discard"] != true
    {
        return Err("Save the current project or confirm that you want to discard it.".into());
    }

    match op {
        "list" => {}
        "new" | "save_as" | "save" => {
            let label = if op == "save" {
                library
                    .active
                    .as_deref()
                    .ok_or("Choose Save As to name this project")?
            } else {
                name(args)?
            }
            .to_owned();
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let file = dir.join(format!("{label}.json"));
            if op != "save" && file.exists() {
                return Err("A project with that name already exists".into());
            }
            if op == "new" {
                let empty = Scene::new();
                save(&file, &empty.data)?;
                *scene = empty;
                replaced = true;
            } else {
                let thumbnail = args
                    .get("thumbnail")
                    .map(|value| {
                        let bytes: Vec<u8> =
                            serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
                        if bytes.len() > 512 * 1024
                            || !bytes.starts_with(b"RIFF")
                            || bytes.get(8..12) != Some(b"WEBP")
                        {
                            return Err("Invalid project thumbnail".to_owned());
                        }
                        Ok(bytes)
                    })
                    .transpose()?;
                save(&file, &scene.data)?;
                if let Some(bytes) = thumbnail {
                    if let Err(error) = atomic_write(&file.with_extension("webp"), &bytes) {
                        eprintln!("Could not write project thumbnail: {error}");
                    }
                }
            }
            library.active = Some(label);
            library.saved_revision = revision;
        }
        "open" | "recover" => {
            let label = if op == "open" {
                Some(name(args)?.to_owned())
            } else {
                None
            };
            let path = label
                .as_ref()
                .map_or_else(|| recovery.clone(), |n| dir.join(format!("{n}.json")));
            let bytes = fs::read(path).map_err(|e| e.to_string())?;
            let data = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            *scene = Scene::new();
            scene.data = data;
            library.active = label;
            if op == "recover" {
                state.mark_changed();
            } else {
                library.saved_revision = revision;
            }
            replaced = true;
        }
        "rename" | "delete" => {
            let previous = name(args)?;
            let path = dir.join(format!("{previous}.json"));
            if op == "delete" {
                if args["confirmed"] != true
                    || library
                        .active
                        .as_deref()
                        .is_some_and(|active| active.eq_ignore_ascii_case(previous))
                {
                    return Err(
                        "Open another project before deleting and confirm the removal.".into(),
                    );
                }
                fs::remove_file(&path).map_err(|e| e.to_string())?;
                let _ = fs::remove_file(path.with_extension("webp"));
                library.recent.retain(|n| n != previous);
            } else {
                let next = name(&json!({"name": args["new_name"]}))?.to_owned();
                let target = dir.join(format!("{next}.json"));
                if target.exists() {
                    return Err("A project with that name already exists".into());
                }
                fs::rename(&path, &target).map_err(|e| e.to_string())?;
                let _ = fs::rename(path.with_extension("webp"), target.with_extension("webp"));
                if library
                    .active
                    .as_deref()
                    .is_some_and(|active| active.eq_ignore_ascii_case(previous))
                {
                    library.active = Some(next.clone());
                }
                for entry in &mut library.recent {
                    if entry == previous {
                        *entry = next.clone();
                    }
                }
            }
        }
        "duplicate" => {
            let original = name(args)?;
            let next = name(&json!({"name": args["new_name"]}))?.to_owned();
            let source = dir.join(format!("{original}.json"));
            let target = dir.join(format!("{next}.json"));
            if target.exists() {
                return Err("A project with that name already exists".into());
            }
            let bytes = fs::read(&source).map_err(|e| e.to_string())?;
            atomic_write(&target, &bytes)?;
            if let Ok(image) = fs::read(source.with_extension("webp")) {
                let _ = atomic_write(&target.with_extension("webp"), &image);
            }
        }
        "autosave" => {
            if revision != library.saved_revision && library.recovery_revision != Some(revision) {
                fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                save(&recovery, &scene.data)?;
                library.recovery_revision = Some(revision);
            }
        }
        _ => return Err("Unknown project action".into()),
    }

    if matches!(op, "new" | "open" | "save" | "save_as") {
        if let Some(active) = library.active.clone() {
            library.recent.retain(|entry| entry != &active);
            library.recent.insert(0, active);
            library.recent.truncate(10);
        }
        // Keep a recovery from another session available until it is explicitly recovered.
        if library.recovery_revision.is_some() {
            let _ = fs::remove_file(&recovery);
            library.recovery_revision = None;
        }
    }
    if matches!(
        op,
        "new" | "open" | "save" | "save_as" | "rename" | "delete"
    ) {
        if let Ok(bytes) = serde_json::to_vec(&library.recent) {
            let _ = atomic_write(&dir.join(".recent.json"), &bytes);
        }
    }
    let has_scene = !scene.data.objects.is_empty();
    let dirty = state.revision.load(Ordering::Relaxed) != library.saved_revision;
    drop(scene);
    if replaced {
        state.log.lock().unwrap().clear();
        state.broadcast_scene();
    }
    let mut names = Vec::new();
    if dir.exists() {
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                    if !stem.starts_with('.') {
                        names.push(stem.to_owned());
                    }
                }
            }
        }
        names.sort_unstable_by_key(|name| name.to_ascii_lowercase());
        library.recent.retain(|name| names.contains(name));
    }
    let metadata: Vec<_> = names
        .iter()
        .map(|name| {
            let path = dir.join(format!("{name}.json"));
            let modified = |file: &Path| {
                fs::metadata(file)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|time| time.as_millis() as u64)
            };
            let thumbnail = modified(&path.with_extension("webp")).map(|stamp| {
                let encoded: String = name
                    .as_bytes()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                format!("/api/project-thumbnail/{encoded}?v={stamp}")
            });
            json!({"name": name, "modified": modified(&path), "thumbnail":thumbnail})
        })
        .collect();
    Ok(
        json!({"active": library.active, "projects": names, "metadata": metadata, "recent": library.recent,
        "recovery": recovery.exists(), "dirty": dirty, "has_scene": has_scene}),
    )
}

pub(crate) fn open_upload(
    state: &EngineState,
    format: &str,
    bytes: &[u8],
    discard: bool,
) -> Result<Value, String> {
    let revision = state.revision.load(Ordering::Relaxed);
    let mut opened = Scene::new();
    opened.disable_history();
    let text = if format == "json"
        && bytes.iter().copied().find(|b| !b.is_ascii_whitespace()) == Some(b'[')
    {
        opened.data = crate::replay_for_editor(
            std::str::from_utf8(bytes).map_err(|e| e.to_string())?,
            false,
        )?;
        "Opened modeling recipe".to_owned()
    } else {
        crate::tools::output::import_bytes(&mut opened, format, bytes)?.text
    };
    let mut library = state.projects.lock().unwrap();
    let mut scene = state.scene.lock().unwrap();
    if revision != state.revision.load(Ordering::Relaxed)
        || (!discard && revision != library.saved_revision)
    {
        return Err(
            "The current project has unsaved changes. Save it before opening another file.".into(),
        );
    }
    *scene = Scene::new();
    scene.data = opened.data;
    library.active = None;
    state.mark_changed();
    drop(scene);
    state.log.lock().unwrap().clear();
    state.broadcast_scene();
    Ok(json!({"text":text}))
}

pub(crate) fn thumbnail(encoded: &str) -> Option<Vec<u8>> {
    if encoded.len() > 200 || encoded.len() % 2 != 0 {
        return None;
    }
    let bytes: Vec<_> = encoded
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect::<Option<_>>()?;
    let args = json!({"name": String::from_utf8(bytes).ok()?});
    let label = name(&args).ok()?;
    let dir = root();
    if !dir.join(format!("{label}.json")).is_file() {
        return None;
    }
    fs::read(dir.join(format!("{label}.webp"))).ok()
}
