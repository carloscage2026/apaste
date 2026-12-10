pub mod autostart;
pub mod display;
pub mod error;
pub mod hotkey;
pub mod keycodes;
pub mod single_instance;
pub mod tray;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use crate::display::ActiveDisplayContext;
use crate::error::Result;
use crate::hotkey::{HotkeyId, HotkeySpec};
use apaste_core::media::MediaStore;
use apaste_core::model::{ClipItem, ClipType, ClipboardSnapshot};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// Accessibility & direct paste capabilities on the current host OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionStatus {
    pub accessibility_granted: bool,
    pub direct_paste_supported: bool,
}

/// Result of attempting a Direct Paste operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasteOutcome {
    pub status: String,
    pub message: Option<String>,
    pub needs_accessibility: bool,
}

impl PasteOutcome {
    pub fn pasted() -> Self {
        Self {
            status: "pasted".to_owned(),
            message: None,
            needs_accessibility: false,
        }
    }

    pub fn copied_only(message: impl Into<String>) -> Self {
        Self {
            status: "copied_only".to_owned(),
            message: Some(message.into()),
            needs_accessibility: false,
        }
    }
}

/// Normalized payload written back to the system clipboard.
#[derive(Debug, Clone)]
pub enum PastePayload {
    Text(String),
    RichText { plain: String, html: String },
    ImagePng(Vec<u8>),
    Files(Vec<String>),
}

/// Build a `PastePayload` from a `ClipItem` and `MediaStore`.
pub fn build_paste_payload(
    clip: &ClipItem,
    media: &MediaStore,
    plain_text_only: bool,
) -> Option<PastePayload> {
    if plain_text_only {
        let text = clip
            .plain_text
            .clone()
            .unwrap_or_else(|| clip.title.clone());
        return Some(PastePayload::Text(text));
    }

    match clip.item_type {
        ClipType::Image => {
            let rel = clip.blob_path.as_deref().or(clip.thumb_path.as_deref())?;
            let png = media.read_png_bytes(rel).ok()?;
            Some(PastePayload::ImagePng(png))
        }
        ClipType::File => {
            if let Some(ref paths) = clip.metadata.file_paths
                && !paths.is_empty()
            {
                return Some(PastePayload::Files(paths.clone()));
            }
            clip.plain_text.clone().map(PastePayload::Text)
        }
        ClipType::RichText => match (&clip.plain_text, &clip.rich_content) {
            (Some(plain), Some(html)) => Some(PastePayload::RichText {
                plain: plain.clone(),
                html: html.clone(),
            }),
            (Some(plain), None) => Some(PastePayload::Text(plain.clone())),
            _ => Some(PastePayload::Text(clip.title.clone())),
        },
        _ => Some(PastePayload::Text(
            clip.plain_text
                .clone()
                .unwrap_or_else(|| clip.title.clone()),
        )),
    }
}

/// Registration status for both global shortcuts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HotkeyRegistrationStatus {
    pub drawer_ok: bool,
    pub stack_ok: bool,
}

/// Main-thread global hotkey controller (wraps OS `GlobalHotKeyManager` which is `!Send` on Windows,
/// with automatic fallback to `PlatformService`'s Windows `WH_KEYBOARD_LL` hook for `Win+*` shortcuts).
pub struct HotkeyController {
    manager: Option<GlobalHotKeyManager>,
    registered: HashMap<HotkeyId, global_hotkey::hotkey::HotKey>,
}

impl HotkeyController {
    pub fn new() -> Self {
        Self {
            manager: GlobalHotKeyManager::new().ok(),
            registered: HashMap::new(),
        }
    }

    pub fn sync_hotkeys(
        &mut self,
        platform: &PlatformService,
        drawer_shortcut: &str,
        stack_shortcut: &str,
        paused: bool,
    ) -> HotkeyRegistrationStatus {
        self.unregister_all(platform);
        if paused {
            return HotkeyRegistrationStatus {
                drawer_ok: true,
                stack_ok: true,
            };
        }

        let drawer_ok = self.register_single(platform, HotkeyId::Drawer, drawer_shortcut);
        let same_shortcut = !drawer_shortcut.trim().is_empty()
            && drawer_shortcut
                .trim()
                .eq_ignore_ascii_case(stack_shortcut.trim());
        let stack_ok = if same_shortcut {
            true
        } else {
            self.register_single(platform, HotkeyId::PasteStack, stack_shortcut)
        };

        HotkeyRegistrationStatus {
            drawer_ok,
            stack_ok,
        }
    }

    fn register_single(&mut self, platform: &PlatformService, id: HotkeyId, raw: &str) -> bool {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return true;
        }
        let Ok(spec) = HotkeySpec::parse(trimmed) else {
            return false;
        };

        if let Ok(hotkey) = spec.to_global_hotkey()
            && let Some(ref mgr) = self.manager
            && mgr.register(hotkey).is_ok()
        {
            self.registered.insert(id, hotkey);
            return true;
        }

        #[cfg(target_os = "windows")]
        {
            spec.hook_eligible() && platform.register_native_hotkey(id, &spec).is_ok()
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = platform;
            false
        }
    }

    pub fn unregister_all(&mut self, platform: &PlatformService) {
        if let Some(ref mgr) = self.manager {
            for (_, hk) in self.registered.drain() {
                let _ = mgr.unregister(hk);
            }
        } else {
            self.registered.clear();
        }
        platform.unregister_all_native_hotkeys();
    }

    pub fn poll_events(&self, platform: &PlatformService) -> Vec<HotkeyId> {
        let mut fired = Vec::new();
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state == HotKeyState::Pressed {
                for (&logical_id, hk) in &self.registered {
                    if hk.id() == ev.id {
                        fired.push(logical_id);
                    }
                }
            }
        }
        fired.extend(platform.drain_native_hotkey_events());
        fired
    }
}

impl Default for HotkeyController {
    fn default() -> Self {
        Self::new()
    }
}

/// Thread-safe (`Send + Sync`) cross-platform runtime facade.
pub struct PlatformService {
    #[cfg(target_os = "windows")]
    inner: windows::WindowsPlatform,
    #[cfg(target_os = "macos")]
    inner: macos::MacosPlatform,
    #[cfg(target_os = "linux")]
    inner: linux::LinuxPlatform,
}

impl PlatformService {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            inner: windows::WindowsPlatform::new(),
            #[cfg(target_os = "macos")]
            inner: macos::MacosPlatform::new(),
            #[cfg(target_os = "linux")]
            inner: linux::LinuxPlatform::new(),
        }
    }

    pub fn permission_status(&self) -> PermissionStatus {
        self.inner.permission_status()
    }

    pub fn request_accessibility_permission(&self) -> bool {
        self.inner.request_accessibility_permission()
    }

    pub fn capture_foreground_target(&self) -> Option<String> {
        self.inner.capture_foreground_target()
    }

    pub fn active_display_context(&self) -> ActiveDisplayContext {
        self.inner.active_display_context()
    }

    pub fn activate_drawer_window(&self, title_hint: &str) {
        self.inner.activate_drawer_window(title_hint);
    }

    pub fn start_outside_click_monitor(&self) {
        #[cfg(target_os = "windows")]
        self.inner.start_outside_click_monitor();
    }

    pub fn stop_outside_click_monitor(&self) {
        #[cfg(target_os = "windows")]
        self.inner.stop_outside_click_monitor();
    }

    pub fn take_outside_click_dismiss(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            self.inner.take_outside_click_dismiss()
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }

    pub fn start_clipboard_watcher(
        &self,
        #[allow(unused_variables)] media: Option<MediaStore>,
        on_snapshot: Arc<dyn Fn(ClipboardSnapshot) + Send + Sync + 'static>,
    ) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            self.inner.start_clipboard_watcher(media, on_snapshot)
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.inner.start_clipboard_watcher(on_snapshot)
        }
    }

    pub fn stop_clipboard_watcher(&self) {
        self.inner.stop_clipboard_watcher();
    }

    pub fn write_clipboard(&self, payload: &PastePayload) -> Result<()> {
        self.inner.write_clipboard(payload)
    }

    pub fn trigger_paste(&self, target_hint: Option<&str>) -> PasteOutcome {
        self.inner.trigger_paste(target_hint)
    }

    #[cfg(target_os = "windows")]
    pub fn register_native_hotkey(&self, id: HotkeyId, spec: &HotkeySpec) -> Result<()> {
        self.inner.register_native_hotkey(id, spec)
    }

    pub fn unregister_all_native_hotkeys(&self) {
        #[cfg(target_os = "windows")]
        {
            self.inner.unregister_native_hotkey(HotkeyId::Drawer);
            self.inner.unregister_native_hotkey(HotkeyId::PasteStack);
        }
    }

    pub fn drain_native_hotkey_events(&self) -> Vec<HotkeyId> {
        #[cfg(target_os = "windows")]
        {
            self.inner.drain_native_hotkey_events()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Vec::new()
        }
    }
}

impl Default for PlatformService {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PlatformService {
    fn drop(&mut self) {
        self.stop_outside_click_monitor();
        self.unregister_all_native_hotkeys();
        self.stop_clipboard_watcher();
    }
}
