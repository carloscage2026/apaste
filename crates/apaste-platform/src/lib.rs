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

pub use crate::hotkey::{HotkeyController, HotkeyRegistrationStatus};

use crate::display::{ActiveDisplayContext, NativeDisplayHint};
use crate::error::{PlatformError, Result};
use crate::hotkey::{HotkeyId, HotkeySpec};
use crate::keycodes::CapturedKeyEvent;
use apaste_core::media::MediaStore;
use apaste_core::model::{ClipItem, ClipType, ClipboardSnapshot};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[cfg(target_os = "windows")]
type ActiveBackend = windows::WindowsPlatform;
#[cfg(target_os = "macos")]
type ActiveBackend = macos::MacosPlatform;
#[cfg(target_os = "linux")]
type ActiveBackend = linux::LinuxPlatform;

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

/// Internal OS backend contract implemented by `windows`, `macos`, and `linux` modules.
///
/// Optional OS-specific capabilities default to safe no-ops so `PlatformService` stays
/// free of scattered `#[cfg(target_os = ...)]` branches while preserving static dispatch.
pub(crate) trait PlatformBackend: Send + Sync {
    fn permission_status(&self) -> PermissionStatus;
    fn request_accessibility_permission(&self) -> bool;
    fn capture_foreground_target(&self) -> Option<String>;
    fn active_display_context(&self) -> ActiveDisplayContext;
    fn start_clipboard_watcher(
        &self,
        media: Option<MediaStore>,
        on_snapshot: Arc<dyn Fn(ClipboardSnapshot) + Send + Sync + 'static>,
    ) -> Result<()>;
    fn stop_clipboard_watcher(&self);
    fn write_clipboard(&self, payload: &PastePayload) -> Result<()>;
    fn trigger_paste(&self, target_hint: Option<&str>) -> PasteOutcome;

    fn list_native_displays(&self) -> Vec<NativeDisplayHint> {
        Vec::new()
    }

    fn activate_drawer_window(&self, _hwnd_hint: Option<isize>, _title_hint: &str) {}

    fn hide_window_immediately(&self, _hwnd: isize) {}

    fn apply_window_icon(&self, _hwnd: isize) {}

    fn start_outside_click_monitor(&self, _drawer_hwnd: Option<isize>) {}

    fn stop_outside_click_monitor(&self) {}

    fn take_outside_click_dismiss(&self) -> bool {
        false
    }

    fn start_shortcut_capture(&self) -> Result<bool> {
        Ok(false)
    }

    fn stop_shortcut_capture(&self) {}

    fn drain_captured_keys(&self) -> Vec<CapturedKeyEvent> {
        Vec::new()
    }

    fn register_native_hotkey(&self, _id: HotkeyId, _spec: &HotkeySpec) -> Result<()> {
        Err(PlatformError::Unsupported(
            "native hotkey hook is not supported on this platform".to_owned(),
        ))
    }

    fn unregister_all_native_hotkeys(&self) {}

    fn drain_native_hotkey_events(&self) -> Vec<HotkeyId> {
        Vec::new()
    }
}

/// Thread-safe (`Send + Sync`) cross-platform runtime facade.
pub struct PlatformService {
    inner: ActiveBackend,
}

impl PlatformService {
    pub fn new() -> Self {
        Self {
            inner: ActiveBackend::new(),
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
        self.inner.list_native_displays()
    }

    pub fn activate_drawer_window(&self, hwnd_hint: Option<isize>, title_hint: &str) {
        self.inner.activate_drawer_window(hwnd_hint, title_hint);
    }

    pub fn hide_window_immediately(&self, hwnd: isize) {
        self.inner.hide_window_immediately(hwnd);
    }

    pub fn apply_window_icon(&self, hwnd: isize) {
        self.inner.apply_window_icon(hwnd);
    }

    pub fn start_outside_click_monitor(&self, drawer_hwnd: Option<isize>) {
        self.inner.start_outside_click_monitor(drawer_hwnd);
    }

    pub fn stop_outside_click_monitor(&self) {
        self.inner.stop_outside_click_monitor();
    }

    pub fn take_outside_click_dismiss(&self) -> bool {
        self.inner.take_outside_click_dismiss()
    }

    pub fn start_shortcut_capture(&self) -> Result<bool> {
        self.inner.start_shortcut_capture()
    }

    pub fn stop_shortcut_capture(&self) {
        self.inner.stop_shortcut_capture();
    }

    pub fn drain_captured_keys(&self) -> Vec<CapturedKeyEvent> {
        self.inner.drain_captured_keys()
    }

    pub fn start_clipboard_watcher(
        &self,
        media: Option<MediaStore>,
        on_snapshot: Arc<dyn Fn(ClipboardSnapshot) + Send + Sync + 'static>,
    ) -> Result<()> {
        self.inner.start_clipboard_watcher(media, on_snapshot)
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

    pub fn register_native_hotkey(&self, id: HotkeyId, spec: &HotkeySpec) -> Result<()> {
        self.inner.register_native_hotkey(id, spec)
    }

    pub fn unregister_all_native_hotkeys(&self) {
        self.inner.unregister_all_native_hotkeys();
    }

    pub fn drain_native_hotkey_events(&self) -> Vec<HotkeyId> {
        self.inner.drain_native_hotkey_events()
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

    fn test_clip(item_type: ClipType) -> ClipItem {
        ClipItem {
            id: "clip1".to_owned(),
            content_hash: "test_hash".to_owned(),
            item_type,
            title: "Title".to_owned(),
            custom_title: None,
            plain_text: Some("Plain".to_owned()),
            rich_content: None,
            blob_path: None,
            thumb_path: None,
            metadata: ClipMetadata::default(),
            source_app_id: None,
            source_app_name: None,
            source_app_icon: None,
            source_accent: None,
            is_pinned: false,
            is_masked: false,
            use_count: 0,
            created_at: 0,
            captured_at: 0,
            updated_at: 0,
            last_used_at: None,
            deleted_at: None,
            pinboard_ids: Vec::new(),
        }
    }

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

        let mut clip = test_clip(ClipType::Image);
        clip.title = "Image 2x2".to_owned();
        clip.plain_text = Some("Image 2x2".to_owned());
        clip.blob_path = Some(stored.blob_rel_path);
        clip.thumb_path = Some(stored.thumb_rel_path);

        let payload = build_paste_payload(&clip, &media, true);
        assert!(matches!(payload, Some(PastePayload::ImagePng(bytes)) if !bytes.is_empty()));

        let mut rich = test_clip(ClipType::RichText);
        rich.rich_content = Some("<b>Plain</b>".to_owned());
        assert!(matches!(
            build_paste_payload(&rich, &media, false),
            Some(PastePayload::RichText { plain, html }) if plain == "Plain" && html == "<b>Plain</b>"
        ));
        assert!(matches!(
            build_paste_payload(&rich, &media, true),
            Some(PastePayload::Text(t)) if t == "Plain"
        ));

        let mut files = test_clip(ClipType::File);
        files.metadata.file_paths = Some(vec!["/a.txt".to_owned(), "/b.txt".to_owned()]);
        assert!(matches!(
            build_paste_payload(&files, &media, false),
            Some(PastePayload::Files(paths)) if paths == vec!["/a.txt", "/b.txt"]
        ));
        assert!(matches!(
            build_paste_payload(&files, &media, true),
            Some(PastePayload::Text(t)) if t == "/a.txt\n/b.txt"
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
