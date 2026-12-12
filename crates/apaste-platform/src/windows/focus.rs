use super::APASTE_INPUT_MARKER;
use super::hooks::is_vk_down;
use crate::PasteOutcome;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
    MapVirtualKeyW, SendInput, SetActiveWindow, SetFocus, VK_CONTROL, VK_LCONTROL, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GA_ROOT, GWL_EXSTYLE, GetAncestor,
    GetClassNameW, GetForegroundWindow, GetSystemMetrics, GetWindowLongW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, ICON_BIG, ICON_SMALL, IMAGE_ICON, IsIconic, IsWindow,
    IsWindowVisible, LR_SHARED, LoadImageW, MSG, PM_NOREMOVE, PeekMessageW, SM_CXICON, SM_CXSMICON,
    SM_CYICON, SM_CYSMICON, SW_HIDE, SW_RESTORE, SendMessageW, SetForegroundWindow, ShowWindow,
    WM_SETICON, WS_EX_TOPMOST,
};

const MASK_VK: u16 = 0xE8;
const VK_V: u16 = 0x56;

static LAST_EXTERNAL_HWND: AtomicIsize = AtomicIsize::new(0);

pub(super) fn record_foreground_hwnd(hwnd: HWND) {
    if is_eligible_paste_target(hwnd) {
        LAST_EXTERNAL_HWND.store(hwnd as isize, Ordering::Release);
    }
}

pub(super) fn seed_initial_foreground_hwnd() {
    let initial_fg = unsafe { GetForegroundWindow() };
    record_foreground_hwnd(initial_fg);
}

pub(super) fn last_external_hwnd() -> HWND {
    LAST_EXTERNAL_HWND.load(Ordering::Acquire) as HWND
}

/// Capture the best target window to restore focus to for Direct Paste.
///
/// Ignores aPaste's own windows and Windows Shell/taskbar windows (e.g., when summoned via
/// the system tray icon), falling back to the last valid external foreground window tracked
/// by `EVENT_SYSTEM_FOREGROUND`.
pub(super) fn capture_foreground_target() -> Option<String> {
    let fg = unsafe { GetForegroundWindow() };
    if is_eligible_paste_target(fg) {
        LAST_EXTERNAL_HWND.store(fg as isize, Ordering::Release);
        return Some((fg as isize).to_string());
    }
    let fallback = last_external_hwnd();
    if is_eligible_paste_target(fallback) {
        return Some((fallback as isize).to_string());
    }
    None
}

/// Bring aPaste's drawer window to the OS foreground and assign Win32 keyboard focus.
pub(super) fn activate_drawer_window(hwnd_hint: Option<isize>, title_hint: &str) {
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
pub(super) fn hide_window_immediately(hwnd: isize) {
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
pub(super) fn apply_window_icon(hwnd: isize) {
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

/// Restore focus to `target_hint` (if provided) and inject `Ctrl+V` via `SendInput`.
pub(super) fn trigger_paste(target_hint: Option<&str>) -> PasteOutcome {
    unsafe {
        // Ensure this worker thread owns a Win32 USER message queue so `AttachThreadInput`
        // succeeds when restoring foreground focus to the target application.
        let mut dummy: MSG = std::mem::zeroed();
        let _ = PeekMessageW(&mut dummy, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);

        let target_hwnd = target_hint
            .and_then(|raw| raw.trim().parse::<isize>().ok())
            .filter(|&val| val != 0)
            .map(|val| val as HWND)
            .filter(|&h| !h.is_null() && IsWindow(h) != 0);

        if let Some(target) = target_hwnd
            && !focus_paste_target(target)
        {
            return PasteOutcome::copied_only(
                "Copied to clipboard — could not focus target window; press Ctrl+V manually",
            );
        }

        release_held_modifiers();
        std::thread::sleep(Duration::from_millis(25));

        let inputs = [
            make_key_input(VK_CONTROL, 0),
            make_key_input(VK_V, 0),
            make_key_input(VK_V, KEYEVENTF_KEYUP),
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

unsafe fn focus_paste_target(target: HWND) -> bool {
    unsafe {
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
        for attempt in 0..15 {
            let fg = GetForegroundWindow();
            if fg == target || (!target_root.is_null() && fg == target_root) {
                return true;
            }
            if attempt == 4 {
                inject_mask_key();
                restore_foreground_window(target);
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let fg = GetForegroundWindow();
        let mut fg_pid = 0u32;
        if !fg.is_null() {
            GetWindowThreadProcessId(fg, &mut fg_pid);
        }
        // If our own window is somehow still foreground, do not inject Ctrl+V into it.
        !fg.is_null() && fg_pid != GetCurrentProcessId()
    }
}

pub(super) unsafe fn inject_mask_key() {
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

pub(super) fn is_eligible_paste_target(hwnd: HWND) -> bool {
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
