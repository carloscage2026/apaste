//! Windows Win32 clipboard listener, privacy format filtering, foreground process lookup,
//! and `SendInput` Direct Paste backend.

use std::{
    cell::Cell,
    ffi::c_void,
    mem::size_of,
    path::Path,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use windows::{
    Win32::{
        Foundation::{
            BOOL, CloseHandle, GlobalFree, HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT,
            POINT, RECT, WPARAM,
        },
        Graphics::Gdi::{
            GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW,
            MonitorFromPoint, MonitorFromWindow,
        },
        System::{
            DataExchange::{
                AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
                GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
                RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
            },
            Memory::{
                GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
            },
            Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT},
            Threading::{
                AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
                PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
                KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU,
                VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
                VK_V,
            },
            Shell::{DROPFILES, DragQueryFileW, HDROP},
            WindowsAndMessaging::{
                BringWindowToTop, CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
                DispatchMessageW, EnumWindows, GWL_EXSTYLE, GetClassNameW, GetCursorPos,
                GetForegroundWindow, GetMessageW, GetWindowLongW, GetWindowRect, GetWindowTextW,
                GetWindowThreadProcessId, HC_ACTION, HHOOK, HWND_MESSAGE, IsWindow,
                IsWindowVisible, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, MSG,
                MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostMessageW, PostThreadMessageW,
                RegisterClassW, SetForegroundWindow, SetWindowsHookExW, TranslateMessage,
                UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE,
                WINDOWS_HOOK_ID, WM_CLIPBOARDUPDATE, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
                WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_USER,
                WM_XBUTTONDOWN, WNDCLASS_STYLES, WNDCLASSW, WS_EX_TOPMOST, WindowFromPoint,
            },
        },
    },
    core::{PCWSTR, PWSTR, w},
};

use crate::{
    hotkey::{HookVerdict, HotkeyMods, SLOTS, SwallowSet, decide},
    model::{
        ActiveDisplayContext, NativeDisplayHint, NativePoint, NativeRect, PasteResult,
        PermissionStatus,
    },
    platform::{
        CapturedKeyEvent, ClipboardSnapshot, ClipboardWritePayload, HotkeyHookHandle,
        OutsideClickHandle, PlatformBackend, PlatformError, ShortcutCaptureHandle, WatcherHandle,
        dib_to_png, extract_cf_html,
        keycodes::{
            RawModifierState, WinSwallowState, build_captured_modifiers, capture_decision,
            code_to_fallback_key, windows_vk_to_code,
        },
        png_to_dib, wrap_cf_html,
    },
};

type ShortcutEventCallback = Arc<dyn Fn(CapturedKeyEvent) + Send + Sync>;
type OutsideClickCallback = Arc<dyn Fn() + Send + Sync>;

static WINDOWS_CAPTURE_CALLBACK: OnceLock<Mutex<Option<ShortcutEventCallback>>> = OnceLock::new();
static WINDOWS_OUTSIDE_CLICK_CALLBACK: OnceLock<Mutex<Option<OutsideClickCallback>>> =
    OnceLock::new();

/// Win keys whose key-down the capture hook swallowed and that are still held
/// (see [`WinSwallowState`]). Only the capture hook thread reads it while the hook runs; it is
/// reset whenever a capture session starts.
static CAPTURE_WIN_SWALLOWED: AtomicU8 = AtomicU8::new(0);

fn capture_callback_slot() -> &'static Mutex<Option<ShortcutEventCallback>> {
    WINDOWS_CAPTURE_CALLBACK.get_or_init(|| Mutex::new(None))
}

fn outside_click_callback_slot() -> &'static Mutex<Option<OutsideClickCallback>> {
    WINDOWS_OUTSIDE_CLICK_CALLBACK.get_or_init(|| Mutex::new(None))
}

/// A dedicated thread that owns one `WH_KEYBOARD_LL` hook and its message loop.
///
/// Windows calls a low-level hook by sending a message to the thread that installed it, so that
/// thread must pump messages, and a hook that answers too slowly is silently removed. Each hook
/// therefore runs on a thread of its own that does nothing else.
struct LlHookThread {
    stop_flag: Arc<AtomicBool>,
    tid: Arc<AtomicU32>,
    handle: Option<JoinHandle<()>>,
}

type LlHookProc = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

impl LlHookThread {
    /// Installs `proc` for `hook_id` on a new thread. Returns `Ok(None)` when Windows refuses the hook.
    fn spawn(
        name: &str,
        hook_id: WINDOWS_HOOK_ID,
        proc: LlHookProc,
    ) -> Result<Option<Self>, PlatformError> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let tid = Arc::new(AtomicU32::new(0));
        let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);

        let stop_clone = Arc::clone(&stop_flag);
        let tid_clone = Arc::clone(&tid);

        let handle = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                // Create the thread's message queue first, so a stop request posted right after
                // the thread id is published always has a queue to land in.
                let mut msg = MSG::default();
                let _ = unsafe { PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_NOREMOVE) };
                tid_clone.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);

                let hook = match unsafe {
                    SetWindowsHookExW(hook_id, Some(proc), HINSTANCE::default(), 0)
                } {
                    Ok(h) => h,
                    Err(_) => {
                        tid_clone.store(0, Ordering::SeqCst);
                        let _ = ready_tx.send(false);
                        return;
                    }
                };

                let _ = ready_tx.send(true);

                while !stop_clone.load(Ordering::SeqCst) {
                    let res = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) };
                    if res.0 <= 0 {
                        break;
                    }
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }

                let _ = unsafe { UnhookWindowsHookEx(hook) };
                tid_clone.store(0, Ordering::SeqCst);
            })
            .map_err(|e| {
                PlatformError::Clipboard(format!("failed to spawn Win32 keyboard hook thread: {e}"))
            })?;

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

    /// Asks the thread to remove its hook and exit. Does not wait for it.
    fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let tid = self.tid.load(Ordering::SeqCst);
        if tid != 0 {
            let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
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

struct WindowsShortcutCapture {
    thread: LlHookThread,
}

impl ShortcutCaptureHandle for WindowsShortcutCapture {
    fn stop(&self) {
        if let Ok(mut guard) = capture_callback_slot().lock() {
            *guard = None;
        }
        self.thread.stop();
    }
}

impl Drop for WindowsShortcutCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

struct WindowsHotkeyHook {
    thread: LlHookThread,
}

impl HotkeyHookHandle for WindowsHotkeyHook {
    fn stop(&self) {
        self.thread.stop();
    }
}

struct WindowsOutsideClickMonitor {
    thread: LlHookThread,
}

impl OutsideClickHandle for WindowsOutsideClickMonitor {
    fn stop(&self) {
        if let Ok(mut guard) = outside_click_callback_slot().lock() {
            *guard = None;
        }
        self.thread.stop();
    }
}

impl Drop for WindowsOutsideClickMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Low-level mouse hook active ONLY while the drawer is open.
///
/// Never swallows any mouse event; on mouse button down outside any window owned by this process,
/// invokes the registered callback so the drawer dismisses even when Windows UIPI or Foreground
/// Lock prevented the drawer from taking OS focus.
unsafe extern "system" fn outside_click_mouse_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code == HC_ACTION as i32 {
        let msg = w_param.0 as u32;
        if matches!(
            msg,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        ) {
            let info = unsafe { &*(l_param.0 as *const MSLLHOOKSTRUCT) };
            let hwnd = unsafe { WindowFromPoint(info.pt) };
            let mut target_pid: u32 = 0;
            if !hwnd.is_invalid() {
                let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut target_pid)) };
            }
            if target_pid != unsafe { GetCurrentProcessId() } {
                let callback = outside_click_callback_slot()
                    .try_lock()
                    .ok()
                    .and_then(|guard| guard.clone());
                if let Some(cb) = callback {
                    cb();
                }
            }
        }
    }
    unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) }
}

fn is_vk_down(vk: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0
}

fn is_current_process_foreground() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return false;
    }
    let mut fg_pid: u32 = 0;
    let _ = unsafe { GetWindowThreadProcessId(fg, Some(&mut fg_pid)) };
    fg_pid != 0 && fg_pid == unsafe { GetCurrentProcessId() }
}

unsafe extern "system" fn ll_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code != HC_ACTION as i32 {
        return unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) };
    }

    let info = unsafe { &*(l_param.0 as *const KBDLLHOOKSTRUCT) };
    if (info.flags.0 & LLKHF_INJECTED.0) != 0 {
        return unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) };
    }

    let msg = w_param.0 as u32;
    let is_down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
    let is_up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
    if !is_down && !is_up {
        return unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) };
    }

    let extended = (info.flags.0 & LLKHF_EXTENDED.0) != 0;
    let Some(code) = windows_vk_to_code(info.vkCode, extended) else {
        return unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) };
    };

    if !is_current_process_foreground() {
        // Focus left the app while this hook still held back a Win key-down. The system never
        // saw that press, so swallow its release as well instead of leaking a lone key-up.
        if is_up && matches!(code, "MetaLeft" | "MetaRight") {
            let state = WinSwallowState::from_bits(CAPTURE_WIN_SWALLOWED.load(Ordering::SeqCst));
            let (next, swallow) = state.transition(code, false);
            CAPTURE_WIN_SWALLOWED.store(next.bits(), Ordering::SeqCst);
            if swallow {
                return LRESULT(1);
            }
        }
        return unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) };
    }

    let state = WinSwallowState::from_bits(CAPTURE_WIN_SWALLOWED.load(Ordering::SeqCst));
    let (state_after, swallow) = capture_decision(state, code, is_down);
    CAPTURE_WIN_SWALLOWED.store(state_after.bits(), Ordering::SeqCst);

    // A swallowed Win key-down never reaches the OS, so its state is tracked in `state_after`
    // instead of being read back from `GetAsyncKeyState`.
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
    let event = CapturedKeyEvent {
        kind: if is_down {
            "keyDown".to_owned()
        } else {
            "keyUp".to_owned()
        },
        code: code.to_owned(),
        key: code_to_fallback_key(code).to_owned(),
        repeat: false,
        modifiers: build_captured_modifiers(raw, state_after, code, is_down),
    };

    let callback = capture_callback_slot()
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    if let Some(cb) = callback {
        cb(event);
    }

    // Swallow non-modifier keys and Win key-downs so another app's RegisterHotKey binding or the
    // Start menu cannot react to the keystroke being recorded. A Win release is swallowed only
    // when its press was. Ctrl, Alt and Shift always pass through, so Windows never keeps a
    // stuck modifier.
    if swallow {
        return LRESULT(1);
    }
    unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) }
}

/// Tag in `dwExtraInfo` of every key event this app injects (Direct Paste and the hotkey mask
/// key), so the hotkey hook never mistakes its own input for the user's.
const APASTE_INPUT_MARKER: usize = 0x6150_4153;

/// Virtual-key code Microsoft documents as unassigned. Pressing it between a Win key press and its
/// release keeps the shell from treating the release as a lone tap that opens the Start menu.
const MASK_VK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

thread_local! {
    /// Keys whose press the hotkey hook swallowed. Only the hook thread touches it.
    static HOTKEY_SWALLOWED: Cell<SwallowSet> = const { Cell::new(SwallowSet::new()) };
}

/// Modifiers the OS reports as held. The hotkey hook never swallows a modifier, so this state is
/// current for every key except the one being processed, which is all the hook needs.
fn read_held_modifiers() -> HotkeyMods {
    HotkeyMods::new(
        is_vk_down(VK_LCONTROL) || is_vk_down(VK_RCONTROL) || is_vk_down(VK_CONTROL),
        is_vk_down(VK_LMENU) || is_vk_down(VK_RMENU) || is_vk_down(VK_MENU),
        is_vk_down(VK_LSHIFT) || is_vk_down(VK_RSHIFT) || is_vk_down(VK_SHIFT),
        is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN),
    )
}

/// Injects the mask key so releasing Win (or Alt) after a hotkey does not open the Start menu (or
/// a menu bar).
fn inject_mask_key() {
    let inputs = [key_input(MASK_VK, false), key_input(MASK_VK, true)];
    let _ = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// Low-level keyboard hook of the native global hotkeys (see `crate::hotkey`).
///
/// Passes everything through except a press that exactly matches a registered hotkey, which it
/// swallows so the shell never sees it. Runs on its own thread and must stay fast: it only reads
/// atomics and a few key states, and never locks, allocates or logs. It looks at the pressed key
/// and the held modifiers and nothing else; no key data is stored or forwarded.
unsafe extern "system" fn hotkey_hook_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code != HC_ACTION as i32 {
        return unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) };
    }

    let info = unsafe { &*(l_param.0 as *const KBDLLHOOKSTRUCT) };
    // Other software may inject real hotkeys (remappers, remote desktop), and `RegisterHotKey`
    // honors them, so only this app's own tagged input is skipped. The check also stops the mask
    // key injected below from re-entering the hook.
    if info.dwExtraInfo == APASTE_INPUT_MARKER {
        return unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) };
    }

    let msg = w_param.0 as u32;
    let is_down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
    let is_up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
    let Ok(vk) = u8::try_from(info.vkCode) else {
        return unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) };
    };
    if !is_down && !is_up {
        return unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) };
    }

    let mut swallowed = HOTKEY_SWALLOWED.with(Cell::get);
    let verdict = decide(&SLOTS, &mut swallowed, vk, is_down, read_held_modifiers);
    HOTKEY_SWALLOWED.with(|cell| cell.set(swallowed));

    match verdict {
        HookVerdict::Pass => unsafe { CallNextHookEx(HHOOK::default(), n_code, w_param, l_param) },
        HookVerdict::Swallow => LRESULT(1),
        HookVerdict::Fire { slot, mask } => {
            SLOTS.mark_fired(slot);
            if mask {
                inject_mask_key();
            }
            LRESULT(1)
        }
    }
}

const WM_STOP_WATCHER: u32 = WM_USER + 1;

/// Windows Win32 platform backend.
pub struct WindowsBackend {
    last_written_seq: Arc<AtomicU32>,
}

impl WindowsBackend {
    /// Creates a new Windows backend instance.
    #[must_use]
    pub fn new() -> Self {
        Self {
            last_written_seq: Arc::new(AtomicU32::new(0)),
        }
    }
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, PlatformError> {
        for attempt in 0..6 {
            if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
                return Ok(Self);
            }
            if attempt < 5 {
                thread::sleep(Duration::from_millis(15));
            }
        }
        Err(PlatformError::Clipboard(
            "OpenClipboard failed after retries".to_owned(),
        ))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

struct WindowsWatcher {
    stop_flag: Arc<AtomicBool>,
    hwnd_raw: Arc<AtomicIsize>,
    handle: Option<JoinHandle<()>>,
}

impl WatcherHandle for WindowsWatcher {
    fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let raw = self.hwnd_raw.load(Ordering::SeqCst);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            let _ = unsafe { PostMessageW(hwnd, WM_STOP_WATCHER, WPARAM(0), LPARAM(0)) };
        }
    }
}

impl Drop for WindowsWatcher {
    fn drop(&mut self) {
        self.stop();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl PlatformBackend for WindowsBackend {
    fn permission_status(&self) -> PermissionStatus {
        PermissionStatus {
            platform: "windows".to_owned(),
            accessibility_granted: true,
            direct_paste_supported: true,
        }
    }

    fn request_accessibility_permission(&self) -> bool {
        true
    }

    fn capture_foreground_target(&self) -> Option<String> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_invalid() {
            None
        } else {
            Some((hwnd.0 as isize).to_string())
        }
    }

    fn active_display_context(&self) -> ActiveDisplayContext {
        ActiveDisplayContext {
            foreground_window: read_foreground_window_display_hint(),
            cursor: read_cursor_display_hint(),
        }
    }

    fn read_clipboard(&self) -> Result<Option<ClipboardSnapshot>, PlatformError> {
        let _guard = ClipboardGuard::open()?;
        let (app_id, app_name) = read_foreground_app();

        // Mandatory Windows privacy markers checked BEFORE reading clipboard payloads.
        if is_windows_privacy_marked() {
            return Ok(Some(ClipboardSnapshot {
                source_app_id: app_id,
                source_app_name: app_name,
                is_concealed: true,
                ..ClipboardSnapshot::default()
            }));
        }

        let file_paths = read_cf_hdrop();
        let image_png = if file_paths.is_empty() {
            read_clipboard_image()
        } else {
            None
        };
        let html = read_cf_html();
        let text = read_cf_unicode_text();

        if file_paths.is_empty() && image_png.is_none() && html.is_none() && text.is_none() {
            return Ok(None);
        }

        Ok(Some(ClipboardSnapshot {
            text,
            html,
            image_png,
            file_paths,
            source_app_id: app_id,
            source_app_name: app_name,
            source_app_icon_path: None,
            source_app_icon_png: None,
            is_concealed: false,
        }))
    }

    fn write_clipboard(&self, payload: &ClipboardWritePayload) -> Result<(), PlatformError> {
        let _guard = ClipboardGuard::open()?;
        unsafe { EmptyClipboard() }
            .map_err(|e| PlatformError::Clipboard(format!("EmptyClipboard failed: {e}")))?;

        match payload {
            ClipboardWritePayload::Text(text) => {
                set_unicode_text(text)?;
            }
            ClipboardWritePayload::RichText { plain, html } => {
                set_unicode_text(plain)?;
                let html_fmt = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
                if html_fmt != 0 {
                    let framed = wrap_cf_html(html);
                    let mut bytes = framed.into_bytes();
                    bytes.push(0);
                    let _ = set_global_bytes(html_fmt, &bytes);
                }
            }
            ClipboardWritePayload::ImagePng(png) => {
                let png_fmt = unsafe { RegisterClipboardFormatW(w!("PNG")) };
                let mut wrote = false;
                if png_fmt != 0 && set_global_bytes(png_fmt, png).is_ok() {
                    wrote = true;
                }
                if let Some(dib) = png_to_dib(png)
                    && set_global_bytes(u32::from(CF_DIB.0), &dib).is_ok()
                {
                    wrote = true;
                }
                if !wrote {
                    return Err(PlatformError::Clipboard(
                        "failed to write PNG/DIB to Windows clipboard".to_owned(),
                    ));
                }
            }
            ClipboardWritePayload::Files(paths) => {
                if paths.is_empty() {
                    return Err(PlatformError::InvalidPayload(
                        "empty file path list".to_owned(),
                    ));
                }
                set_hdrop_files(paths)?;
            }
        }

        let seq = unsafe { GetClipboardSequenceNumber() };
        self.last_written_seq.store(seq, Ordering::SeqCst);
        Ok(())
    }

    fn trigger_paste(&self, target_hint: Option<&str>) -> PasteResult {
        if let Some(raw) = target_hint
            && let Ok(ptr_val) = raw.trim().parse::<isize>()
            && ptr_val != 0
        {
            let target = HWND(ptr_val as *mut c_void);
            if unsafe { IsWindow(target) }.as_bool() {
                restore_foreground_window(target);
                thread::sleep(Duration::from_millis(40));
            }
        }

        release_held_modifiers();

        let inputs = [
            key_input(VK_CONTROL, false),
            key_input(VK_V, false),
            key_input(VK_V, true),
            key_input(VK_CONTROL, true),
        ];

        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        if sent < inputs.len() as u32 {
            return PasteResult {
                status: "copied_only".to_owned(),
                message: Some(
                    "Direct paste was blocked (target window may be elevated). Content copied to clipboard — press Ctrl+V manually."
                        .to_owned(),
                ),
                needs_accessibility: false,
            };
        }

        PasteResult {
            status: "pasted".to_owned(),
            message: None,
            needs_accessibility: false,
        }
    }

    fn start_watcher(
        &self,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Box<dyn WatcherHandle>, PlatformError> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let hwnd_clone = Arc::clone(&hwnd_raw);
        let last_seq = Arc::clone(&self.last_written_seq);

        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

        let handle = thread::Builder::new()
            .name("apaste-win32-clipboard-watcher".to_owned())
            .spawn(move || {
                let class_name: Vec<u16> =
                    format!("aPasteClipboardWatcher_{}\0", std::process::id())
                        .encode_utf16()
                        .collect();

                let wc = WNDCLASSW {
                    style: WNDCLASS_STYLES(0),
                    lpfnWndProc: Some(watcher_wnd_proc),
                    lpszClassName: PCWSTR(class_name.as_ptr()),
                    ..Default::default()
                };
                unsafe { RegisterClassW(&wc) };

                let hwnd = match unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(class_name.as_ptr()),
                        w!("aPasteClipboardWatcher"),
                        WINDOW_STYLE(0),
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE,
                        None,
                        None,
                        None,
                    )
                } {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("CreateWindowExW failed: {e}")));
                        return;
                    }
                };

                if let Err(e) = unsafe { AddClipboardFormatListener(hwnd) } {
                    let _ = unsafe { DestroyWindow(hwnd) };
                    let _ = ready_tx.send(Err(format!("AddClipboardFormatListener failed: {e}")));
                    return;
                }

                hwnd_clone.store(hwnd.0 as isize, Ordering::SeqCst);
                let _ = ready_tx.send(Ok(()));

                let mut msg = MSG::default();
                while !stop_clone.load(Ordering::SeqCst) {
                    let ret = unsafe { GetMessageW(&mut msg, hwnd, 0, 0) };
                    if ret.0 <= 0 {
                        break;
                    }
                    if msg.message == WM_STOP_WATCHER {
                        break;
                    }
                    if msg.message == WM_CLIPBOARDUPDATE {
                        let seq = unsafe { GetClipboardSequenceNumber() };
                        if seq != 0 && seq == last_seq.load(Ordering::SeqCst) {
                            continue;
                        }
                        on_change();
                        continue;
                    }
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }

                let _ = unsafe { RemoveClipboardFormatListener(hwnd) };
                let _ = unsafe { DestroyWindow(hwnd) };
                hwnd_clone.store(0, Ordering::SeqCst);
            })
            .map_err(|e| PlatformError::Clipboard(format!("failed to spawn Win32 watcher: {e}")))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Box::new(WindowsWatcher {
                stop_flag,
                hwnd_raw,
                handle: Some(handle),
            })),
            Ok(Err(msg)) => {
                let _ = handle.join();
                Err(PlatformError::Clipboard(msg))
            }
            Err(e) => {
                let _ = handle.join();
                Err(PlatformError::Clipboard(format!(
                    "Win32 watcher startup channel closed: {e}"
                )))
            }
        }
    }

    fn start_shortcut_capture(
        &self,
        on_event: Arc<dyn Fn(CapturedKeyEvent) + Send + Sync>,
    ) -> Result<Option<Box<dyn ShortcutCaptureHandle>>, PlatformError> {
        if let Ok(mut guard) = capture_callback_slot().lock() {
            *guard = Some(on_event);
        }
        // A new session starts with no Win key held back by an earlier one.
        CAPTURE_WIN_SWALLOWED.store(0, Ordering::SeqCst);

        let thread = match LlHookThread::spawn(
            "apaste-win32-shortcut-capture",
            WH_KEYBOARD_LL,
            ll_keyboard_proc,
        ) {
            Ok(Some(thread)) => thread,
            failed => {
                if let Ok(mut guard) = capture_callback_slot().lock() {
                    *guard = None;
                }
                return failed.map(|_| None);
            }
        };
        Ok(Some(Box::new(WindowsShortcutCapture { thread })))
    }

    fn start_hotkey_hook(&self) -> Result<Option<Box<dyn HotkeyHookHandle>>, PlatformError> {
        let hook =
            LlHookThread::spawn("apaste-win32-hotkey-hook", WH_KEYBOARD_LL, hotkey_hook_proc)?;
        Ok(hook.map(|thread| Box::new(WindowsHotkeyHook { thread }) as Box<dyn HotkeyHookHandle>))
    }

    fn activate_own_window(&self, title_hint: Option<&str>) -> bool {
        let Some(hwnd) = find_own_drawer_window(title_hint) else {
            return false;
        };
        restore_foreground_window(hwnd);
        let _ = unsafe { BringWindowToTop(hwnd) };
        true
    }

    fn start_outside_click_monitor(
        &self,
        on_outside_click: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Option<Box<dyn OutsideClickHandle>>, PlatformError> {
        if let Ok(mut guard) = outside_click_callback_slot().lock() {
            *guard = Some(on_outside_click);
        }
        let thread = match LlHookThread::spawn(
            "apaste-win32-outside-click",
            WH_MOUSE_LL,
            outside_click_mouse_proc,
        ) {
            Ok(Some(thread)) => thread,
            failed => {
                if let Ok(mut guard) = outside_click_callback_slot().lock() {
                    *guard = None;
                }
                return failed.map(|_| None);
            }
        };
        Ok(Some(Box::new(WindowsOutsideClickMonitor { thread })))
    }
}

unsafe extern "system" fn watcher_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn is_windows_privacy_marked() -> bool {
    let exclude_fmt =
        unsafe { RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")) };
    if exclude_fmt != 0 && unsafe { IsClipboardFormatAvailable(exclude_fmt) }.is_ok() {
        return true;
    }

    let history_fmt = unsafe { RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")) };
    if history_fmt != 0
        && unsafe { IsClipboardFormatAvailable(history_fmt) }.is_ok()
        && let Some(bytes) = read_global_bytes(history_fmt)
        && bytes.len() >= 4
    {
        let allowed = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if allowed == 0 {
            return true;
        }
    }
    false
}

fn read_global_bytes(format: u32) -> Option<Vec<u8>> {
    let handle = unsafe { GetClipboardData(format) }.ok()?;
    let hglobal = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(hglobal) };
    if size == 0 {
        return None;
    }
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) };
    let owned = slice.to_vec();
    let _ = unsafe { GlobalUnlock(hglobal) };
    Some(owned)
}

fn read_cf_unicode_text() -> Option<String> {
    let raw = read_global_bytes(u32::from(CF_UNICODETEXT.0))?;
    let u16_len = raw.len() / 2;
    let mut wide = Vec::with_capacity(u16_len);
    let (chunks, _) = raw.as_chunks::<2>();
    for chunk in chunks {
        let unit = u16::from_le_bytes([chunk[0], chunk[1]]);
        if unit == 0 {
            break;
        }
        wide.push(unit);
    }
    if wide.is_empty() {
        None
    } else {
        Some(String::from_utf16_lossy(&wide))
    }
}

fn read_cf_html() -> Option<String> {
    let fmt = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
    if fmt == 0 || unsafe { IsClipboardFormatAvailable(fmt) }.is_err() {
        return None;
    }
    let bytes = read_global_bytes(fmt)?;
    extract_cf_html(&bytes)
}

fn read_clipboard_image() -> Option<Vec<u8>> {
    let png_fmt = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    if png_fmt != 0
        && unsafe { IsClipboardFormatAvailable(png_fmt) }.is_ok()
        && let Some(bytes) = read_global_bytes(png_fmt)
        && !bytes.is_empty()
    {
        return Some(bytes);
    }

    if unsafe { IsClipboardFormatAvailable(u32::from(CF_DIB.0)) }.is_ok()
        && let Some(dib) = read_global_bytes(u32::from(CF_DIB.0))
    {
        return dib_to_png(&dib);
    }
    None
}

fn read_cf_hdrop() -> Vec<String> {
    if unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP.0)) }.is_err() {
        return Vec::new();
    }
    let Ok(handle) = (unsafe { GetClipboardData(u32::from(CF_HDROP.0)) }) else {
        return Vec::new();
    };
    let hdrop = HDROP(handle.0);
    let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
    let mut paths = Vec::with_capacity(count as usize);
    for i in 0..count {
        let needed = unsafe { DragQueryFileW(hdrop, i, None) };
        if needed == 0 {
            continue;
        }
        let mut buf = vec![0u16; needed as usize + 1];
        let written = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
        if written > 0
            && let Some(slice) = buf.get(..written as usize)
        {
            paths.push(String::from_utf16_lossy(slice));
        }
    }
    paths
}

fn read_foreground_app() -> (Option<String>, Option<String>) {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return (None, None);
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return (None, None);
    }
    let Ok(proc_handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return (None, None);
    };

    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            proc_handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    let _ = unsafe { CloseHandle(proc_handle) };

    if ok.is_err() || len == 0 {
        return (None, None);
    }

    let full_path = buf
        .get(..len as usize)
        .map(String::from_utf16_lossy)
        .unwrap_or_default();
    if full_path.is_empty() {
        return (None, None);
    }
    let path = Path::new(&full_path);
    let exe_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty());
    let display_name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty());
    (exe_name.or(Some(full_path)), display_name)
}

fn set_unicode_text(text: &str) -> Result<(), PlatformError> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let mut bytes = Vec::with_capacity(wide.len() * 2);
    for unit in wide {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    set_global_bytes(u32::from(CF_UNICODETEXT.0), &bytes)
}

fn set_hdrop_files(paths: &[String]) -> Result<(), PlatformError> {
    let header_size = size_of::<DROPFILES>();
    let dropfiles = DROPFILES {
        pFiles: header_size as u32,
        pt: Default::default(),
        fNC: BOOL(0),
        fWide: BOOL(1),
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

    set_global_bytes(u32::from(CF_HDROP.0), &buf)
}

fn set_global_bytes(format: u32, bytes: &[u8]) -> Result<(), PlatformError> {
    let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len().max(1)) }
        .map_err(|e| PlatformError::Clipboard(format!("GlobalAlloc failed: {e}")))?;
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        let _ = unsafe { GlobalFree(hglobal) };
        return Err(PlatformError::Clipboard(
            "GlobalLock returned null".to_owned(),
        ));
    }
    if !bytes.is_empty() {
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        }
    }
    let _ = unsafe { GlobalUnlock(hglobal) };

    if let Err(e) = unsafe { SetClipboardData(format, HANDLE(hglobal.0)) } {
        let _ = unsafe { GlobalFree(hglobal) };
        return Err(PlatformError::Clipboard(format!(
            "SetClipboardData({format}) failed: {e}"
        )));
    }
    Ok(())
}

fn restore_foreground_window(target: HWND) {
    let current_tid = unsafe { GetCurrentThreadId() };
    let fg = unsafe { GetForegroundWindow() };
    let fg_tid = if !fg.is_invalid() {
        unsafe { GetWindowThreadProcessId(fg, None) }
    } else {
        0
    };
    let target_tid = unsafe { GetWindowThreadProcessId(target, None) };

    let attached_fg = fg_tid != 0
        && fg_tid != current_tid
        && unsafe { AttachThreadInput(current_tid, fg_tid, true) }.as_bool();
    let attached_target = target_tid != 0
        && target_tid != current_tid
        && target_tid != fg_tid
        && unsafe { AttachThreadInput(current_tid, target_tid, true) }.as_bool();

    let _ = unsafe { SetForegroundWindow(target) };

    if attached_target {
        let _ = unsafe { AttachThreadInput(current_tid, target_tid, false) };
    }
    if attached_fg {
        let _ = unsafe { AttachThreadInput(current_tid, fg_tid, false) };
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
    let search = unsafe { &mut *(lparam.0 as *mut OwnWindowSearch) };
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut pid: u32 = 0;
    let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != search.own_pid {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err()
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return BOOL(1);
    }

    if let Some(expected_title) = search.title_hint.as_deref() {
        let mut title_buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
        if len > 0 {
            let title = String::from_utf16_lossy(&title_buf[..len as usize]);
            if title == expected_title {
                search.best_match = Some(hwnd);
                return BOOL(0);
            }
        }
    }

    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOPMOST.0) != 0 && search.fallback_topmost.is_none() {
        search.fallback_topmost = Some(hwnd);
    }
    if search.fallback_any.is_none() {
        search.fallback_any = Some(hwnd);
    }

    BOOL(1)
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
    let _ = unsafe { EnumWindows(Some(enum_own_windows_proc), LPARAM(ptr)) };
    search
        .best_match
        .or(search.fallback_topmost)
        .or(search.fallback_any)
}

fn release_held_modifiers() {
    let modifiers = [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_CONTROL];
    let mut release = Vec::new();
    for vk in modifiers {
        let state = unsafe { GetAsyncKeyState(i32::from(vk.0)) };
        if (state as u16 & 0x8000) != 0 {
            release.push(key_input(vk, true));
        }
    }
    if !release.is_empty() {
        let _ = unsafe { SendInput(&release, size_of::<INPUT>() as i32) };
    }
}

fn key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: APASTE_INPUT_MARKER,
            },
        },
    }
}

const WIN32_MONITORINFOF_PRIMARY: u32 = 1;

fn is_shell_desktop_window(hwnd: HWND) -> bool {
    let mut class_buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut class_buf) };
    if len <= 0 {
        return false;
    }
    let class_name = String::from_utf16_lossy(&class_buf[..len as usize]);
    matches!(
        class_name.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

fn monitor_hint_from_hmonitor(
    hmon: HMONITOR,
    physical_point: Option<NativePoint>,
) -> Option<NativeDisplayHint> {
    if hmon.is_invalid() {
        return None;
    }
    let mut info_ex = MONITORINFOEXW::default();
    info_ex.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe { GetMonitorInfoW(hmon, (&raw mut info_ex).cast::<MONITORINFO>()) }.as_bool();
    if !ok {
        return None;
    }

    let rc = info_ex.monitorInfo.rcMonitor;
    let phys_w = (rc.right - rc.left) as f64;
    let phys_h = (rc.bottom - rc.top) as f64;
    if phys_w <= 0.0 || phys_h <= 0.0 {
        return None;
    }

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    let scale = if unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
        .is_ok()
        && dpi_x > 0
    {
        (f64::from(dpi_x) / 96.0).max(0.5)
    } else {
        1.0
    };

    let name_len = info_ex
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info_ex.szDevice.len());
    let name_str = String::from_utf16_lossy(&info_ex.szDevice[..name_len]);
    let name = if name_str.trim().is_empty() {
        None
    } else {
        Some(name_str)
    };

    let primary = (info_ex.monitorInfo.dwFlags & WIN32_MONITORINFOF_PRIMARY) != 0;
    let physical_bounds = NativeRect {
        x: f64::from(rc.left),
        y: f64::from(rc.top),
        width: phys_w,
        height: phys_h,
    };
    let bounds = NativeRect {
        x: f64::from(rc.left) / scale,
        y: f64::from(rc.top) / scale,
        width: phys_w / scale,
        height: phys_h / scale,
    };
    let point = physical_point.as_ref().map(|pt| NativePoint {
        x: pt.x / scale,
        y: pt.y / scale,
    });

    Some(NativeDisplayHint {
        name,
        primary,
        bounds: Some(bounds),
        physical_bounds: Some(physical_bounds),
        scale_factor: Some(scale),
        point,
        physical_point,
    })
}

fn read_cursor_display_hint() -> Option<NativeDisplayHint> {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return None;
    }
    let hmon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    monitor_hint_from_hmonitor(
        hmon,
        Some(NativePoint {
            x: f64::from(pt.x),
            y: f64::from(pt.y),
        }),
    )
}

fn read_foreground_window_display_hint() -> Option<NativeDisplayHint> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() || !unsafe { IsWindow(hwnd) }.as_bool() {
        return None;
    }

    let mut fg_pid: u32 = 0;
    let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut fg_pid)) };
    if fg_pid == 0 || fg_pid == unsafe { GetCurrentProcessId() } {
        return None;
    }

    if is_shell_desktop_window(hwnd) {
        return None;
    }

    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut rect = RECT::default();
    let center = if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok()
        && rect.right > rect.left
        && rect.bottom > rect.top
    {
        Some(NativePoint {
            x: f64::from(rect.left) + f64::from(rect.right - rect.left) / 2.0,
            y: f64::from(rect.top) + f64::from(rect.bottom - rect.top) / 2.0,
        })
    } else {
        None
    };

    monitor_hint_from_hmonitor(hmon, center)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_display_context_returns_valid_geometry_when_available() {
        let backend = WindowsBackend::new();
        let ctx = backend.active_display_context();
        if let Some(cursor) = ctx.cursor {
            if let Some(phys) = cursor.physical_bounds {
                assert!(phys.width > 0.0);
                assert!(phys.height > 0.0);
            }
            if let Some(scale) = cursor.scale_factor {
                assert!(scale >= 0.5);
            }
        }
    }
}
