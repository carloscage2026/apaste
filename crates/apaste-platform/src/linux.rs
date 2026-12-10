#![cfg(target_os = "linux")]

use crate::display::ActiveDisplayContext;
use crate::error::{PlatformError, Result};
use crate::{PasteOutcome, PastePayload, PermissionStatus};
use apaste_core::classifier::sha256_hex;
use apaste_core::model::{ClipboardSnapshot, SourceAppInfo};
use std::borrow::Cow;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct LinuxPlatform {
    last_written_hash: Arc<Mutex<Option<String>>>,
    watcher_stop: Arc<AtomicBool>,
}

impl LinuxPlatform {
    pub fn new() -> Self {
        Self {
            last_written_hash: Arc::new(Mutex::new(None)),
            watcher_stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn permission_status(&self) -> PermissionStatus {
        let has_x11 =
            std::env::var_os("DISPLAY").is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none();
        PermissionStatus {
            accessibility_granted: true,
            direct_paste_supported: has_x11,
        }
    }

    pub fn request_accessibility_permission(&self) -> bool {
        true
    }

    pub fn capture_foreground_target(&self) -> Option<String> {
        None
    }

    pub fn active_display_context(&self) -> ActiveDisplayContext {
        ActiveDisplayContext::default()
    }

    pub fn activate_drawer_window(&self, _title_hint: &str) {}

    pub fn start_clipboard_watcher(
        &self,
        on_snapshot: Arc<dyn Fn(ClipboardSnapshot) + Send + Sync + 'static>,
    ) -> Result<()> {
        self.watcher_stop.store(false, Ordering::Release);
        let stop = Arc::clone(&self.watcher_stop);
        let last_written = Arc::clone(&self.last_written_hash);

        std::thread::Builder::new()
            .name("apaste-linux-clipboard".to_owned())
            .spawn(move || {
                let mut last_seen_hash: Option<String> = None;
                while !stop.load(Ordering::Acquire) {
                    if let Some((snap, fp)) = read_linux_clipboard() {
                        let is_self = last_written
                            .lock()
                            .ok()
                            .and_then(|g| g.clone())
                            .is_some_and(|w| w == fp);
                        if !is_self && last_seen_hash.as_deref() != Some(fp.as_str()) {
                            last_seen_hash = Some(fp);
                            on_snapshot(snap);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            })
            .map_err(|e| PlatformError::Clipboard(e.to_string()))?;
        Ok(())
    }

    pub fn stop_clipboard_watcher(&self) {
        self.watcher_stop.store(true, Ordering::Release);
    }

    pub fn write_clipboard(&self, payload: &PastePayload) -> Result<()> {
        let mut cb =
            arboard::Clipboard::new().map_err(|e| PlatformError::Clipboard(e.to_string()))?;
        let fp = match payload {
            PastePayload::Text(text) => {
                cb.set_text(text.clone())
                    .map_err(|e| PlatformError::Clipboard(e.to_string()))?;
                sha256_hex(text.as_bytes())
            }
            PastePayload::RichText { plain, html } => {
                cb.set_html(html.clone(), Some(plain.clone()))
                    .map_err(|e| PlatformError::Clipboard(e.to_string()))?;
                sha256_hex(plain.as_bytes())
            }
            PastePayload::ImagePng(png) => {
                let img = image::load_from_memory(png)
                    .map_err(|e| PlatformError::Clipboard(e.to_string()))?
                    .to_rgba8();
                let (w, h) = img.dimensions();
                let data = arboard::ImageData {
                    width: w as usize,
                    height: h as usize,
                    bytes: Cow::Owned(img.into_raw()),
                };
                cb.set_image(data)
                    .map_err(|e| PlatformError::Clipboard(e.to_string()))?;
                sha256_hex(png)
            }
            PastePayload::Files(paths) => {
                let pb: Vec<std::path::PathBuf> = paths.iter().map(Into::into).collect();
                cb.set()
                    .file_list(&pb)
                    .map_err(|e| PlatformError::Clipboard(e.to_string()))?;
                sha256_hex(paths.join("\n").as_bytes())
            }
        };
        if let Ok(mut guard) = self.last_written_hash.lock() {
            *guard = Some(fp);
        }
        Ok(())
    }

    pub fn trigger_paste(&self, _target_hint: Option<&str>) -> PasteOutcome {
        if !self.permission_status().direct_paste_supported {
            return PasteOutcome::copied_only("Wayland direct paste unsupported; press Ctrl+V");
        }
        match Command::new("xdotool")
            .args(["key", "--clearmodifiers", "ctrl+v"])
            .status()
        {
            Ok(status) if status.success() => PasteOutcome::pasted(),
            _ => PasteOutcome::copied_only("Copied to clipboard — press Ctrl+V to paste"),
        }
    }
}

fn read_linux_clipboard() -> Option<(ClipboardSnapshot, String)> {
    let mut cb = arboard::Clipboard::new().ok()?;
    if let Ok(files) = cb.get().file_list()
        && !files.is_empty()
    {
        let paths: Vec<String> = files
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let fp = sha256_hex(paths.join("\n").as_bytes());
        return Some((
            ClipboardSnapshot {
                file_paths: paths,
                source_app: SourceAppInfo::default(),
                ..Default::default()
            },
            fp,
        ));
    }
    if let Ok(img) = cb.get_image() {
        let rgba = image::RgbaImage::from_raw(
            img.width as u32,
            img.height as u32,
            img.bytes.into_owned(),
        )?;
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut out, image::ImageFormat::Png)
            .ok()?;
        let png = out.into_inner();
        let fp = sha256_hex(&png);
        return Some((
            ClipboardSnapshot {
                image_bytes: Some(png),
                source_app: SourceAppInfo::default(),
                ..Default::default()
            },
            fp,
        ));
    }
    let html = cb.get().html().ok();
    let text = cb.get_text().ok();
    if text.is_none() && html.is_none() {
        return None;
    }
    let fp = sha256_hex(
        format!(
            "{}\0{}",
            text.as_deref().unwrap_or(""),
            html.as_deref().unwrap_or("")
        )
        .as_bytes(),
    );
    Some((
        ClipboardSnapshot {
            plain_text: text,
            html,
            source_app: SourceAppInfo::default(),
            ..Default::default()
        },
        fp,
    ))
}
