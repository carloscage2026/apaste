use super::focus;
use crate::PastePayload;
use crate::codecs::{dib_to_png, extract_cf_html, png_to_dib, wrap_cf_html};
use crate::error::{PlatformError, Result};
use apaste_core::model::{ClipboardSnapshot, SourceAppInfo};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    BOOL, CloseHandle, GlobalFree, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Shell::{DROPFILES, DragQueryFileW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EVENT_SYSTEM_FOREGROUND,
    GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, HWND_MESSAGE, MSG, PostMessageW,
    RegisterClassW, TranslateMessage, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_CLIPBOARDUPDATE, WM_USER, WNDCLASSW,
};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const WM_STOP_WATCHER: u32 = WM_USER + 1;

static CF_HTML_FORMAT: AtomicU32 = AtomicU32::new(0);
static CF_PNG_FORMAT: AtomicU32 = AtomicU32::new(0);
static CF_EXCLUDE_MONITOR: AtomicU32 = AtomicU32::new(0);
static CF_CAN_INCLUDE_HISTORY: AtomicU32 = AtomicU32::new(0);

/// Win32 clipboard watcher (`WM_CLIPBOARDUPDATE`), privacy filter, and payload writer.
pub(super) struct Win32Clipboard {
    last_written_seq: Arc<AtomicU32>,
    writing_self: Arc<AtomicBool>,
    watcher_hwnd: Arc<AtomicIsize>,
}

impl Win32Clipboard {
    pub(super) fn new() -> Self {
        Self {
            last_written_seq: Arc::new(AtomicU32::new(0)),
            writing_self: Arc::new(AtomicBool::new(false)),
            watcher_hwnd: Arc::new(AtomicIsize::new(0)),
        }
    }

    pub(super) fn start_watcher(
        &self,
        on_snapshot: Arc<dyn Fn(ClipboardSnapshot) + Send + Sync + 'static>,
    ) -> Result<()> {
        focus::seed_initial_foreground_hwnd();

        let last_written = Arc::clone(&self.last_written_seq);
        let writing_self = Arc::clone(&self.writing_self);
        let hwnd_slot = Arc::clone(&self.watcher_hwnd);

        std::thread::Builder::new()
            .name("apaste-win32-clipboard".to_owned())
            .spawn(move || unsafe {
                let class_name: Vec<u16> =
                    format!("aPasteClipboardWatcher_{}\0", GetCurrentProcessId())
                        .encode_utf16()
                        .collect();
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
                hwnd_slot.store(hwnd as isize, Ordering::Release);
                AddClipboardFormatListener(hwnd);

                // Track external foreground window changes on this existing message loop so
                // clicking the tray icon (which activates Shell_TrayWnd) still knows the prior
                // user editor window for Direct Paste.
                let fg_hook: HWINEVENTHOOK = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    std::ptr::null_mut(),
                    Some(foreground_win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    if msg.hwnd == hwnd && msg.message == WM_STOP_WATCHER {
                        break;
                    }
                    if msg.hwnd == hwnd && msg.message == WM_CLIPBOARDUPDATE {
                        if writing_self.load(Ordering::Acquire) {
                            continue;
                        }
                        let seq = GetClipboardSequenceNumber();
                        if seq != 0 && seq == last_written.load(Ordering::Acquire) {
                            continue;
                        }
                        if let Some(snap) = read_win32_clipboard() {
                            on_snapshot(snap);
                        }
                        continue;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                if !fg_hook.is_null() {
                    UnhookWinEvent(fg_hook);
                }
                RemoveClipboardFormatListener(hwnd);
                DestroyWindow(hwnd);
                hwnd_slot.store(0, Ordering::Release);
            })
            .map_err(|e| PlatformError::Clipboard(e.to_string()))?;
        Ok(())
    }

    pub(super) fn stop_watcher(&self) {
        let raw = self.watcher_hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                PostMessageW(raw as HWND, WM_STOP_WATCHER, 0, 0);
            }
        }
    }

    pub(super) fn write_clipboard(&self, payload: &PastePayload) -> Result<()> {
        // Drop order matters: `_clip_guard` closes the clipboard before `_self_guard`
        // snapshots `GetClipboardSequenceNumber()` and clears `writing_self`.
        let _self_guard = WritingSelfGuard::enter(&self.writing_self, &self.last_written_seq);
        let _clip_guard = ClipboardOpenGuard::open_with_retry().ok_or_else(|| {
            PlatformError::Clipboard("failed to open Windows clipboard".to_owned())
        })?;

        unsafe {
            EmptyClipboard();
            match payload {
                PastePayload::Text(text) => set_unicode_text(text),
                PastePayload::RichText { plain, html } => {
                    set_unicode_text(plain)?;
                    let cf_html = cached_format(&CF_HTML_FORMAT, "HTML Format");
                    if cf_html != 0 {
                        let wrapped = wrap_cf_html(html);
                        let _ = set_global_bytes(cf_html, wrapped.as_bytes());
                    }
                    Ok(())
                }
                PastePayload::ImagePng(png) => {
                    let cf_png = cached_format(&CF_PNG_FORMAT, "PNG");
                    let png_ok = cf_png != 0 && set_global_bytes(cf_png, png).is_ok();
                    let dib_ok =
                        png_to_dib(png).is_some_and(|dib| set_global_bytes(CF_DIB, &dib).is_ok());
                    if png_ok || dib_ok {
                        Ok(())
                    } else {
                        Err(PlatformError::Clipboard(
                            "failed to write image to Windows clipboard".to_owned(),
                        ))
                    }
                }
                PastePayload::Files(paths) => {
                    if paths.is_empty() {
                        Err(PlatformError::Clipboard("empty file path list".to_owned()))
                    } else {
                        set_hdrop_files(paths)
                    }
                }
            }
        }
    }
}

struct ClipboardOpenGuard;

impl ClipboardOpenGuard {
    fn open_with_retry() -> Option<Self> {
        for _ in 0..8 {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Some(Self);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        None
    }
}

impl Drop for ClipboardOpenGuard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

struct WritingSelfGuard<'a> {
    flag: &'a AtomicBool,
    seq: &'a AtomicU32,
}

impl<'a> WritingSelfGuard<'a> {
    fn enter(flag: &'a AtomicBool, seq: &'a AtomicU32) -> Self {
        flag.store(true, Ordering::Release);
        Self { flag, seq }
    }
}

impl Drop for WritingSelfGuard<'_> {
    fn drop(&mut self) {
        self.seq
            .store(unsafe { GetClipboardSequenceNumber() }, Ordering::Release);
        self.flag.store(false, Ordering::Release);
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

unsafe extern "system" fn foreground_win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    focus::record_foreground_hwnd(hwnd);
}

fn cached_format(slot: &AtomicU32, name: &str) -> u32 {
    let existing = slot.load(Ordering::Relaxed);
    if existing != 0 {
        return existing;
    }
    let registered = unsafe { register_format(name) };
    if registered != 0 {
        slot.store(registered, Ordering::Relaxed);
    }
    registered
}

unsafe fn register_format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}

unsafe fn set_unicode_text(text: &str) -> Result<()> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
    unsafe { set_global_bytes(CF_UNICODETEXT, bytes) }
}

unsafe fn set_hdrop_files(paths: &[String]) -> Result<()> {
    let header_size = std::mem::size_of::<DROPFILES>();
    let dropfiles = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };
    let mut wide_units: Vec<u16> = Vec::new();
    for p in paths {
        wide_units.extend(p.encode_utf16());
        wide_units.push(0);
    }
    wide_units.push(0);

    let mut buf = vec![0u8; header_size + wide_units.len() * 2];
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&raw const dropfiles).cast::<u8>(),
            buf.as_mut_ptr(),
            header_size,
        );
    }
    for (idx, unit) in wide_units.iter().enumerate() {
        let le = unit.to_le_bytes();
        let pos = header_size + idx * 2;
        buf[pos] = le[0];
        buf[pos + 1] = le[1];
    }
    unsafe { set_global_bytes(CF_HDROP, &buf) }
}

unsafe fn set_global_bytes(format: u32, bytes: &[u8]) -> Result<()> {
    let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len().max(1)) };
    if hmem.is_null() {
        return Err(PlatformError::Clipboard("GlobalAlloc failed".to_owned()));
    }
    let ptr = unsafe { GlobalLock(hmem) };
    if ptr.is_null() {
        unsafe {
            GlobalFree(hmem);
        }
        return Err(PlatformError::Clipboard(
            "GlobalLock returned null".to_owned(),
        ));
    }
    if !bytes.is_empty() {
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        }
    }
    unsafe {
        GlobalUnlock(hmem);
        if SetClipboardData(format, hmem).is_null() {
            GlobalFree(hmem);
            return Err(PlatformError::Clipboard(format!(
                "SetClipboardData({format}) failed"
            )));
        }
    }
    Ok(())
}

unsafe fn read_global_bytes(format: u32) -> Option<Vec<u8>> {
    let h = unsafe { GetClipboardData(format) };
    if h.is_null() {
        return None;
    }
    let size = unsafe { GlobalSize(h) };
    if size == 0 {
        return None;
    }
    let p = unsafe { GlobalLock(h) };
    if p.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), size) }.to_vec();
    unsafe {
        GlobalUnlock(h);
    }
    Some(bytes)
}

fn read_win32_clipboard() -> Option<ClipboardSnapshot> {
    let _clip_guard = ClipboardOpenGuard::open_with_retry()?;

    // Privacy check MUST run before reading any payload data.
    if unsafe { is_concealed_clipboard() } {
        return Some(ClipboardSnapshot {
            is_concealed: true,
            ..Default::default()
        });
    }

    let source_app = read_foreground_app();

    // 1. CF_HDROP (copied files)
    if let Some(file_paths) = unsafe { read_hdrop_files() } {
        return Some(ClipboardSnapshot {
            file_paths,
            source_app,
            ..Default::default()
        });
    }

    // 2. Images: PNG first, then CF_DIB (Snipping Tool, PrintScreen, Paint, Office, etc.)
    if let Some(image_bytes) = unsafe { read_clipboard_image() } {
        return Some(ClipboardSnapshot {
            image_bytes: Some(image_bytes),
            source_app,
            ..Default::default()
        });
    }

    // 3. HTML Format + Plain Text
    let (plain_text, html) = unsafe { read_html_and_text() };
    if plain_text.is_some() || html.is_some() {
        return Some(ClipboardSnapshot {
            plain_text,
            html,
            source_app,
            ..Default::default()
        });
    }

    None
}

unsafe fn is_concealed_clipboard() -> bool {
    let cf_exclude = cached_format(
        &CF_EXCLUDE_MONITOR,
        "ExcludeClipboardContentFromMonitorProcessing",
    );
    if cf_exclude != 0 && unsafe { IsClipboardFormatAvailable(cf_exclude) } != 0 {
        return true;
    }

    let cf_history = cached_format(&CF_CAN_INCLUDE_HISTORY, "CanIncludeInClipboardHistory");
    if cf_history != 0
        && unsafe { IsClipboardFormatAvailable(cf_history) } != 0
        && let Some(bytes) = unsafe { read_global_bytes(cf_history) }
        && bytes.len() >= 4
    {
        let allow = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if allow == 0 {
            return true;
        }
    }

    false
}

unsafe fn read_hdrop_files() -> Option<Vec<String>> {
    if unsafe { IsClipboardFormatAvailable(CF_HDROP) } == 0 {
        return None;
    }
    let h = unsafe { GetClipboardData(CF_HDROP) };
    if h.is_null() {
        return None;
    }
    let count = unsafe { DragQueryFileW(h as _, u32::MAX, std::ptr::null_mut(), 0) };
    let mut paths = Vec::new();
    for i in 0..count {
        let len = unsafe { DragQueryFileW(h as _, i, std::ptr::null_mut(), 0) };
        if len > 0 {
            let mut buf = vec![0u16; (len + 1) as usize];
            unsafe {
                DragQueryFileW(h as _, i, buf.as_mut_ptr(), len + 1);
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            if !path.is_empty() {
                paths.push(path);
            }
        }
    }
    (!paths.is_empty()).then_some(paths)
}

unsafe fn read_clipboard_image() -> Option<Vec<u8>> {
    let cf_png = cached_format(&CF_PNG_FORMAT, "PNG");
    if cf_png != 0
        && unsafe { IsClipboardFormatAvailable(cf_png) } != 0
        && let Some(bytes) = unsafe { read_global_bytes(cf_png) }
        && !bytes.is_empty()
    {
        return Some(bytes);
    }

    if unsafe { IsClipboardFormatAvailable(CF_DIB) } != 0
        && let Some(dib) = unsafe { read_global_bytes(CF_DIB) }
        && let Some(png) = dib_to_png(&dib)
    {
        return Some(png);
    }

    None
}

unsafe fn read_html_and_text() -> (Option<String>, Option<String>) {
    let cf_html = cached_format(&CF_HTML_FORMAT, "HTML Format");
    let html = if cf_html != 0 && unsafe { IsClipboardFormatAvailable(cf_html) } != 0 {
        unsafe { read_global_bytes(cf_html) }.and_then(|bytes| extract_cf_html(&bytes))
    } else {
        None
    };

    let plain_text = if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } != 0 {
        unsafe { read_global_bytes(CF_UNICODETEXT) }.and_then(|raw| decode_utf16le_nul(&raw))
    } else {
        None
    };

    (plain_text, html)
}

fn decode_utf16le_nul(raw: &[u8]) -> Option<String> {
    let mut wide = Vec::with_capacity(raw.len() / 2);
    for chunk in raw.as_chunks::<2>().0 {
        let unit = u16::from_le_bytes([chunk[0], chunk[1]]);
        if unit == 0 {
            break;
        }
        wide.push(unit);
    }
    (!wide.is_empty()).then(|| String::from_utf16_lossy(&wide))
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
        CloseHandle(proc);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_nul_terminated_utf16le() {
        let wide: Vec<u16> = "Hello 世界\0ignored".encode_utf16().collect();
        let bytes: Vec<u8> = wide.into_iter().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode_utf16le_nul(&bytes).as_deref(), Some("Hello 世界"));
        assert_eq!(decode_utf16le_nul(&[0, 0]), None);
    }
}
