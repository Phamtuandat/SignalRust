use std::env;
use std::fs::{self, File};
use std::io::{self, Read};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub(crate) const READY_SIGNAL: &str = "SignalRust first HID frame sent";

pub struct Playback {
    child: Child,
    log: PathBuf,
    output: PathBuf,
    ready: bool,
}

impl Playback {
    pub fn start(executable: &Path, config: &Path) -> io::Result<Self> {
        let storage = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir)
            .join("SignalRust");
        fs::create_dir_all(&storage)?;
        let log = storage.join("playback.log");
        let output = storage.join("playback-output.log");
        let mut command = Command::new(executable);
        #[cfg(windows)]
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        let child = command
            .args(["play", "--config"])
            .arg(config)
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

    pub fn completed(&mut self) -> io::Result<Option<String>> {
        let Some(status) = self.child.try_wait()? else {
            return Ok(None);
        };
        if status.success() {
            return Ok(Some("Lighting stopped.".into()));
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

fn read_log(path: &Path) -> Vec<u8> {
    let mut data = Vec::new();
    if let Ok(file) = File::open(path) {
        let _ = file.take(4096).read_to_end(&mut data);
    }
    data
}
