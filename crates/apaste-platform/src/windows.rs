#![cfg(target_os = "windows")]

use crate::codecs::{dib_to_png, extract_cf_html, png_to_dib, wrap_cf_html};
use crate::display::{ActiveDisplayContext, NativeDisplayHint, ScreenPoint, ScreenRect};
use crate::error::{PlatformError, Result};
use crate::hotkey::{HotkeyId, HotkeySpec};
use crate::keycodes::{
    CapturedKeyEvent, RawModifierState, WinSwallowState, build_captured_modifiers,
    capture_decision, key_name_to_win32_vk, win32_vk_to_w3c_code,
};
use crate::{PasteOutcome, PastePayload, PermissionStatus};
use apaste_core::model::{ClipboardSnapshot, SourceAppInfo};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    BOOL, GlobalFree, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW,
    MonitorFromPoint, MonitorFromWindow,
};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, SetActiveWindow, SetFocus, VK_CONTROL, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::{DROPFILES, DragQueryFileW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, CallNextHookEx, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EnumWindows, GA_ROOT, GA_ROOTOWNER,
    GWL_EXSTYLE, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    HHOOK, HWND_MESSAGE, ICON_BIG, ICON_SMALL, IMAGE_ICON, IsIconic, IsWindow, IsWindowVisible,
    KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LR_SHARED, LoadImageW, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
    PeekMessageW, PostMessageW, PostThreadMessageW, RegisterClassW, SM_CXICON, SM_CXSMICON,
    SM_CYICON, SM_CYSMICON, SW_HIDE, SW_RESTORE, SendMessageW, SetForegroundWindow,
    SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CLIPBOARDUPDATE, WM_KEYDOWN,
    WM_KEYUP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN, WM_SETICON, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_USER, WM_XBUTTONDOWN, WNDCLASSW, WS_EX_TOPMOST, WindowFromPoint,
};

const APASTE_INPUT_MARKER: usize = 0x6150_4153;
const MASK_VK: u16 = 0xE8;
const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const MAX_HOOK_SLOTS: usize = 4;
const WM_STOP_WATCHER: u32 = WM_USER + 1;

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
static OUTSIDE_DRAWER_HWND: AtomicIsize = AtomicIsize::new(0);
static LAST_EXTERNAL_HWND: AtomicIsize = AtomicIsize::new(0);
static CAPTURE_WIN_SWALLOWED: AtomicU8 = AtomicU8::new(0);
static CAPTURED_KEYS: OnceLock<Mutex<VecDeque<CapturedKeyEvent>>> = OnceLock::new();

fn captured_keys_queue() -> &'static Mutex<VecDeque<CapturedKeyEvent>> {
    CAPTURED_KEYS.get_or_init(|| Mutex::new(VecDeque::new()))
}

type LlHookProc = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

/// Dedicated Win32 message-loop thread owning a single low-level hook (`WH_KEYBOARD_LL` / `WH_MOUSE_LL`).
///
/// Uses blocking `GetMessageW` instead of polling + sleep so Windows never evicts the hook
/// due to `LowLevelHooksTimeout` and global mouse/keyboard responsiveness is unaffected.
struct LlHookThread {
    stop_flag: Arc<AtomicBool>,
    tid: Arc<AtomicU32>,
    handle: Option<JoinHandle<()>>,
}

impl LlHookThread {
    fn spawn(name: &str, hook_id: i32, proc: LlHookProc) -> Result<Option<Self>> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let tid = Arc::new(AtomicU32::new(0));
        let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);

        let stop_clone = Arc::clone(&stop_flag);
        let tid_clone = Arc::clone(&tid);

        let handle = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || unsafe {
                // Force creation of this thread's USER message queue before publishing `tid`.
                let mut msg: MSG = std::mem::zeroed();
                let _ = PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                tid_clone.store(GetCurrentThreadId(), Ordering::Release);

                let hmod = GetModuleHandleW(std::ptr::null());
                let hook: HHOOK = SetWindowsHookExW(hook_id, Some(proc), hmod, 0);
                if hook.is_null() {
                    tid_clone.store(0, Ordering::Release);
                    let _ = ready_tx.send(false);
                    return;
                }

                let _ = ready_tx.send(true);

                while !stop_clone.load(Ordering::Acquire) {
                    let res = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                    if res <= 0 {
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                UnhookWindowsHookEx(hook);
                tid_clone.store(0, Ordering::Release);
            })
            .map_err(|e| PlatformError::Hotkey(e.to_string()))?;

        match ready_rx.recv() {
            Ok(true) => Ok(Some(Self {
                stop_flag,
                tid,
                handle: Some(handle),
            })),
            Ok(false) | Err(_) => {
                let _ = handle.join();
                Ok(None)
            }
        }
    }

    fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        let tid = self.tid.load(Ordering::Acquire);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
    }
}

impl Drop for LlHookThread {
    fn drop(&mut self) {
        self.stop();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub struct WindowsPlatform {
    last_written_seq: Arc<AtomicU32>,
    writing_self: Arc<AtomicBool>,
    watcher_hwnd: Arc<AtomicIsize>,
    outside_hook: Mutex<Option<LlHookThread>>,
    hotkey_hook: Mutex<Option<LlHookThread>>,
    capture_hook: Mutex<Option<LlHookThread>>,
}

impl WindowsPlatform {
    pub fn new() -> Self {
        Self {
            last_written_seq: Arc::new(AtomicU32::new(0)),
            writing_self: Arc::new(AtomicBool::new(false)),
            watcher_hwnd: Arc::new(AtomicIsize::new(0)),
            outside_hook: Mutex::new(None),
            hotkey_hook: Mutex::new(None),
            capture_hook: Mutex::new(None),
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

    /// Capture the best target window to restore focus to for Direct Paste.
    ///
    /// Ignores aPaste's own windows and Windows Shell/taskbar windows (e.g., when summoned via
    /// the system tray icon), falling back to the last valid external foreground window tracked
    /// by `EVENT_SYSTEM_FOREGROUND`.
    pub fn capture_foreground_target(&self) -> Option<String> {
        let fg = unsafe { GetForegroundWindow() };
        if is_eligible_paste_target(fg) {
            LAST_EXTERNAL_HWND.store(fg as isize, Ordering::Release);
            return Some((fg as isize).to_string());
        }
        let fallback = LAST_EXTERNAL_HWND.load(Ordering::Acquire) as HWND;
        if is_eligible_paste_target(fallback) {
            return Some((fallback as isize).to_string());
        }
        None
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

    pub fn list_native_displays(&self) -> Vec<NativeDisplayHint> {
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

    /// Bring aPaste's drawer window to the OS foreground and assign Win32 keyboard focus.
    pub fn activate_drawer_window(&self, hwnd_hint: Option<isize>, title_hint: &str) {
        let target = hwnd_hint
            .filter(|&raw| raw != 0)
            .map(|raw| raw as HWND)
            .filter(|&h| unsafe { IsWindow(h) != 0 })
            .or_else(|| find_own_drawer_window(Some(title_hint)));
        let Some(drawer_hwnd) = target else {
            return;
        };

        unsafe {
            // Already OS foreground: just ensure Win32 keyboard focus without re-running
            // AttachThreadInput / SetForegroundWindow churn on follow-up ticks.
            if GetForegroundWindow() == drawer_hwnd {
                if GetFocus() != drawer_hwnd {
                    let _ = SetFocus(drawer_hwnd);
                }
                return;
            }

            let own_pid = GetCurrentProcessId();
            let _ = AllowSetForegroundWindow(own_pid);
            restore_foreground_window(drawer_hwnd);

            // If Windows Foreground Lock still kept focus on the previous app, inject an
            // unassigned mask key (0xE8 — never activates Start Menu or Alt menu bars) to
            // satisfy the foreground input requirement, then retry SetForegroundWindow.
            // Do NOT call SetActiveWindow before confirming OS foreground: a premature
            // thread-local WM_ACTIVATE(WA_ACTIVE) immediately bounces to WM_ACTIVATE(WA_INACTIVE)
            // when the retry AttachThreadInput merges with the external foreground thread.
            if GetForegroundWindow() != drawer_hwnd {
                inject_mask_key();
                restore_foreground_window(drawer_hwnd);
            }

            if GetForegroundWindow() == drawer_hwnd {
                let _ = BringWindowToTop(drawer_hwnd);
                let _ = SetActiveWindow(drawer_hwnd);
                let _ = SetFocus(drawer_hwnd);
            }
        }
    }

    /// Synchronously hide a window before GPUI tears it down so Direct Paste can immediately
    /// restore foreground focus to the previous application without racing `DestroyWindow`.
    pub fn hide_window_immediately(&self, hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let h = hwnd as HWND;
        unsafe {
            if IsWindow(h) != 0 {
                ShowWindow(h, SW_HIDE);
            }
        }
    }

    /// Assign crisp native small (`ICON_SMALL`) and big (`ICON_BIG`) icons from embedded EXE
    /// resource ID 1 to a top-level Win32 window (e.g., Settings titlebar & taskbar button).
    pub fn apply_window_icon(&self, hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let h = hwnd as HWND;
        unsafe {
            if IsWindow(h) == 0 {
                return;
            }
            let hmod = GetModuleHandleW(std::ptr::null());
            let res_id = std::ptr::without_provenance::<u16>(1);
            let small_w = GetSystemMetrics(SM_CXSMICON);
            let small_h = GetSystemMetrics(SM_CYSMICON);
            let big_w = GetSystemMetrics(SM_CXICON);
            let big_h = GetSystemMetrics(SM_CYICON);

            let small_icon = LoadImageW(hmod, res_id, IMAGE_ICON, small_w, small_h, LR_SHARED);
            if !small_icon.is_null() {
                SendMessageW(h, WM_SETICON, ICON_SMALL as WPARAM, small_icon as LPARAM);
            }
            let big_icon = LoadImageW(hmod, res_id, IMAGE_ICON, big_w, big_h, LR_SHARED);
            if !big_icon.is_null() {
                SendMessageW(h, WM_SETICON, ICON_BIG as WPARAM, big_icon as LPARAM);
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
        let mut guard = self
            .hotkey_hook
            .lock()
            .map_err(|_| PlatformError::Hotkey("hotkey hook mutex poisoned".to_owned()))?;
        if guard.is_some() {
            return Ok(());
        }
        let thread =
            LlHookThread::spawn("apaste-win32-hotkey-hook", WH_KEYBOARD_LL, hotkey_ll_proc)?;
        *guard = thread;
        Ok(())
    }

    /// Start OS-level keyboard interception for shortcut recording (allows capturing `Win+V`).
    pub fn start_shortcut_capture(&self) -> Result<bool> {
        CAPTURE_WIN_SWALLOWED.store(0, Ordering::SeqCst);
        if let Ok(mut q) = captured_keys_queue().lock() {
            q.clear();
        }
        let mut guard = self
            .capture_hook
            .lock()
            .map_err(|_| PlatformError::Hotkey("capture hook mutex poisoned".to_owned()))?;
        if guard.is_some() {
            return Ok(true);
        }
        let thread = LlHookThread::spawn(
            "apaste-win32-shortcut-capture",
            WH_KEYBOARD_LL,
            shortcut_capture_ll_proc,
        )?;
        let active = thread.is_some();
        *guard = thread;
        Ok(active)
    }

    pub fn stop_shortcut_capture(&self) {
        CAPTURE_WIN_SWALLOWED.store(0, Ordering::SeqCst);
        if let Ok(mut guard) = self.capture_hook.lock() {
            *guard = None;
        }
        if let Ok(mut q) = captured_keys_queue().lock() {
            q.clear();
        }
    }

    pub fn drain_captured_keys(&self) -> Vec<CapturedKeyEvent> {
        captured_keys_queue()
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn start_outside_click_monitor(&self, drawer_hwnd: Option<isize>) {
        OUTSIDE_DRAWER_HWND.store(drawer_hwnd.unwrap_or(0), Ordering::Release);
        OUTSIDE_CLICK_FIRED.store(false, Ordering::Release);
        if let Ok(mut guard) = self.outside_hook.lock() {
            if guard.is_some() {
                return;
            }
            if let Ok(thread) = LlHookThread::spawn(
                "apaste-win32-outside-click",
                WH_MOUSE_LL,
                outside_click_mouse_proc,
            ) {
                *guard = thread;
            }
        }
    }

    pub fn stop_outside_click_monitor(&self) {
        OUTSIDE_DRAWER_HWND.store(0, Ordering::Release);
        OUTSIDE_CLICK_FIRED.store(false, Ordering::Release);
        if let Ok(mut guard) = self.outside_hook.lock() {
            *guard = None;
        }
    }

    pub fn take_outside_click_dismiss(&self) -> bool {
        OUTSIDE_CLICK_FIRED.swap(false, Ordering::AcqRel)
    }

    pub fn start_clipboard_watcher(
        &self,
        on_snapshot: Arc<dyn Fn(ClipboardSnapshot) + Send + Sync + 'static>,
    ) -> Result<()> {
        // Seed initial external foreground window before starting the hook.
        let initial_fg = unsafe { GetForegroundWindow() };
        if is_eligible_paste_target(initial_fg) {
            LAST_EXTERNAL_HWND.store(initial_fg as isize, Ordering::Release);
        }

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

    pub fn stop_clipboard_watcher(&self) {
        let raw = self.watcher_hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                PostMessageW(raw as HWND, WM_STOP_WATCHER, 0, 0);
            }
        }
    }

    pub fn write_clipboard(&self, payload: &PastePayload) -> Result<()> {
        let _guard = WritingSelfGuard::enter(&self.writing_self, &self.last_written_seq);
        if !open_clipboard_with_retry() {
            return Err(PlatformError::Clipboard(
                "failed to open Windows clipboard".to_owned(),
            ));
        }
        let write_result = unsafe {
            EmptyClipboard();
            match payload {
                PastePayload::Text(text) => set_unicode_text(text),
                PastePayload::RichText { plain, html } => {
                    set_unicode_text(plain)?;
                    let cf_html = register_format("HTML Format");
                    if cf_html != 0 {
                        let wrapped = wrap_cf_html(html);
                        let _ = set_global_bytes(cf_html, wrapped.as_bytes());
                    }
                    Ok(())
                }
                PastePayload::ImagePng(png) => {
                    let cf_png = register_format("PNG");
                    let png_ok = if cf_png != 0 {
                        set_global_bytes(cf_png, png).is_ok()
                    } else {
                        false
                    };
                    let dib_ok = if let Some(dib) = png_to_dib(png) {
                        set_global_bytes(CF_DIB, &dib).is_ok()
                    } else {
                        false
                    };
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
        };
        unsafe {
            CloseClipboard();
            self.last_written_seq
                .store(GetClipboardSequenceNumber(), Ordering::Release);
        }
        write_result
    }

    pub fn trigger_paste(&self, target_hint: Option<&str>) -> PasteOutcome {
        unsafe {
            // Ensure this worker thread owns a Win32 USER message queue so `AttachThreadInput`
            // succeeds when restoring foreground focus to the target application.
            let mut dummy: MSG = std::mem::zeroed();
            let _ = PeekMessageW(&mut dummy, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);

            let mut target_hwnd: Option<HWND> = None;
            if let Some(raw) = target_hint
                && let Ok(val) = raw.trim().parse::<isize>()
                && val != 0
            {
                let candidate = val as HWND;
                if !candidate.is_null() && IsWindow(candidate) != 0 {
                    target_hwnd = Some(candidate);
                }
            }

            if let Some(target) = target_hwnd {
                if IsIconic(target) != 0 {
                    ShowWindow(target, SW_RESTORE);
                }
                let mut target_pid = 0u32;
                GetWindowThreadProcessId(target, &mut target_pid);
                if target_pid != 0 {
                    let _ = AllowSetForegroundWindow(target_pid);
                }
                restore_foreground_window(target);
                let _ = BringWindowToTop(target);

                let target_root = GetAncestor(target, GA_ROOT);
                let mut focused = false;
                for attempt in 0..15 {
                    let fg = GetForegroundWindow();
                    if fg == target || (!target_root.is_null() && fg == target_root) {
                        focused = true;
                        break;
                    }
                    if attempt == 4 {
                        inject_mask_key();
                        restore_foreground_window(target);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }

                if !focused {
                    let fg = GetForegroundWindow();
                    let mut fg_pid = 0u32;
                    if !fg.is_null() {
                        GetWindowThreadProcessId(fg, &mut fg_pid);
                    }
                    // If our own window is somehow still foreground, do not inject Ctrl+V into it.
                    if fg.is_null() || fg_pid == GetCurrentProcessId() {
                        return PasteOutcome::copied_only(
                            "Copied to clipboard — could not focus target window; press Ctrl+V manually",
                        );
                    }
                }
            }

            release_held_modifiers();
            std::thread::sleep(Duration::from_millis(25));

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
    if is_eligible_paste_target(hwnd) {
        LAST_EXTERNAL_HWND.store(hwnd as isize, Ordering::Release);
    }
}

thread_local! {
    /// Virtual-key codes whose key-down the hotkey hook swallowed (hook thread only).
    static HOTKEY_SWALLOWED: RefCell<[u64; 4]> = const { RefCell::new([0; 4]) };
}

fn is_swallowed(vk: u8) -> bool {
    HOTKEY_SWALLOWED.with(|cell| {
        let bits = cell.borrow();
        (bits[(vk / 64) as usize] & (1u64 << (vk % 64))) != 0
    })
}

fn mark_swallowed(vk: u8) {
    HOTKEY_SWALLOWED.with(|cell| {
        let mut bits = cell.borrow_mut();
        bits[(vk / 64) as usize] |= 1u64 << (vk % 64);
    });
}

fn take_swallowed(vk: u8) -> bool {
    HOTKEY_SWALLOWED.with(|cell| {
        let mut bits = cell.borrow_mut();
        let word = &mut bits[(vk / 64) as usize];
        let mask = 1u64 << (vk % 64);
        let was_set = (*word & mask) != 0;
        *word &= !mask;
        was_set
    })
}

unsafe extern "system" fn hotkey_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam != 0 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if info.dwExtraInfo != APASTE_INPUT_MARKER
            && let Ok(vk_u8) = u8::try_from(info.vkCode)
        {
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
                        // Swallow OS auto-repeat WM_KEYDOWN without firing the toggle hotkey twice.
                        if !is_swallowed(vk_u8) {
                            HOOK_FIRED[idx].store(true, Ordering::Release);
                            mark_swallowed(vk_u8);
                            if (req_mods & (2 | 8)) != 0 {
                                unsafe {
                                    inject_mask_key();
                                }
                            }
                        }
                        return 1;
                    }
                }
            } else if is_up && take_swallowed(vk_u8) {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn shortcut_capture_ll_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && lparam != 0 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if info.dwExtraInfo != APASTE_INPUT_MARKER {
            let is_down = wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN;
            let is_up = wparam as u32 == WM_KEYUP || wparam as u32 == WM_SYSKEYUP;
            if is_down || is_up {
                let extended = (info.flags & LLKHF_EXTENDED) != 0;
                if let Some(w3c_code) = win32_vk_to_w3c_code(info.vkCode, extended) {
                    if !is_current_process_foreground() {
                        if is_up && matches!(w3c_code, "MetaLeft" | "MetaRight") {
                            let state = WinSwallowState::from_bits(
                                CAPTURE_WIN_SWALLOWED.load(Ordering::SeqCst),
                            );
                            let (next, swallow) = state.transition(w3c_code, false);
                            CAPTURE_WIN_SWALLOWED.store(next.bits(), Ordering::SeqCst);
                            if swallow {
                                return 1;
                            }
                        }
                        return unsafe {
                            CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
                        };
                    }

                    let state =
                        WinSwallowState::from_bits(CAPTURE_WIN_SWALLOWED.load(Ordering::SeqCst));
                    let (state_after, swallow) = capture_decision(state, w3c_code, is_down);
                    CAPTURE_WIN_SWALLOWED.store(state_after.bits(), Ordering::SeqCst);

                    let lctrl = is_vk_down(VK_LCONTROL);
                    let rctrl = is_vk_down(VK_RCONTROL);
                    let lalt = is_vk_down(VK_LMENU);
                    let ralt = is_vk_down(VK_RMENU);
                    let lshift = is_vk_down(VK_LSHIFT);
                    let rshift = is_vk_down(VK_RSHIFT);
                    let raw = RawModifierState {
                        control: lctrl || rctrl || is_vk_down(VK_CONTROL),
                        alt: lalt || ralt || is_vk_down(VK_MENU),
                        shift: lshift || rshift || is_vk_down(VK_SHIFT),
                        win: is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN),
                        alt_graph: ralt && lctrl,
                    };
                    let modifiers = build_captured_modifiers(raw, state_after, w3c_code, is_down);
                    let ev = CapturedKeyEvent {
                        is_down,
                        code: w3c_code.to_owned(),
                        modifiers,
                    };
                    if let Ok(mut q) = captured_keys_queue().try_lock() {
                        if q.len() >= 64 {
                            q.pop_front();
                        }
                        q.push_back(ev);
                    }
                    if swallow {
                        return 1;
                    }
                }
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
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let hwnd = unsafe { WindowFromPoint(info.pt) };
        let drawer_raw = OUTSIDE_DRAWER_HWND.load(Ordering::Acquire);
        let is_inside = if drawer_raw != 0 {
            let drawer = drawer_raw as HWND;
            if hwnd.is_null() {
                false
            } else {
                let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
                let root_owner = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
                hwnd == drawer || root == drawer || root_owner == drawer
            }
        } else {
            let mut pid = 0u32;
            if !hwnd.is_null() {
                unsafe {
                    GetWindowThreadProcessId(hwnd, &mut pid);
                }
            }
            pid == unsafe { GetCurrentProcessId() }
        };
        if !is_inside {
            OUTSIDE_CLICK_FIRED.store(true, Ordering::Release);
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

fn is_vk_down(vk: u16) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(vk)) } as u16 & 0x8000) != 0
}

fn is_current_process_foreground() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_null() {
        return false;
    }
    let mut fg_pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(fg, &mut fg_pid);
    }
    fg_pid == unsafe { GetCurrentProcessId() }
}

fn current_async_modifiers() -> u32 {
    let mut mods = 0u32;
    if is_vk_down(VK_LCONTROL) || is_vk_down(VK_RCONTROL) || is_vk_down(VK_CONTROL) {
        mods |= 1;
    }
    if is_vk_down(VK_LMENU) || is_vk_down(VK_RMENU) || is_vk_down(VK_MENU) {
        mods |= 2;
    }
    if is_vk_down(VK_LSHIFT) || is_vk_down(VK_RSHIFT) || is_vk_down(VK_SHIFT) {
        mods |= 4;
    }
    if is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN) {
        mods |= 8;
    }
    mods
}

unsafe fn inject_mask_key() {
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

unsafe fn restore_foreground_window(target: HWND) {
    unsafe {
        let cur_tid = GetCurrentThreadId();
        let fg = GetForegroundWindow();
        let fg_tid = if fg.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        };
        let target_tid = GetWindowThreadProcessId(target, std::ptr::null_mut());

        let attached_fg =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
        let attached_target = target_tid != 0
            && target_tid != cur_tid
            && target_tid != fg_tid
            && AttachThreadInput(cur_tid, target_tid, 1) != 0;

        let _ = SetForegroundWindow(target);

        if attached_target {
            let _ = AttachThreadInput(cur_tid, target_tid, 0);
        }
        if attached_fg {
            let _ = AttachThreadInput(cur_tid, fg_tid, 0);
        }
    }
}

unsafe fn release_held_modifiers() {
    let mut releases = Vec::new();
    for vk in [
        VK_LSHIFT,
        VK_RSHIFT,
        VK_SHIFT,
        VK_LMENU,
        VK_RMENU,
        VK_MENU,
        VK_LWIN,
        VK_RWIN,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_CONTROL,
    ] {
        if is_vk_down(vk) {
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
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: APASTE_INPUT_MARKER,
            },
        },
    }
}

fn is_shell_or_desktop_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "Windows.UI.Core.CoreWindow"
    )
}

fn is_eligible_paste_target(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    unsafe {
        if IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        let mut class_buf = [0u16; 128];
        let clen = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        if clen > 0 {
            let class_name = String::from_utf16_lossy(&class_buf[..clen as usize]);
            if is_shell_or_desktop_class(&class_name) {
                return false;
            }
        }
        true
    }
}

struct OwnWindowSearch {
    own_pid: u32,
    title_hint: Option<String>,
    best_match: Option<HWND>,
    fallback_topmost: Option<HWND>,
    fallback_any: Option<HWND>,
}

unsafe extern "system" fn enum_own_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = unsafe { &mut *(lparam as *mut OwnWindowSearch) };
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid != search.own_pid {
        return 1;
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return 1;
    }
    if let Some(expected_title) = search.title_hint.as_deref() {
        let mut title_buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32) };
        if len > 0 {
            let title = String::from_utf16_lossy(&title_buf[..len as usize]);
            if title == expected_title {
                search.best_match = Some(hwnd);
                return 0;
            }
        }
    }
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOPMOST) != 0 && search.fallback_topmost.is_none() {
        search.fallback_topmost = Some(hwnd);
    }
    if search.fallback_any.is_none() {
        search.fallback_any = Some(hwnd);
    }
    1
}

fn find_own_drawer_window(title_hint: Option<&str>) -> Option<HWND> {
    let mut search = OwnWindowSearch {
        own_pid: unsafe { GetCurrentProcessId() },
        title_hint: title_hint
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        best_match: None,
        fallback_topmost: None,
        fallback_any: None,
    };
    let ptr = (&raw mut search) as isize;
    unsafe {
        let _ = EnumWindows(Some(enum_own_windows_proc), ptr);
    }
    search
        .best_match
        .or(search.fallback_topmost)
        .or(search.fallback_any)
}

fn open_clipboard_with_retry() -> bool {
    for _ in 0..8 {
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
        if cf_history != 0
            && IsClipboardFormatAvailable(cf_history) != 0
            && let Some(bytes) = read_global_bytes(cf_history)
            && bytes.len() >= 4
        {
            let allow = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            if allow == 0 {
                return Some(ClipboardSnapshot {
                    is_concealed: true,
                    ..Default::default()
                });
            }
        }

        let source_app = read_foreground_app();

        // 1. CF_HDROP (copied files)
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

        // 2. Images: PNG first, then CF_DIB (Snipping Tool, PrintScreen, Paint, Office, etc.)
        let cf_png = register_format("PNG");
        if cf_png != 0
            && IsClipboardFormatAvailable(cf_png) != 0
            && let Some(bytes) = read_global_bytes(cf_png)
            && !bytes.is_empty()
        {
            return Some(ClipboardSnapshot {
                image_bytes: Some(bytes),
                source_app,
                ..Default::default()
            });
        }
        if IsClipboardFormatAvailable(CF_DIB) != 0
            && let Some(dib) = read_global_bytes(CF_DIB)
            && let Some(png) = dib_to_png(&dib)
        {
            return Some(ClipboardSnapshot {
                image_bytes: Some(png),
                source_app,
                ..Default::default()
            });
        }

        // 3. HTML Format + Plain Text
        let cf_html = register_format("HTML Format");
        let html = if cf_html != 0 && IsClipboardFormatAvailable(cf_html) != 0 {
            read_global_bytes(cf_html).and_then(|bytes| extract_cf_html(&bytes))
        } else {
            None
        };

        let plain_text = if IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 {
            read_global_bytes(CF_UNICODETEXT).and_then(|raw| {
                let mut wide = Vec::with_capacity(raw.len() / 2);
                for chunk in raw.as_chunks::<2>().0 {
                    let unit = u16::from_le_bytes([chunk[0], chunk[1]]);
                    if unit == 0 {
                        break;
                    }
                    wide.push(unit);
                }
                (!wide.is_empty()).then(|| String::from_utf16_lossy(&wide))
            })
        } else {
            None
        };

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
        let mut hwnd = GetForegroundWindow();
        if !is_eligible_paste_target(hwnd) {
            hwnd = LAST_EXTERNAL_HWND.load(Ordering::Acquire) as HWND;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_windows_shell_and_desktop_classes() {
        assert!(is_shell_or_desktop_class("Shell_TrayWnd"));
        assert!(is_shell_or_desktop_class("Shell_SecondaryTrayWnd"));
        assert!(is_shell_or_desktop_class("NotifyIconOverflowWindow"));
        assert!(is_shell_or_desktop_class("Progman"));
        assert!(is_shell_or_desktop_class("WorkerW"));
        assert!(!is_shell_or_desktop_class("Notepad"));
        assert!(!is_shell_or_desktop_class("Chrome_WidgetWin_1"));
    }
}
