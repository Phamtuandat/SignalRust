use super::turing::UsbOutput;
use super::{Panel, Target, WARNING_PREFIX};
use crate::lighting::Color;
use crate::screen::{self, Display, DpiContext};
use crate::{STOP, invalid};
use std::io;
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, HALFTONE, ReleaseDC, SRCCOPY,
    SetBrushOrgEx, SetStretchBltMode, StretchDIBits,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HTTRANSPARENT, HWND_TOPMOST,
    MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetWindowPos, ShowWindow, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND,
    WM_NCHITTEST, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows_sys::w;

pub(super) struct Window {
    hwnd: HWND,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    shown: bool,
    bitmap: BITMAPINFO,
    bgra: Vec<[u8; 4]>,
}

pub(super) enum Output {
    Desktop(Window),
    Usb(UsbOutput),
    Inactive(usize),
}

impl Output {
    pub(super) fn pixels(&self) -> usize {
        match self {
            Self::Desktop(window) => window.pixels(),
            Self::Usb(output) => output.pixels(),
            Self::Inactive(pixels) => *pixels,
        }
    }

    pub(super) fn present(&mut self, colors: &[Color], has_fallback: bool) -> io::Result<bool> {
        match self {
            Self::Desktop(window) => window.present(colors).map(|()| true),
            Self::Usb(output) => match output.present(colors) {
                Err(error) if has_fallback => {
                    *self = inactive_usb(colors.len(), error);
                    Ok(true)
                }
                result => result,
            },
            Self::Inactive(_) => Ok(true),
        }
    }
}

fn inactive_usb(pixels: usize, error: io::Error) -> Output {
    eprintln!("{WARNING_PREFIX}Turing USB LCD skipped. {error}");
    Output::Inactive(pixels)
}

pub(super) fn open(
    panels: &[Panel],
    capture: Option<&Display>,
    has_fallback: bool,
) -> io::Result<Vec<Output>> {
    let _dpi = DpiContext::enter()?;
    let displays = screen::displays()?;
    let instance = unsafe { GetModuleHandleW(null()) };
    if instance.is_null() {
        return Err(io::Error::last_os_error());
    }
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: w!("SignalRustLCD"),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    panels.iter().map(|panel| {
        let (id, allow_primary) = match &panel.placement.target {
            Target::Desktop { id, allow_primary } => (id, allow_primary),
            Target::Turing35 { id } => {
                return match UsbOutput::open(panel,id) {
                    Err(error) if has_fallback => Ok(inactive_usb(panel.pixels(), error)),
                    result => result.map(Output::Usb),
                };
            }
        };
        let mut matches = displays.iter().filter(|display| {
            display.id.as_ref().is_some_and(|path| path.eq_ignore_ascii_case(id))
        });
        let display = matches.next().ok_or_else(|| invalid(
            "An LCD target is disconnected. Refresh the displays and check its binding in Layout."
        ))?;
        if matches.next().is_some() {
            return Err(invalid("This LCD target is ambiguous. Switch Windows to an extended desktop."));
        }
        if display.primary && !allow_primary {
            return Err(invalid("Enable primary-display output for this target in Layout."));
        }
        if capture.is_some_and(|source| match (&source.id,&display.id) {
            (Some(source),Some(output)) => source.eq_ignore_ascii_case(output),
            _ => source.index == display.index,
        }) {
            return Err(invalid("The same display is set as screen capture input and LCD output. Choose a different input display."));
        }
        Window::open(panel, display, instance).map(Output::Desktop)
    }).collect()
}

impl Window {
    fn open(
        panel: &Panel,
        display: &Display,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
    ) -> io::Result<Self> {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("SignalRustLCD"),
                w!("SignalRust LCD"),
                WS_POPUP,
                display.x,
                display.y,
                display.width,
                display.height,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            hwnd,
            x: display.x,
            y: display.y,
            width: display.width,
            height: display.height,
            shown: false,
            bitmap: BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: panel.width as i32,
                    biHeight: -(panel.height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            },
            bgra: vec![[0; 4]; panel.pixels()],
        })
    }

    pub(super) fn pixels(&self) -> usize {
        self.bgra.len()
    }

    pub(super) fn present(&mut self, colors: &[Color]) -> io::Result<()> {
        for (pixel, &[r, g, b]) in self.bgra.iter_mut().zip(colors) {
            *pixel = [b, g, r, 0];
        }
        if !self.shown {
            let shown = unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    self.x,
                    self.y,
                    self.width,
                    self.height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            };
            if shown == 0 {
                return Err(io::Error::last_os_error());
            }
            self.shown = true;
        }
        let dc = unsafe { GetDC(self.hwnd) };
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        let lines = unsafe {
            if SetStretchBltMode(dc, HALFTONE) != 0 {
                SetBrushOrgEx(dc, 0, 0, null_mut());
            }
            let lines = StretchDIBits(
                dc,
                0,
                0,
                self.width,
                self.height,
                0,
                0,
                self.bitmap.bmiHeader.biWidth,
                -self.bitmap.bmiHeader.biHeight,
                self.bgra.as_ptr().cast(),
                &self.bitmap,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            ReleaseDC(self.hwnd, dc);
            lines
        };
        if lines <= 0 {
            return Err(io::Error::other("Could not draw the LCD output window"));
        }
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hwnd) };
    }
}

pub(super) fn poll(outputs: &[Output]) {
    if !outputs
        .iter()
        .any(|output| matches!(output, Output::Desktop(_)))
    {
        return;
    }
    let mut message = MSG::default();
    unsafe {
        while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&message);
        }
        if GetAsyncKeyState(i32::from(VK_ESCAPE)) < 0 {
            STOP.store(true, Ordering::Relaxed);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_CLOSE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            STOP.store(true, Ordering::Relaxed);
            unsafe { ShowWindow(hwnd, SW_HIDE) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
