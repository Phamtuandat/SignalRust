use super::Status;
use crate::canvas::Canvas;
use crate::devices::Family;
use crate::invalid;
use crate::light_resources::{Library, Script};
use crate::resource_config::Config;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, value};

const PROFILES: [(&str, &str); 5] = [
    ("config.toml", "Default"),
    ("config.windows.toml", "Windows"),
    ("config.screen.windows.toml", "Screen capture"),
    ("config.screen.toml", "Screen from image"),
    ("config.audio.windows.toml", "System audio"),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    effect: String,
    fps: u32,
    layout: Option<String>,
    #[serde(default)]
    parameters: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutDraft {
    file: PathBuf,
    layout: Canvas,
}

pub fn profile(directory: &Path, name: &str) -> io::Result<PathBuf> {
    if PROFILES.iter().any(|(id, _)| *id == name) {
        let path = directory.join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    Err(invalid("Profile not found"))
}

pub fn read_project(directory: &Path, status: Status) -> Value {
    let profiles: Vec<_> = PROFILES
        .iter()
        .filter_map(|(id, label)| {
            profile(directory, id)
                .ok()
                .map(|path| json!({"id": id, "label": label, "path": path}))
        })
        .collect();
    match project_info(&status.config) {
        Ok(project) => json!({"status": status, "profiles": profiles, "project": project}),
        Err(error) => json!({"status": status, "profiles": profiles, "error": error.to_string()}),
    }
}

fn project_info(path: &Path) -> io::Result<Value> {
    let config = Config::read(path)?;
    let playback = config.playback()?;
    let layout = read_canvas(&playback.layout)?;
    let layouts = available_layouts(path)?;
    Ok(json!({
        "effect": playback.effect, "fps": playback.fps, "parameters": playback.parameters,
        "layout": playback.layout, "layouts": layouts, "selectedLayout": layout,
        "sources": config.signalrgb.sources,
        "hasScreen": config.screen.is_some(), "hasAudio": config.audio.is_some(),
    }))
}

fn available_layouts(path: &Path) -> io::Result<BTreeMap<String, PathBuf>> {
    let folder = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("layouts");
    let mut layouts = BTreeMap::new();
    match fs::read_dir(&folder) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                if entry.file_type()?.is_file()
                    && entry.path().extension().is_some_and(|ext| ext == "json")
                    && let Ok(name) = entry.file_name().into_string()
                {
                    layouts.insert(format!("layouts/{name}"), entry.path());
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    Ok(layouts)
}

pub fn effects(path: &Path) -> io::Result<Vec<Value>> {
    let config = Config::read(path)?;
    let mut library = Library::open(&config.signalrgb.sources)?;
    library.ids()?.into_iter().map(|id| {
        let effect = library.load(&id).and_then(|(html, source)| Ok((Script::parse(&html, &id)?, source)));
        Ok(match effect {
            Ok((script, source)) => json!({
                "id": id, "title": script.title, "description": script.description, "source": source,
                "controls": script.controls, "defaults": script.parameters,
                "screen": script.needs_screen, "audio": script.needs_audio, "blocked": script.requires_host,
            }),
            Err(error) => json!({ "id": id, "title": id, "error": error.to_string(), "blocked": true }),
        })
    }).collect()
}

pub fn preview(path: &Path, draft: Draft) -> io::Result<Vec<u8>> {
    let mut config = Config::read(path)?;
    let script = validate_draft(&config, &draft)?;
    let (screen, audio) = missing_inputs(&config, &script)?;
    if screen {
        config.screen = Some(crate::screen::Config::Desktop {
            monitor: 0,
            fps: 20,
        });
    }
    if audio {
        config.audio = Some(crate::audio::Config::Loopback);
    }
    config.playback.as_mut().unwrap().fps = draft.fps;
    crate::resource_commands::render_png(&config, &script, 12)
}

pub fn apply(path: &Path, draft: Draft) -> io::Result<()> {
    let config = Config::read(path)?;
    let script = validate_draft(&config, &draft)?;
    let (screen, audio) = missing_inputs(&config, &script)?;
    let original = fs::read_to_string(path)?;
    let mut doc: DocumentMut = original
        .trim_start_matches('\u{feff}')
        .parse()
        .map_err(io::Error::other)?;
    for (needed, key, source) in [(screen, "screen", "desktop"), (audio, "audio", "loopback")] {
        if needed {
            let mut input = Table::new();
            input.insert("source", value(source));
            doc[key] = Item::Table(input);
        }
    }
    let playback = doc
        .get_mut("playback")
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| invalid("Profile needs an editable [playback] table"))?;
    playback.insert("effect", value(draft.effect));
    playback.insert("fps", value(i64::from(draft.fps)));
    if let Some(choice) = draft.layout {
        let layouts = available_layouts(path)?;
        let layout_path = layouts
            .get(&choice)
            .ok_or_else(|| invalid("Layout not found"))?;
        let next = read_canvas(layout_path)?.map()?;
        let previous = read_canvas(&config.playback()?.layout)?.map()?;
        if previous.device != next.device {
            playback.remove("device");
        }
        if next.device == Family::Keyboard || !next.keyboard {
            playback.remove("keyboard");
        }
        if next.device != Family::Msi {
            playback.remove("zones");
        }
        if next.device != Family::Corsair {
            playback.remove("arduino");
        }
        playback.insert("layout", value(choice));
    }
    let mut params = Table::new();
    for (name, parameter) in draft.parameters {
        let item = match parameter {
            Value::Bool(flag) => value(flag),
            Value::String(text) => value(text),
            Value::Number(number) => match number.as_i64() {
                Some(integer) => value(integer),
                None => value(
                    number
                        .as_f64()
                        .ok_or_else(|| invalid("Invalid parameter number"))?,
                ),
            },
            _ => {
                return Err(invalid(
                    "Effect parameters must be booleans, strings, or numbers",
                ));
            }
        };
        params.insert(&name, item);
    }
    if params.is_empty() {
        playback.remove("parameters");
    } else {
        playback.insert("parameters", Item::Table(params));
    }
    let text = doc.to_string();
    if text.len() > 64 * 1024 {
        return Err(invalid("Profile exceeds 64 KiB"));
    }
    replace(path, text.as_bytes())
}

fn validate_draft(config: &Config, draft: &Draft) -> io::Result<Script> {
    config.playback()?;
    if !(1..=60).contains(&draft.fps) {
        return Err(invalid("Frame rate must be between 1 and 60"));
    }
    let mut library = Library::open(&config.signalrgb.sources)?;
    let (html, _) = library.load(&draft.effect)?;
    let script = Script::parse(&html, &draft.effect)?.with_parameters(&draft.parameters)?;
    if script.requires_host {
        return Err(invalid(
            "Effect requires an unsupported SignalRGB host interface",
        ));
    }
    Ok(script)
}

fn missing_inputs(config: &Config, script: &Script) -> io::Result<(bool, bool)> {
    let screen = script.needs_screen && config.screen.is_none();
    let audio = script.needs_audio && config.audio.is_none();
    if !cfg!(windows) && (screen || audio) {
        let input = if screen { "screen" } else { "audio" };
        return Err(invalid(format!(
            "Choose a profile with a [{input}] input for this effect"
        )));
    }
    Ok((screen, audio))
}

pub fn layout(path: &Path) -> io::Result<Value> {
    let config = Config::read(path)?;
    let file = &config.playback()?.layout;
    Ok(json!({ "file": file, "layout": read_canvas(file)? }))
}

pub fn save_layout(path: &Path, draft: LayoutDraft) -> io::Result<()> {
    let config = Config::read(path)?;
    let file = &config.playback()?.layout;
    if draft.file != *file {
        return Err(invalid(
            "The active layout changed. Reopen the layout editor.",
        ));
    }
    draft.layout.map()?;
    let mut data = serde_json::to_vec_pretty(&draft.layout)?;
    data.push(b'\n');
    replace(file, &data)
}

fn read_canvas(path: &Path) -> io::Result<Canvas> {
    Canvas::read(path).map_err(|error| io::Error::other(error.to_string()))
}

pub fn editor() -> String {
    let layout = include_str!("../../layouts/cmk75.json");
    include_str!("../../ui/canvas.html").replace(
        "<!-- CANVAS_DATA -->",
        &format!(r#"{{"layout":{layout},"effect":"rainbow"}}"#),
    )
}

fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    let temporary = path.with_extension(format!(
        "signalrust-{:016x}.tmp",
        u64::from_le_bytes(random)
    ));
    let mut file = File::options()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    let written = file.write_all(bytes);
    drop(file);
    let result = written.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
