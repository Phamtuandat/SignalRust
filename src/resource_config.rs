use crate::invalid;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::{env, fs};

const MAX_CONFIG_BYTES: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub signalrgb: SignalRgb,
    pub playback: Option<Playback>,
    pub screen: Option<crate::screen::Config>,
    pub audio: Option<crate::audio::Config>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignalRgb {
    source: Option<PathBuf>,
    #[serde(default)]
    pub sources: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Playback {
    pub layout: PathBuf,
    pub effect: String,
    #[serde(default = "default_fps")]
    pub fps: u32,
    pub device: Option<usize>,
    pub keyboard: Option<usize>,
    #[serde(default)]
    pub zones: bool,
    #[serde(default)]
    pub arduino: bool,
    #[serde(default)]
    pub parameters: BTreeMap<String, serde_json::Value>,
}

fn default_fps() -> u32 {
    30
}

impl Config {
    pub fn read(path: &Path) -> io::Result<Self> {
        let file = fs::File::open(path).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", path.display()))
        })?;
        let mut text = String::new();
        file.take(MAX_CONFIG_BYTES + 1).read_to_string(&mut text)?;
        let mut config = Self::parse(path, &text)?;
        let directory = path.parent().unwrap_or_else(|| Path::new("."));
        config.signalrgb.resolve(directory)?;
        if let Some(playback) = &mut config.playback {
            playback.layout = directory.join(&playback.layout);
        }
        if let Some(crate::screen::Config::Image { path }) = &mut config.screen {
            *path = directory.join(&*path);
        }
        if let Some(crate::audio::Config::Wav { path }) = &mut config.audio {
            *path = directory.join(&*path);
        }
        Ok(config)
    }

    pub fn parse(path: &Path, text: &str) -> io::Result<Self> {
        if text.len() as u64 > MAX_CONFIG_BYTES {
            return Err(invalid("SignalRust config exceeds 64 KiB"));
        }
        let config: Self = toml::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|error| invalid(format!("{}: {error}", path.display())))?;
        config.signalrgb.configured()?;
        if let Some(playback) = &config.playback
            && !(1..=60).contains(&playback.fps)
        {
            return Err(invalid("playback.fps must be between 1 and 60"));
        }
        Ok(config)
    }

    pub fn playback(&self) -> io::Result<&Playback> {
        self.playback
            .as_ref()
            .ok_or_else(|| invalid("config needs a [playback] section"))
    }
}

impl SignalRgb {
    pub fn configured(&self) -> io::Result<&[PathBuf]> {
        let sources = match (&self.source, self.sources.as_slice()) {
            (Some(source), []) => std::slice::from_ref(source),
            (None, sources) if !sources.is_empty() => sources,
            _ => return Err(invalid("set either signalrgb.source or signalrgb.sources")),
        };
        if sources.iter().any(|source| source.as_os_str().is_empty()) {
            return Err(invalid("SignalRGB source cannot be empty"));
        }
        Ok(sources)
    }

    fn resolve(&mut self, directory: &Path) -> io::Result<()> {
        let configured = self.configured()?.to_vec();
        self.source = None;
        self.sources.clear();
        let multiple_sources = configured.len() > 1;
        for source in configured {
            if source == Path::new("installed") {
                let local = env::var_os("LOCALAPPDATA").map(PathBuf::from);
                let documents = documents_dir();
                match installed_effects(local.as_deref(), documents.as_deref()) {
                    Ok(paths) => self.sources.extend(paths),
                    Err(error) if multiple_sources && error.kind() == io::ErrorKind::NotFound => {
                        eprintln!("SignalRGB source 'installed' skipped: {error}");
                    }
                    Err(error) => return Err(error),
                }
            } else {
                self.sources.push(directory.join(source));
            }
        }
        if self.sources.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no configured SignalRGB sources found",
            ));
        }
        Ok(())
    }
}

fn installed_effects(local: Option<&Path>, documents: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    let mut sources = Vec::new();
    if let Some(local) = local {
        let root = local.join("VortxEngine");
        match fs::read_dir(&root) {
            Ok(entries) => sources.extend(latest_effects(entries)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("{}: {error}", root.display()),
                ));
            }
        }
    }
    if let Some(documents) = documents {
        let custom = documents.join("WhirlwindFX").join("Effects");
        if custom.is_dir() {
            sources.push(custom);
        }
    }
    if sources.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no SignalRGB Effects directory in the installation or Documents. Set signalrgb.source to an Effects directory or .nupkg.",
        ));
    }
    Ok(sources)
}

fn latest_effects(entries: fs::ReadDir) -> Option<PathBuf> {
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let filename = entry.file_name();
            let version: Vec<u32> = filename
                .to_str()?
                .strip_prefix("app-")?
                .split('.')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let effects = entry.path().join("Signal-x64").join("Effects");
            effects.is_dir().then_some((version, effects))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, path)| path)
}

fn documents_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(path) = windows_documents_dir() {
        return Some(path);
    }
    env::var_os("USERPROFILE").map(|profile| PathBuf::from(profile).join("Documents"))
}

#[cfg(windows)]
fn windows_documents_dir() -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};

    // COM is balanced on this thread, and the shell owns the temporary UTF-16 allocation.
    unsafe {
        if CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return None;
        }
        let mut raw = null_mut();
        let status = SHGetKnownFolderPath(&FOLDERID_Documents, 0, null_mut(), &mut raw);
        let path = if status >= 0 && !raw.is_null() {
            let length = (0..).take_while(|&index| *raw.add(index) != 0).count();
            Some(PathBuf::from(OsString::from_wide(
                std::slice::from_raw_parts(raw, length),
            )))
        } else {
            None
        };
        CoTaskMemFree(raw.cast());
        CoUninitialize();
        path
    }
}
