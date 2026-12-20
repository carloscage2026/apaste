#![cfg(target_os = "windows")]

mod clipboard;
mod display;
mod focus;
mod hooks;
pub(crate) mod run_key;

use crate::display::{ActiveDisplayContext, NativeDisplayHint};
use crate::error::Result;
use crate::hotkey::{HotkeyId, HotkeySpec};
use crate::keycodes::CapturedKeyEvent;
use crate::{PasteOutcome, PastePayload, PermissionStatus, PlatformBackend};
use apaste_core::media::MediaStore;
use apaste_core::model::ClipboardSnapshot;
use std::sync::Arc;

/// Marker embedded in `KEYBDINPUT::dwExtraInfo` so our low-level keyboard hooks
/// ignore synthetic keystrokes injected by aPaste itself (mask key, Ctrl+V, modifier releases).
const APASTE_INPUT_MARKER: usize = 0x6150_4153;

pub(crate) struct WindowsPlatform {
    clipboard: clipboard::Win32Clipboard,
    hooks: hooks::HookManager,
}

impl WindowsPlatform {
    pub(crate) fn new() -> Self {
        Self {
            clipboard: clipboard::Win32Clipboard::new(),
            hooks: hooks::HookManager::new(),
        }
    }
}

impl PlatformBackend for WindowsPlatform {
    fn permission_status(&self) -> PermissionStatus {
        PermissionStatus {
            accessibility_granted: true,
            direct_paste_supported: true,
        }
    }

    fn request_accessibility_permission(&self) -> bool {
        true
    }

    fn capture_foreground_target(&self) -> Option<String> {
        focus::capture_foreground_target()
    }

    fn active_display_context(&self) -> ActiveDisplayContext {
        display::active_display_context()
    }

    fn list_native_displays(&self) -> Vec<NativeDisplayHint> {
        display::list_native_displays()
    }

    fn activate_drawer_window(&self, hwnd_hint: Option<isize>, title_hint: &str) {
        focus::activate_drawer_window(hwnd_hint, title_hint);
    }

    fn hide_window_immediately(&self, hwnd: isize) {
        focus::hide_window_immediately(hwnd);
    }

    fn apply_window_icon(&self, hwnd: isize) {
        focus::apply_window_icon(hwnd);
    }

    fn start_outside_click_monitor(&self, drawer_hwnd: Option<isize>) {
        self.hooks.start_outside_click_monitor(drawer_hwnd);
    }

    fn stop_outside_click_monitor(&self) {
        self.hooks.stop_outside_click_monitor();
    }

    fn take_outside_click_dismiss(&self) -> bool {
        self.hooks.take_outside_click_dismiss()
    }

    fn start_shortcut_capture(&self) -> Result<bool> {
        self.hooks.start_shortcut_capture()
    }

    fn stop_shortcut_capture(&self) {
        self.hooks.stop_shortcut_capture();
    }

    fn drain_captured_keys(&self) -> Vec<CapturedKeyEvent> {
        self.hooks.drain_captured_keys()
    }

    fn start_clipboard_watcher(
        &self,
        _media: Option<MediaStore>,
        on_snapshot: Arc<dyn Fn(ClipboardSnapshot) + Send + Sync + 'static>,
    ) -> Result<()> {
        self.clipboard.start_watcher(on_snapshot)
    }

    fn stop_clipboard_watcher(&self) {
        self.clipboard.stop_watcher();
    }

    fn write_clipboard(&self, payload: &PastePayload) -> Result<()> {
        self.clipboard.write_clipboard(payload)
    }

    fn trigger_paste(&self, target_hint: Option<&str>) -> PasteOutcome {
        focus::trigger_paste(target_hint)
    }

    fn register_native_hotkey(&self, id: HotkeyId, spec: &HotkeySpec) -> Result<()> {
        self.hooks.register_hotkey(id, spec)
    }

    fn unregister_all_native_hotkeys(&self) {
        self.hooks.unregister_all_hotkeys();
    }

    fn drain_native_hotkey_events(&self) -> Vec<HotkeyId> {
        self.hooks.drain_hotkey_events()
    }
}
