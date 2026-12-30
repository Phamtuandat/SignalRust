use super::Status;
use crate::canvas::{Canvas, MappedCanvas};
use crate::devices::Family;
use crate::invalid;
use crate::light_resources::{Library, Script};
use crate::lighting::Color;
use crate::resource_commands;
use crate::resource_config::Config;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, value};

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
    if PROFILES.iter().any(|(id, _)| *id == name) || custom_profile(name).is_some() {
        let path = directory.join(name);
        if path.symlink_metadata().is_ok_and(|info| info.is_file()) {
            return Ok(path);
        }
    }
    Err(invalid("Profile not found"))
}

pub fn read_project(directory: &Path, status: Status) -> Value {
    let mut profiles: Vec<_> = PROFILES
        .iter()
        .filter_map(|(id, label)| {
            profile(directory, id)
                .ok()
                .map(|path| json!({"id": id, "label": label, "path": path}))
        })
        .collect();
    if let Ok(entries) = fs::read_dir(directory) {
        let custom: BTreeMap<_, _> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| {
                let id = entry.file_name().into_string().ok()?;
                let label = custom_profile(&id)?.replace('-', " ");
                Some((id, (label, entry.path())))
            })
            .collect();
        profiles.extend(
            custom
                .into_iter()
                .map(|(id, (label, path))| json!({"id": id, "label": label, "path": path})),
        );
    }
    let layouts = available_layouts(&status.config).unwrap_or_default();
    let configuration = configuration(&status.config, &layouts).ok();
    let project = project_info(&status.config, &layouts);
    json!({
        "status": status, "profiles": profiles, "configuration": configuration,
        "error": project.as_ref().err().map(ToString::to_string), "project": project.ok()
    })
}

fn custom_profile(name: &str) -> Option<&str> {
    let slug = name.strip_prefix("config.studio-")?.strip_suffix(".toml")?;
    slug_name(slug).ok()
}

fn slug_name(name: &str) -> io::Result<&str> {
    if name.is_empty()
        || name.len() > 64
        || !name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        || !name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err(invalid(
            "Use 1–64 lowercase letters, numbers, or hyphens for the name",
        ));
    }
    Ok(name)
}

fn profile_text(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    File::open(path)?
        .take(64 * 1024 + 1)
        .read_to_string(&mut text)?;
    if text.len() > 64 * 1024 {
        return Err(invalid("Profile exceeds 64 KiB"));
    }
    Ok(text)
}

pub(super) fn raw_config(path: &Path) -> io::Result<Config> {
    Config::parse(path, &profile_text(path)?)
}

fn document(text: &str) -> io::Result<DocumentMut> {
    text.trim_start_matches('\u{feff}')
        .parse()
        .map_err(io::Error::other)
}

fn playback_table(doc: &mut DocumentMut) -> io::Result<&mut dyn TableLike> {
    doc.get_mut("playback")
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| invalid("Profile needs an editable [playback] table"))
}

fn save_config(path: &Path, doc: &DocumentMut) -> io::Result<()> {
    let text = doc.to_string();
    Config::parse(path, &text)?;
    replace(path, text.as_bytes())
}

fn configuration(path: &Path, layouts: &BTreeMap<String, PathBuf>) -> io::Result<Value> {
    let config = Config::parse(path, &profile_text(path)?)?;
    let output = config.playback.as_ref().map(|playback| {
        json!({
            "device": playback.device, "keyboard": playback.keyboard,
            "zones": playback.zones, "arduino": playback.arduino,
        })
    });
    Ok(json!({
        "sources": config.signalrgb.configured()?, "screen": config.screen, "audio": config.audio,
        "output": output, "windows": cfg!(windows), "layouts": layouts,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewProfile {
    name: String,
    contents: Option<String>,
}

pub fn create_profile(directory: &Path, active: &Path, draft: NewProfile) -> io::Result<Value> {
    let name = slug_name(&draft.name)?;
    let id = format!("config.studio-{name}.toml");
    let path = directory.join(&id);
    let contents = match draft.contents {
        Some(text) => text,
        None => {
            let text = profile_text(active)?;
            let parent = active.parent().unwrap_or_else(|| Path::new("."));
            if parent == directory {
                text
            } else {
                rebase_profile(&text, parent)?.to_string()
            }
        }
    };
    Config::parse(&path, &contents)?.playback()?;
    create_file(&path, contents.as_bytes())?;
    Ok(json!({ "id": id }))
}

fn rebase_profile(text: &str, parent: &Path) -> io::Result<DocumentMut> {
    let mut doc = document(text)?;
    for (section, key) in [
        ("signalrgb", "source"),
        ("playback", "layout"),
        ("screen", "path"),
        ("audio", "path"),
    ] {
        if let Some(item) = doc
            .get_mut(section)
            .and_then(Item::as_table_like_mut)
            .and_then(|table| table.get_mut(key))
            && let Some(path) = item.as_str()
            && (section != "signalrgb" || path != "installed")
        {
            *item = value(absolute_text(parent, path)?);
        }
    }
    if let Some(sources) = doc
        .get_mut("signalrgb")
        .and_then(Item::as_table_like_mut)
        .and_then(|table| table.get_mut("sources"))
        .and_then(Item::as_array_mut)
    {
        for index in 0..sources.len() {
            if let Some(path) = sources.get(index).and_then(toml_edit::Value::as_str)
                && path != "installed"
            {
                sources.replace(index, absolute_text(parent, path)?);
            }
        }
    }
    Ok(doc)
}

fn absolute_text(parent: &Path, path: &str) -> io::Result<String> {
    parent
        .join(path)
        .into_os_string()
        .into_string()
        .map_err(|_| invalid("Profile contains a path that cannot be represented in TOML"))
}

pub fn export_profile(path: &Path) -> io::Result<Value> {
    Ok(json!({
        "name": path.file_name().and_then(|name| name.to_str()).unwrap_or("config.toml"),
        "contents": profile_text(path)?,
    }))
}

pub fn save_sources(path: &Path, sources: Vec<String>) -> io::Result<()> {
    let mut doc = document(&profile_text(path)?)?;
    let table = doc
        .get_mut("signalrgb")
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| invalid("Profile needs an editable [signalrgb] table"))?;
    if sources.len() == 1 {
        table.remove("sources");
        table.insert("source", value(&sources[0]));
    } else {
        table.remove("source");
        let array: Array = sources.into_iter().collect();
        table.insert("sources", value(array));
    }
    save_config(path, &doc)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    screen: Option<crate::screen::Config>,
    audio: Option<crate::audio::Config>,
}

pub fn save_inputs(path: &Path, inputs: Inputs) -> io::Result<()> {
    use crate::{audio, screen};
    let mut doc = document(&profile_text(path)?)?;
    match inputs.screen {
        Some(screen::Config::Image { path }) => {
            doc["screen"] = input_table("image", Some(&path))?;
        }
        Some(screen::Config::Desktop {
            monitor,
            monitor_id,
            fps,
        }) => {
            if !(1..=60).contains(&fps) {
                return Err(invalid("Screen capture rate must be between 1 and 60"));
            }
            let mut table = Table::new();
            table.insert("source", value("desktop"));
            table.insert("monitor", index_item(monitor)?);
            if let Some(id) = monitor_id {
                if id.trim().is_empty() || id.len() > 512 {
                    return Err(invalid("Invalid capture display identifier"));
                }
                table.insert("monitor_id", value(id));
            }
            table.insert("fps", value(i64::from(fps)));
            doc["screen"] = Item::Table(table);
        }
        None => {
            doc.remove("screen");
        }
    }
    match inputs.audio {
        Some(audio::Config::Wav { path }) => {
            doc["audio"] = input_table("wav", Some(&path))?;
        }
        Some(audio::Config::Loopback) => doc["audio"] = input_table("loopback", None)?,
        None => {
            doc.remove("audio");
        }
    }
    save_config(path, &doc)
}

fn input_table(source: &str, path: Option<&Path>) -> io::Result<Item> {
    let mut table = Table::new();
    table.insert("source", value(source));
    if let Some(path) = path {
        let path = path
            .to_str()
            .filter(|path| !path.trim().is_empty())
            .ok_or_else(|| invalid("Enter a local input file path"))?;
        table.insert("path", value(path));
    }
    Ok(Item::Table(table))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    device: Option<usize>,
    keyboard: Option<usize>,
    zones: bool,
    arduino: bool,
}

pub fn save_output(path: &Path, output: Output) -> io::Result<()> {
    let text = profile_text(path)?;
    let config = Config::parse(path, &text)?;
    let mapped = read_canvas(&relative_to_profile(path, &config.playback()?.layout))?.map()?;
    let mut doc = document(&text)?;
    let playback = playback_table(&mut doc)?;
    let keyboard = output
        .keyboard
        .filter(|_| mapped.device != Some(Family::Keyboard) && mapped.keyboard);
    for (key, index) in [
        ("device", output.device.filter(|_| mapped.device.is_some())),
        ("keyboard", keyboard),
    ] {
        if let Some(index) = index {
            playback.insert(key, index_item(index)?);
        } else {
            playback.remove(key);
        }
    }
    for (key, enabled) in [
        ("zones", output.zones && mapped.device == Some(Family::Msi)),
        (
            "arduino",
            output.arduino && mapped.device == Some(Family::Corsair),
        ),
    ] {
        if enabled {
            playback.insert(key, value(true));
        } else {
            playback.remove(key);
        }
    }
    save_config(path, &doc)
}

fn index_item(index: usize) -> io::Result<Item> {
    let index =
        i64::try_from(index).map_err(|_| invalid("Endpoint or monitor index is too large"))?;
    Ok(value(index))
}

fn project_info(path: &Path, layouts: &BTreeMap<String, PathBuf>) -> io::Result<Value> {
    let config = raw_config(path)?;
    let playback = config.playback()?;
    let file = relative_to_profile(path, &playback.layout);
    let layout = read_canvas(&file)?;
    let mapped = layout.map()?;
    let layout_id = layouts
        .iter()
        .find_map(|(id, candidate)| (candidate == &file).then_some(id));
    let sources = Config::read(path)
        .ok()
        .map(|resolved| resolved.signalrgb.sources);
    Ok(json!({
        "effect": playback.effect, "fps": playback.fps, "parameters": playback.parameters,
        "layout": file, "layoutId": layout_id, "selectedLayout": layout, "sources": sources,
        "ledCounts": mapped.counts,
    }))
}

fn available_layouts(path: &Path) -> io::Result<BTreeMap<String, PathBuf>> {
    let folder = relative_to_profile(path, Path::new("layouts"));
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

pub(super) fn relative_to_profile(profile: &Path, path: &Path) -> PathBuf {
    profile
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(path)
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
    default_inputs(&mut config, screen, audio);
    config.playback.as_mut().unwrap().fps = draft.fps;
    resource_commands::render_png(&config, &script, preview_frame(draft.fps))
}

fn default_inputs(config: &mut Config, screen: bool, audio: bool) {
    if screen {
        config.screen = Some(crate::screen::Config::Desktop {
            monitor: 0,
            monitor_id: None,
            fps: 20,
        });
    }
    if audio {
        config.audio = Some(crate::audio::Config::Loopback);
    }
}

fn preview_frame(fps: u32) -> u64 {
    u64::from((fps * 2 / 5).min(12))
}

#[derive(Serialize)]
pub struct LayoutPreview {
    leds: Vec<Color>,
    counts: [usize; 3],
    panels: Vec<Vec<u8>>,
}

pub fn preview_layout(path: &Path, requested_layout: Canvas) -> io::Result<LayoutPreview> {
    let layout = requested_layout.map()?;
    let mut config = Config::read(path)?;
    let (script, _) = resource_commands::configured_script(&config)?;
    let (screen, audio) = missing_inputs(&config, &script)?;
    default_inputs(&mut config, screen, audio);
    let count = layout.counts.iter().sum::<usize>() + usize::from(layout.keyboard);
    let mut pixels = vec![
        [0; 3];
        count
            + layout
                .panels
                .iter()
                .map(crate::lcd::Panel::pixels)
                .sum::<usize>()
    ];
    resource_commands::render_samples(
        &config,
        &script,
        preview_frame(config.playback()?.fps),
        layout.brightness(),
        layout.output_points(),
        &mut pixels,
    )?;
    let (leds, mut display_pixels) = pixels.split_at(count);
    let panels = layout
        .panels
        .iter()
        .map(|panel| {
            let samples;
            (samples, display_pixels) = display_pixels.split_at(panel.pixels());
            resource_commands::encode_png(panel.width as u32, panel.height as u32, samples)
        })
        .collect::<io::Result<_>>()?;
    Ok(LayoutPreview {
        leds: leds.to_vec(),
        counts: layout.counts,
        panels,
    })
}

pub struct PreparedPlayback {
    original: String,
    updated: DocumentMut,
}

impl PreparedPlayback {
    pub fn save(self, path: &Path) -> io::Result<()> {
        if profile_text(path)? != self.original {
            return Err(invalid(
                "The profile changed during validation. Review it and save again.",
            ));
        }
        save_config(path, &self.updated)
    }
}

pub fn prepare_playback(path: &Path, draft: Draft) -> io::Result<PreparedPlayback> {
    let original = profile_text(path)?;
    let mut config = Config::read(path)?;
    let script = validate_draft(&config, &draft)?;
    let (screen, audio) = missing_inputs(&config, &script)?;
    default_inputs(&mut config, screen, audio);
    config.playback.as_mut().unwrap().fps = draft.fps;
    let mut doc = document(&original)?;
    for (needed, key, source) in [(screen, "screen", "desktop"), (audio, "audio", "loopback")] {
        if needed {
            let mut input = Table::new();
            input.insert("source", value(source));
            doc[key] = Item::Table(input);
        }
    }
    let playback = playback_table(&mut doc)?;
    playback.insert("effect", value(draft.effect));
    playback.insert("fps", value(i64::from(draft.fps)));
    let layout = if let Some(choice) = draft.layout {
        select_layout(path, playback, &config.playback()?.layout, &choice)?
    } else {
        read_canvas(&config.playback()?.layout)?.map()?
    };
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
    resource_commands::verify_render(&config, &script, &layout)?;
    Ok(PreparedPlayback {
        original,
        updated: doc,
    })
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
    let file = active_layout(path)?;
    let canvas = read_canvas(&file)?;
    let led_counts = canvas.map().ok().map(|mapped| mapped.counts);
    Ok(json!({ "file": file, "ledCounts": led_counts, "layout": canvas }))
}

pub fn save_layout(path: &Path, draft: LayoutDraft) -> io::Result<()> {
    let file = active_layout(path)?;
    if draft.file != file {
        return Err(invalid(
            "The active layout changed. Reopen the layout editor.",
        ));
    }
    replace(&file, &layout_bytes(&draft.layout)?)
}

fn active_layout(path: &Path) -> io::Result<PathBuf> {
    let config = raw_config(path)?;
    Ok(relative_to_profile(path, &config.playback()?.layout))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewLayout {
    name: String,
    contents: Option<Canvas>,
}

pub fn create_layout(path: &Path, draft: NewLayout) -> io::Result<Value> {
    let name = slug_name(&draft.name)?;
    let id = format!("layouts/studio-{name}.json");
    let canvas = match draft.contents {
        Some(canvas) => canvas,
        None => read_canvas(&active_layout(path)?)?,
    };
    let data = layout_bytes(&canvas)?;
    fs::create_dir_all(relative_to_profile(path, Path::new("layouts")))?;
    create_file(&relative_to_profile(path, Path::new(&id)), &data)?;
    Ok(json!({ "id": id }))
}

fn layout_bytes(canvas: &Canvas) -> io::Result<Vec<u8>> {
    canvas.map()?;
    let mut data = serde_json::to_vec_pretty(canvas)?;
    data.push(b'\n');
    Ok(data)
}

pub fn change_layout(path: &Path, choice: &str) -> io::Result<()> {
    let text = profile_text(path)?;
    let config = Config::parse(path, &text)?;
    let mut doc = document(&text)?;
    select_layout(
        path,
        playback_table(&mut doc)?,
        &config.playback()?.layout,
        choice,
    )?;
    save_config(path, &doc)
}

fn select_layout(
    profile: &Path,
    table: &mut dyn TableLike,
    current: &Path,
    choice: &str,
) -> io::Result<MappedCanvas> {
    let layouts = available_layouts(profile)?;
    let next = layouts
        .get(choice)
        .ok_or_else(|| invalid("Layout not found"))?;
    let next = read_canvas(next)?.map()?;
    let previous =
        read_canvas(&relative_to_profile(profile, current)).and_then(|canvas| canvas.map());
    if previous.is_err() || previous.is_ok_and(|layout| layout.device != next.device) {
        table.remove("device");
    }
    if next.device == Some(Family::Keyboard) || !next.keyboard {
        table.remove("keyboard");
    }
    if next.device != Some(Family::Msi) {
        table.remove("zones");
    }
    if next.device != Some(Family::Corsair) {
        table.remove("arduino");
    }
    table.insert("layout", value(choice));
    Ok(next)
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

fn create_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::options()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                invalid("That name already exists. Choose a different name.")
            } else {
                error
            }
        })?;
    let result = file.write_all(bytes);
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}
