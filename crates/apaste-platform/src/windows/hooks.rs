use super::APASTE_INPUT_MARKER;
use super::focus;
use crate::error::{PlatformError, Result};
use crate::hotkey::{HotkeyId, HotkeySpec};
use crate::keycodes::{
    CapturedKeyEvent, RawModifierState, WinSwallowState, build_captured_modifiers,
    capture_decision, key_name_to_win32_vk, win32_vk_to_w3c_code,
};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GA_ROOT, GA_ROOTOWNER, GetAncestor, GetForegroundWindow,
    GetMessageW, GetWindowThreadProcessId, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_XBUTTONDOWN, WindowFromPoint,
};

const MAX_HOOK_SLOTS: usize = 4;
const SLOT_ACTIVE_BIT: u32 = 1 << 16;
const MOD_CTRL: u32 = 1;
const MOD_ALT: u32 = 2;
const MOD_SHIFT: u32 = 4;
const MOD_WIN: u32 = 8;
const CAPTURED_KEYS_CAPACITY: usize = 64;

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

/// Manages Win32 low-level keyboard and mouse hooks for fallback `Win+*` hotkeys,
/// shortcut recording, and outside-click drawer dismissal.
pub(super) struct HookManager {
    outside_hook: Mutex<Option<LlHookThread>>,
    hotkey_hook: Mutex<Option<LlHookThread>>,
    capture_hook: Mutex<Option<LlHookThread>>,
}

impl HookManager {
    pub(super) fn new() -> Self {
        Self {
            outside_hook: Mutex::new(None),
            hotkey_hook: Mutex::new(None),
            capture_hook: Mutex::new(None),
        }
    }

    /// Register a Windows-key fallback shortcut (`WH_KEYBOARD_LL`) in a lock-free slot.
    pub(super) fn register_hotkey(&self, id: HotkeyId, spec: &HotkeySpec) -> Result<()> {
        let vk = key_name_to_win32_vk(&spec.key)
            .ok_or_else(|| PlatformError::Hotkey(format!("unsupported Win32 key: {}", spec.key)))?;
        let slot = hotkey_slot_index(id);
        HOOK_SLOTS[slot].store(pack_hotkey_slot(spec, vk), Ordering::Release);
        self.ensure_hotkey_hook_thread()
    }

    pub(super) fn unregister_hotkey(&self, id: HotkeyId) {
        let slot = hotkey_slot_index(id);
        HOOK_SLOTS[slot].store(0, Ordering::Release);
        HOOK_FIRED[slot].store(false, Ordering::Release);
    }

    pub(super) fn unregister_all_hotkeys(&self) {
        self.unregister_hotkey(HotkeyId::Drawer);
        self.unregister_hotkey(HotkeyId::PasteStack);
    }

    pub(super) fn drain_hotkey_events(&self) -> Vec<HotkeyId> {
        let mut out = Vec::new();
        if HOOK_FIRED[hotkey_slot_index(HotkeyId::Drawer)].swap(false, Ordering::AcqRel) {
            out.push(HotkeyId::Drawer);
        }
        if HOOK_FIRED[hotkey_slot_index(HotkeyId::PasteStack)].swap(false, Ordering::AcqRel) {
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
    pub(super) fn start_shortcut_capture(&self) -> Result<bool> {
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

    pub(super) fn stop_shortcut_capture(&self) {
        CAPTURE_WIN_SWALLOWED.store(0, Ordering::SeqCst);
        if let Ok(mut guard) = self.capture_hook.lock() {
            *guard = None;
        }
        if let Ok(mut q) = captured_keys_queue().lock() {
            q.clear();
        }
    }

    pub(super) fn drain_captured_keys(&self) -> Vec<CapturedKeyEvent> {
        captured_keys_queue()
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default()
    }

    pub(super) fn start_outside_click_monitor(&self, drawer_hwnd: Option<isize>) {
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

    pub(super) fn stop_outside_click_monitor(&self) {
        OUTSIDE_DRAWER_HWND.store(0, Ordering::Release);
        OUTSIDE_CLICK_FIRED.store(false, Ordering::Release);
        if let Ok(mut guard) = self.outside_hook.lock() {
            *guard = None;
        }
    }

    pub(super) fn take_outside_click_dismiss(&self) -> bool {
        OUTSIDE_CLICK_FIRED.swap(false, Ordering::AcqRel)
    }
}

const fn hotkey_slot_index(id: HotkeyId) -> usize {
    match id {
        HotkeyId::Drawer => 0,
        HotkeyId::PasteStack => 1,
    }
}

fn pack_hotkey_slot(spec: &HotkeySpec, vk: u16) -> u32 {
    let mut mods = 0u32;
    if spec.ctrl {
        mods |= MOD_CTRL;
    }
    if spec.alt {
        mods |= MOD_ALT;
    }
    if spec.shift {
        mods |= MOD_SHIFT;
    }
    if spec.super_key {
        mods |= MOD_WIN;
    }
    SLOT_ACTIVE_BIT | (mods << 8) | u32::from(vk)
}

const fn unpack_hotkey_slot(packed: u32) -> Option<(u32, u32)> {
    if (packed & SLOT_ACTIVE_BIT) == 0 {
        return None;
    }
    Some(((packed >> 8) & 0xFF, packed & 0xFF))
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

/// Lock-free, allocation-free `WH_KEYBOARD_LL` callback for registered `Win+*` hotkeys.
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
                    let Some((req_mods, target_vk)) =
                        unpack_hotkey_slot(slot.load(Ordering::Acquire))
                    else {
                        continue;
                    };
                    if info.vkCode != target_vk {
                        continue;
                    }
                    if current_async_modifiers() == req_mods {
                        // Swallow OS auto-repeat WM_KEYDOWN without firing the toggle hotkey twice.
                        if !is_swallowed(vk_u8) {
                            HOOK_FIRED[idx].store(true, Ordering::Release);
                            mark_swallowed(vk_u8);
                            if (req_mods & (MOD_ALT | MOD_WIN)) != 0 {
                                unsafe {
                                    focus::inject_mask_key();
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

                    let raw = read_raw_modifier_state();
                    let modifiers = build_captured_modifiers(raw, state_after, w3c_code, is_down);
                    if let Ok(mut q) = captured_keys_queue().try_lock() {
                        if q.len() >= CAPTURED_KEYS_CAPACITY {
                            q.pop_front();
                        }
                        q.push_back(CapturedKeyEvent {
                            is_down,
                            code: w3c_code.to_owned(),
                            modifiers,
                        });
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

/// Lock-free, allocation-free `WH_MOUSE_LL` callback that flags clicks outside the drawer window.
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

pub(super) fn is_vk_down(vk: u16) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(vk)) } as u16 & 0x8000) != 0
}

fn read_raw_modifier_state() -> RawModifierState {
    let lctrl = is_vk_down(VK_LCONTROL);
    let rctrl = is_vk_down(VK_RCONTROL);
    let lalt = is_vk_down(VK_LMENU);
    let ralt = is_vk_down(VK_RMENU);
    let lshift = is_vk_down(VK_LSHIFT);
    let rshift = is_vk_down(VK_RSHIFT);
    RawModifierState {
        control: lctrl || rctrl || is_vk_down(VK_CONTROL),
        alt: lalt || ralt || is_vk_down(VK_MENU),
        shift: lshift || rshift || is_vk_down(VK_SHIFT),
        win: is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN),
        alt_graph: ralt && lctrl,
    }
}

fn current_async_modifiers() -> u32 {
    let mut mods = 0u32;
    if is_vk_down(VK_LCONTROL) || is_vk_down(VK_RCONTROL) || is_vk_down(VK_CONTROL) {
        mods |= MOD_CTRL;
    }
    if is_vk_down(VK_LMENU) || is_vk_down(VK_RMENU) || is_vk_down(VK_MENU) {
        mods |= MOD_ALT;
    }
    if is_vk_down(VK_LSHIFT) || is_vk_down(VK_RSHIFT) || is_vk_down(VK_SHIFT) {
        mods |= MOD_SHIFT;
    }
    if is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN) {
        mods |= MOD_WIN;
    }
    mods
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn packs_and_unpacks_hotkey_slots() {
        assert_eq!(unpack_hotkey_slot(0), None);
        let spec = HotkeySpec::parse("Win+Shift+V").unwrap();
        let packed = pack_hotkey_slot(&spec, 0x56);
        assert_eq!(
            unpack_hotkey_slot(packed),
            Some((MOD_SHIFT | MOD_WIN, 0x56))
        );
    }
}
