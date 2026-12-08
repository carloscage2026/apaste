//! Linux clipboard (`arboard` X11 / Wayland data-control) and Direct Paste fallback backend.

use std::{
    borrow::Cow,
    io::Cursor,
    path::PathBuf,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use arboard::{Clipboard, ImageData};
use image::{DynamicImage, ImageFormat, RgbaImage};

use crate::{
    classifier::sha256_hex,
    model::{ActiveDisplayContext, PasteResult, PermissionStatus},
    platform::{
        CapturedKeyEvent, ClipboardSnapshot, ClipboardWritePayload, HotkeyHookHandle,
        OutsideClickHandle, PlatformBackend, PlatformError, ShortcutCaptureHandle, WatcherHandle,
    },
};

/// Linux platform backend using `arboard` with graceful `copied_only` fallback.
pub struct LinuxBackend {
    last_written_fingerprint: Arc<Mutex<Option<String>>>,
}

impl LinuxBackend {
    /// Creates a new Linux backend instance.
    #[must_use]
    pub fn new() -> Self {
        Self {
            last_written_fingerprint: Arc::new(Mutex::new(None)),
        }
    }
}

struct LinuxWatcher {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl WatcherHandle for LinuxWatcher {
    fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

impl Drop for LinuxWatcher {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl PlatformBackend for LinuxBackend {
    fn permission_status(&self) -> PermissionStatus {
        let is_x11 =
            std::env::var_os("DISPLAY").is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none();
        PermissionStatus {
            platform: "linux".to_owned(),
            accessibility_granted: true,
            direct_paste_supported: is_x11,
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
        let mut cb = Clipboard::new()
            .map_err(|e| PlatformError::Clipboard(format!("Linux clipboard unavailable: {e}")))?;

        let file_paths: Vec<String> = cb
            .get()
            .file_list()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| p.to_str().map(str::to_owned))
            .collect();

        let image_png = if file_paths.is_empty() {
            cb.get().image().ok().and_then(image_data_to_png)
        } else {
            None
        };

        let html = cb.get().html().ok().filter(|s| !s.trim().is_empty());
        let text = cb.get().text().ok().filter(|s| !s.is_empty());

        if file_paths.is_empty() && image_png.is_none() && html.is_none() && text.is_none() {
            return Ok(None);
        }

        Ok(Some(ClipboardSnapshot {
            text,
            html,
            image_png,
            file_paths,
            source_app_id: None,
            source_app_name: None,
            source_app_icon_path: None,
            source_app_icon_png: None,
            is_concealed: false,
        }))
    }

    fn write_clipboard(&self, payload: &ClipboardWritePayload) -> Result<(), PlatformError> {
        let mut cb = Clipboard::new()
            .map_err(|e| PlatformError::Clipboard(format!("Linux clipboard unavailable: {e}")))?;

        let fingerprint = payload_fingerprint(payload);

        match payload {
            ClipboardWritePayload::Text(text) => {
                cb.set_text(text.clone())
                    .map_err(|e| PlatformError::Clipboard(format!("set_text failed: {e}")))?;
            }
            ClipboardWritePayload::RichText { plain, html } => {
                cb.set_html(html.clone(), Some(plain.clone()))
                    .map_err(|e| PlatformError::Clipboard(format!("set_html failed: {e}")))?;
            }
            ClipboardWritePayload::ImagePng(png) => {
                let img = image::load_from_memory(png)
                    .map_err(|e| PlatformError::InvalidPayload(format!("invalid PNG: {e}")))?
                    .to_rgba8();
                let (w, h) = img.dimensions();
                let data = ImageData {
                    width: w as usize,
                    height: h as usize,
                    bytes: Cow::Owned(img.into_raw()),
                };
                cb.set_image(data)
                    .map_err(|e| PlatformError::Clipboard(format!("set_image failed: {e}")))?;
            }
            ClipboardWritePayload::Files(paths) => {
                if paths.is_empty() {
                    return Err(PlatformError::InvalidPayload(
                        "empty file path list".to_owned(),
                    ));
                }
                let path_bufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
                cb.set()
                    .file_list(&path_bufs)
                    .map_err(|e| PlatformError::Clipboard(format!("file_list failed: {e}")))?;
            }
        }

        if let Ok(mut guard) = self.last_written_fingerprint.lock() {
            *guard = Some(fingerprint);
        }
        Ok(())
    }

    fn trigger_paste(&self, _target_hint: Option<&str>) -> PasteResult {
        let is_x11 =
            std::env::var_os("DISPLAY").is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none();

        if is_x11
            && let Ok(status) = Command::new("xdotool")
                .args(["key", "--clearmodifiers", "ctrl+v"])
                .status()
            && status.success()
        {
            return PasteResult {
                status: "pasted".to_owned(),
                message: None,
                needs_accessibility: false,
            };
        }

        PasteResult {
            status: "copied_only".to_owned(),
            message: Some(
                "Content copied to clipboard. Press Ctrl+V to paste in the active window."
                    .to_owned(),
            ),
            needs_accessibility: false,
        }
    }

    fn start_watcher(
        &self,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Box<dyn WatcherHandle>, PlatformError> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let written_fp = Arc::clone(&self.last_written_fingerprint);

        let handle = thread::Builder::new()
            .name("apaste-linux-clipboard-watcher".to_owned())
            .spawn(move || {
                let mut last_seen = read_fingerprint();
                while !stop_clone.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(500));
                    if stop_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    let current = read_fingerprint();
                    if current.is_some() && current != last_seen {
                        last_seen = current.clone();
                        let matches_written = written_fp
                            .lock()
                            .ok()
                            .is_some_and(|g| g.as_ref() == current.as_ref());
                        if matches_written {
                            continue;
                        }
                        on_change();
                    }
                }
            })
            .map_err(|e| PlatformError::Clipboard(format!("failed to spawn Linux watcher: {e}")))?;

        Ok(Box::new(LinuxWatcher {
            stop_flag,
            handle: Some(handle),
        }))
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

fn image_data_to_png(img: ImageData<'_>) -> Option<Vec<u8>> {
    let rgba = RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())?;
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba)
        .write_to(&mut cursor, ImageFormat::Png)
        .ok()?;
    Some(cursor.into_inner())
}

fn payload_fingerprint(payload: &ClipboardWritePayload) -> String {
    match payload {
        ClipboardWritePayload::Text(s) => sha256_hex(s.as_bytes()),
        ClipboardWritePayload::RichText { plain, html } => {
            sha256_hex(format!("{plain}\0{html}").as_bytes())
        }
        ClipboardWritePayload::ImagePng(bytes) => sha256_hex(bytes),
        ClipboardWritePayload::Files(paths) => sha256_hex(paths.join("\n").as_bytes()),
    }
}

fn read_fingerprint() -> Option<String> {
    let mut cb = Clipboard::new().ok()?;
    if let Ok(files) = cb.get().file_list()
        && !files.is_empty()
    {
        let joined: String = files
            .iter()
            .filter_map(|p| p.to_str())
            .collect::<Vec<_>>()
            .join("\n");
        return Some(sha256_hex(joined.as_bytes()));
    }
    if let Ok(img) = cb.get().image() {
        return Some(sha256_hex(&img.bytes));
    }
    if let Ok(text) = cb.get().text()
        && !text.is_empty()
    {
        return Some(sha256_hex(text.as_bytes()));
    }
    None
}
