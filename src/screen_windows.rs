use super::{Display, HEIGHT, PIXELS, WIDTH, select_display};
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, DeleteDC, DeleteObject,
    EnumDisplayDevicesW, EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW, HALFTONE, HBITMAP,
    HDC, HGDIOBJ, HMONITOR, MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject, SetBrushOrgEx,
    SetStretchBltMode, StretchBlt,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;

struct Monitor {
    id: HMONITOR,
    bounds: RECT,
    primary: bool,
    device: [u16; 32],
}

impl Monitor {
    fn display(&self, index: usize) -> Display {
        let (id, name) = display_identity(&self.device);
        Display {
            index,
            id,
            name,
            x: self.bounds.left,
            y: self.bounds.top,
            width: self.bounds.right - self.bounds.left,
            height: self.bounds.bottom - self.bounds.top,
            primary: self.primary,
        }
    }
}

pub(crate) struct DpiContext(DPI_AWARENESS_CONTEXT);

impl DpiContext {
    pub(crate) fn enter() -> io::Result<Self> {
        // Thread-local DPI context makes monitor bounds and desktop pixels agree.
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.is_null() {
            return Err(failed("set display DPI context"));
        }
        Ok(Self(previous))
    }
}

impl Drop for DpiContext {
    fn drop(&mut self) {
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

fn monitor_info(id: HMONITOR) -> Option<MONITORINFOEXW> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    (unsafe { GetMonitorInfoW(id, &mut info.monitorInfo) } != 0).then_some(info)
}

unsafe extern "system" fn collect(id: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> i32 {
    if let Some(info) = monitor_info(id) {
        // EnumDisplayMonitors invokes this callback synchronously with our Vec pointer.
        let monitors = unsafe { &mut *(list as *mut Vec<Monitor>) };
        monitors.push(Monitor {
            id,
            bounds: info.monitorInfo.rcMonitor,
            primary: info.monitorInfo.dwFlags & 1 != 0,
            device: info.szDevice,
        });
    }
    1
}

fn enumerate() -> io::Result<Vec<Monitor>> {
    let _dpi = DpiContext::enter()?;
    let mut monitors: Vec<Monitor> = Vec::new();
    if unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            (&mut monitors as *mut Vec<Monitor>) as LPARAM,
        )
    } == 0
    {
        return Err(failed("enumerate monitors"));
    }
    monitors.sort_by_key(|monitor| (!monitor.primary, monitor.bounds.left, monitor.bounds.top));
    Ok(monitors)
}

pub fn displays() -> io::Result<Vec<Display>> {
    Ok(enumerate()?
        .into_iter()
        .enumerate()
        .map(|(index, monitor)| monitor.display(index))
        .collect())
}

fn display_identity(device: &[u16; 32]) -> (Option<String>, String) {
    let mut found = None;
    for index in 0.. {
        let mut info = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if unsafe {
            EnumDisplayDevicesW(
                device.as_ptr(),
                index,
                &mut info,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
        } == 0
        {
            break;
        }
        if info.StateFlags & DISPLAY_DEVICE_ACTIVE == 0 {
            continue;
        }
        let path = from_wide(&info.DeviceID);
        if path.is_empty() || found.is_some() {
            return (None, from_wide(device));
        }
        found = Some((Some(path), from_wide(&info.DeviceString)));
    }
    found.unwrap_or_else(|| (None, from_wide(device)))
}

fn from_wide(text: &[u16]) -> String {
    let end = text
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

pub struct Capture {
    monitor: HMONITOR,
    pub(super) display: Display,
    source: HDC,
    destination: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut c_void,
}

impl Capture {
    pub fn open(index: usize, monitor_id: Option<&str>) -> io::Result<Self> {
        let monitors = enumerate()?;
        let displays: Vec<_> = monitors
            .iter()
            .enumerate()
            .map(|(index, monitor)| monitor.display(index))
            .collect();
        let display = select_display(&displays, index, monitor_id)?.clone();
        let monitor = monitors[display.index].id;
        let _dpi = DpiContext::enter()?;
        let mut state = Self {
            monitor,
            display,
            source: null_mut(),
            destination: null_mut(),
            bitmap: null_mut(),
            previous: null_mut(),
            bits: null_mut(),
        };
        unsafe {
            state.source = GetDC(null_mut());
            if state.source.is_null() {
                return Err(failed("open the desktop device context"));
            }
            state.destination = CreateCompatibleDC(state.source);
            if state.destination.is_null() {
                return Err(failed("create a screen capture buffer"));
            }
            let bitmap_info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: WIDTH as i32,
                    biHeight: -(HEIGHT as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            state.bitmap = CreateDIBSection(
                state.source,
                &bitmap_info,
                DIB_RGB_COLORS,
                &mut state.bits,
                null_mut(),
                0,
            );
            if state.bitmap.is_null() || state.bits.is_null() {
                return Err(failed("allocate the screen capture bitmap"));
            }
            state.previous = SelectObject(state.destination, state.bitmap);
            if state.previous.is_null() {
                return Err(failed("select the screen capture bitmap"));
            }
            if SetStretchBltMode(state.destination, HALFTONE) == 0
                || SetBrushOrgEx(state.destination, 0, 0, null_mut::<POINT>()) == 0
            {
                return Err(failed("configure screen downsampling"));
            }
        }
        Ok(state)
    }

    pub fn grab(&mut self, rgba: &mut [u8]) -> io::Result<()> {
        let _dpi = DpiContext::enter()?;
        let bounds = monitor_info(self.monitor)
            .ok_or_else(|| failed("read the selected monitor bounds"))?
            .monitorInfo
            .rcMonitor;
        // GDI owns the backing storage. Flush before reading the 32-bit DIB pixels.
        let pixels = unsafe {
            let ok = StretchBlt(
                self.destination,
                0,
                0,
                WIDTH as i32,
                HEIGHT as i32,
                self.source,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SRCCOPY | CAPTUREBLT,
            );
            if ok == 0 || GdiFlush() == 0 {
                return Err(failed("capture the selected monitor"));
            }
            std::slice::from_raw_parts(self.bits.cast::<u8>(), PIXELS * 4)
        };
        for (output, input) in rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(pixels.as_chunks::<4>().0)
        {
            output.copy_from_slice(&[input[2], input[1], input[0], 255]);
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.destination, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.destination.is_null() {
                DeleteDC(self.destination);
            }
            if !self.source.is_null() {
                ReleaseDC(null_mut(), self.source);
            }
        }
    }
}

fn failed(operation: &str) -> io::Error {
    io::Error::other(format!(
        "could not {operation}: {}",
        io::Error::last_os_error()
    ))
}
