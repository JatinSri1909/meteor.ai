use super::*;

use rec::{Input, Model};
use reconstruction as rec;
use std::sync::atomic::Ordering;
use std::sync::Arc;
type Shared = Arc<Mutex<Session>>;
pub(super) const TOOLS: [&str; 8] = [
    "reference_ops",
    "reference_analyze",
    "reconstruct_model",
    "compare_reference",
    "refine_model",
    "refine_texture",
    "reconstruction_status",
    "reconstruction_control",
];

pub(super) fn register(out: &mut Vec<Value>) {
    let string = json!({"type":"string"});
    let number = json!({"type":"number"});
    let boolean = json!({"type":"boolean"});
    let index = json!({"type":"integer","minimum":0});
    let quality = json!({"type":"string","enum":["draft","balanced","high"]});
    let views = json!({"type":"string","enum":["front","right","back","left","top","bottom","custom","auto"]});
    let align = json!({"features":{"type":"object","additionalProperties":{"type":"array","minItems":2,"maxItems":2,"items":number}},"landmarks":{"type":"array","items":{"type":"array","minItems":5,"maxItems":5,"items":number}},"strokes":{"type":"array","maxItems":4096,"items":{"type":"array","minItems":3,"maxItems":3,"items":number}},"view":views,"angle":number,"elevation":number,"zoom":number,"holdout":boolean,"threshold":{"type":"integer","minimum":0,"maximum":255},"crop":{"type":"array","items":index,"minItems":4,"maxItems":4},"offset":{"type":"array","items":number,"minItems":2,"maxItems":2}});
    for (name,description,props,required) in [
 ("reference_ops","Add a PNG/JPEG by path or base64. Crop [x,y,width,height], offset [x,y] in frame fractions. Update or remove by zero-based index. Save/load a local session by name.",{
 let mut p=json!({"operation":{"type":"string","enum":["add","update","remove","clear","save","load"]},"path":string,"base64":string,"index":index,"name":string});
 p.as_object_mut().unwrap().extend(align.as_object().unwrap().clone());p},vec!["operation"]),
 ("reference_analyze","Inspect foreground bounds, alignment and view coverage.",json!({}),vec![]),
 ("reconstruct_model","Create a visual hull or start from an existing static mesh object. Defaults to automatic fitting and texture baking. Budget counts faces.",json!({"quality":quality,"object":string,"adaptive":boolean,"rounded":boolean,"budget":index,"iterations":index,"texture":boolean,"estimate":boolean,"background":boolean}),vec![]),
 ("compare_reference","Render one diagnostic view of the preview or named mesh. Reports silhouette and color error.",json!({"index":index,"object":string,"pass":{"type":"string","enum":["reference","color","error","color_error","overlay","normal","depth","silhouette","uv","object_id","albedo"]},"save_path":string}),vec![]),
 ("refine_model","Continue fitting the current preview or a named static mesh.",json!({"object":string,"iterations":index,"estimate":boolean,"background":boolean,"texture":boolean,"quality":quality}),vec![]),
 ("refine_texture","Reproject visible colors on the preview mesh.",json!({"quality":quality,"estimate":boolean,"background":boolean}),vec![]),
 ("reconstruction_status","Read job state, scores and progress.",json!({}),vec![]),
 ("reconstruction_control","Control a job, restore the pre-run checkpoint or accept a new mesh at the origin.",json!({"operation":{"type":"string","enum":["pause","resume","cancel","accept","restore"]},"height":number,"name":string}),vec!["operation"])
 ]{out.push(json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":props,"required":required}}))}
}

#[derive(Default, Serialize, Deserialize, Clone)]
struct Snapshot {
    inputs: Vec<Input>,
    model: Option<Model>,
    quality: String,
    #[serde(default)]
    slots: Vec<String>,
    #[serde(default)]
    scores: Value,
    #[serde(default)]
    initial: Value,
    #[serde(default)]
    feature_rmse: Option<f32>,
}
#[derive(Default)]
pub(super) struct Session {
    current: Snapshot,
    previous: Option<Snapshot>,
    running: bool,
    paused: bool,
    cancel: bool,
    phase: String,
    iteration: usize,
    limit: usize,
    error: Option<String>,
    revision: u64,
}
fn status(s: &Session) -> ToolOutput {
    let m = s.current.model.as_ref();
    ToolOutput::ok(
        "Reference modeling",
        json!({"phase":s.phase,"running":s.running,"paused":s.paused,"error":s.error,"iteration":s.iteration,"limit":s.limit,"scores":s.current.scores,"initial":s.current.initial,"feature_rmse":s.current.feature_rmse,"views":s.current.inputs.iter().map(|v|json!({"features":v.features,"landmarks":v.landmarks,"strokes":v.strokes,"view":v.view,"angle":v.angle,"elevation":v.elevation,"holdout":v.holdout,"zoom":v.zoom,"offset":v.offset,"crop":v.crop,"threshold":v.threshold})).collect::<Vec<_>>(),"faces":m.map(|m|m.mesh.faces.iter().flatten().count()),"uncovered_faces":m.filter(|m|m.atlas.is_some()).map(|m|m.missing),"quality":s.current.quality,"checkpoint":s.previous.is_some()}),
        false,
    )
}
fn number(a: &Value, k: &str, default: usize) -> usize {
    a[k].as_u64().map(|x| x as usize).unwrap_or(default)
}
fn quality(q: &str) -> Result<(usize, usize, usize, usize), String> {
    match q {
        "draft" | "" => Ok((64, 256, 25, 1024)),
        "balanced" => Ok((128, 512, 100, 2048)),
        "high" => Ok((256, 1024, 300, 4096)),
        _ => Err("Unknown quality".into()),
    }
}
fn decode(s: &str) -> Result<Vec<u8>, String> {
    let trimmed = s.trim();
    let payload = if let Some(idx) = trimmed.find(";base64,") {
        if trimmed[..idx].starts_with("data:") {
            &trimmed[idx + ";base64,".len()..]
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    let mut out = Vec::new();
    let mut bits = 0;
    let mut value = 0u32;
    for c in payload.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        let digit = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return Err("Invalid base64".into()),
        };
        value = (value << 6) | digit as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((value >> bits) as u8)
        }
    }
    Ok(out)
}
fn input(a: &Value) -> Result<Input, String> {
    let bytes = if let Some(path) = a["path"].as_str() {
        std::fs::read(path).map_err(|e| e.to_string())?
    } else {
        decode(a["base64"].as_str().ok_or("Expected path or base64")?)?
    };
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let im = reader.decode().map_err(|e| e.to_string())?.to_rgba8();
    let mut v = Input {
        view: "front".into(),
        angle: 0.,
        elevation: 0.,
        zoom: None,
        offset: [0.; 2],
        crop: None,
        threshold: None,
        holdout: false,
        strokes: vec![],
        landmarks: vec![],
        features: Default::default(),
        image: im.into(),
    };
    update(&mut v, a)?;
    Ok(v)
}
fn update(v: &mut Input, a: &Value) -> Result<(), String> {
    macro_rules! field {
        ($k:ident) => {
            if let Some(val) = a.get(stringify!($k)) {
                v.$k = serde_json::from_value(val.clone()).map_err(|e| e.to_string())?;
            }
        };
    }
    field!(view);
    field!(angle);
    field!(elevation);
    field!(offset);
    field!(zoom);
    field!(threshold);
    field!(crop);
    field!(holdout);
    field!(strokes);
    field!(landmarks);
    field!(features);
    rec::prepare(std::slice::from_ref(v), 128)?;
    Ok(())
}
fn snapshot_path(a: &Value) -> Result<std::path::PathBuf, String> {
    let name = a["name"].as_str().unwrap_or("default");
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err("Use letters, digits, '-' or '_' for session name".into());
    }
    Ok(std::env::var_os("METEOR_PROJECT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "projects".into())
        .join("references")
        .join(format!("{name}.json")))
}
fn manage(s: &mut Session, a: &Value, revision: u64) -> Result<ToolOutput, String> {
    let i = number(a, "index", usize::MAX);
    let mut next = s.current.clone();
    match a["operation"].as_str().unwrap_or("") {
        "add" => {
            if next.inputs.len() >= 16 {
                return Err("Maximum 16 views".into());
            }
            next.inputs.push(input(a)?);
        }
        "update" => update(next.inputs.get_mut(i).ok_or("Missing reference")?, a)?,
        "remove" if i < next.inputs.len() => {
            next.inputs.remove(i);
        }
        "clear" => {
            *s = Session::default();
            return Ok(status(s));
        }
        "save" => {
            let path = snapshot_path(a)?;
            std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            let tmp = path.with_extension("tmp");
            let mut w =
                std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(|e| e.to_string())?);
            serde_json::to_writer(&mut w, &next).map_err(|e| e.to_string())?;
            std::io::Write::flush(&mut w).map_err(|e| e.to_string())?;
            drop(w);
            std::fs::rename(tmp, path).map_err(|e| e.to_string())?;
            return Ok(status(s));
        }
        "load" => {
            let data = std::fs::read(snapshot_path(a)?).map_err(|e| e.to_string())?;
            next = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            quality(&next.quality)?;
            if !next.inputs.is_empty() {
                rec::prepare(&next.inputs, 128)?;
            }
            if let Some(m) = &next.model {
                m.mesh.validate().map_err(|e| e.join(", "))?;
                if let Some(tex) = &m.atlas {
                    if tex.width == 0
                        || tex.height == 0
                        || tex.width > 4096
                        || tex.height > 4096
                        || tex.rgba.len() != tex.width as usize * tex.height as usize * 4
                    {
                        return Err("Invalid texture in reference session".into());
                    }
                }
            }
        }
        _ => return Err("Unknown reference operation or index".into()),
    }
    if a["operation"] != "load" {
        next.model = None;
        next.initial = Value::Null;
        next.feature_rmse = None;
        next.scores = Value::Null;
        next.slots.clear();
    }
    *s = Session {
        phase: if next.model.is_some() {
            "ready".into()
        } else {
            "".into()
        },
        current: next,
        revision,
        ..Default::default()
    };
    Ok(status(s))
}
fn control(state: &EngineState, s: &mut Session, a: &Value) -> Result<ToolOutput, String> {
    match a["operation"].as_str().unwrap_or("") {
        "pause" if s.running => s.paused = true,
        "resume" if s.running => s.paused = false,
        "cancel" if s.running => {
            s.cancel = true;
            s.paused = false
        }
        "restore" if !s.running => {
            s.current = s.previous.take().ok_or("No checkpoint")?;
            s.phase = "restored".into();
            s.error = None;
        }
        "accept" if !s.running => {
            let model = s.current.model.as_ref().ok_or("No preview")?;
            let mut scene = state.scene.lock().unwrap();
            if s.revision != state.model_revision.load(Ordering::Relaxed) {
                return Err(
                    "Scene changed. Refit or reload the saved session before accepting".into(),
                );
            }
            let height = if let Some(h) = a["height"].as_f64() {
                h as f32
            } else {
                2.
            };
            let texture = model.atlas.as_ref().map(|tex| ProceduralTexture::Image {
                width: tex.width,
                height: tex.height,
                rgba: Arc::from(tex.rgba.as_slice()),
            });
            let name = scene.accept_reconstruction(
                a["name"].as_str().unwrap_or("Reconstruction"),
                model.mesh.clone(),
                height,
                texture,
                s.current.slots.clone(),
            )?;
            state.mark_changed();
            s.phase = "accepted".into();
            return Ok(ToolOutput::ok(
                format!("Created {name}"),
                json!({"object":name}),
                true,
            ));
        }
        _ => return Err("That control is unavailable in the current state".into()),
    }
    Ok(status(s))
}

fn poll(shared: &Shared) -> Result<(), String> {
    loop {
        {
            let s = shared.lock().unwrap();
            if s.cancel {
                return Err("Cancelled".into());
            }
            if !s.paused {
                return Ok(());
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(60))
    }
}
fn run(
    shared: &Shared,
    mut snapshot: Snapshot,
    a: Value,
    texture_only: bool,
) -> Result<(), String> {
    let (grid, n, limit, atlas) = quality(&snapshot.quality)?;
    let views = rec::prepare(&snapshot.inputs, n)?;
    let check = || poll(shared);
    let budget = number(&a, "budget", 200_000);
    let from_hull = snapshot.model.is_none();
    let mut model = match snapshot.model.take() {
        Some(m) => m,
        None => rec::hull(&views, grid, budget, a["rounded"] == true, &check)?,
    };
    if a.get("budget").is_some() && model.mesh.stats().faces > budget {
        return Err("Starting mesh exceeds budget".into());
    }
    let iterations = if texture_only {
        0
    } else {
        number(&a, "iterations", limit).min(300)
    };
    let mut first = true;
    rec::refine(&mut model, &views, iterations, |i, m, eval| {
        check()?;
        let mut s = shared.lock().unwrap();
        s.phase = "fitting".into();
        s.iteration = i;
        s.current.scores = json!(eval.scores);
        s.current.feature_rmse = eval.feature_rmse;
        if first {
            s.current.initial = s.current.scores.clone();
            first = false;
        }
        s.current.model = Some(m.clone());
        Ok(())
    })?;
    check()?;
    if from_hull && iterations >= 8 && a["adaptive"] != false {
        shared.lock().unwrap().phase = "detailing".into();
        rec::adaptive_detail(&mut model, &views, budget, &check)?;
    }
    let evaluation = rec::evaluate(&model.mesh, &views);
    {
        let mut s = shared.lock().unwrap();
        s.current.scores = json!(evaluation.scores);
        s.current.feature_rmse = evaluation.feature_rmse;
        if first {
            s.current.initial = s.current.scores.clone()
        }
        s.current.model = Some(model.clone());
        s.phase = "projecting".into();
    }
    if texture_only || a["texture"] != false {
        let source = rec::prepare(&snapshot.inputs, (n * 2).min(1024))?;
        rec::bake(&mut model, &source, atlas, a["estimate"] == true, &check)?;
    }
    check()?;
    shared.lock().unwrap().current.model = Some(model);
    Ok(())
}
fn execute_job(
    shared: Shared,
    snapshot: Snapshot,
    a: Value,
    texture_only: bool,
) -> Result<ToolOutput, String> {
    let result = run(&shared, snapshot, a, texture_only);
    let mut s = shared.lock().unwrap();
    s.running = false;
    s.paused = false;
    if s.cancel || result.is_err() {
        s.current = s.previous.take().unwrap_or_default();
        if s.cancel {
            s.phase = "cancelled".into();
            return Ok(status(&s));
        }
        s.phase = "failed".into();
        s.error = result.err();
        return Err(s.error.clone().unwrap());
    }
    s.phase = "ready".into();
    Ok(status(&s))
}

pub(super) fn execute(state: &EngineState, name: &str, a: Value) -> Result<ToolOutput, String> {
    let shared = state.references.clone();
    let mut s = shared.lock().unwrap();
    if name == "reconstruction_status" {
        return Ok(status(&s));
    }
    if name == "reconstruction_control" {
        return control(state, &mut s, &a);
    }
    if s.running && !matches!(name, "compare_reference" | "reference_analyze") {
        return Err("A reconstruction is running".into());
    }
    let revision = state.model_revision.load(Ordering::Relaxed);
    if name == "reference_ops" {
        return manage(&mut s, &a, revision);
    }
    let mut snapshot = s.current.clone();
    if let Some(q) = a["quality"].as_str() {
        snapshot.quality = q.into()
    }
    let (_, n, limit, _) = quality(&snapshot.quality)?;
    if snapshot.inputs.is_empty() {
        return Err("Add reference images first".into());
    }
    if let Some(object) = a["object"].as_str() {
        let mut mesh = {
            let scene = state.scene.lock().unwrap();
            let o = scene.find_object(object).ok_or("Unknown starting object")?;
            let ObjectData::Mesh { mesh } = &o.data else {
                return Err("Choose a mesh".into());
            };
            snapshot.slots = o.materials.clone();
            let mut mesh = mesh.clone();
            mesh.transform_all(&scene.object_world_matrix(object));
            mesh
        };
        mesh.recompute_normals();
        snapshot.model = Some(rec::normalize(mesh)?)
    } else if name == "reconstruct_model" {
        snapshot.slots.clear();
        snapshot.model = None
    }
    if matches!(name, "reference_analyze" | "compare_reference") {
        drop(s);
        let views = rec::prepare(&snapshot.inputs, n)?;
        if name == "reference_analyze" {
            let rows=views.iter().map(|v|json!({"view":v.name,"bounds":v.bounds,"landmark_rmse_px":v.landmark_rmse_px,"holdout":v.holdout,"pixels_per_unit":v.camera.scale,"eye":v.camera.eye.to_array()})).collect::<Vec<_>>();
            return Ok(ToolOutput::ok(
                "Reference measurements",
                json!({"views":rows,"surface_features":rec::surface_features(&views)}),
                false,
            ));
        }
        let v = views
            .get(number(&a, "index", 0))
            .ok_or("Missing reference")?;
        let pass = a["pass"].as_str().unwrap_or("error");
        let (im, data) = if pass == "reference" {
            (v.img.clone(), json!({"bounds":v.bounds}))
        } else {
            let m = snapshot
                .model
                .as_ref()
                .ok_or("No preview. Build a mesh or supply object")?;
            let (im, error) = rec::diagnostic(m, v, pass)?;
            let score = rec::evaluate(&m.mesh, std::slice::from_ref(v)).scores;
            (im, json!({"score":score[0],"color_mae":error}))
        };
        let png = meteor::renderer::encode_rgba_png(n as u32, n as u32, im.as_raw());
        if let Some(path) = a["save_path"].as_str() {
            output::write_output_file(path, &png)?
        }
        return Ok(ToolOutput::with_image(
            format!("{} {pass}", v.name),
            data,
            png,
        ));
    }
    if name != "reconstruct_model" && snapshot.model.is_none() {
        return Err("No model to refine".into());
    }
    if snapshot.inputs.iter().all(|v| v.holdout) {
        return Err("At least one fitting view is required".into());
    }
    let previous = s.current.clone();
    snapshot.initial = Value::Null;
    snapshot.feature_rmse = None;
    snapshot.scores = Value::Null;
    *s = Session {
        current: snapshot.clone(),
        previous: Some(previous),
        running: true,
        phase: "building".into(),
        limit: number(&a, "iterations", limit).min(300),
        revision,
        ..Default::default()
    };
    let started = status(&s);
    drop(s);
    let texture_only = name == "refine_texture";
    if a["background"] == true {
        std::thread::spawn(move || {
            let _ = execute_job(shared, snapshot, a, texture_only);
        });
        Ok(started)
    } else {
        execute_job(shared, snapshot, a, texture_only)
    }
}

#[cfg(test)]
mod tests;
