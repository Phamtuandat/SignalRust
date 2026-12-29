use super::playback::Playback;
use super::settings::{Settings, wide};
use std::env;
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    POINT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_WINDOW, DEFAULT_GUI_FONT, GetStockObject, GetSysColorBrush,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

const TRAY_EVENT: u32 = WM_APP + 1;
const ACTION: u32 = WM_APP + 2;
const RESTORE_ICON: u32 = WM_APP + 3;
const TIMER: usize = 1;
const OPEN: usize = 100;
const BROWSE: usize = 101;
const START: usize = 102;
const STOP: usize = 103;
const MINIMIZE: usize = 104;
const STARTUP: usize = 105;
const EXIT: usize = 106;
const CLOSE: usize = 107;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

struct Instance(HANDLE);

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct App {
    window: HWND,
    icon: TrayIcon,
    controls: Controls,
    settings: Settings,
    executable: PathBuf,
    directory: PathBuf,
    playback: Option<Playback>,
    closing: bool,
}

struct Controls {
    config: HWND,
    status: HWND,
    browse: HWND,
    start: HWND,
    stop: HWND,
    minimize: HWND,
    startup: HWND,
}

struct TrayIcon {
    data: NOTIFYICONDATAW,
    added: bool,
}

pub fn main() {
    if let Err(error) = run() {
        message(null_mut(), &error.to_string());
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let minimized = env::args_os().skip(1).any(|arg| arg == "--minimized");
    let handle = unsafe { CreateMutexW(null(), 0, w!("Local\\SignalRustTray")) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let _instance = Instance(handle);
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        let existing = unsafe { FindWindowW(w!("SignalRustTray"), null()) };
        if !minimized && !existing.is_null() {
            unsafe { PostMessageW(existing, ACTION, OPEN, 0) };
        }
        return Ok(());
    }

    let executable = env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| io::Error::other("Missing app directory."))?
        .to_owned();
    let settings = Settings::read(&directory)?;
    let module = unsafe { GetModuleHandleW(null()) };
    let window = create_window(module)?;
    let mut app = App {
        window,
        icon: TrayIcon::new(window),
        controls: Controls::create(window, module)?,
        settings,
        executable,
        directory,
        playback: None,
        closing: false,
    };
    if unsafe { SetTimer(window, TIMER, 250, None) } == 0 {
        return Err(io::Error::last_os_error());
    }
    app.icon.ensure_visible();
    app.update_controls();
    app.status("Lighting stopped.");
    if minimized {
        app.start_playback();
    } else {
        app.show();
    }
    let mut event = MSG::default();
    loop {
        match unsafe { GetMessageW(&mut event, null_mut(), 0, 0) } {
            -1 => return Err(io::Error::last_os_error()),
            0 => return Ok(()),
            _ => (),
        }
        if event.hwnd == window {
            match event.message {
                ACTION => {
                    app.action(event.wParam);
                    continue;
                }
                TRAY_EVENT => {
                    app.tray_event(event.lParam as u32);
                    continue;
                }
                RESTORE_ICON => {
                    app.icon.added = false;
                    app.icon.ensure_visible();
                    continue;
                }
                WM_TIMER if event.wParam == TIMER => {
                    app.tick();
                    continue;
                }
                _ => (),
            }
        }
        unsafe {
            if IsDialogMessageW(window, &event) == 0 {
                TranslateMessage(&event);
                DispatchMessageW(&event);
            }
        }
    }
}

fn create_window(module: HINSTANCE) -> io::Result<HWND> {
    unsafe {
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_message),
            hInstance: module,
            hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszClassName: w!("SignalRustTray"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let window = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            w!("SignalRustTray"),
            w!("SignalRust"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            520,
            264,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if window.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(window)
        }
    }
}

unsafe extern "system" fn window_message(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => {
                PostMessageW(window, ACTION, CLOSE, 0);
            }
            WM_COMMAND if w >> 16 == BN_CLICKED as usize => {
                PostMessageW(window, ACTION, w & 0xffff, 0);
            }
            WM_ENDSESSION if w != 0 => {
                PostMessageW(window, ACTION, EXIT, 0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
            }
            message if message == TASKBAR_CREATED.load(Ordering::Relaxed) && message != 0 => {
                PostMessageW(window, RESTORE_ICON, 0, 0);
            }
            _ => return DefWindowProcW(window, msg, w, l),
        }
    }
    0
}

impl App {
    fn action(&mut self, action: usize) {
        if self.closing {
            return;
        }
        let result = match action {
            OPEN => {
                self.show();
                Ok(())
            }
            START => {
                self.start_playback();
                Ok(())
            }
            STOP => {
                self.stop_playback();
                Ok(())
            }
            BROWSE if self.playback.is_none() => choose_config(self.window).and_then(|path| {
                if let Some(path) = path {
                    self.settings.set_config(path)?;
                }
                Ok(())
            }),
            MINIMIZE => self.settings.set_minimize(!self.settings.minimize_on_close),
            STARTUP => self
                .settings
                .set_startup(!self.settings.start_with_windows, &self.executable),
            CLOSE if self.settings.minimize_on_close => {
                if self.icon.added {
                    unsafe { ShowWindow(self.window, SW_HIDE) };
                }
                Ok(())
            }
            CLOSE | EXIT => {
                self.closing = true;
                self.stop_playback();
                self.tick();
                return;
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            message(self.window, &error.to_string());
        }
        self.update_controls();
    }

    fn tick(&mut self) {
        self.icon.ensure_visible();
        if let Some(playback) = &mut self.playback {
            match playback.completed() {
                Ok(Some(status)) => {
                    self.playback = None;
                    self.status(&status);
                    self.update_controls();
                }
                Ok(None) => (),
                Err(error) => self.status(&format!("Could not check lighting status: {error}")),
            }
        }
        if self.closing && self.playback.is_none() {
            unsafe { DestroyWindow(self.window) };
        }
    }

    fn start_playback(&mut self) {
        if self.playback.is_none() {
            match Playback::start(&self.directory, &self.settings.config) {
                Ok(playback) => {
                    self.playback = Some(playback);
                    self.status("Lighting running.");
                }
                Err(error) => self.status(&format!("Could not start lighting: {error}")),
            }
            self.update_controls();
        }
    }

    fn stop_playback(&mut self) {
        if let Some(playback) = &mut self.playback {
            playback.stop();
            self.status("Stopping lighting and restoring device settings…");
            self.update_controls();
        }
    }

    fn update_controls(&self) {
        let active = self.playback.is_some();
        let can_stop = self
            .playback
            .as_ref()
            .is_some_and(|playback| !playback.stopping());
        unsafe {
            EnableWindow(self.controls.browse, (!active && !self.closing).into());
            EnableWindow(self.controls.start, (!active && !self.closing).into());
            EnableWindow(self.controls.stop, (can_stop && !self.closing).into());
            SetWindowTextW(self.controls.config, wide(&self.settings.config).as_ptr());
        }
        set_check(self.controls.minimize, self.settings.minimize_on_close);
        set_check(self.controls.startup, self.settings.start_with_windows);
    }

    fn status(&self, text: &str) {
        unsafe { SetWindowTextW(self.controls.status, wide(text).as_ptr()) };
    }

    fn show(&self) {
        unsafe {
            ShowWindow(self.window, SW_RESTORE);
            SetForegroundWindow(self.window);
        }
    }

    fn tray_event(&mut self, event: u32) {
        match event {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => self.action(OPEN),
            WM_RBUTTONUP => {
                let choice = tray_menu(self.window, self.playback.is_some());
                self.action(choice);
            }
            _ => (),
        }
    }
}

impl Controls {
    fn create(window: HWND, module: HINSTANCE) -> io::Result<Self> {
        let add =
            |class, text, style, rect, id| control(window, module, class, text, style, rect, id);
        add(
            w!("STATIC"),
            w!("Playback configuration"),
            0,
            [16, 14, 480, 20],
            0,
        )?;
        let config = add(
            w!("EDIT"),
            w!(""),
            WS_BORDER | (ES_AUTOHSCROLL | ES_READONLY) as u32,
            [16, 38, 386, 25],
            0,
        )?;
        let button = |text, rect, id| add(w!("BUTTON"), text, WS_TABSTOP, rect, id);
        let browse = button(w!("Browse…"), [411, 38, 83, 25], BROWSE)?;
        let start = button(w!("Start lighting"), [16, 76, 113, 28], START)?;
        let stop = button(w!("Stop lighting"), [139, 76, 113, 28], STOP)?;
        let checkbox = |text, rect, id| {
            add(
                w!("BUTTON"),
                text,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                rect,
                id,
            )
        };
        let minimize = checkbox(
            w!("Minimize to the system tray when closing"),
            [16, 120, 474, 23],
            MINIMIZE,
        )?;
        let startup = checkbox(
            w!("Start with Windows in the system tray"),
            [16, 149, 474, 23],
            STARTUP,
        )?;
        let status = add(w!("STATIC"), w!(""), 0, [16, 187, 478, 40], 0)?;
        Ok(Self {
            config,
            status,
            browse,
            start,
            stop,
            minimize,
            startup,
        })
    }
}

fn control(
    window: HWND,
    module: HINSTANCE,
    class: *const u16,
    text: *const u16,
    style: u32,
    [x, y, width, height]: [i32; 4],
    id: usize,
) -> io::Result<HWND> {
    let child = unsafe {
        CreateWindowExW(
            0,
            class,
            text,
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            width,
            height,
            window,
            id as HMENU,
            module,
            null(),
        )
    };
    if child.is_null() {
        return Err(io::Error::last_os_error());
    }
    unsafe {
        SendMessageW(
            child,
            WM_SETFONT,
            GetStockObject(DEFAULT_GUI_FONT) as usize,
            1,
        )
    };
    Ok(child)
}

fn set_check(control: HWND, selected: bool) {
    let value = if selected { BST_CHECKED } else { BST_UNCHECKED };
    unsafe { SendMessageW(control, BM_SETCHECK, value as usize, 0) };
}

impl TrayIcon {
    fn new(window: HWND) -> Self {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY_EVENT,
            hIcon: unsafe { LoadIconW(null_mut(), IDI_APPLICATION) },
            ..Default::default()
        };
        let title = wide("SignalRust");
        data.szTip[..title.len()].copy_from_slice(&title);
        Self { data, added: false }
    }

    fn ensure_visible(&mut self) {
        if !self.added {
            self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &self.data) } != 0;
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data) };
        }
    }
}

fn tray_menu(window: HWND, playing: bool) -> usize {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        AppendMenuW(menu, MF_STRING, OPEN, w!("Open SignalRust"));
        if playing {
            AppendMenuW(menu, MF_STRING, STOP, w!("Stop lighting"));
        } else {
            AppendMenuW(menu, MF_STRING, START, w!("Start lighting"));
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, EXIT, w!("Exit SignalRust"));
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        SetForegroundWindow(window);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            0,
            window,
            null(),
        );
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        choice as usize
    }
}

fn choose_config(window: HWND) -> io::Result<Option<PathBuf>> {
    let mut selection = vec![0u16; 32_768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window,
        lpstrFilter: w!("TOML configuration\0*.toml\0All files\0*.*\0"),
        lpstrFile: selection.as_mut_ptr(),
        nMaxFile: selection.len() as u32,
        lpstrTitle: w!("Select playback configuration"),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 {
            Ok(None)
        } else {
            Err(io::Error::other(format!("File dialog error {error:#x}.")))
        };
    }
    let end = selection
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(selection.len());
    Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(
        &selection[..end],
    ))))
}

fn message(window: HWND, body: &str) {
    unsafe {
        MessageBoxW(
            window,
            wide(OsStr::new(body)).as_ptr(),
            w!("SignalRust"),
            MB_OK | MB_ICONERROR,
        )
    };
}
