#![cfg(target_os = "windows")]

use crate::display::{ActiveDisplayContext, NativeDisplayHint, ScreenPoint, ScreenRect};
use crate::error::{PlatformError, Result};
use crate::hotkey::{HotkeyId, HotkeySpec};
use crate::keycodes::key_name_to_win32_vk;
use crate::{PasteOutcome, PastePayload, PermissionStatus};
use apaste_core::model::{ClipboardSnapshot, SourceAppInfo};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromPoint,
    MonitorFromWindow,
};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::DragQueryFileW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowRect,
    GetWindowThreadProcessId, HHOOK, HWND_MESSAGE, IsWindow, KBDLLHOOKSTRUCT, MSG, PostMessageW,
    RegisterClassW, SetForegroundWindow, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_CLIPBOARDUPDATE, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_USER, WM_XBUTTONDOWN, WNDCLASSW,
    WindowFromPoint,
};

const APASTE_INPUT_MARKER: usize = 0x6150_4153;
const MASK_VK: u16 = 0xE8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const MAX_HOOK_SLOTS: usize = 4;

static HOOK_SLOTS: [AtomicU32; MAX_HOOK_SLOTS] = [
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
];
static HOOK_FIRED: [AtomicBool; MAX_HOOK_SLOTS] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];
static OUTSIDE_CLICK_FIRED: AtomicBool = AtomicBool::new(false);

pub struct WindowsPlatform {
    last_written_seq: Arc<AtomicU32>,
    watcher_hwnd: Arc<AtomicU32>,
    outside_hook_stop: Arc<AtomicBool>,
    hotkey_hook_running: Arc<AtomicBool>,
}

impl WindowsPlatform {
    pub fn new() -> Self {
        Self {
            last_written_seq: Arc::new(AtomicU32::new(0)),
            watcher_hwnd: Arc::new(AtomicU32::new(0)),
            outside_hook_stop: Arc::new(AtomicBool::new(true)),
            hotkey_hook_running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn permission_status(&self) -> PermissionStatus {
        PermissionStatus {
            accessibility_granted: true,
            direct_paste_supported: true,
        }
    }

    pub fn request_accessibility_permission(&self) -> bool {
        true
    }

    pub fn capture_foreground_target(&self) -> Option<String> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return None;
        }
        Some((hwnd as isize).to_string())
    }

    pub fn active_display_context(&self) -> ActiveDisplayContext {
        let mut cursor_pt = POINT { x: 0, y: 0 };
        let cursor = if unsafe { GetCursorPos(&mut cursor_pt) } != 0 {
            let hmon = unsafe { MonitorFromPoint(cursor_pt, MONITOR_DEFAULTTONEAREST) };
            monitor_hint_from_hmonitor(hmon, Some(cursor_pt))
        } else {
            None
        };

        let foreground_window = read_foreground_display_hint();
        ActiveDisplayContext {
            foreground_window,
            cursor,
        }
    }

    pub fn activate_drawer_window(&self, _title_hint: &str) {
        let fg = unsafe { GetForegroundWindow() };
        if fg.is_null() {
            return;
        }
        let fg_tid = unsafe { GetWindowThreadProcessId(fg, std::ptr::null_mut()) };
        let cur_tid = unsafe { GetCurrentThreadId() };
        if fg_tid != 0 && fg_tid != cur_tid {
            unsafe {
                AttachThreadInput(cur_tid, fg_tid, 1);
                BringWindowToTop(fg);
                AttachThreadInput(cur_tid, fg_tid, 0);
            }
        }
    }

    /// Register a Windows-key fallback shortcut (`WH_KEYBOARD_LL`) in a lock-free slot.
    pub fn register_native_hotkey(&self, id: HotkeyId, spec: &HotkeySpec) -> Result<()> {
        let vk = key_name_to_win32_vk(&spec.key)
            .ok_or_else(|| PlatformError::Hotkey(format!("unsupported Win32 key: {}", spec.key)))?;
        let mut mods = 0u32;
        if spec.ctrl {
            mods |= 1;
        }
        if spec.alt {
            mods |= 2;
        }
        if spec.shift {
            mods |= 4;
        }
        if spec.super_key {
            mods |= 8;
        }
        let packed = (1u32 << 16) | (mods << 8) | u32::from(vk);
        let slot = match id {
            HotkeyId::Drawer => 0,
            HotkeyId::PasteStack => 1,
        };
        HOOK_SLOTS[slot].store(packed, Ordering::Release);
        self.ensure_hotkey_hook_thread()?;
        Ok(())
    }

    pub fn unregister_native_hotkey(&self, id: HotkeyId) {
        let slot = match id {
            HotkeyId::Drawer => 0,
            HotkeyId::PasteStack => 1,
        };
        HOOK_SLOTS[slot].store(0, Ordering::Release);
        HOOK_FIRED[slot].store(false, Ordering::Release);
    }

    pub fn drain_native_hotkey_events(&self) -> Vec<HotkeyId> {
        let mut out = Vec::new();
        if HOOK_FIRED[0].swap(false, Ordering::AcqRel) {
            out.push(HotkeyId::Drawer);
        }
        if HOOK_FIRED[1].swap(false, Ordering::AcqRel) {
            out.push(HotkeyId::PasteStack);
        }
        out
    }

    fn ensure_hotkey_hook_thread(&self) -> Result<()> {
        if self
            .hotkey_hook_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Ok(());
        }
        std::thread::Builder::new()
            .name("apaste-win32-hotkey-hook".to_owned())
            .spawn(move || unsafe {
                let hook: HHOOK = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(hotkey_ll_proc),
                    std::ptr::null_mut(),
                    0,
                );
                if hook.is_null() {
                    return;
                }
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                UnhookWindowsHookEx(hook);
            })
            .map_err(|e| PlatformError::Hotkey(e.to_string()))?;
        Ok(())
    }

    pub fn start_outside_click_monitor(&self) {
        if !self.outside_hook_stop.swap(false, Ordering::AcqRel) {
            return;
        }
        OUTSIDE_CLICK_FIRED.store(false, Ordering::Release);
        let stop = Arc::clone(&self.outside_hook_stop);
        let _ = std::thread::Builder::new()
            .name("apaste-win32-outside-click".to_owned())
            .spawn(move || unsafe {
                let hook = SetWindowsHookExW(
                    WH_MOUSE_LL,
                    Some(outside_click_mouse_proc),
                    std::ptr::null_mut(),
                    0,
                );
                if hook.is_null() {
                    return;
                }
                let mut msg: MSG = std::mem::zeroed();
                while !stop.load(Ordering::Acquire) {
                    if windows_sys::Win32::UI::WindowsAndMessaging::PeekMessageW(
                        &mut msg,
                        std::ptr::null_mut(),
                        0,
                        0,
                        1,
                    ) != 0
                    {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    } else {
                        std::thread::sleep(Duration::from_millis(16));
                    }
                }
                UnhookWindowsHookEx(hook);
            });
    }

    pub fn stop_outside_click_monitor(&self) {
        self.outside_hook_stop.store(true, Ordering::Release);
    }

    pub fn take_outside_click_dismiss(&self) -> bool {
        OUTSIDE_CLICK_FIRED.swap(false, Ordering::AcqRel)
    }

    pub fn start_clipboard_watcher(
        &self,
        on_snapshot: Arc<dyn Fn(ClipboardSnapshot) + Send + Sync + 'static>,
    ) -> Result<()> {
        let last_written = Arc::clone(&self.last_written_seq);
        let hwnd_slot = Arc::clone(&self.watcher_hwnd);

        std::thread::Builder::new()
            .name("apaste-win32-clipboard".to_owned())
            .spawn(move || unsafe {
                let class_name: Vec<u16> = "aPasteClipboardWatcher\0".encode_utf16().collect();
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(clipboard_wnd_proc),
                    lpszClassName: class_name.as_ptr(),
                    ..std::mem::zeroed()
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    class_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    return;
                }
                hwnd_slot.store(hwnd as u32, Ordering::Release);
                AddClipboardFormatListener(hwnd);

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, hwnd, 0, 0) > 0 {
                    if msg.message == WM_USER + 1 {
                        break;
                    }
                    if msg.message == WM_CLIPBOARDUPDATE {
                        let seq = GetClipboardSequenceNumber();
                        if seq != last_written.load(Ordering::Acquire)
                            && let Some(snap) = read_win32_clipboard()
                        {
                            on_snapshot(snap);
                        }
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                RemoveClipboardFormatListener(hwnd);
                DestroyWindow(hwnd);
            })
            .map_err(|e| PlatformError::Clipboard(e.to_string()))?;
        Ok(())
    }

    pub fn stop_clipboard_watcher(&self) {
        let raw = self.watcher_hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                PostMessageW(raw as HWND, WM_USER + 1, 0, 0);
            }
        }
    }

    pub fn write_clipboard(&self, payload: &PastePayload) -> Result<()> {
        if !open_clipboard_with_retry() {
            return Err(PlatformError::Clipboard(
                "failed to open Windows clipboard".to_owned(),
            ));
        }
        unsafe {
            EmptyClipboard();
            match payload {
                PastePayload::Text(text) => {
                    set_unicode_text(text);
                }
                PastePayload::RichText { plain, html } => {
                    set_unicode_text(plain);
                    let cf_html = register_format("HTML Format");
                    let wrapped = wrap_cf_html(html);
                    set_global_bytes(cf_html, wrapped.as_bytes());
                }
                PastePayload::ImagePng(png) => {
                    let cf_png = register_format("PNG");
                    set_global_bytes(cf_png, png);
                }
                PastePayload::Files(paths) => {
                    let _ = paths;
                    set_unicode_text(&paths.join("\n"));
                }
            }
            CloseClipboard();
            self.last_written_seq
                .store(GetClipboardSequenceNumber(), Ordering::Release);
        }
        Ok(())
    }

    pub fn trigger_paste(&self, target_hint: Option<&str>) -> PasteOutcome {
        unsafe {
            if let Some(raw) = target_hint
                && let Ok(val) = raw.trim().parse::<isize>()
            {
                let target = val as HWND;
                if !target.is_null() && IsWindow(target) != 0 {
                    let cur_tid = GetCurrentThreadId();
                    let fg = GetForegroundWindow();
                    let fg_tid = if fg.is_null() {
                        0
                    } else {
                        GetWindowThreadProcessId(fg, std::ptr::null_mut())
                    };
                    let target_tid = GetWindowThreadProcessId(target, std::ptr::null_mut());
                    if fg_tid != 0 && fg_tid != cur_tid {
                        AttachThreadInput(cur_tid, fg_tid, 1);
                    }
                    if target_tid != 0 && target_tid != cur_tid {
                        AttachThreadInput(cur_tid, target_tid, 1);
                    }
                    SetForegroundWindow(target);
                    if target_tid != 0 && target_tid != cur_tid {
                        AttachThreadInput(cur_tid, target_tid, 0);
                    }
                    if fg_tid != 0 && fg_tid != cur_tid {
                        AttachThreadInput(cur_tid, fg_tid, 0);
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
            }

            release_held_modifiers();
            let inputs = [
                make_key_input(VK_CONTROL, 0),
                make_key_input(0x56, 0),
                make_key_input(0x56, KEYEVENTF_KEYUP),
                make_key_input(VK_CONTROL, KEYEVENTF_KEYUP),
            ];
            let sent = SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
            if sent < inputs.len() as u32 {
                return PasteOutcome::copied_only(
                    "Copied to clipboard — target window may be elevated; press Ctrl+V manually",
                );
            }
        }
        PasteOutcome::pasted()
    }
}

unsafe extern "system" fn clipboard_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn hotkey_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam != 0 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if info.dwExtraInfo != APASTE_INPUT_MARKER {
            let is_down = wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN;
            let is_up = wparam as u32 == WM_KEYUP || wparam as u32 == WM_SYSKEYUP;
            if is_down {
                for (idx, slot) in HOOK_SLOTS.iter().enumerate() {
                    let packed = slot.load(Ordering::Acquire);
                    if (packed & (1 << 16)) == 0 {
                        continue;
                    }
                    let target_vk = packed & 0xFF;
                    if info.vkCode != target_vk {
                        continue;
                    }
                    let req_mods = (packed >> 8) & 0xFF;
                    let cur_mods = current_async_modifiers();
                    if cur_mods == req_mods {
                        HOOK_FIRED[idx].store(true, Ordering::Release);
                        if (req_mods & (2 | 8)) != 0 {
                            let mask = [
                                make_key_input(MASK_VK, 0),
                                make_key_input(MASK_VK, KEYEVENTF_KEYUP),
                            ];
                            unsafe {
                                SendInput(
                                    mask.len() as u32,
                                    mask.as_ptr(),
                                    std::mem::size_of::<INPUT>() as i32,
                                );
                            }
                        }
                        return 1;
                    }
                }
            } else if is_up {
                // Allow key-ups to pass cleanly unless matched
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn outside_click_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0
        && matches!(
            wparam as u32,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        )
        && lparam != 0
    {
        let pt = unsafe { *(lparam as *const POINT) };
        let hwnd = unsafe { WindowFromPoint(pt) };
        let mut pid = 0u32;
        if !hwnd.is_null() {
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
            }
        }
        if pid != unsafe { GetCurrentProcessId() } {
            OUTSIDE_CLICK_FIRED.store(true, Ordering::Release);
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

fn current_async_modifiers() -> u32 {
    let mut mods = 0u32;
    unsafe {
        if (GetAsyncKeyState(i32::from(VK_CONTROL)) as u16 & 0x8000) != 0 {
            mods |= 1;
        }
        if (GetAsyncKeyState(i32::from(VK_MENU)) as u16 & 0x8000) != 0 {
            mods |= 2;
        }
        if (GetAsyncKeyState(i32::from(VK_SHIFT)) as u16 & 0x8000) != 0 {
            mods |= 4;
        }
        if (GetAsyncKeyState(i32::from(VK_LWIN)) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(i32::from(VK_RWIN)) as u16 & 0x8000) != 0
        {
            mods |= 8;
        }
    }
    mods
}

unsafe fn release_held_modifiers() {
    let mut releases = Vec::new();
    for vk in [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_CONTROL] {
        if (unsafe { GetAsyncKeyState(i32::from(vk)) } as u16 & 0x8000) != 0 {
            releases.push(make_key_input(vk, KEYEVENTF_KEYUP));
        }
    }
    if !releases.is_empty() {
        unsafe {
            SendInput(
                releases.len() as u32,
                releases.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }
}

fn make_key_input(vk: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: APASTE_INPUT_MARKER,
            },
        },
    }
}

fn open_clipboard_with_retry() -> bool {
    for _ in 0..6 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    false
}

unsafe fn register_format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}

unsafe fn set_unicode_text(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
    unsafe {
        set_global_bytes(CF_UNICODETEXT, bytes);
    }
}

unsafe fn set_global_bytes(format: u32, bytes: &[u8]) {
    let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
    if hmem.is_null() {
        return;
    }
    let ptr = unsafe { GlobalLock(hmem) };
    if !ptr.is_null() {
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
            GlobalUnlock(hmem);
            SetClipboardData(format, hmem);
        }
    }
}

fn wrap_cf_html(html: &str) -> String {
    let header_placeholder = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
    let prefix = "<html><body><!--StartFragment-->";
    let suffix = "<!--EndFragment--></body></html>";
    let start_html = header_placeholder.len();
    let start_frag = start_html + prefix.len();
    let end_frag = start_frag + html.len();
    let end_html = end_frag + suffix.len();
    format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_frag:010}\r\nEndFragment:{end_frag:010}\r\n{prefix}{html}{suffix}"
    )
}

unsafe fn read_win32_clipboard() -> Option<ClipboardSnapshot> {
    if !open_clipboard_with_retry() {
        return None;
    }
    let result = read_win32_clipboard_inner();
    unsafe {
        CloseClipboard();
    }
    result
}

fn read_win32_clipboard_inner() -> Option<ClipboardSnapshot> {
    unsafe {
        // Privacy check BEFORE reading payloads
        let cf_exclude = register_format("ExcludeClipboardContentFromMonitorProcessing");
        if cf_exclude != 0 && IsClipboardFormatAvailable(cf_exclude) != 0 {
            return Some(ClipboardSnapshot {
                is_concealed: true,
                ..Default::default()
            });
        }
        let cf_history = register_format("CanIncludeInClipboardHistory");
        if cf_history != 0 && IsClipboardFormatAvailable(cf_history) != 0 {
            let h = GetClipboardData(cf_history);
            if !h.is_null() {
                let p = GlobalLock(h);
                if !p.is_null() {
                    let allow = *(p.cast::<u32>());
                    GlobalUnlock(h);
                    if allow == 0 {
                        return Some(ClipboardSnapshot {
                            is_concealed: true,
                            ..Default::default()
                        });
                    }
                }
            }
        }

        let source_app = read_foreground_app();

        // 1. CF_HDROP
        if IsClipboardFormatAvailable(CF_HDROP) != 0 {
            let h = GetClipboardData(CF_HDROP);
            if !h.is_null() {
                let count = DragQueryFileW(h as _, u32::MAX, std::ptr::null_mut(), 0);
                let mut paths = Vec::new();
                for i in 0..count {
                    let len = DragQueryFileW(h as _, i, std::ptr::null_mut(), 0);
                    if len > 0 {
                        let mut buf = vec![0u16; (len + 1) as usize];
                        DragQueryFileW(h as _, i, buf.as_mut_ptr(), len + 1);
                        let path = String::from_utf16_lossy(&buf[..len as usize]);
                        if !path.is_empty() {
                            paths.push(path);
                        }
                    }
                }
                if !paths.is_empty() {
                    return Some(ClipboardSnapshot {
                        file_paths: paths,
                        source_app,
                        ..Default::default()
                    });
                }
            }
        }

        // 2. PNG
        let cf_png = register_format("PNG");
        if cf_png != 0 && IsClipboardFormatAvailable(cf_png) != 0 {
            let h = GetClipboardData(cf_png);
            if !h.is_null() {
                let size = windows_sys::Win32::System::Memory::GlobalSize(h);
                let p = GlobalLock(h);
                if !p.is_null() && size > 0 {
                    let bytes = std::slice::from_raw_parts(p.cast::<u8>(), size).to_vec();
                    GlobalUnlock(h);
                    return Some(ClipboardSnapshot {
                        image_bytes: Some(bytes),
                        source_app,
                        ..Default::default()
                    });
                }
            }
        }

        // 3. Text
        if IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 {
            let h = GetClipboardData(CF_UNICODETEXT);
            if !h.is_null() {
                let p = GlobalLock(h);
                if !p.is_null() {
                    let mut len = 0usize;
                    let ptr = p.cast::<u16>();
                    while *ptr.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(ptr, len);
                    let text = String::from_utf16_lossy(slice);
                    GlobalUnlock(h);
                    return Some(ClipboardSnapshot {
                        plain_text: Some(text),
                        source_app,
                        ..Default::default()
                    });
                }
            }
        }

        None
    }
}

fn read_foreground_app() -> SourceAppInfo {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return SourceAppInfo::default();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return SourceAppInfo::default();
        }
        let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc.is_null() {
            return SourceAppInfo::default();
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok: BOOL = QueryFullProcessImageNameW(proc, 0, buf.as_mut_ptr(), &mut len);
        windows_sys::Win32::Foundation::CloseHandle(proc);
        if ok == 0 || len == 0 {
            return SourceAppInfo::default();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        let exe = std::path::Path::new(&full)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&full)
            .to_owned();
        let stem = std::path::Path::new(&exe)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&exe)
            .to_owned();
        SourceAppInfo {
            app_id: Some(exe),
            app_name: Some(stem),
            app_icon_path: None,
        }
    }
}

fn read_foreground_display_hint() -> Option<NativeDisplayHint> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == GetCurrentProcessId() {
            return None;
        }
        let mut class_buf = [0u16; 128];
        let clen = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        if clen > 0 {
            let class_name = String::from_utf16_lossy(&class_buf[..clen as usize]);
            if matches!(
                class_name.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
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
