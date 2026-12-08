//! Cross-platform clipboard, foreground app detection, privacy filtering, and Direct Paste.

use std::{path::Path, sync::Arc};

use thiserror::Error;

use crate::model::{ActiveDisplayContext, IgnoredApp, PasteResult, PermissionStatus};

pub mod keycodes;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

pub use keycodes::CapturedKeyEvent;
#[cfg(target_os = "macos")]
pub use keycodes::CapturedKeyModifiers;

/// Snapshot of system clipboard state and source application context at capture time.
#[derive(Debug, Clone, Default)]
pub struct ClipboardSnapshot {
    /// UTF-8 plain text on the clipboard, if present.
    pub text: Option<String>,
    /// HTML payload on the clipboard, if present.
    pub html: Option<String>,
    /// Encoded PNG image bytes on the clipboard, if present.
    pub image_png: Option<Vec<u8>>,
    /// File system paths copied to the clipboard, if any.
    pub file_paths: Vec<String>,
    /// Source application bundle ID or process/executable identifier.
    pub source_app_id: Option<String>,
    /// Human-readable source application name.
    pub source_app_name: Option<String>,
    /// Optional pre-saved path to the source app icon.
    pub source_app_icon_path: Option<String>,
    /// Optional raw PNG bytes of the source app icon.
    pub source_app_icon_png: Option<Vec<u8>>,
    /// Whether OS-level privacy/transient/concealed clipboard flags were present.
    pub is_concealed: bool,
}

/// Payload written back to the system clipboard on copy/paste actions.
#[derive(Debug, Clone)]
pub enum ClipboardWritePayload {
    /// Plain UTF-8 text.
    Text(String),
    /// Formatted HTML alongside plain-text fallback.
    RichText { plain: String, html: String },
    /// PNG image bytes.
    ImagePng(Vec<u8>),
    /// Local file system paths.
    Files(Vec<String>),
}

/// Errors surfaced by platform clipboard or window backends.
#[derive(Debug, Error)]
pub enum PlatformError {
    /// Clipboard access failed or is unavailable (e.g. headless display).
    #[error("clipboard unavailable: {0}")]
    Clipboard(String),
    /// Invalid payload passed to platform writer.
    #[error("invalid payload: {0}")]
    InvalidPayload(String),
}

/// Handle controlling a running background clipboard watcher thread.
pub trait WatcherHandle: Send + Sync {
    /// Stops the watcher thread cleanly.
    fn stop(&self);
}

/// Handle controlling a running OS-level low-level keyboard capture hook.
pub trait ShortcutCaptureHandle: Send + Sync {
    /// Stops the keyboard capture hook and joins its background thread.
    fn stop(&self);
}

/// Handle controlling a running OS-level hotkey hook (see `crate::hotkey`).
pub trait HotkeyHookHandle: Send + Sync {
    /// Stops the hotkey hook and joins its background thread.
    fn stop(&self);
}

/// Handle controlling a running OS-level outside-click dismiss monitor.
pub trait OutsideClickHandle: Send + Sync {
    /// Stops the outside-click monitor and joins its background thread.
    fn stop(&self);
}

/// Abstraction implemented by each OS backend (`windows`, `macos`, `linux`).
pub trait PlatformBackend: Send + Sync {
    /// Returns current Accessibility / Direct Paste capability status.
    fn permission_status(&self) -> PermissionStatus;

    /// Requests OS permission if applicable (e.g. macOS Accessibility prompt).
    fn request_accessibility_permission(&self) -> bool;

    /// Captures an opaque token identifying the current foreground target window/app.
    fn capture_foreground_target(&self) -> Option<String>;

    /// Returns monitor hints for the current foreground window and mouse cursor.
    fn active_display_context(&self) -> ActiveDisplayContext;

    /// Reads the current system clipboard contents and privacy markers.
    fn read_clipboard(&self) -> Result<Option<ClipboardSnapshot>, PlatformError>;

    /// Writes `payload` to the system clipboard and records self-write suppression state.
    fn write_clipboard(&self, payload: &ClipboardWritePayload) -> Result<(), PlatformError>;

    /// Attempts to restore focus to `target_hint` (if provided) and inject paste (`Ctrl+V` / `Cmd+V`).
    fn trigger_paste(&self, target_hint: Option<&str>) -> PasteResult;

    /// Starts background monitoring for external clipboard changes.
    fn start_watcher(
        &self,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Box<dyn WatcherHandle>, PlatformError>;

    /// Starts an OS-level low-level keyboard capture hook while recording a shortcut.
    ///
    /// Returns `Ok(None)` when the current platform or permissions do not support interception.
    fn start_shortcut_capture(
        &self,
        on_event: Arc<dyn Fn(CapturedKeyEvent) + Send + Sync>,
    ) -> Result<Option<Box<dyn ShortcutCaptureHandle>>, PlatformError>;

    /// Starts the OS-level low-level keyboard hook that serves native global hotkeys, the
    /// fallback for combinations such as Win+V that `RegisterHotKey` cannot claim.
    ///
    /// The hook reads its bindings from `crate::hotkey::SLOTS`. Returns `Ok(None)` when the
    /// current platform has no such hook.
    fn start_hotkey_hook(&self) -> Result<Option<Box<dyn HotkeyHookHandle>>, PlatformError>;

    /// Attempts to bring this process's visible drawer window to the foreground and give it
    /// keyboard focus (bypassing Windows Foreground Lock when opened from a background trigger).
    fn activate_own_window(&self, title_hint: Option<&str>) -> bool;

    /// Starts an OS-level outside-click monitor while the drawer is open.
    ///
    /// When the user clicks outside any window owned by this process, `on_outside_click` is
    /// invoked without swallowing the click. Returns `Ok(None)` on platforms that rely on
    /// native window blur alone.
    fn start_outside_click_monitor(
        &self,
        on_outside_click: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Option<Box<dyn OutsideClickHandle>>, PlatformError>;
}

/// Instantiates the platform backend for the current target OS.
#[must_use]
pub fn create_backend() -> Box<dyn PlatformBackend> {
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsBackend::new())
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacOsBackend::new())
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxBackend::new())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Box::new(FallbackBackend)
    }
}

/// Returns `true` if `snapshot` must be skipped due to OS privacy flags or `ignored_apps`.
#[must_use]
pub fn should_skip_snapshot(snapshot: &ClipboardSnapshot, ignored_apps: &[IgnoredApp]) -> bool {
    if snapshot.is_concealed {
        return true;
    }

    let app_id = snapshot
        .source_app_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let app_name = snapshot
        .source_app_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if app_id.is_none() && app_name.is_none() {
        return false;
    }

    let exe_basename = app_id.and_then(extract_basename);

    ignored_apps.iter().any(|ignored| {
        let rule = ignored.app_id.trim();
        if rule.is_empty() {
            return false;
        }
        if let Some(id) = app_id
            && id.eq_ignore_ascii_case(rule)
        {
            return true;
        }
        if let Some(base) = exe_basename
            && base.eq_ignore_ascii_case(rule)
        {
            return true;
        }
        if let Some(name) = app_name
            && name.eq_ignore_ascii_case(rule)
        {
            return true;
        }
        false
    })
}

fn extract_basename(path_or_id: &str) -> Option<&str> {
    // Support both Windows `\` and Unix `/` separators regardless of host OS.
    let after_slash = path_or_id.rsplit(['\\', '/']).next()?;
    if after_slash.is_empty() {
        Path::new(path_or_id).file_name().and_then(|s| s.to_str())
    } else {
        Some(after_slash)
    }
}

/// Extracts HTML fragment from Windows `CF_HTML` (`HTML Format`) clipboard bytes.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[must_use]
pub fn extract_cf_html(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw).ok()?;
    let trimmed = text.trim_end_matches('\0');

    let start_frag = parse_cf_html_offset(trimmed, "StartFragment:");
    let end_frag = parse_cf_html_offset(trimmed, "EndFragment:");
    if let (Some(s), Some(e)) = (start_frag, end_frag)
        && s < e
        && e <= trimmed.len()
        && trimmed.is_char_boundary(s)
        && trimmed.is_char_boundary(e)
    {
        return Some(trimmed[s..e].trim().to_owned());
    }

    let start_html = parse_cf_html_offset(trimmed, "StartHTML:");
    let end_html = parse_cf_html_offset(trimmed, "EndHTML:");
    if let (Some(s), Some(e)) = (start_html, end_html)
        && s < e
        && e <= trimmed.len()
        && trimmed.is_char_boundary(s)
        && trimmed.is_char_boundary(e)
    {
        return Some(trimmed[s..e].trim().to_owned());
    }

    if let (Some(s), Some(e)) = (
        trimmed.find("<!--StartFragment-->"),
        trimmed.find("<!--EndFragment-->"),
    ) {
        let frag_start = s + "<!--StartFragment-->".len();
        if frag_start <= e {
            return Some(trimmed[frag_start..e].trim().to_owned());
        }
    }

    if !trimmed.is_empty() {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

fn parse_cf_html_offset(header: &str, key: &str) -> Option<usize> {
    let line = header.lines().find(|l| l.starts_with(key))?;
    line.strip_prefix(key)?.trim().parse::<usize>().ok()
}

/// Wraps an HTML fragment in Windows `CF_HTML` (`HTML Format`) header framing.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[must_use]
pub fn wrap_cf_html(fragment: &str) -> String {
    let prefix = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
    let html_open = "<html><body>\r\n<!--StartFragment-->";
    let html_close = "<!--EndFragment-->\r\n</body></html>";

    let start_html = prefix.len();
    let start_fragment = start_html + html_open.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + html_close.len();

    format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n{html_open}{fragment}{html_close}"
    )
}

/// Converts uncompressed 24-bit or 32-bit Windows `CF_DIB` bytes into encoded PNG bytes.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[must_use]
pub fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    if header_size < 40 || dib.len() < header_size {
        return None;
    }
    let width_i32 = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]);
    let height_i32 = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]);
    let planes = u16::from_le_bytes([dib[12], dib[13]]);
    let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);

    if planes != 1 || width_i32 <= 0 || height_i32 == 0 {
        return None;
    }
    // Support BI_RGB (0) and BI_BITFIELDS (3 for 32bpp).
    if compression != 0 && !(compression == 3 && bit_count == 32) {
        return None;
    }

    let width = width_i32 as u32;
    let top_down = height_i32 < 0;
    let height = height_i32.unsigned_abs();
    if width > 16_384 || height > 16_384 {
        return None;
    }

    let pixel_offset = if compression == 3 && header_size == 40 {
        header_size + 12
    } else {
        header_size
    };
    if dib.len() < pixel_offset {
        return None;
    }
    let pixels = &dib[pixel_offset..];

    let bytes_per_pixel = match bit_count {
        24 => 3usize,
        32 => 4usize,
        _ => return None,
    };
    let row_stride = (width as usize * bytes_per_pixel).div_ceil(4) * 4;
    let needed = row_stride.checked_mul(height as usize)?;
    if pixels.len() < needed {
        return None;
    }

    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    let has_nonzero_alpha = bit_count == 32
        && (0..height as usize).any(|y| {
            let src_y = if top_down { y } else { height as usize - 1 - y };
            let row = &pixels[src_y * row_stride..src_y * row_stride + (width as usize) * 4];
            row.as_chunks::<4>().0.iter().any(|px| px[3] != 0)
        });

    for y in 0..height as usize {
        let src_y = if top_down { y } else { height as usize - 1 - y };
        let src_row = &pixels[src_y * row_stride..];
        let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
        for x in 0..width as usize {
            let s = x * bytes_per_pixel;
            let d = x * 4;
            dst_row[d] = src_row[s + 2];
            dst_row[d + 1] = src_row[s + 1];
            dst_row[d + 2] = src_row[s];
            dst_row[d + 3] = if bit_count == 32 && has_nonzero_alpha {
                src_row[s + 3]
            } else {
                255
            };
        }
    }

    let img = image::RgbaImage::from_raw(width, height, rgba)?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .ok()?;
    Some(cursor.into_inner())
}

/// Converts PNG bytes into a 32-bit bottom-up Windows `CF_DIB` buffer.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[must_use]
pub fn png_to_dib(png: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(png).ok()?.to_rgba8();
    let width = img.width();
    let height = img.height();
    let raw = img.into_raw();

    let image_size = width.checked_mul(height)?.checked_mul(4)?;
    let mut out = Vec::with_capacity(40 + image_size as usize);

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&image_size.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let stride = (width as usize) * 4;
    for y in (0..height as usize).rev() {
        let row = &raw[y * stride..(y + 1) * stride];
        let (pixels, _) = row.as_chunks::<4>();
        for px in pixels {
            out.push(px[2]);
            out.push(px[1]);
            out.push(px[0]);
            out.push(px[3]);
        }
    }
    Some(out)
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
struct FallbackBackend;

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
struct NoopWatcher;

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
impl WatcherHandle for NoopWatcher {
    fn stop(&self) {}
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
impl PlatformBackend for FallbackBackend {
    fn permission_status(&self) -> PermissionStatus {
        PermissionStatus {
            platform: std::env::consts::OS.to_owned(),
            accessibility_granted: true,
            direct_paste_supported: false,
        }
    }

    fn request_accessibility_permission(&self) -> bool {
        true
    }

    fn capture_foreground_target(&self) -> Option<String> {
        None
    }

    fn active_display_context(&self) -> ActiveDisplayContext {
        ActiveDisplayContext::default()
    }

    fn read_clipboard(&self) -> Result<Option<ClipboardSnapshot>, PlatformError> {
        Ok(None)
    }

    fn write_clipboard(&self, _payload: &ClipboardWritePayload) -> Result<(), PlatformError> {
        Err(PlatformError::Clipboard(
            "clipboard unsupported on this platform".to_owned(),
        ))
    }

    fn trigger_paste(&self, _target_hint: Option<&str>) -> PasteResult {
        PasteResult {
            status: "copied_only".to_owned(),
            message: Some("Direct paste unsupported on this platform.".to_owned()),
            needs_accessibility: false,
        }
    }

    fn start_watcher(
        &self,
        _on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Box<dyn WatcherHandle>, PlatformError> {
        Ok(Box::new(NoopWatcher))
    }

    fn start_shortcut_capture(
        &self,
        _on_event: Arc<dyn Fn(CapturedKeyEvent) + Send + Sync>,
    ) -> Result<Option<Box<dyn ShortcutCaptureHandle>>, PlatformError> {
        Ok(None)
    }

    fn start_hotkey_hook(&self) -> Result<Option<Box<dyn HotkeyHookHandle>>, PlatformError> {
        Ok(None)
    }

    fn activate_own_window(&self, _title_hint: Option<&str>) -> bool {
        false
    }

    fn start_outside_click_monitor(
        &self,
        _on_outside_click: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Option<Box<dyn OutsideClickHandle>>, PlatformError> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_filter_skips_concealed_and_ignored_apps() {
        let ignored = vec![
            IgnoredApp {
                app_id: "com.1password.1password".to_owned(),
                app_name: "1Password".to_owned(),
                created_at: 0,
            },
            IgnoredApp {
                app_id: "1Password.exe".to_owned(),
                app_name: "1Password".to_owned(),
                created_at: 0,
            },
        ];

        let concealed = ClipboardSnapshot {
            text: Some("super-secret-password".to_owned()),
            is_concealed: true,
            ..ClipboardSnapshot::default()
        };
        assert!(should_skip_snapshot(&concealed, &ignored));

        let mac_1pw = ClipboardSnapshot {
            text: Some("secret".to_owned()),
            source_app_id: Some("com.1password.1password".to_owned()),
            ..ClipboardSnapshot::default()
        };
        assert!(should_skip_snapshot(&mac_1pw, &ignored));

        let win_1pw = ClipboardSnapshot {
            text: Some("secret".to_owned()),
            source_app_id: Some(r"C:\Program Files\1Password\1Password.exe".to_owned()),
            ..ClipboardSnapshot::default()
        };
        assert!(should_skip_snapshot(&win_1pw, &ignored));

        let allowed = ClipboardSnapshot {
            text: Some("public snippet".to_owned()),
            source_app_id: Some("com.microsoft.VSCode".to_owned()),
            source_app_name: Some("Visual Studio Code".to_owned()),
            ..ClipboardSnapshot::default()
        };
        assert!(!should_skip_snapshot(&allowed, &ignored));
    }

    #[test]
    fn cf_html_and_dib_codecs_roundtrip() {
        let framed = wrap_cf_html("<b>Hello</b>");
        let extracted = extract_cf_html(framed.as_bytes()).unwrap();
        assert_eq!(extracted, "<b>Hello</b>");

        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        let png = cursor.into_inner();
        let dib = png_to_dib(&png).unwrap();
        let back_png = dib_to_png(&dib).unwrap();
        let decoded = image::load_from_memory(&back_png).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (2, 2));
        assert_eq!(decoded.get_pixel(0, 0).0, [10, 20, 30, 255]);
    }
}
