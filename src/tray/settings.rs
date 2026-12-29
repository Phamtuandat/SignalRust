use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

const PREFERENCES: &str = r"Software\SignalRust";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_ENTRY: &str = "SignalRust";

pub struct Settings {
    pub config: PathBuf,
    pub minimize_on_close: bool,
    pub start_with_windows: bool,
}

impl Settings {
    pub fn read(directory: &Path) -> io::Result<Self> {
        Ok(Self {
            config: read(PREFERENCES, "PlaybackConfig")?
                .map(PathBuf::from)
                .unwrap_or_else(|| directory.join("config.toml")),
            minimize_on_close: read(PREFERENCES, "MinimizeOnClose")?.as_deref()
                != Some(OsStr::new("0")),
            start_with_windows: read(RUN, STARTUP_ENTRY)?.is_some(),
        })
    }

    pub fn set_config(&mut self, path: PathBuf) -> io::Result<()> {
        write(PREFERENCES, "PlaybackConfig", path.as_os_str())?;
        self.config = path;
        Ok(())
    }

    pub fn set_minimize(&mut self, enabled: bool) -> io::Result<()> {
        write(
            PREFERENCES,
            "MinimizeOnClose",
            OsStr::new(if enabled { "1" } else { "0" }),
        )?;
        self.minimize_on_close = enabled;
        Ok(())
    }

    pub fn set_startup(&mut self, enabled: bool, executable: &Path) -> io::Result<()> {
        if enabled {
            let mut command = OsString::from("\"");
            command.push(executable);
            command.push("\" --minimized");
            if command.encode_wide().count() > 260 {
                return Err(io::Error::other(
                    "The app path is too long for Windows startup.",
                ));
            }
            write(RUN, STARTUP_ENTRY, &command)?;
        } else {
            let status = unsafe {
                RegDeleteKeyValueW(
                    HKEY_CURRENT_USER,
                    wide(RUN).as_ptr(),
                    wide(STARTUP_ENTRY).as_ptr(),
                )
            };
            if !matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
                check(status)?;
            }
        }
        self.start_with_windows = enabled;
        Ok(())
    }
}

pub fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

fn read(key: &str, name: &str) -> io::Result<Option<OsString>> {
    let key = wide(key);
    let name = wide(name);
    let mut bytes = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut bytes,
        )
    };
    if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    check(status)?;
    if bytes > 65_536 || bytes % 2 != 0 {
        return Err(io::Error::other("Invalid registry setting size."));
    }
    let mut value = vec![0u16; bytes as usize / 2];
    check(unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut bytes,
        )
    })?;
    let end = value
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(value.len());
    Ok(Some(OsString::from_wide(&value[..end])))
}

fn write(key: &str, name: &str, value: &OsStr) -> io::Result<()> {
    let value = wide(value);
    check(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            REG_SZ,
            value.as_ptr().cast(),
            size_of_val(value.as_slice()) as u32,
        )
    })
}

fn check(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}
