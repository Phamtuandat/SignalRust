#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod playback;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() {
    windows::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The SignalRust tray is available on Windows.");
    std::process::exit(1);
}
