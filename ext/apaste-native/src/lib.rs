//! Native Rust core engine for aPaste.

mod classifier;
mod db;
mod hotkey;
mod media;
mod model;
mod platform;
mod stack;
mod sync;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

use directories::{BaseDirs, ProjectDirs};
use nsh_core::prelude::*;
use serde::Serialize;

use crate::{
    classifier::{
        classify_files, classify_text_and_html, decode_base64, derive_app_accent, encode_base64,
        sha256_hex,
    },
    db::{Database, normalize_s3_config, now_ms},
    media::MediaStore,
    model::{
        AppSettings, ClipItem, ClipMetadata, ClipType, IngestClipInput, NewClipRecord, PasteResult,
        PasteStackState, QueryParams, QueryResult, SaveS3ConfigInput, SyncStatus,
    },
    platform::{
        CapturedKeyEvent, ClipboardSnapshot, ClipboardWritePayload, OutsideClickHandle,
        PlatformBackend, ShortcutCaptureHandle, WatcherHandle, create_backend,
        should_skip_snapshot,
    },
    stack::PasteStack,
    sync::credentials::{CredentialStore, ENCRYPTION_PASSPHRASE, SECRET_ACCESS_KEY},
};

const APP_DATA_ID: &str = "dev.apaste.app";

static GLOBAL_ENGINE: OnceLock<RwLock<Option<Arc<EngineState>>>> = OnceLock::new();
static GLOBAL_REVISION: AtomicU64 = AtomicU64::new(1);
static OUTSIDE_CLICK_DISMISSED: AtomicBool = AtomicBool::new(false);

/// Exports native modules and components to TSX under `"apaste-native"`.
#[native_module("apaste-native")]
fn native(registry: &mut Registry) {
    registry.module::<APasteEngine>();
}

#[derive(Debug, Serialize)]
struct InitInfo {
    data_dir: String,
    revision: u64,
    platform: String,
    accessibility_granted: bool,
    direct_paste_supported: bool,
}

#[derive(Debug, Serialize)]
struct StackPasteOutcome {
    paste_result: PasteResult,
    pasted_item: Option<ClipItem>,
    stack_state: PasteStackState,
}

struct WatcherRuntime {
    platform_watcher: Box<dyn WatcherHandle>,
    worker_stop: Arc<AtomicBool>,
    worker_tx: mpsc::SyncSender<()>,
    worker_thread: Option<JoinHandle<()>>,
}

impl WatcherRuntime {
    fn shutdown(mut self) {
        self.worker_stop.store(true, Ordering::SeqCst);
        self.platform_watcher.stop();
        let _ = self.worker_tx.try_send(());
        if let Some(handle) = self.worker_thread.take() {
            let _ = handle.join();
        }
    }
}

struct ShortcutCaptureRuntime {
    handle: Box<dyn ShortcutCaptureHandle>,
    rx: mpsc::Receiver<CapturedKeyEvent>,
}

impl ShortcutCaptureRuntime {
    fn shutdown(self) {
        self.handle.stop();
        drop(self.handle);
    }
}

/// Shared native engine state holding SQLite DB, media store, Paste Stack, and platform backend.
pub struct EngineState {
    data_dir: PathBuf,
    db: Database,
    media: MediaStore,
    stack: Mutex<PasteStack>,
    backend: Box<dyn PlatformBackend>,
    revision: Arc<AtomicU64>,
    publish_global_revision: bool,
    watcher: Mutex<Option<WatcherRuntime>>,
    shortcut_capture: Mutex<Option<ShortcutCaptureRuntime>>,
    outside_click_monitor: Mutex<Option<Box<dyn OutsideClickHandle>>>,
    credentials: CredentialStore,
    sync_in_progress: AtomicBool,
    sync_status: Mutex<SyncStatus>,
}

impl EngineState {
    #[cfg(test)]
    fn open(data_dir: PathBuf, revision: Arc<AtomicU64>) -> Result<Arc<Self>, String> {
        Self::open_inner(data_dir, revision, false, false)
    }

    fn open_with_keychain(
        data_dir: PathBuf,
        revision: Arc<AtomicU64>,
        use_os_keychain: bool,
    ) -> Result<Arc<Self>, String> {
        Self::open_inner(data_dir, revision, use_os_keychain, true)
    }

    fn open_inner(
        data_dir: PathBuf,
        revision: Arc<AtomicU64>,
        use_os_keychain: bool,
        publish_global_revision: bool,
    ) -> Result<Arc<Self>, String> {
        let db_path = data_dir.join("apaste.sqlite3");
        let db = Database::open(&db_path).map_err(|e| e.to_string())?;
        let media = MediaStore::open(&data_dir).map_err(|e| e.to_string())?;
        let backend = create_backend();
        let credentials = CredentialStore::new(&data_dir, use_os_keychain);

        let mut initial_sync_status = db
            .get_sync_meta(sync::META_SYNC_STATUS)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<SyncStatus>(&raw).ok())
            .unwrap_or_default();
        if initial_sync_status.state == "syncing" {
            initial_sync_status.state = "idle".to_owned();
        }

        let state = Arc::new(Self {
            data_dir,
            db,
            media,
            stack: Mutex::new(PasteStack::new()),
            backend,
            revision,
            publish_global_revision,
            watcher: Mutex::new(None),
            shortcut_capture: Mutex::new(None),
            outside_click_monitor: Mutex::new(None),
            credentials,
            sync_in_progress: AtomicBool::new(false),
            sync_status: Mutex::new(initial_sync_status),
        });

        let settings = state.db.get_settings().map_err(|e| e.to_string())?;
        if let Ok(removed) = state
            .db
            .enforce_retention(settings.max_items, settings.retention_days)
            && removed > 0
            && let Ok(refs) = state.db.referenced_media_paths()
        {
            let _ = state.media.cleanup_orphans(&refs);
        }

        Ok(state)
    }

    fn bump_revision(&self) -> u64 {
        let next = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        if self.publish_global_revision {
            GLOBAL_REVISION.store(next, Ordering::SeqCst);
        }
        next
    }

    fn current_revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn stop_watcher_inner(&self) -> Result<bool, String> {
        let mut guard = self
            .watcher
            .lock()
            .map_err(|_| "watcher lock poisoned".to_owned())?;
        if let Some(runtime) = guard.take() {
            runtime.shutdown();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn start_shortcut_capture_inner(&self) -> Result<bool, String> {
        let mut guard = self
            .shortcut_capture
            .lock()
            .map_err(|_| "shortcut capture lock poisoned".to_owned())?;
        if guard.is_some() {
            return Ok(true);
        }

        let (tx, rx) = mpsc::sync_channel::<CapturedKeyEvent>(64);
        let on_event: Arc<dyn Fn(CapturedKeyEvent) + Send + Sync> = Arc::new(move |ev| {
            let _ = tx.try_send(ev);
        });

        let Some(handle) = self
            .backend
            .start_shortcut_capture(on_event)
            .map_err(|e| e.to_string())?
        else {
            return Ok(false);
        };

        *guard = Some(ShortcutCaptureRuntime { handle, rx });
        Ok(true)
    }

    fn stop_shortcut_capture_inner(&self) -> Result<bool, String> {
        let mut guard = self
            .shortcut_capture
            .lock()
            .map_err(|_| "shortcut capture lock poisoned".to_owned())?;
        if let Some(runtime) = guard.take() {
            runtime.shutdown();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn drain_shortcut_capture_events_inner(&self) -> Result<Vec<CapturedKeyEvent>, String> {
        let guard = self
            .shortcut_capture
            .lock()
            .map_err(|_| "shortcut capture lock poisoned".to_owned())?;
        let mut events = Vec::new();
        if let Some(runtime) = guard.as_ref() {
            while let Ok(ev) = runtime.rx.try_recv() {
                events.push(ev);
            }
        }
        Ok(events)
    }

    fn start_watcher_inner(self: &Arc<Self>) -> Result<bool, String> {
        let mut guard = self
            .watcher
            .lock()
            .map_err(|_| "watcher lock poisoned".to_owned())?;
        if guard.is_some() {
            return Ok(true);
        }

        let (tx, rx) = mpsc::sync_channel::<()>(1);
        let worker_stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&worker_stop);
        let state_weak = Arc::downgrade(self);

        let worker_thread = thread::Builder::new()
            .name("apaste-capture-worker".to_owned())
            .spawn(move || {
                while !stop_clone.load(Ordering::SeqCst) {
                    if rx.recv().is_err() {
                        break;
                    }
                    if stop_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Some(state) = state_weak.upgrade()
                        && let Err(err) = state.capture_from_os()
                    {
                        log::debug!("clipboard capture skipped/error: {err}");
                    }
                }
            })
            .map_err(|e| format!("failed to spawn capture worker: {e}"))?;

        let tx_signal = tx.clone();
        let platform_watcher = self
            .backend
            .start_watcher(Arc::new(move || {
                let _ = tx_signal.try_send(());
            }))
            .map_err(|e| {
                worker_stop.store(true, Ordering::SeqCst);
                let _ = tx.try_send(());
                e.to_string()
            })?;

        *guard = Some(WatcherRuntime {
            platform_watcher,
            worker_stop,
            worker_tx: tx,
            worker_thread: Some(worker_thread),
        });

        Ok(true)
    }

    fn capture_from_os(&self) -> Result<Option<ClipItem>, String> {
        let snapshot = self.backend.read_clipboard().map_err(|e| e.to_string())?;
        let Some(snapshot) = snapshot else {
            return Ok(None);
        };
        let captured = self.ingest_snapshot(snapshot, None, false)?;
        if captured.is_some() {
            let settings = self.db.get_settings().map_err(|e| e.to_string())?;
            if let Ok(removed) = self
                .db
                .enforce_retention(settings.max_items, settings.retention_days)
                && removed > 0
                && let Ok(refs) = self.db.referenced_media_paths()
            {
                let _ = self.media.cleanup_orphans(&refs);
            }
        }
        Ok(captured)
    }

    fn ingest_snapshot(
        &self,
        snapshot: ClipboardSnapshot,
        timestamp_override: Option<i64>,
        is_pinned: bool,
    ) -> Result<Option<ClipItem>, String> {
        let ignored = self.db.list_ignored_apps().map_err(|e| e.to_string())?;
        if should_skip_snapshot(&snapshot, &ignored) {
            return Ok(None);
        }

        let source_app_id = snapshot
            .source_app_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let source_app_name = snapshot
            .source_app_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let source_accent = source_app_id.as_deref().map(derive_app_accent);

        let source_app_icon = match (
            snapshot.source_app_icon_path,
            snapshot.source_app_icon_png,
            source_app_id.as_deref(),
        ) {
            (Some(path), _, _) if !path.trim().is_empty() => Some(path),
            (None, Some(icon_bytes), Some(app_id)) => {
                self.media.save_app_icon(app_id, &icon_bytes).ok()
            }
            _ => None,
        };

        let timestamp_ms = timestamp_override.unwrap_or_else(now_ms);

        let record = if !snapshot.file_paths.is_empty() {
            let classified = classify_files(&snapshot.file_paths);
            NewClipRecord {
                content_hash: classified.content_hash,
                item_type: classified.item_type,
                title: classified.title,
                plain_text: classified.plain_text,
                rich_content: classified.rich_content,
                blob_path: None,
                thumb_path: None,
                metadata: classified.metadata,
                source_app_id,
                source_app_name,
                source_app_icon,
                source_accent,
                is_pinned,
                timestamp_ms,
            }
        } else if let Some(image_bytes) = snapshot.image_png {
            let content_hash = sha256_hex(&image_bytes);
            let (blob_rel, thumb_rel, width, height, byte_size) = self
                .media
                .save_image_and_thumb(&image_bytes, &content_hash)
                .map_err(|e| e.to_string())?;
            NewClipRecord {
                content_hash,
                item_type: ClipType::Image,
                title: format!("Image ({width}x{height})"),
                plain_text: None,
                rich_content: None,
                blob_path: Some(blob_rel),
                thumb_path: Some(thumb_rel),
                metadata: ClipMetadata {
                    width: Some(width),
                    height: Some(height),
                    byte_size: Some(byte_size),
                    ..ClipMetadata::default()
                },
                source_app_id,
                source_app_name,
                source_app_icon,
                source_accent,
                is_pinned,
                timestamp_ms,
            }
        } else if snapshot.text.as_deref().is_some_and(|t| !t.is_empty())
            || snapshot
                .html
                .as_deref()
                .is_some_and(|h| !h.trim().is_empty())
        {
            let classified =
                classify_text_and_html(snapshot.text.as_deref(), snapshot.html.as_deref());
            NewClipRecord {
                content_hash: classified.content_hash,
                item_type: classified.item_type,
                title: classified.title,
                plain_text: classified.plain_text,
                rich_content: classified.rich_content,
                blob_path: None,
                thumb_path: None,
                metadata: classified.metadata,
                source_app_id,
                source_app_name,
                source_app_icon,
                source_accent,
                is_pinned,
                timestamp_ms,
            }
        } else {
            return Ok(None);
        };

        let item = self.db.upsert_clip(record).map_err(|e| e.to_string())?;
        if let Ok(mut stack) = self.stack.lock()
            && stack.is_enabled()
        {
            stack.push(item.id.clone());
        }
        self.bump_revision();
        Ok(Some(item))
    }

    fn ingest_input(&self, input: IngestClipInput) -> Result<Option<ClipItem>, String> {
        let image_png = if let Some(b64) = input.image_base64 {
            Some(decode_base64(&b64)?)
        } else {
            input.image_bytes
        };

        let file_paths = input.file_paths.unwrap_or_default();
        let has_payload = !file_paths.is_empty()
            || image_png.is_some()
            || input.text.as_deref().is_some_and(|t| !t.is_empty())
            || input.html.as_deref().is_some_and(|h| !h.trim().is_empty());

        if !has_payload && !input.is_concealed {
            return Err("ingest_clip requires text, html, image, or file_paths".to_owned());
        }

        let explicit_accent = input.source_accent;
        let snapshot = ClipboardSnapshot {
            text: input.text,
            html: input.html,
            image_png,
            file_paths,
            source_app_id: input.source_app_id,
            source_app_name: input.source_app_name,
            source_app_icon_path: input.source_app_icon,
            source_app_icon_png: None,
            is_concealed: input.is_concealed,
        };

        let mut item = self.ingest_snapshot(snapshot, input.created_at, input.is_pinned)?;
        if let (Some(accent), Some(clip)) = (explicit_accent, item.as_mut())
            && !accent.trim().is_empty()
        {
            clip.source_accent = Some(accent);
        }
        Ok(item)
    }

    fn paste_stack_state_inner(&self) -> Result<PasteStackState, String> {
        let (enabled, ids) = {
            let stack = self
                .stack
                .lock()
                .map_err(|_| "paste stack lock poisoned".to_owned())?;
            (stack.is_enabled(), stack.item_ids())
        };
        let items = self.db.get_items_by_ids(&ids).map_err(|e| e.to_string())?;
        Ok(PasteStackState { enabled, items })
    }

    fn write_item_to_clipboard(
        &self,
        item: &ClipItem,
        plain_text_only: bool,
    ) -> Result<(), String> {
        let payload = if plain_text_only {
            let text = item
                .plain_text
                .clone()
                .unwrap_or_else(|| item.title.clone());
            ClipboardWritePayload::Text(text)
        } else {
            match item.item_type {
                ClipType::Image => {
                    let blob_rel = item
                        .blob_path
                        .as_deref()
                        .ok_or_else(|| "image clip missing blob_path".to_owned())?;
                    let raw = self
                        .media
                        .read_rel_bytes(blob_rel)
                        .map_err(|e| e.to_string())?;
                    let png = ensure_png_bytes(&raw)?;
                    ClipboardWritePayload::ImagePng(png)
                }
                ClipType::File => {
                    let paths = item.metadata.file_paths.clone().unwrap_or_else(|| {
                        item.plain_text
                            .as_deref()
                            .map(|t| {
                                t.lines()
                                    .map(str::trim)
                                    .filter(|l| !l.is_empty())
                                    .map(str::to_owned)
                                    .collect()
                            })
                            .unwrap_or_default()
                    });
                    ClipboardWritePayload::Files(paths)
                }
                ClipType::RichText => {
                    let plain = item
                        .plain_text
                        .clone()
                        .unwrap_or_else(|| item.title.clone());
                    if let Some(html) = &item.rich_content {
                        ClipboardWritePayload::RichText {
                            plain,
                            html: html.clone(),
                        }
                    } else {
                        ClipboardWritePayload::Text(plain)
                    }
                }
                ClipType::Text | ClipType::Link | ClipType::Color | ClipType::Code => {
                    let text = item
                        .plain_text
                        .clone()
                        .unwrap_or_else(|| item.title.clone());
                    ClipboardWritePayload::Text(text)
                }
            }
        };

        self.backend
            .write_clipboard(&payload)
            .map_err(|e| e.to_string())
    }
}

impl Drop for EngineState {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.watcher.lock()
            && let Some(runtime) = guard.take()
        {
            runtime.shutdown();
        }
    }
}

fn ensure_png_bytes(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if matches!(image::guess_format(bytes), Ok(image::ImageFormat::Png)) {
        return Ok(bytes.to_vec());
    }
    let img = image::load_from_memory(bytes).map_err(|e| format!("invalid image blob: {e}"))?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    img.write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| format!("failed to encode PNG: {e}"))?;
    Ok(cursor.into_inner())
}

fn resolve_default_data_dir() -> PathBuf {
    if let Some(env_dir) = std::env::var_os("APASTE_DATA_DIR")
        && !env_dir.is_empty()
    {
        return PathBuf::from(env_dir);
    }
    if let Some(base) = BaseDirs::new() {
        return base.data_local_dir().join(APP_DATA_ID);
    }
    if let Some(proj) = ProjectDirs::from("dev", "apaste", "aPaste") {
        return proj.data_local_dir().to_path_buf();
    }
    std::env::temp_dir().join(APP_DATA_ID)
}

fn engine_cell() -> &'static RwLock<Option<Arc<EngineState>>> {
    GLOBAL_ENGINE.get_or_init(|| RwLock::new(None))
}

fn init_global_engine(data_dir: Option<String>) -> Result<Arc<EngineState>, String> {
    let has_custom_dir = data_dir
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
        || std::env::var_os("APASTE_DATA_DIR").is_some_and(|v| !v.is_empty());
    let use_os_keychain = cfg!(not(test)) && !has_custom_dir;

    let dir = data_dir
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map_or_else(resolve_default_data_dir, PathBuf::from);

    let cell = engine_cell();
    let old = {
        let mut guard = cell
            .write()
            .map_err(|_| "engine write lock poisoned".to_owned())?;
        guard.take()
    };
    if let Some(prev) = old {
        let _ = prev.stop_watcher_inner();
    }

    let rev = Arc::new(AtomicU64::new(
        GLOBAL_REVISION.load(Ordering::Acquire).max(1),
    ));
    let state = EngineState::open_with_keychain(dir, rev, use_os_keychain)?;
    state.bump_revision();

    let mut guard = cell
        .write()
        .map_err(|_| "engine write lock poisoned".to_owned())?;
    *guard = Some(Arc::clone(&state));
    Ok(state)
}

fn get_or_init_engine() -> Result<Arc<EngineState>, String> {
    let cell = engine_cell();
    {
        let guard = cell
            .read()
            .map_err(|_| "engine read lock poisoned".to_owned())?;
        if let Some(state) = guard.as_ref() {
            return Ok(Arc::clone(state));
        }
    }
    let mut guard = cell
        .write()
        .map_err(|_| "engine write lock poisoned".to_owned())?;
    if let Some(state) = guard.as_ref() {
        return Ok(Arc::clone(state));
    }
    let rev = Arc::new(AtomicU64::new(
        GLOBAL_REVISION.load(Ordering::Acquire).max(1),
    ));
    let use_os_keychain =
        cfg!(not(test)) && !std::env::var_os("APASTE_DATA_DIR").is_some_and(|v| !v.is_empty());
    let state = EngineState::open_with_keychain(resolve_default_data_dir(), rev, use_os_keychain)?;
    *guard = Some(Arc::clone(&state));
    Ok(state)
}

async fn run_blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    blocking(f)
        .await
        .map_err(|e| format!("blocking task failed: {e}"))?
}

fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    }
}

/// Core native engine interface for aPaste.
#[module]
pub struct APasteEngine;

#[module]
impl APasteEngine {
    /// Returns `"pong"` to confirm the native Rust module is loaded and responsive.
    pub fn ping() -> String {
        "pong".to_owned()
    }

    /// Returns the monotonic mutation revision counter bumped on every capture or change.
    pub fn get_revision() -> u64 {
        GLOBAL_REVISION.load(Ordering::Acquire)
    }

    /// Initializes or re-binds the native engine storage under `dataDir` (optional) and returns runtime info JSON.
    pub async fn init(data_dir: Option<String>) -> Result<String, String> {
        run_blocking(move || {
            let state = init_global_engine(data_dir)?;
            let perms = state.backend.permission_status();
            let info = InitInfo {
                data_dir: state.data_dir.to_string_lossy().into_owned(),
                revision: state.current_revision(),
                platform: perms.platform,
                accessibility_granted: perms.accessibility_granted,
                direct_paste_supported: perms.direct_paste_supported,
            };
            serde_json::to_string(&info).map_err(|e| e.to_string())
        })
        .await
    }

    /// Returns the active local data directory path.
    pub async fn get_data_dir() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            Ok(state.data_dir.to_string_lossy().into_owned())
        })
        .await
    }

    /// Resolves a relative media path (`blobs/...`, `thumbs/...`, `icons/...`) to an absolute file path.
    pub async fn resolve_media_path(rel_path: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let abs = state
                .media
                .resolve_rel_path(&rel_path)
                .map_err(|e| e.to_string())?;
            Ok(abs.to_string_lossy().into_owned())
        })
        .await
    }

    /// Reads a relative media file and encodes it as a `data:<mime>;base64,...` URI.
    pub async fn read_media_data_url(rel_path: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let bytes = state
                .media
                .read_rel_bytes(&rel_path)
                .map_err(|e| e.to_string())?;
            let mime = mime_for_path(Path::new(&rel_path));
            let b64 = encode_base64(&bytes);
            Ok(format!("data:{mime};base64,{b64}"))
        })
        .await
    }

    /// Starts background monitoring of OS clipboard changes.
    pub async fn start_watcher() -> Result<bool, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            state.start_watcher_inner()
        })
        .await
    }

    /// Stops background OS clipboard monitoring.
    pub async fn stop_watcher() -> Result<bool, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            state.stop_watcher_inner()
        })
        .await
    }

    /// Reads the current OS clipboard immediately, filters privacy flags/ignored apps, and stores any new clip.
    pub async fn capture_now() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let item = state.capture_from_os()?;
            serde_json::to_string(&item).map_err(|e| e.to_string())
        })
        .await
    }

    /// Captures an opaque handle/identifier of the currently active foreground window before showing the drawer.
    pub async fn capture_foreground_target() -> Result<Option<String>, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            Ok(state.backend.capture_foreground_target())
        })
        .await
    }

    /// Returns JSON-encoded `ActiveDisplayContext` describing the monitors hosting the current
    /// foreground window and mouse cursor.
    pub async fn get_active_display_context() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let ctx = state.backend.active_display_context();
            serde_json::to_string(&ctx).map_err(|e| e.to_string())
        })
        .await
    }

    /// Deterministically ingests a test/synthetic clip payload JSON without touching the OS clipboard.
    pub async fn ingest_clip(json: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let input: IngestClipInput =
                serde_json::from_str(&json).map_err(|e| format!("invalid ingest JSON: {e}"))?;
            let item = state.ingest_input(input)?;
            serde_json::to_string(&item).map_err(|e| e.to_string())
        })
        .await
    }

    /// Queries clipboard history with optional search, item type, pinboard, limit, and offset JSON.
    pub async fn query_items(params_json: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let params: QueryParams = if params_json.trim().is_empty() {
                QueryParams::default()
            } else {
                serde_json::from_str(&params_json)
                    .map_err(|e| format!("invalid query params JSON: {e}"))?
            };
            let (items, total) = state.db.query_items(&params).map_err(|e| e.to_string())?;
            let result = QueryResult {
                items,
                total,
                revision: state.current_revision(),
            };
            serde_json::to_string(&result).map_err(|e| e.to_string())
        })
        .await
    }

    /// Returns a single `ClipItem` JSON (or `"null"`) by ID.
    pub async fn get_item(id: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let item = state.db.get_item(&id).map_err(|e| e.to_string())?;
            serde_json::to_string(&item).map_err(|e| e.to_string())
        })
        .await
    }

    /// Deletes a clip by ID, removes it from Paste Stack, and cleans up orphaned media files.
    pub async fn delete_item(id: String) -> Result<bool, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let deleted = state.db.delete_item(&id).map_err(|e| e.to_string())?;
            if let Ok(mut stack) = state.stack.lock() {
                stack.remove(&id);
            }
            if deleted {
                if let Ok(refs) = state.db.referenced_media_paths() {
                    let _ = state.media.cleanup_orphans(&refs);
                }
                state.bump_revision();
            }
            Ok(deleted)
        })
        .await
    }

    /// Renames a clip's title and returns the updated `ClipItem` JSON.
    pub async fn rename_item(id: String, title: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let item = state
                .db
                .rename_item(&id, &title)
                .map_err(|e| e.to_string())?;
            state.bump_revision();
            serde_json::to_string(&item).map_err(|e| e.to_string())
        })
        .await
    }

    /// Updates a clip's plain-text content, re-classifies it, and returns the updated `ClipItem` JSON.
    pub async fn update_item_text(id: String, plain_text: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let item = state
                .db
                .update_item_text(&id, &plain_text)
                .map_err(|e| e.to_string())?;
            state.bump_revision();
            serde_json::to_string(&item).map_err(|e| e.to_string())
        })
        .await
    }

    /// Toggles `is_pinned` on a clip and returns the updated `ClipItem` JSON.
    pub async fn toggle_pin(id: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let item = state.db.toggle_pin(&id).map_err(|e| e.to_string())?;
            state.bump_revision();
            serde_json::to_string(&item).map_err(|e| e.to_string())
        })
        .await
    }

    /// Clears history entries (preserving pinned and pinboard-assigned items when `keepPinned` is `true`).
    pub async fn clear_history(keep_pinned: bool) -> Result<u64, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let removed = state
                .db
                .clear_history(keep_pinned)
                .map_err(|e| e.to_string())?;
            if let Ok(mut stack) = state.stack.lock() {
                if keep_pinned {
                    let remaining_ids = stack.item_ids();
                    for id in remaining_ids {
                        if state.db.get_item(&id).ok().flatten().is_none() {
                            stack.remove(&id);
                        }
                    }
                } else {
                    stack.clear();
                }
            }
            if let Ok(refs) = state.db.referenced_media_paths() {
                let _ = state.media.cleanup_orphans(&refs);
            }
            state.bump_revision();
            Ok(removed)
        })
        .await
    }

    /// Enforces `max_items` and `retention_days` from current settings and sweeps orphaned media.
    pub async fn enforce_retention() -> Result<u64, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let settings = state.db.get_settings().map_err(|e| e.to_string())?;
            let removed = state
                .db
                .enforce_retention(settings.max_items, settings.retention_days)
                .map_err(|e| e.to_string())?;
            if removed > 0 {
                if let Ok(refs) = state.db.referenced_media_paths() {
                    let _ = state.media.cleanup_orphans(&refs);
                }
                state.bump_revision();
            }
            Ok(removed)
        })
        .await
    }

    /// Sweeps orphaned media blobs and thumbnails no longer referenced by any clip.
    pub async fn cleanup_orphaned_media() -> Result<u64, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let refs = state
                .db
                .referenced_media_paths()
                .map_err(|e| e.to_string())?;
            state
                .media
                .cleanup_orphans(&refs)
                .map_err(|e| e.to_string())
        })
        .await
    }

    /// Copies a clip to the OS clipboard without injecting paste, increments `use_count`, and returns `ClipItem` JSON.
    pub async fn copy_item(id: String, plain_text_only: Option<bool>) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let item = state
                .db
                .get_item(&id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("clip item not found: {id}"))?;
            state.write_item_to_clipboard(&item, plain_text_only.unwrap_or(false))?;
            let updated = state.db.mark_used(&id).map_err(|e| e.to_string())?;
            state.bump_revision();
            serde_json::to_string(&updated).map_err(|e| e.to_string())
        })
        .await
    }

    /// Copies a clip to the OS clipboard and injects paste into `targetHint` if Direct Paste is enabled and permitted.
    pub async fn paste_item(
        id: String,
        plain_text_only: Option<bool>,
        target_hint: Option<String>,
    ) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let settings = state.db.get_settings().map_err(|e| e.to_string())?;
            let item = state
                .db
                .get_item(&id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("clip item not found: {id}"))?;
            let as_plain = plain_text_only.unwrap_or(settings.plain_text_default);
            state.write_item_to_clipboard(&item, as_plain)?;
            let _ = state.db.mark_used(&id).map_err(|e| e.to_string())?;
            state.bump_revision();

            let result = if settings.direct_paste {
                state.backend.trigger_paste(target_hint.as_deref())
            } else {
                PasteResult {
                    status: "copied_only".to_owned(),
                    message: Some(
                        "Direct paste disabled in settings; copied to clipboard.".to_owned(),
                    ),
                    needs_accessibility: false,
                }
            };
            serde_json::to_string(&result).map_err(|e| e.to_string())
        })
        .await
    }

    /// Lists all pinboards with item counts as JSON.
    pub async fn list_pinboards() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let boards = state.db.list_pinboards().map_err(|e| e.to_string())?;
            serde_json::to_string(&boards).map_err(|e| e.to_string())
        })
        .await
    }

    /// Creates a new pinboard and returns it as JSON.
    pub async fn create_pinboard(name: String, color: Option<String>) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let board = state
                .db
                .create_pinboard(&name, color.as_deref())
                .map_err(|e| e.to_string())?;
            state.bump_revision();
            serde_json::to_string(&board).map_err(|e| e.to_string())
        })
        .await
    }

    /// Updates a pinboard's name, color, or sort order and returns the updated `Pinboard` JSON.
    pub async fn update_pinboard(
        id: String,
        name: Option<String>,
        color: Option<String>,
        sort_order: Option<i64>,
    ) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let board = state
                .db
                .update_pinboard(&id, name.as_deref(), color.as_deref(), sort_order)
                .map_err(|e| e.to_string())?;
            state.bump_revision();
            serde_json::to_string(&board).map_err(|e| e.to_string())
        })
        .await
    }

    /// Atomically reorders active pinboards according to a JSON array of pinboard IDs and returns the updated `Pinboard[]` JSON.
    pub async fn reorder_pinboards(ordered_ids_json: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let ordered_ids: Vec<String> = serde_json::from_str(&ordered_ids_json)
                .map_err(|e| format!("invalid pinboard order JSON: {e}"))?;
            let boards = state
                .db
                .reorder_pinboards(&ordered_ids)
                .map_err(|e| e.to_string())?;
            state.bump_revision();
            serde_json::to_string(&boards).map_err(|e| e.to_string())
        })
        .await
    }

    /// Deletes a pinboard by ID.
    pub async fn delete_pinboard(id: String) -> Result<bool, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let deleted = state.db.delete_pinboard(&id).map_err(|e| e.to_string())?;
            if deleted {
                state.bump_revision();
            }
            Ok(deleted)
        })
        .await
    }

    /// Assigns a clip to a pinboard.
    pub async fn assign_pinboard(clip_id: String, pinboard_id: String) -> Result<bool, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let added = state
                .db
                .assign_pinboard(&clip_id, &pinboard_id)
                .map_err(|e| e.to_string())?;
            state.bump_revision();
            Ok(added)
        })
        .await
    }

    /// Removes a clip from a pinboard.
    pub async fn remove_from_pinboard(
        clip_id: String,
        pinboard_id: String,
    ) -> Result<bool, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let removed = state
                .db
                .remove_from_pinboard(&clip_id, &pinboard_id)
                .map_err(|e| e.to_string())?;
            if removed {
                state.bump_revision();
            }
            Ok(removed)
        })
        .await
    }

    /// Returns the current `PasteStackState` (`{ enabled, items }`) JSON.
    pub async fn get_paste_stack_state() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let stack_state = state.paste_stack_state_inner()?;
            serde_json::to_string(&stack_state).map_err(|e| e.to_string())
        })
        .await
    }

    /// Enables or disables Paste Stack mode and returns the updated `PasteStackState` JSON.
    pub async fn set_paste_stack_enabled(enabled: bool) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            {
                let mut stack = state
                    .stack
                    .lock()
                    .map_err(|_| "paste stack lock poisoned".to_owned())?;
                stack.set_enabled(enabled);
            }
            state.bump_revision();
            let stack_state = state.paste_stack_state_inner()?;
            serde_json::to_string(&stack_state).map_err(|e| e.to_string())
        })
        .await
    }

    /// Appends an existing clip ID to the back of the Paste Stack queue and returns `PasteStackState` JSON.
    pub async fn push_paste_stack(item_id: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            if state
                .db
                .get_item(&item_id)
                .map_err(|e| e.to_string())?
                .is_none()
            {
                return Err(format!("clip item not found: {item_id}"));
            }
            {
                let mut stack = state
                    .stack
                    .lock()
                    .map_err(|_| "paste stack lock poisoned".to_owned())?;
                stack.push(item_id);
            }
            state.bump_revision();
            let stack_state = state.paste_stack_state_inner()?;
            serde_json::to_string(&stack_state).map_err(|e| e.to_string())
        })
        .await
    }

    /// Removes an item ID from the Paste Stack queue and returns `PasteStackState` JSON.
    pub async fn remove_paste_stack_item(item_id: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            {
                let mut stack = state
                    .stack
                    .lock()
                    .map_err(|_| "paste stack lock poisoned".to_owned())?;
                stack.remove(&item_id);
            }
            state.bump_revision();
            let stack_state = state.paste_stack_state_inner()?;
            serde_json::to_string(&stack_state).map_err(|e| e.to_string())
        })
        .await
    }

    /// Clears all queued items in the Paste Stack and returns `PasteStackState` JSON.
    pub async fn clear_paste_stack() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            {
                let mut stack = state
                    .stack
                    .lock()
                    .map_err(|_| "paste stack lock poisoned".to_owned())?;
                stack.clear();
            }
            state.bump_revision();
            let stack_state = state.paste_stack_state_inner()?;
            serde_json::to_string(&stack_state).map_err(|e| e.to_string())
        })
        .await
    }

    /// Pops the next item from the Paste Stack, writes it to clipboard, and triggers Direct Paste if enabled.
    pub async fn paste_next_from_stack(
        plain_text_only: Option<bool>,
        target_hint: Option<String>,
    ) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let settings = state.db.get_settings().map_err(|e| e.to_string())?;

            let mut popped_item: Option<ClipItem> = None;
            loop {
                let next_id = {
                    let mut stack = state
                        .stack
                        .lock()
                        .map_err(|_| "paste stack lock poisoned".to_owned())?;
                    stack.pop_front()
                };
                let Some(id) = next_id else {
                    break;
                };
                if let Some(found) = state.db.get_item(&id).map_err(|e| e.to_string())? {
                    popped_item = Some(found);
                    break;
                }
            }

            let Some(item) = popped_item else {
                let stack_state = state.paste_stack_state_inner()?;
                let outcome = StackPasteOutcome {
                    paste_result: PasteResult {
                        status: "failed".to_owned(),
                        message: Some("Paste Stack is empty.".to_owned()),
                        needs_accessibility: false,
                    },
                    pasted_item: None,
                    stack_state,
                };
                return serde_json::to_string(&outcome).map_err(|e| e.to_string());
            };

            let as_plain = plain_text_only.unwrap_or(settings.plain_text_default);
            state.write_item_to_clipboard(&item, as_plain)?;
            let updated_item = state.db.mark_used(&item.id).map_err(|e| e.to_string())?;
            state.bump_revision();

            let paste_result = if settings.direct_paste {
                state.backend.trigger_paste(target_hint.as_deref())
            } else {
                PasteResult {
                    status: "copied_only".to_owned(),
                    message: Some(
                        "Direct paste disabled in settings; copied to clipboard.".to_owned(),
                    ),
                    needs_accessibility: false,
                }
            };

            let stack_state = state.paste_stack_state_inner()?;
            let outcome = StackPasteOutcome {
                paste_result,
                pasted_item: Some(updated_item),
                stack_state,
            };
            serde_json::to_string(&outcome).map_err(|e| e.to_string())
        })
        .await
    }

    /// Lists all configured ignored applications as JSON.
    pub async fn list_ignored_apps() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let apps = state.db.list_ignored_apps().map_err(|e| e.to_string())?;
            serde_json::to_string(&apps).map_err(|e| e.to_string())
        })
        .await
    }

    /// Adds or updates an ignored application rule and returns `IgnoredApp` JSON.
    pub async fn add_ignored_app(app_id: String, app_name: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let app = state
                .db
                .add_ignored_app(&app_id, &app_name)
                .map_err(|e| e.to_string())?;
            state.bump_revision();
            serde_json::to_string(&app).map_err(|e| e.to_string())
        })
        .await
    }

    /// Removes an ignored application rule by `appId`.
    pub async fn remove_ignored_app(app_id: String) -> Result<bool, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let removed = state
                .db
                .remove_ignored_app(&app_id)
                .map_err(|e| e.to_string())?;
            if removed {
                state.bump_revision();
            }
            Ok(removed)
        })
        .await
    }

    /// Returns persisted `AppSettings` as JSON.
    pub async fn get_settings() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let settings = state.db.get_settings().map_err(|e| e.to_string())?;
            serde_json::to_string(&settings).map_err(|e| e.to_string())
        })
        .await
    }

    /// Validates and persists `AppSettings` JSON, enforcing retention and returning normalized JSON.
    pub async fn save_settings(settings_json: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let incoming: AppSettings = serde_json::from_str(&settings_json)
                .map_err(|e| format!("invalid settings JSON: {e}"))?;
            let saved = state
                .db
                .save_settings(&incoming)
                .map_err(|e| e.to_string())?;
            if let Ok(removed) = state
                .db
                .enforce_retention(saved.max_items, saved.retention_days)
                && removed > 0
                && let Ok(refs) = state.db.referenced_media_paths()
            {
                let _ = state.media.cleanup_orphans(&refs);
            }
            state.bump_revision();
            serde_json::to_string(&saved).map_err(|e| e.to_string())
        })
        .await
    }

    /// Returns `PermissionStatus` JSON for Direct Paste capabilities on the current OS.
    pub async fn get_permission_status() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let status = state.backend.permission_status();
            serde_json::to_string(&status).map_err(|e| e.to_string())
        })
        .await
    }

    /// Prompts for OS Accessibility permission (on macOS) and returns whether Direct Paste is granted.
    pub async fn request_accessibility_permission() -> Result<bool, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            Ok(state.backend.request_accessibility_permission())
        })
        .await
    }

    /// Returns persisted `S3Config` JSON with `has_secret_key` / `has_passphrase` indicators (never raw secrets).
    pub async fn get_s3_config() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let mut cfg = state.db.get_s3_config().map_err(|e| e.to_string())?;
            cfg.has_secret_key = state.credentials.has(SECRET_ACCESS_KEY)?;
            cfg.has_passphrase = state.credentials.has(ENCRYPTION_PASSPHRASE)?;
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        })
        .await
    }

    /// Persists S3 sync settings and securely updates secret credentials, returning normalized `S3Config` JSON.
    pub async fn save_s3_config(config_json: String) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let input: SaveS3ConfigInput = serde_json::from_str(&config_json)
                .map_err(|e| format!("invalid S3 config JSON: {e}"))?;

            let prev_cfg = state.db.get_s3_config().map_err(|e| e.to_string())?;

            if input.clear_secret_key == Some(true) {
                state.credentials.delete(SECRET_ACCESS_KEY)?;
            } else if let Some(secret) = input
                .secret_access_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                state.credentials.set(SECRET_ACCESS_KEY, secret)?;
            }

            if input.clear_passphrase == Some(true) {
                state.credentials.delete(ENCRYPTION_PASSPHRASE)?;
            } else if let Some(pass) = input
                .encryption_passphrase
                .as_deref()
                .filter(|s| !s.is_empty())
            {
                state.credentials.set(ENCRYPTION_PASSPHRASE, pass)?;
            }

            let mut saved = state
                .db
                .save_s3_config(&input.to_s3_config())
                .map_err(|e| e.to_string())?;

            let target_changed = prev_cfg.endpoint != saved.endpoint
                || prev_cfg.bucket != saved.bucket
                || prev_cfg.prefix != saved.prefix;
            let encryption_enabled_now = !prev_cfg.encryption_enabled && saved.encryption_enabled;
            let images_enabled_now = !prev_cfg.sync_images && saved.sync_images;

            if target_changed || encryption_enabled_now || images_enabled_now {
                let _ = state.db.delete_sync_meta(sync::META_LAST_PUSH_MS);
                let _ = state.db.delete_sync_meta(sync::META_REMOTE_CACHE);
            }
            if target_changed || encryption_enabled_now {
                let _ = state.db.clear_uploaded_blobs();
            }

            saved.has_secret_key = state.credentials.has(SECRET_ACCESS_KEY)?;
            saved.has_passphrase = state.credentials.has(ENCRYPTION_PASSPHRASE)?;
            state.bump_revision();
            serde_json::to_string(&saved).map_err(|e| e.to_string())
        })
        .await
    }

    /// Tests connectivity and credentials against the supplied (or saved) S3 config, returning `S3TestResult` JSON.
    pub async fn test_s3_connection(config_json: Option<String>) -> Result<String, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            let (cfg, secret_key) = match config_json.as_deref().map(str::trim) {
                Some(raw) if !raw.is_empty() => {
                    let input: SaveS3ConfigInput = serde_json::from_str(raw)
                        .map_err(|e| format!("invalid S3 config JSON: {e}"))?;
                    let normalized = normalize_s3_config(&input.to_s3_config());
                    let secret = match input
                        .secret_access_key
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        Some(s) => Some(s.to_owned()),
                        None => state.credentials.get(SECRET_ACCESS_KEY)?,
                    };
                    (normalized, secret)
                }
                _ => {
                    let saved = state.db.get_s3_config().map_err(|e| e.to_string())?;
                    let secret = state.credentials.get(SECRET_ACCESS_KEY)?;
                    (saved, secret)
                }
            };
            let result = sync::test_connection(&cfg, secret_key.as_deref());
            serde_json::to_string(&result).map_err(|e| e.to_string())
        })
        .await
    }

    /// Runs an immediate S3 pull + push sync cycle off the UI thread and returns `SyncStatus` JSON.
    pub async fn sync_now() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let status = sync::sync_now(&state)?;
            serde_json::to_string(&status).map_err(|e| e.to_string())
        })
        .await
    }

    /// Returns the current `SyncStatus` JSON.
    pub async fn get_sync_status() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let status = state
                .sync_status
                .lock()
                .map_err(|_| "sync status lock poisoned".to_owned())?
                .clone();
            serde_json::to_string(&status).map_err(|e| e.to_string())
        })
        .await
    }

    /// Starts an OS-level low-level keyboard hook for shortcut recording (`WH_KEYBOARD_LL` on Windows, `CGEventTap` on macOS).
    pub async fn start_shortcut_capture() -> Result<bool, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            state.start_shortcut_capture_inner()
        })
        .await
    }

    /// Stops any active OS-level shortcut capture hook and releases its resources.
    pub async fn stop_shortcut_capture() -> Result<bool, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            state.stop_shortcut_capture_inner()
        })
        .await
    }

    /// Drains queued hardware key events captured by the active shortcut hook as a JSON array.
    pub async fn drain_shortcut_capture_events() -> Result<String, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let events = state.drain_shortcut_capture_events_inner()?;
            serde_json::to_string(&events).map_err(|e| e.to_string())
        })
        .await
    }

    /// Registers a global hotkey served by a native low-level keyboard hook, for Windows-key
    /// combinations such as `win+v` that the system shell reserves and `GlobalShortcut` is refused.
    ///
    /// `id` names the binding (`"hotkey"` or `"stack_hotkey"`); registering an id again replaces its
    /// shortcut. Returns `false` when the shortcut cannot be served: it has no Windows key, it is
    /// taken by another id, or the platform has no such hook (everything but Windows).
    pub async fn register_native_hotkey(id: String, shortcut: String) -> Result<bool, String> {
        run_blocking(move || hotkey::register_global(&id, &shortcut)).await
    }

    /// Removes the native hotkey `id`, but only while it still holds `shortcut`, so a late call for
    /// an old shortcut cannot remove its replacement. The hook stops with the last binding.
    /// Returns whether a binding was removed.
    pub async fn unregister_native_hotkey(id: String, shortcut: String) -> Result<bool, String> {
        run_blocking(move || hotkey::unregister_global(&id, &shortcut)).await
    }

    /// Removes every native hotkey and stops the hook. Returns whether anything was active.
    pub async fn stop_native_hotkeys() -> Result<bool, String> {
        run_blocking(hotkey::stop_all_global).await
    }

    /// Returns the ids of native hotkeys pressed since the last call as a JSON array such as
    /// `["hotkey"]`, each id at most once.
    ///
    /// Only reads in-memory flags and never waits, so it is cheap to poll every few tens of
    /// milliseconds.
    pub fn drain_native_hotkey_events() -> String {
        serde_json::to_string(&hotkey::drain_fired_ids_global()).unwrap_or_else(|_| "[]".to_owned())
    }

    /// Attempts to bring this process's visible drawer window to the foreground and give it
    /// keyboard focus (needed on Windows when opened from a background hotkey or tray trigger).
    pub async fn activate_drawer_window(title_hint: Option<String>) -> Result<bool, String> {
        run_blocking(move || {
            let state = get_or_init_engine()?;
            Ok(state.backend.activate_own_window(title_hint.as_deref()))
        })
        .await
    }

    /// Starts the OS-level outside-click monitor while the drawer is open.
    ///
    /// Returns `true` when an OS monitor is active, or `false` when the platform relies on
    /// native window blur alone.
    pub async fn start_outside_click_monitor() -> Result<bool, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let mut guard = state
                .outside_click_monitor
                .lock()
                .map_err(|_| "outside click monitor lock poisoned".to_owned())?;
            if let Some(prev) = guard.take() {
                prev.stop();
            }
            OUTSIDE_CLICK_DISMISSED.store(false, Ordering::SeqCst);

            let on_outside_click: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {
                OUTSIDE_CLICK_DISMISSED.store(true, Ordering::SeqCst);
            });
            match state
                .backend
                .start_outside_click_monitor(on_outside_click)
                .map_err(|e| e.to_string())?
            {
                Some(handle) => {
                    *guard = Some(handle);
                    Ok(true)
                }
                None => Ok(false),
            }
        })
        .await
    }

    /// Stops any active OS-level outside-click monitor and clears its pending flag.
    pub async fn stop_outside_click_monitor() -> Result<bool, String> {
        run_blocking(|| {
            let state = get_or_init_engine()?;
            let mut guard = state
                .outside_click_monitor
                .lock()
                .map_err(|_| "outside click monitor lock poisoned".to_owned())?;
            OUTSIDE_CLICK_DISMISSED.store(false, Ordering::SeqCst);
            if let Some(handle) = guard.take() {
                handle.stop();
                Ok(true)
            } else {
                Ok(false)
            }
        })
        .await
    }

    /// Returns `true` if a mouse click outside aPaste's windows occurred since the last check,
    /// clearing the flag atomically. Lock-free and safe to poll while the drawer is open.
    pub fn drain_outside_click_dismiss() -> bool {
        OUTSIDE_CLICK_DISMISSED.swap(false, Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use tempfile::tempdir;

    fn make_png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_fn(w, h, |x, y| Rgba([x as u8, y as u8, 200, 255]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    #[test]
    fn ping_returns_pong() {
        assert_eq!(APasteEngine::ping(), "pong");
    }

    #[test]
    fn engine_state_end_to_end_ingest_privacy_stack_and_media() {
        let dir = tempdir().unwrap();
        let rev = Arc::new(AtomicU64::new(1));
        let state = EngineState::open(dir.path().to_path_buf(), rev).unwrap();

        // Privacy filters: concealed & default ignored app
        let skipped_concealed = state
            .ingest_input(IngestClipInput {
                text: Some("secret-token".to_owned()),
                is_concealed: true,
                ..IngestClipInput::default()
            })
            .unwrap();
        assert!(skipped_concealed.is_none());

        let skipped_1pw = state
            .ingest_input(IngestClipInput {
                text: Some("hunter2".to_owned()),
                source_app_id: Some("com.1password.1password".to_owned()),
                source_app_name: Some("1Password".to_owned()),
                ..IngestClipInput::default()
            })
            .unwrap();
        assert!(skipped_1pw.is_none());

        // Valid ingest: image + stack auto-enqueue
        {
            let mut stack = state.stack.lock().unwrap();
            stack.set_enabled(true);
        }
        let png = make_png_bytes(800, 600);
        let b64 = encode_base64(&png);
        let img_clip = state
            .ingest_input(IngestClipInput {
                image_base64: Some(b64),
                source_app_id: Some("com.apple.Preview".to_owned()),
                source_app_name: Some("Preview".to_owned()),
                ..IngestClipInput::default()
            })
            .unwrap()
            .unwrap();
        assert_eq!(img_clip.item_type, ClipType::Image);
        assert_eq!(img_clip.metadata.width, Some(800));
        assert_eq!(img_clip.metadata.height, Some(600));
        assert!(img_clip.blob_path.is_some());
        assert!(img_clip.thumb_path.is_some());

        let text_clip = state
            .ingest_input(IngestClipInput {
                text: Some("https://nsh.dev/docs".to_owned()),
                ..IngestClipInput::default()
            })
            .unwrap()
            .unwrap();
        assert_eq!(text_clip.item_type, ClipType::Link);

        let stack_state = state.paste_stack_state_inner().unwrap();
        assert!(stack_state.enabled);
        assert_eq!(stack_state.items.len(), 2);
        assert_eq!(stack_state.items[0].id, img_clip.id);
        assert_eq!(stack_state.items[1].id, text_clip.id);

        // Deleting image clip removes blob & thumb via orphan cleanup
        let blob_rel = img_clip.blob_path.clone().unwrap();
        let thumb_rel = img_clip.thumb_path.clone().unwrap();
        assert!(state.media.resolve_rel_path(&blob_rel).unwrap().exists());
        assert!(state.media.resolve_rel_path(&thumb_rel).unwrap().exists());

        assert!(state.db.delete_item(&img_clip.id).unwrap());
        let refs = state.db.referenced_media_paths().unwrap();
        let removed = state.media.cleanup_orphans(&refs).unwrap();
        assert_eq!(removed, 2);
        assert!(!state.media.resolve_rel_path(&blob_rel).unwrap().exists());
        assert!(!state.media.resolve_rel_path(&thumb_rel).unwrap().exists());
    }

    #[tokio::test]
    async fn async_module_api_works_with_blocking_offload() {
        let dir = tempdir().unwrap();
        let dir_str = dir.path().to_string_lossy().into_owned();

        let init_json = APasteEngine::init(Some(dir_str)).await.unwrap();
        let init_val: serde_json::Value = serde_json::from_str(&init_json).unwrap();
        assert!(init_val["revision"].as_u64().unwrap() >= 1);

        let rev_before = APasteEngine::get_revision();
        let clip_json = APasteEngine::ingest_clip(
            r##"{"text":"#2563eb","sourceAppName":"Figma","sourceAppId":"com.figma.Desktop"}"##
                .to_owned(),
        )
        .await
        .unwrap();
        let clip: ClipItem = serde_json::from_str(&clip_json).unwrap();
        assert_eq!(clip.item_type, ClipType::Color);
        assert_eq!(clip.metadata.color_hex.as_deref(), Some("#2563EB"));
        assert!(APasteEngine::get_revision() > rev_before);

        let query_json = APasteEngine::query_items("{}".to_owned()).await.unwrap();
        let qr: QueryResult = serde_json::from_str(&query_json).unwrap();
        assert_eq!(qr.total, 1);
        assert_eq!(qr.items[0].id, clip.id);

        // Pinboard, rename, toggle_pin, stack, settings, ignored apps roundtrips
        let renamed_json = APasteEngine::rename_item(clip.id.clone(), "Brand Blue".to_owned())
            .await
            .unwrap();
        let renamed: ClipItem = serde_json::from_str(&renamed_json).unwrap();
        assert_eq!(renamed.title, "Brand Blue");

        let pinned_json = APasteEngine::toggle_pin(clip.id.clone()).await.unwrap();
        let pinned: ClipItem = serde_json::from_str(&pinned_json).unwrap();
        assert!(pinned.is_pinned);

        let pb_json =
            APasteEngine::create_pinboard("Design".to_owned(), Some("#3B82F6".to_owned()))
                .await
                .unwrap();
        let pb: crate::model::Pinboard = serde_json::from_str(&pb_json).unwrap();
        assert!(
            APasteEngine::assign_pinboard(clip.id.clone(), pb.id.clone())
                .await
                .unwrap()
        );

        let stack_json = APasteEngine::set_paste_stack_enabled(true).await.unwrap();
        let stack_state: PasteStackState = serde_json::from_str(&stack_json).unwrap();
        assert!(stack_state.enabled);

        let stack_json = APasteEngine::push_paste_stack(clip.id.clone())
            .await
            .unwrap();
        let stack_state: PasteStackState = serde_json::from_str(&stack_json).unwrap();
        assert_eq!(stack_state.items.len(), 1);

        let perms_json = APasteEngine::get_permission_status().await.unwrap();
        let perms: crate::model::PermissionStatus = serde_json::from_str(&perms_json).unwrap();
        assert!(!perms.platform.is_empty());

        let settings_json = APasteEngine::get_settings().await.unwrap();
        let mut settings: AppSettings = serde_json::from_str(&settings_json).unwrap();
        settings.theme = "dark".to_owned();
        let saved_json = APasteEngine::save_settings(serde_json::to_string(&settings).unwrap())
            .await
            .unwrap();
        let saved: AppSettings = serde_json::from_str(&saved_json).unwrap();
        assert_eq!(saved.theme, "dark");

        // S3 config, secret isolation, test_s3_connection, sync_status roundtrip
        let initial_s3_json = APasteEngine::get_s3_config().await.unwrap();
        let initial_s3: crate::model::S3Config = serde_json::from_str(&initial_s3_json).unwrap();
        assert!(!initial_s3.enabled);
        assert!(!initial_s3.has_secret_key);
        assert!(!initial_s3.has_passphrase);

        let save_payload = r#"{
            "enabled": false,
            "endpoint": "https://s3.example.com/",
            "region": "auto",
            "bucket": "apaste-test",
            "prefix": "/clips",
            "accessKeyId": "AKIA_DEMO",
            "forcePathStyle": true,
            "autoSyncIntervalMins": 15,
            "syncOnCapture": true,
            "syncImages": true,
            "maxBlobMb": 12,
            "encryptionEnabled": true,
            "secretAccessKey": "super-secret-dont-leak",
            "encryptionPassphrase": "e2e-passphrase-dont-leak"
        }"#;
        let saved_s3_json = APasteEngine::save_s3_config(save_payload.to_owned())
            .await
            .unwrap();
        assert!(!saved_s3_json.contains("super-secret-dont-leak"));
        assert!(!saved_s3_json.contains("e2e-passphrase-dont-leak"));
        let saved_s3: crate::model::S3Config = serde_json::from_str(&saved_s3_json).unwrap();
        assert_eq!(saved_s3.endpoint, "https://s3.example.com");
        assert_eq!(saved_s3.prefix, "clips/");
        assert_eq!(saved_s3.access_key_id, "AKIA_DEMO");
        assert_eq!(saved_s3.auto_sync_interval_mins, 15);
        assert!(saved_s3.sync_on_capture);
        assert!(saved_s3.has_secret_key);
        assert!(saved_s3.has_passphrase);

        // Clearing secret & passphrase works
        let cleared_s3_json = APasteEngine::save_s3_config(
            r#"{"clearSecretKey":true,"clearPassphrase":true}"#.to_owned(),
        )
        .await
        .unwrap();
        let cleared_s3: crate::model::S3Config = serde_json::from_str(&cleared_s3_json).unwrap();
        assert!(!cleared_s3.has_secret_key);
        assert!(!cleared_s3.has_passphrase);

        let sync_status_json = APasteEngine::get_sync_status().await.unwrap();
        let sync_status: SyncStatus = serde_json::from_str(&sync_status_json).unwrap();
        assert_eq!(sync_status.state, "idle");

        // Missing secret returns structured S3TestResult { ok: false, ... }
        let test_res_json = APasteEngine::test_s3_connection(None).await.unwrap();
        let test_res: crate::model::S3TestResult = serde_json::from_str(&test_res_json).unwrap();
        assert!(!test_res.ok);

        // Disabled sync_now returns error and updates sync_status to "error"
        assert!(APasteEngine::sync_now().await.is_err());
        let err_status_json = APasteEngine::get_sync_status().await.unwrap();
        let err_status: SyncStatus = serde_json::from_str(&err_status_json).unwrap();
        assert_eq!(err_status.state, "error");

        // Shortcut capture drain & stop are safe and idempotent even when no hook is active
        let drained_empty = APasteEngine::drain_shortcut_capture_events().await.unwrap();
        assert_eq!(drained_empty, "[]");
        assert!(!APasteEngine::stop_shortcut_capture().await.unwrap());

        // Clean shutdown of any state before tempdir drops
        let _ = APasteEngine::stop_watcher().await.unwrap();
    }

    #[tokio::test]
    async fn native_hotkeys_refuse_unservable_shortcuts_and_stop_is_idempotent() {
        // Only shortcuts without the Windows key, or invalid ones, are used here: they are refused
        // before any hook starts, so no host installs a real keyboard hook during tests.
        for shortcut in ["alt+shift+v", "ctrl+shift+s", "not a shortcut", ""] {
            let registered =
                APasteEngine::register_native_hotkey("hotkey".to_owned(), shortcut.to_owned())
                    .await
                    .unwrap();
            assert!(!registered, "{shortcut:?} must be left to GlobalShortcut");
        }
        let removed =
            APasteEngine::unregister_native_hotkey("hotkey".to_owned(), "alt+shift+v".to_owned())
                .await
                .unwrap();
        assert!(!removed, "nothing was registered");
        assert_eq!(APasteEngine::drain_native_hotkey_events(), "[]");
        assert!(!APasteEngine::stop_native_hotkeys().await.unwrap());
        assert!(!APasteEngine::stop_native_hotkeys().await.unwrap());
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn win_hotkeys_are_unsupported_without_a_platform_hook() {
        let registered =
            APasteEngine::register_native_hotkey("hotkey".to_owned(), "win+v".to_owned())
                .await
                .unwrap();
        assert!(!registered, "only Windows has a hotkey hook");
        assert_eq!(APasteEngine::drain_native_hotkey_events(), "[]");
    }

    #[test]
    fn outside_click_dismiss_flag_drains_once_atomically() {
        OUTSIDE_CLICK_DISMISSED.store(false, Ordering::SeqCst);
        assert!(!APasteEngine::drain_outside_click_dismiss());

        OUTSIDE_CLICK_DISMISSED.store(true, Ordering::SeqCst);
        assert!(APasteEngine::drain_outside_click_dismiss());
        assert!(!APasteEngine::drain_outside_click_dismiss());
    }
}
