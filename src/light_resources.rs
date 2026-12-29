use crate::invalid;
use scraper::{Html, Selector};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};

const MAX_EFFECT_BYTES: u64 = 2 * 1024 * 1024;

pub struct Library(Vec<(PathBuf, Source)>);

enum Source {
    Directory(PathBuf),
    Archive {
        archive: zip::ZipArchive<BufReader<File>>,
        members: BTreeMap<String, (String, usize)>,
    },
}

fn is_html(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".html")
}

fn resource_id(name: &str) -> io::Result<String> {
    let fixed = name.replace('\\', "/");
    if !is_html(&fixed)
        || fixed.contains(':')
        || fixed
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || Path::new(&fixed)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(invalid(
            "effect must be a relative .html path inside the configured SignalRGB source",
        ));
    }
    Ok(fixed)
}

impl Library {
    pub fn open(paths: &[PathBuf]) -> io::Result<Self> {
        let mut sources = Vec::with_capacity(paths.len());
        let mut missing = Vec::new();
        for path in paths {
            match Source::open(path) {
                Ok(source) => sources.push((path.clone(), source)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    missing.push(format!("{}: {error}", path.display()));
                }
                Err(error) => {
                    return Err(io::Error::new(
                        error.kind(),
                        format!("{}: {error}", path.display()),
                    ));
                }
            }
        }
        if sources.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "no configured SignalRGB sources found ({})",
                    missing.join(", ")
                ),
            ));
        }
        for source in missing {
            eprintln!("SignalRGB source skipped: {source}");
        }
        Ok(Self(sources))
    }

    pub fn ids(&self) -> io::Result<BTreeSet<String>> {
        let mut ids = BTreeMap::new();
        for (_, source) in &self.0 {
            match source {
                Source::Archive { members, .. } => {
                    for (key, (id, _)) in members {
                        ids.entry(key.clone()).or_insert_with(|| id.clone());
                    }
                }
                Source::Directory(root) => {
                    let mut directory_ids = BTreeSet::new();
                    scan(root, root, &mut directory_ids, 0)?;
                    for id in directory_ids {
                        ids.entry(id.to_lowercase()).or_insert(id);
                    }
                }
            }
        }
        Ok(ids.into_values().collect())
    }

    pub fn load(&mut self, name: &str) -> io::Result<(String, &Path)> {
        let name = resource_id(name)?;
        let key = name.to_lowercase();
        for (path, source) in &mut self.0 {
            match source.load(&name, &key) {
                Ok(html) => return Ok((html, path)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "Lightscript {name:?} not found in the configured sources. Run signalrust resources with the same config."
            ),
        ))
    }
}

impl Source {
    fn open(path: &Path) -> io::Result<Self> {
        let info = fs::metadata(path)?;
        if info.is_dir() {
            return Ok(Self::Directory(path.canonicalize()?));
        }
        if !info.is_file() {
            return Err(invalid("expected an Effects directory or archive file"));
        }
        let mut archive =
            zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(io::Error::other)?;
        let mut members = BTreeMap::new();
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(io::Error::other)?;
            let name = entry.name().map_err(io::Error::other)?;
            let relative = name.strip_prefix("Effects/").or_else(|| {
                name.split_once("/Signal-x64/Effects/")
                    .map(|(_, rest)| rest)
            });
            if let Some(relative) = relative
                && let Ok(id) = resource_id(relative)
                && let Some((earlier, _)) = members.insert(id.to_lowercase(), (id, index))
            {
                return Err(invalid(format!(
                    "duplicate Lightscript path {earlier:?} (ignoring case)"
                )));
            }
        }
        if members.is_empty() {
            return Err(invalid("no SignalRGB HTML effects found in archive"));
        }
        Ok(Self::Archive { archive, members })
    }

    fn load(&mut self, name: &str, key: &str) -> io::Result<String> {
        match self {
            Self::Directory(root) => {
                let path = resolve_effect_path(root, key)?;
                read_text(File::open(path)?, name)
            }
            Self::Archive { archive, members } => {
                let (_, index) = members.get(key).ok_or(io::ErrorKind::NotFound)?;
                let entry = archive.by_index(*index).map_err(io::Error::other)?;
                read_text(entry, name)
            }
        }
    }
}

fn resolve_effect_path(root: &Path, key: &str) -> io::Result<PathBuf> {
    let mut path = root.to_owned();
    for component in key.split('/') {
        if !fs::metadata(&path)?.is_dir() {
            return Err(io::ErrorKind::NotFound.into());
        }
        let mut found = None;
        for entry in fs::read_dir(&path)? {
            let entry = entry?;
            if let Some(filename) = entry.file_name().to_str()
                && filename.to_lowercase() == component
                && found.replace(entry.path()).is_some()
            {
                return Err(invalid(format!(
                    "ambiguous Lightscript path {key:?} in {} (ignoring case)",
                    path.display()
                )));
            }
        }
        path = found.ok_or(io::ErrorKind::NotFound)?.canonicalize()?;
        if !path.starts_with(root) {
            return Err(invalid(
                "effect file is outside the configured SignalRGB source",
            ));
        }
    }
    if !fs::metadata(&path)?.is_file() {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(path)
}

fn read_text(file: impl Read, name: &str) -> io::Result<String> {
    let mut text = String::new();
    file.take(MAX_EFFECT_BYTES + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_EFFECT_BYTES {
        return Err(invalid(format!("Lightscript {name:?} exceeds 2 MiB")));
    }
    Ok(text)
}

fn scan(root: &Path, directory: &Path, out: &mut BTreeSet<String>, depth: usize) -> io::Result<()> {
    if depth > 16 {
        return Err(invalid(
            "SignalRGB Effects directory is nested more than 16 levels deep",
        ));
    }
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            scan(root, &path, out, depth + 1)?;
        } else if kind.is_file()
            && let Some(relative) = path.strip_prefix(root).expect("walk is rooted").to_str()
            && let Ok(id) = resource_id(relative)
        {
            out.insert(id);
        }
    }
    Ok(())
}

pub struct Script {
    pub title: String,
    pub description: String,
    pub canvas_id: String,
    pub size: [u32; 2],
    pub parameters: BTreeMap<String, serde_json::Value>,
    pub controls: Vec<EffectControl>,
    pub code: Vec<String>,
    pub needs_screen: bool,
    pub needs_audio: bool,
    pub requires_host: bool,
}

#[derive(Serialize)]
pub struct EffectControl {
    pub name: String,
    pub label: String,
    pub kind: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub choices: Vec<String>,
}

impl Script {
    pub fn parse(html: &str, fallback: &str) -> io::Result<Self> {
        let doc = Html::parse_document(html);
        let select = |selector| Selector::parse(selector).expect("static HTML selector");
        let title = doc
            .select(&select("title"))
            .next()
            .map(|title| title.text().collect::<String>())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| fallback.to_owned());
        let canvases = select("canvas");
        let mut canvases = doc.select(&canvases);
        let canvas = canvases
            .next()
            .ok_or_else(|| invalid("Lightscript has no canvas"))?;
        if canvases.next().is_some() {
            return Err(invalid("Lightscript must declare one drawing canvas"));
        }
        let canvas_id = canvas.attr("id").unwrap_or("canvas").to_owned();
        let dimension = |key, default| match canvas.attr(key) {
            Some(value) => value
                .parse::<u32>()
                .ok()
                .filter(|&size| (1..=4096).contains(&size))
                .ok_or_else(|| invalid(format!("invalid canvas {key}"))),
            None => Ok(default),
        };
        let size = [dimension("width", 320)?, dimension("height", 200)?];
        let mut parameters = BTreeMap::new();
        let mut controls = Vec::new();
        let mut description = String::new();
        let mut requires_host = false;
        let mut needs_screen = false;
        let mut needs_audio = false;
        for meta in doc.select(&select("meta")) {
            if description.is_empty()
                && let Some(value) = meta.attr("description")
            {
                description = value.to_owned();
            }
            needs_screen |= meta.attr("zone").is_some() || meta.attr("screen").is_some();
            needs_audio |= meta.attr("audio").is_some();
            requires_host |= ["image", "meter"]
                .iter()
                .any(|tag| meta.attr(tag).is_some());
            if let (Some(name), Some(default)) = (meta.attr("property"), meta.attr("default")) {
                let value = match meta.attr("type") {
                    Some("number" | "hue") => {
                        if let Ok(value) = default.parse::<i64>() {
                            value.into()
                        } else {
                            serde_json::Number::from_f64(
                                default
                                    .parse()
                                    .map_err(|_| invalid(format!("invalid default for {name}")))?,
                            )
                            .ok_or_else(|| invalid(format!("invalid default for {name}")))?
                            .into()
                        }
                    }
                    Some("boolean") => match default {
                        "1" | "true" => true.into(),
                        "0" | "false" => false.into(),
                        _ => return Err(invalid(format!("invalid boolean default for {name}"))),
                    },
                    _ => default.into(),
                };
                parameters.entry(name.to_owned()).or_insert_with(|| {
                    controls.push(EffectControl {
                        name: name.to_owned(),
                        label: meta.attr("label").unwrap_or(name).to_owned(),
                        kind: meta.attr("type").unwrap_or("textfield").to_owned(),
                        min: meta.attr("min").and_then(|value| value.parse().ok()),
                        max: meta.attr("max").and_then(|value| value.parse().ok()),
                        choices: meta
                            .attr("values")
                            .unwrap_or_default()
                            .split(',')
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .map(str::to_owned)
                            .collect(),
                    });
                    value
                });
            }
        }
        let mut code = Vec::new();
        for script in doc.select(&select("script")) {
            if script.attr("src").is_some() || script.attr("type") == Some("module") {
                requires_host = true;
                continue;
            }
            if !matches!(
                script.attr("type"),
                None | Some("" | "text/javascript" | "application/javascript")
            ) {
                continue;
            }
            let source: String = script.text().collect();
            for usage in source
                .split("engine.")
                .skip(1)
                .chain(source.split("engine?.").skip(1))
            {
                if usage.starts_with("zone.") {
                    needs_screen = true;
                } else if usage.starts_with("audio.") {
                    needs_audio = true;
                } else {
                    requires_host = true;
                }
            }
            code.push(source);
        }
        if code.is_empty() && !requires_host {
            return Err(invalid("Lightscript contains no inline JavaScript"));
        }
        Ok(Self {
            title,
            description,
            canvas_id,
            size,
            parameters,
            controls,
            code,
            needs_screen,
            needs_audio,
            requires_host,
        })
    }

    pub fn with_parameters(
        mut self,
        overrides: &BTreeMap<String, serde_json::Value>,
    ) -> io::Result<Self> {
        for (name, value) in overrides {
            let default = self
                .parameters
                .get_mut(name)
                .ok_or_else(|| invalid(format!("unknown Lightscript parameter {name:?}")))?;
            if !(default.is_number() && value.is_number()
                || default.is_boolean() && value.is_boolean()
                || default.is_string() && value.is_string())
            {
                return Err(invalid(format!(
                    "wrong TOML type for Lightscript parameter {name:?}"
                )));
            }
            *default = value.clone();
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_windows_paths_and_rejects_paths_outside_source() {
        assert_eq!(
            resource_id(r"Static\Rainbow.html").unwrap(),
            "Static/Rainbow.html"
        );
        for name in [
            "../test.html",
            "/test.html",
            "C:/test.html",
            "folder//test.html",
            "effect.js",
        ] {
            assert!(resource_id(name).is_err(), "{name}");
        }
    }

    #[test]
    fn finds_a_local_effect_case_insensitively_with_missing_sources() {
        let effects = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
        let mut library = Library::open(&[effects.join("absent"), effects.clone()]).unwrap();
        assert!(library.ids().unwrap().contains("Audio Spectrum.html"));
        let (html, source) = library.load("audio spectrum.HTML").unwrap();
        assert_eq!(source, effects);
        assert!(html.contains("<title>Audio Spectrum</title>"));
    }
}
