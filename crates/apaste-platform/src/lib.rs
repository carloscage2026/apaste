pub mod autostart;
pub mod codecs;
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

use crate::display::{ActiveDisplayContext, NativeDisplayHint};
use crate::error::Result;
use crate::hotkey::{HotkeyId, HotkeySpec};
use crate::keycodes::CapturedKeyEvent;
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
///
/// Images always yield `PastePayload::ImagePng` even when `plain_text_only` is set (such as
/// when the user enables `plain_text_default` in Settings), because turning an image into its
/// synthetic `"Image (WxH)"` title text would break image pasting.
pub fn build_paste_payload(
    clip: &ClipItem,
    media: &MediaStore,
    plain_text_only: bool,
) -> Option<PastePayload> {
    if clip.item_type == ClipType::Image {
        let rel = clip.blob_path.as_deref().or(clip.thumb_path.as_deref())?;
        let png = media.read_png_bytes(rel).ok()?;
        return Some(PastePayload::ImagePng(png));
    }

    if plain_text_only {
        if clip.item_type == ClipType::File
            && let Some(ref paths) = clip.metadata.file_paths
            && !paths.is_empty()
        {
            return Some(PastePayload::Text(paths.join("\n")));
        }
        let text = clip
            .plain_text
            .clone()
            .unwrap_or_else(|| clip.title.clone());
        return Some(PastePayload::Text(text));
    }

    match clip.item_type {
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

    pub fn list_native_displays(&self) -> Vec<NativeDisplayHint> {
        #[cfg(target_os = "windows")]
        {
            self.inner.list_native_displays()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Vec::new()
        }
    }

    pub fn activate_drawer_window(&self, hwnd_hint: Option<isize>, title_hint: &str) {
        self.inner.activate_drawer_window(hwnd_hint, title_hint);
    }

    pub fn hide_window_immediately(&self, #[allow(unused_variables)] hwnd: isize) {
        #[cfg(target_os = "windows")]
        self.inner.hide_window_immediately(hwnd);
    }

    pub fn apply_window_icon(&self, #[allow(unused_variables)] hwnd: isize) {
        #[cfg(target_os = "windows")]
        self.inner.apply_window_icon(hwnd);
    }

    pub fn start_outside_click_monitor(
        &self,
        #[allow(unused_variables)] drawer_hwnd: Option<isize>,
    ) {
        #[cfg(target_os = "windows")]
        self.inner.start_outside_click_monitor(drawer_hwnd);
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

    pub fn start_shortcut_capture(&self) -> Result<bool> {
        #[cfg(target_os = "windows")]
        {
            self.inner.start_shortcut_capture()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(false)
        }
    }

    pub fn stop_shortcut_capture(&self) {
        #[cfg(target_os = "windows")]
        self.inner.stop_shortcut_capture();
    }

    pub fn drain_captured_keys(&self) -> Vec<CapturedKeyEvent> {
        #[cfg(target_os = "windows")]
        {
            self.inner.drain_captured_keys()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Vec::new()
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
        self.stop_shortcut_capture();
        self.stop_outside_click_monitor();
        self.unregister_all_native_hotkeys();
        self.stop_clipboard_watcher();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use apaste_core::model::ClipMetadata;
    use std::io::Cursor;

    #[test]
    fn build_paste_payload_keeps_image_even_in_plain_text_mode() {
        let dir = std::env::temp_dir().join(format!(
            "apaste_platform_payload_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let media = MediaStore::new(dir.clone()).unwrap();

        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let stored = media
            .save_image_and_thumb(png.get_ref(), "test_img_hash")
            .unwrap();

        let clip = ClipItem {
            id: "img1".to_owned(),
            content_hash: "test_img_hash".to_owned(),
            item_type: ClipType::Image,
            title: "Image 2x2".to_owned(),
            custom_title: None,
            plain_text: Some("Image 2x2".to_owned()),
            rich_content: None,
            blob_path: Some(stored.blob_rel_path),
            thumb_path: Some(stored.thumb_rel_path),
            metadata: ClipMetadata::default(),
            source_app_id: None,
            source_app_name: None,
            source_app_icon: None,
            source_accent: None,
            is_pinned: false,
            use_count: 0,
            created_at: 0,
            captured_at: 0,
            updated_at: 0,
            last_used_at: None,
            deleted_at: None,
            pinboard_ids: Vec::new(),
        };

        let payload = build_paste_payload(&clip, &media, true);
        assert!(matches!(payload, Some(PastePayload::ImagePng(bytes)) if !bytes.is_empty()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
