use std::env;
use std::fs::{self, File};
use std::io::{self, Read};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub struct Playback {
    child: Child,
    log: PathBuf,
}

impl Playback {
    pub fn start(executable: &Path, config: &Path) -> io::Result<Self> {
        let storage = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir)
            .join("SignalRust");
        fs::create_dir_all(&storage)?;
        let log = storage.join("playback.log");
        let mut command = Command::new(executable);
        #[cfg(windows)]
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        let child = command
            .args(["play", "--config"])
            .arg(config)
            .arg("--stop-on-stdin-close")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(File::create(&log)?)
            .spawn()?;
        Ok(Self { child, log })
    }

    pub fn stop(&mut self) {
        drop(self.child.stdin.take());
    }

    pub fn stopping(&self) -> bool {
        self.child.stdin.is_none()
    }

    pub fn completed(&mut self) -> io::Result<Option<String>> {
        let Some(status) = self.child.try_wait()? else {
            return Ok(None);
        };
        if status.success() {
            return Ok(Some("Lighting stopped.".into()));
        }
        let mut log = Vec::new();
        if let Ok(file) = File::open(&self.log) {
            let _ = file.take(4096).read_to_end(&mut log);
        }
        let text = String::from_utf8_lossy(&log);
        let message = text
            .lines()
            .last()
            .unwrap_or("Lighting stopped with an error.");
        Ok(Some(message.chars().take(240).collect()))
    }
}
