use crate::lighting::Color;
use std::env;
use std::fs::{self, File};
use std::io::{self, Read};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub(crate) const READY_SIGNAL: &str = "SignalRust first output frame sent";

pub struct Playback {
    child: Child,
    log: PathBuf,
    output: PathBuf,
    ready: bool,
    testing: bool,
}

impl Playback {
    pub fn start(executable: &Path, config: &Path) -> io::Result<Self> {
        let mut command = Command::new(executable);
        command.args(["play", "--config"]).arg(config);
        Self::launch(command, false)
    }

    pub fn test(executable: &Path, profile: &Path, [r, g, b]: Color) -> io::Result<Self> {
        let config = super::project::raw_config(profile)?;
        let playback = config.playback()?;
        let layout = super::project::relative_to_profile(profile, &playback.layout);
        let mut command = Command::new(executable);
        command
            .arg("canvas")
            .arg(layout)
            .arg(format!("{r:02x}{g:02x}{b:02x}"))
            .args(["--fps", "20", "--frames", "40", "--leds-only"]);
        for (flag, index) in [
            ("--device", playback.device),
            ("--keyboard", playback.keyboard),
        ] {
            if let Some(index) = index {
                command.arg(flag).arg(index.to_string());
            }
        }
        for (flag, enabled) in [("--zones", playback.zones), ("--arduino", playback.arduino)] {
            if enabled {
                command.arg(flag);
            }
        }
        Self::launch(command, true)
    }

    fn launch(mut command: Command, testing: bool) -> io::Result<Self> {
        let storage = storage();
        fs::create_dir_all(&storage)?;
        let log = storage.join("playback.log");
        let output = storage.join("playback-output.log");
        #[cfg(windows)]
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        let child = command
            .arg("--stop-on-stdin-close")
            .stdin(Stdio::piped())
            .stdout(File::create(&output)?)
            .stderr(File::create(&log)?)
            .spawn()?;
        Ok(Self {
            child,
            log,
            output,
            ready: false,
            testing,
        })
    }

    pub fn stop(&mut self) {
        drop(self.child.stdin.take());
    }

    pub fn stopping(&self) -> bool {
        self.child.stdin.is_none()
    }

    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn ready_message(&self) -> &'static str {
        if self.testing {
            "Test color active."
        } else {
            "Lighting running."
        }
    }

    pub fn refresh_ready(&mut self) -> bool {
        if self.ready || self.stopping() {
            return false;
        }
        let data = read_log(&self.output);
        self.ready = String::from_utf8_lossy(&data)
            .lines()
            .any(|line| line == READY_SIGNAL);
        self.ready
    }

    pub fn warning(&self) -> Option<String> {
        let log = read_log(&self.log);
        let text = String::from_utf8_lossy(&log);
        text.lines()
            .filter_map(|line| line.strip_prefix(crate::lcd::WARNING_PREFIX))
            .next_back()
            .map(|line| line.chars().take(240).collect())
    }

    pub fn completed(&mut self) -> io::Result<Option<String>> {
        let Some(status) = self.child.try_wait()? else {
            return Ok(None);
        };
        if status.success() {
            let message = if self.testing && !self.stopping() {
                "Color test complete. Device settings restored."
            } else {
                "Lighting stopped."
            };
            return Ok(Some(message.into()));
        }
        let log = read_log(&self.log);
        let text = String::from_utf8_lossy(&log);
        let message = text
            .lines()
            .find_map(|line| line.strip_prefix("signalrust: "))
            .or_else(|| text.lines().next())
            .unwrap_or("Lighting stopped with an error.");
        Ok(Some(message.chars().take(240).collect()))
    }
}

fn storage() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("SignalRust")
}

pub fn diagnostics() -> serde_json::Value {
    let root = storage();
    serde_json::json!({
        "output": String::from_utf8_lossy(&read_log(&root.join("playback-output.log"))),
        "errors": String::from_utf8_lossy(&read_log(&root.join("playback.log"))),
    })
}

fn read_log(path: &Path) -> Vec<u8> {
    let mut data = Vec::new();
    if let Ok(file) = File::open(path) {
        let _ = file.take(4096).read_to_end(&mut data);
    }
    data
}
