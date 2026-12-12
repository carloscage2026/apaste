use super::focus::{is_eligible_paste_target, last_external_hwnd};
use crate::display::{ActiveDisplayContext, NativeDisplayHint, ScreenPoint, ScreenRect};
use windows_sys::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW,
    MonitorFromPoint, MonitorFromWindow,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowRect,
};

pub(super) fn active_display_context() -> ActiveDisplayContext {
    let mut cursor_pt = POINT { x: 0, y: 0 };
    let cursor = if unsafe { GetCursorPos(&mut cursor_pt) } != 0 {
        let hmon = unsafe { MonitorFromPoint(cursor_pt, MONITOR_DEFAULTTONEAREST) };
        monitor_hint_from_hmonitor(hmon, Some(cursor_pt))
    } else {
        None
    };

    ActiveDisplayContext {
        foreground_window: read_foreground_display_hint(),
        cursor,
    }
}

pub(super) fn list_native_displays() -> Vec<NativeDisplayHint> {
    let mut displays: Vec<NativeDisplayHint> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_monitors_proc),
            (&raw mut displays) as isize,
        );
    }
    displays
}

fn read_foreground_display_hint() -> Option<NativeDisplayHint> {
    unsafe {
        let mut hwnd = GetForegroundWindow();
        if !is_eligible_paste_target(hwnd) {
            hwnd = last_external_hwnd();
            if !is_eligible_paste_target(hwnd) {
                return None;
            }
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let center = if GetWindowRect(hwnd, &mut rect) != 0 {
            Some(POINT {
                x: (rect.left + rect.right) / 2,
                y: (rect.top + rect.bottom) / 2,
            })
        } else {
            None
        };
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        monitor_hint_from_hmonitor(hmon, center)
    }
}

unsafe extern "system" fn enum_monitors_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _lprc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = unsafe { &mut *(lparam as *mut Vec<NativeDisplayHint>) };
    if let Some(hint) = monitor_hint_from_hmonitor(hmon, None) {
        out.push(hint);
    }
    1
}

fn monitor_hint_from_hmonitor(hmon: HMONITOR, pt: Option<POINT>) -> Option<NativeDisplayHint> {
    if hmon.is_null() {
        return None;
    }
    unsafe {
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &raw mut info.monitorInfo) == 0 {
            return None;
        }
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = (dpi_x as f32 / 96.0).max(0.5);
        let rc = info.monitorInfo.rcMonitor;
        let phys = ScreenRect {
            x: rc.left as f32,
            y: rc.top as f32,
            width: (rc.right - rc.left) as f32,
            height: (rc.bottom - rc.top) as f32,
        };
        let logical = ScreenRect {
            x: phys.x / scale,
            y: phys.y / scale,
            width: phys.width / scale,
            height: phys.height / scale,
        };
        let name_end = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..name_end]);
        Some(NativeDisplayHint {
            name: if name.is_empty() { None } else { Some(name) },
            primary: Some((info.monitorInfo.dwFlags & 1) != 0),
            scale_factor: Some(scale),
            bounds: Some(logical),
            physical_bounds: Some(phys),
            point: pt.map(|p| ScreenPoint {
                x: p.x as f32 / scale,
                y: p.y as f32 / scale,
            }),
            physical_point: pt.map(|p| ScreenPoint {
                x: p.x as f32,
                y: p.y as f32,
            }),
        })
    }
}
