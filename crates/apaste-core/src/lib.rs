pub mod classifier;
pub mod db;
pub mod error;
pub mod media;
pub mod model;
pub mod privacy;
pub mod stack;
pub mod sync;
pub mod updater;

use crate::classifier::{
    classify_text_and_html, derive_app_accent, hash_file_paths, make_files_title, sha256_hex,
};
use crate::db::{Database, NewClipRecord};
use crate::error::{CoreError, Result};
use crate::media::MediaStore;
use crate::model::{
    AppSettings, ClipItem, ClipMetadata, ClipType, ClipboardSnapshot, IgnoredApp, PasteStackState,
    Pinboard, QueryParams, QueryResult, S3Config, SyncStatus, SyncTestResult,
};
use crate::privacy::should_skip_snapshot;
use crate::stack::PasteStack;
use crate::sync::S3SecretUpdate;
use crate::sync::credentials::{CredentialStore, PASSPHRASE_KEY_NAME, SECRET_KEY_NAME};
use directories::{BaseDirs, ProjectDirs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Resolve the default local data directory (`dev.apaste.app`), honoring `APASTE_DATA_DIR`.
pub fn resolve_default_data_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("APASTE_DATA_DIR")
        && !env_dir.trim().is_empty()
    {
        return PathBuf::from(env_dir.trim());
    }
    if let Some(base) = BaseDirs::new() {
        return base.data_local_dir().join("dev.apaste.app");
    }
    if let Some(proj) = ProjectDirs::from("dev", "apaste", "aPaste") {
        return proj.data_local_dir().to_path_buf();
    }
    std::env::temp_dir().join("dev.apaste.app")
}

/// Thread-safe facade owning SQLite storage, media cache, Paste Stack, credentials, and S3 sync.
pub struct CoreEngine {
    data_dir: PathBuf,
    db: Mutex<Database>,
    media: MediaStore,
    stack: Mutex<PasteStack>,
    creds: CredentialStore,
    revision: AtomicU64,
    capture_count: AtomicU64,
    sync_in_progress: AtomicBool,
    monitoring_paused: AtomicBool,
}

impl CoreEngine {
    /// Open or initialize the engine at `data_dir` (or default `dev.apaste.app` when `None`).
    pub fn open(custom_data_dir: Option<PathBuf>) -> Result<Arc<Self>> {
        let use_os_keyring = custom_data_dir.is_none();
        let data_dir = custom_data_dir.unwrap_or_else(resolve_default_data_dir);
        std::fs::create_dir_all(&data_dir)?;

        let db_path = data_dir.join("apaste.sqlite3");
        let mut db = Database::open(&db_path)?;
        let media = MediaStore::new(data_dir.clone())?;
        let creds = CredentialStore::new(&data_dir, use_os_keyring);

        // Reset stale "syncing" status on cold start.
        if let Ok(mut status) = db.get_sync_status()
            && status.state == "syncing"
        {
            status.state = "idle".to_owned();
            let _ = db.save_sync_status(&status);
        }

        // Enforce retention on startup.
        if let Ok(settings) = db.get_settings()
            && db.enforce_retention(settings.max_items, settings.retention_days)? > 0
            && let Ok(refs) = db.referenced_media_paths()
        {
            let _ = media.cleanup_orphans(&refs);
        }

        Ok(Arc::new(Self {
            data_dir,
            db: Mutex::new(db),
            media,
            stack: Mutex::new(PasteStack::new()),
            creds,
            revision: AtomicU64::new(1),
            capture_count: AtomicU64::new(0),
            sync_in_progress: AtomicBool::new(false),
            monitoring_paused: AtomicBool::new(false),
        }))
    }

    pub fn capture_count(&self) -> u64 {
        self.capture_count.load(Ordering::Acquire)
    }

    pub fn is_monitoring_paused(&self) -> bool {
        self.monitoring_paused.load(Ordering::Acquire)
    }

    pub fn set_monitoring_paused(&self, paused: bool) {
        self.monitoring_paused.store(paused, Ordering::Release);
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn media(&self) -> &MediaStore {
        &self.media
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    /// Ingest a raw OS clipboard snapshot: checks privacy/ignored apps, classifies,
    /// saves media/thumb, upserts into SQLite, enqueues into Paste Stack if enabled,
    /// and enforces retention.
    pub fn ingest_snapshot(&self, snapshot: ClipboardSnapshot) -> Result<Option<ClipItem>> {
        if self.is_monitoring_paused() {
            return Ok(None);
        }
        let ignored = {
            let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.list_ignored_apps()?
        };
        if should_skip_snapshot(&snapshot, &ignored) {
            return Ok(None);
        }

        let accent = snapshot
            .source_app
            .app_id
            .as_deref()
            .or(snapshot.source_app.app_name.as_deref())
            .map(|s| derive_app_accent(s).to_owned());

        let clean_files: Vec<String> = snapshot
            .file_paths
            .into_iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect();

        let record = if !clean_files.is_empty() {
            let joined = clean_files.join("\n");
            let content_hash = hash_file_paths(&clean_files);
            let title = make_files_title(&clean_files);
            let metadata = ClipMetadata {
                file_paths: Some(clean_files),
                byte_size: Some(joined.len() as u64),
                char_count: Some(joined.chars().count() as u64),
                line_count: Some(joined.lines().count().max(1) as u64),
                ..ClipMetadata::default()
            };
            NewClipRecord {
                content_hash,
                item_type: ClipType::File,
                title,
                plain_text: Some(joined),
                rich_content: None,
                blob_path: None,
                thumb_path: None,
                metadata,
                source_app_id: snapshot.source_app.app_id,
                source_app_name: snapshot.source_app.app_name,
                source_app_icon: snapshot.source_app.app_icon_path,
                source_accent: accent,
                is_pinned: false,
            }
        } else if let Some(img_bytes) = snapshot.image_bytes
            && !img_bytes.is_empty()
        {
            let content_hash = sha256_hex(&img_bytes);
            let saved = self.media.save_image_and_thumb(&img_bytes, &content_hash)?;
            let title = format!("Image ({}x{})", saved.width, saved.height);
            let metadata = ClipMetadata {
                width: Some(saved.width),
                height: Some(saved.height),
                byte_size: Some(saved.byte_size),
                ..ClipMetadata::default()
            };
            NewClipRecord {
                content_hash,
                item_type: ClipType::Image,
                title,
                plain_text: None,
                rich_content: None,
                blob_path: Some(saved.blob_rel_path),
                thumb_path: Some(saved.thumb_rel_path),
                metadata,
                source_app_id: snapshot.source_app.app_id,
                source_app_name: snapshot.source_app.app_name,
                source_app_icon: snapshot.source_app.app_icon_path,
                source_accent: accent,
                is_pinned: false,
            }
        } else if let Some(classified) =
            classify_text_and_html(snapshot.plain_text.as_deref(), snapshot.html.as_deref())
        {
            NewClipRecord {
                content_hash: classified.content_hash,
                item_type: classified.item_type,
                title: classified.title,
                plain_text: Some(classified.plain_text),
                rich_content: classified.rich_content,
                blob_path: None,
                thumb_path: None,
                metadata: classified.metadata,
                source_app_id: snapshot.source_app.app_id,
                source_app_name: snapshot.source_app.app_name,
                source_app_icon: snapshot.source_app.app_icon_path,
                source_accent: accent,
                is_pinned: false,
            }
        } else {
            return Ok(None);
        };

        let (item, pruned_active_ids) = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            let inserted = db.upsert_clip(record)?;
            let settings = db.get_settings()?;
            let active_ids =
                if db.enforce_retention(settings.max_items, settings.retention_days)? > 0 {
                    let refs = db.referenced_media_paths()?;
                    let _ = self.media.cleanup_orphans(&refs);
                    Some(db.active_clip_ids()?)
                } else {
                    None
                };
            (inserted, active_ids)
        };

        {
            let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            if let Some(ids) = pruned_active_ids {
                stack.retain_existing(&ids);
            }
            if stack.is_enabled() {
                stack.push(item.id.clone());
            }
        }

        self.capture_count.fetch_add(1, Ordering::AcqRel);
        self.bump_revision();
        Ok(Some(item))
    }

    pub fn query_items(&self, params: &QueryParams) -> Result<QueryResult> {
        let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
        db.query_items(params)
    }

    pub fn get_active_item(&self, id: &str) -> Result<Option<ClipItem>> {
        let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
        db.get_active_item(id)
    }

    pub fn rename_item(&self, id: &str, title: &str) -> Result<ClipItem> {
        let item = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.rename_item(id, title)?
        };
        self.bump_revision();
        Ok(item)
    }

    pub fn toggle_pin(&self, id: &str) -> Result<ClipItem> {
        let item = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.toggle_pin(id)?
        };
        self.bump_revision();
        Ok(item)
    }

    pub fn mark_used(&self, id: &str) -> Result<()> {
        {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.mark_used(id)?;
        }
        self.bump_revision();
        Ok(())
    }

    pub fn delete_item(&self, id: &str) -> Result<bool> {
        let removed = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            let ok = db.delete_item(id)?;
            if ok {
                let refs = db.referenced_media_paths()?;
                let _ = self.media.cleanup_orphans(&refs);
            }
            ok
        };
        if removed {
            let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            stack.remove_all(id);
            self.bump_revision();
        }
        Ok(removed)
    }

    pub fn clear_history(&self, keep_pinned: bool) -> Result<u64> {
        let (deleted, existing_ids) = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            let count = db.clear_history(keep_pinned)?;
            let refs = db.referenced_media_paths()?;
            let _ = self.media.cleanup_orphans(&refs);
            let ids = if keep_pinned {
                Some(db.active_clip_ids()?)
            } else {
                None
            };
            (count, ids)
        };

        {
            let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            match existing_ids {
                Some(ids) => stack.retain_existing(&ids),
                None => stack.clear(),
            }
        }
        self.bump_revision();
        Ok(deleted)
    }

    // --- Pinboards ---

    pub fn list_pinboards(&self) -> Result<Vec<Pinboard>> {
        let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
        db.list_pinboards()
    }

    pub fn create_pinboard(&self, name: &str, color: Option<&str>) -> Result<Pinboard> {
        let board = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.create_pinboard(name, color)?
        };
        self.bump_revision();
        Ok(board)
    }

    pub fn update_pinboard(
        &self,
        id: &str,
        name: Option<&str>,
        color: Option<&str>,
        sort_order: Option<i64>,
    ) -> Result<Pinboard> {
        let board = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.update_pinboard(id, name, color, sort_order)?
        };
        self.bump_revision();
        Ok(board)
    }

    pub fn reorder_pinboards(&self, ordered_ids: &[String]) -> Result<Vec<Pinboard>> {
        let boards = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.reorder_pinboards(ordered_ids)?
        };
        self.bump_revision();
        Ok(boards)
    }

    pub fn delete_pinboard(&self, id: &str) -> Result<bool> {
        let ok = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.delete_pinboard(id)?
        };
        if ok {
            self.bump_revision();
        }
        Ok(ok)
    }

    pub fn assign_pinboard(&self, clip_id: &str, pinboard_id: &str) -> Result<()> {
        {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.assign_pinboard(clip_id, pinboard_id)?;
        }
        self.bump_revision();
        Ok(())
    }

    pub fn remove_from_pinboard(&self, clip_id: &str, pinboard_id: &str) -> Result<()> {
        {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.remove_from_pinboard(clip_id, pinboard_id)?;
        }
        self.bump_revision();
        Ok(())
    }

    // --- Paste Stack ---

    pub fn paste_stack_state(&self) -> Result<PasteStackState> {
        let (enabled, item_ids) = {
            let stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            (stack.is_enabled(), stack.item_ids())
        };
        let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
        let mut items = Vec::with_capacity(item_ids.len());
        for id in &item_ids {
            if let Some(clip) = db.get_active_item(id)? {
                items.push(clip);
            }
        }
        Ok(PasteStackState {
            enabled,
            item_ids,
            items,
        })
    }

    pub fn set_paste_stack_enabled(&self, enabled: bool) -> Result<PasteStackState> {
        {
            let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            stack.set_enabled(enabled);
        }
        self.bump_revision();
        self.paste_stack_state()
    }

    pub fn push_paste_stack(&self, item_id: &str) -> Result<PasteStackState> {
        {
            let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            if db.get_active_item(item_id)?.is_none() {
                return Err(CoreError::NotFound(format!("clip {item_id}")));
            }
        }
        {
            let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            stack.push(item_id.to_owned());
        }
        self.bump_revision();
        self.paste_stack_state()
    }

    pub fn remove_paste_stack_item(&self, item_id: &str) -> Result<PasteStackState> {
        {
            let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            stack.remove_all(item_id);
        }
        self.bump_revision();
        self.paste_stack_state()
    }

    pub fn remove_paste_stack_at(&self, index: usize) -> Result<PasteStackState> {
        let removed = {
            let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            stack.remove_at(index)
        };
        if removed {
            self.bump_revision();
        }
        self.paste_stack_state()
    }

    pub fn clear_paste_stack(&self) -> Result<PasteStackState> {
        {
            let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            stack.clear();
        }
        self.bump_revision();
        self.paste_stack_state()
    }

    /// Pop the next existing active clip from Paste Stack (skipping deleted/expired IDs).
    pub fn pop_next_paste_stack_item(&self) -> Result<Option<ClipItem>> {
        let mut popped = None;
        loop {
            let next_id = {
                let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
                stack.pop_front()
            };
            let Some(id) = next_id else {
                break;
            };
            let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            if let Some(clip) = db.get_active_item(&id)? {
                popped = Some(clip);
                break;
            }
        }
        if popped.is_some() {
            self.bump_revision();
        }
        Ok(popped)
    }

    // --- Settings & Ignored Apps ---

    pub fn get_settings(&self) -> Result<AppSettings> {
        let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
        db.get_settings()
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings> {
        let (saved, pruned_active_ids) = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            let normalized = db.save_settings(settings)?;
            let active_ids =
                if db.enforce_retention(normalized.max_items, normalized.retention_days)? > 0 {
                    let refs = db.referenced_media_paths()?;
                    let _ = self.media.cleanup_orphans(&refs);
                    Some(db.active_clip_ids()?)
                } else {
                    None
                };
            (normalized, active_ids)
        };
        if let Some(ids) = pruned_active_ids {
            let mut stack = self.stack.lock().map_err(|_| CoreError::LockPoisoned)?;
            stack.retain_existing(&ids);
        }
        self.bump_revision();
        Ok(saved)
    }

    pub fn list_ignored_apps(&self) -> Result<Vec<IgnoredApp>> {
        let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
        db.list_ignored_apps()
    }

    pub fn add_ignored_app(&self, app_id: &str, app_name: &str) -> Result<IgnoredApp> {
        let app = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.add_ignored_app(app_id, app_name)?
        };
        self.bump_revision();
        Ok(app)
    }

    pub fn remove_ignored_app(&self, app_id: &str) -> Result<bool> {
        let ok = {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.remove_ignored_app(app_id)?
        };
        if ok {
            self.bump_revision();
        }
        Ok(ok)
    }

    // --- S3 Cloud Sync ---

    pub fn get_s3_config(&self) -> Result<S3Config> {
        let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
        let mut cfg = db.get_s3_config()?;
        cfg.has_secret_key = self.creds.has(SECRET_KEY_NAME);
        cfg.has_passphrase = self.creds.has(PASSPHRASE_KEY_NAME);
        Ok(cfg)
    }

    pub fn save_s3_config(&self, config: &S3Config, secrets: &S3SecretUpdate) -> Result<S3Config> {
        if let Some(ref secret) = secrets.secret_access_key
            && !secret.is_empty()
        {
            self.creds.set(SECRET_KEY_NAME, secret)?;
        }
        if let Some(ref pass) = secrets.encryption_passphrase
            && !pass.is_empty()
        {
            self.creds.set(PASSPHRASE_KEY_NAME, pass)?;
        }

        let passphrase_updated = secrets
            .encryption_passphrase
            .as_deref()
            .is_some_and(|p| !p.is_empty());
        {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            let prev = db.get_s3_config()?;
            let prev_ep = prev.endpoint.trim().trim_end_matches('/');
            let next_ep = config.endpoint.trim().trim_end_matches('/');
            let target_changed = prev_ep != next_ep
                || prev.region.trim() != config.region.trim()
                || prev.bucket.trim() != config.bucket.trim()
                || prev.normalized_prefix() != config.normalized_prefix();
            let encryption_changed = (!prev.encryption_enabled && config.encryption_enabled)
                || (config.encryption_enabled && passphrase_updated);
            let images_expanded = (!prev.sync_images && config.sync_images)
                || (config.sync_images
                    && prev.max_blob_mb != 0
                    && (config.max_blob_mb == 0 || config.max_blob_mb > prev.max_blob_mb));

            if target_changed || encryption_changed || images_expanded {
                db.delete_sync_meta("last_push_ms")?;
                db.delete_sync_meta("remote_object_cache")?;
            }
            if target_changed || encryption_changed {
                db.clear_uploaded_blobs()?;
            }
            db.save_s3_config(config)?;
        }

        self.bump_revision();
        self.get_s3_config()
    }

    pub fn get_sync_status(&self) -> Result<SyncStatus> {
        let db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
        db.get_sync_status()
    }

    pub fn test_s3_connection(
        &self,
        config: &S3Config,
        override_secret: Option<&str>,
    ) -> SyncTestResult {
        sync::test_connection(config, &self.creds, override_secret)
    }

    pub fn sync_now(&self) -> Result<SyncStatus> {
        if self
            .sync_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return self.get_sync_status();
        }

        let _guard = SyncFlagGuard(&self.sync_in_progress);
        {
            let mut db = self.db.lock().map_err(|_| CoreError::LockPoisoned)?;
            let mut status = db.get_sync_status()?;
            status.state = "syncing".to_owned();
            status.last_error = None;
            let _ = db.save_sync_status(&status);
        }

        let result = sync::run_sync_cycle(&self.db, &self.media, &self.creds);

        match result {
            Ok((status, mutated, any_deleted)) => {
                if any_deleted
                    && let Ok(active_ids) = self
                        .db
                        .lock()
                        .map_err(|_| CoreError::LockPoisoned)
                        .and_then(|db| db.active_clip_ids())
                    && let Ok(mut stack) = self.stack.lock()
                {
                    stack.retain_existing(&active_ids);
                }
                if mutated {
                    self.bump_revision();
                }
                Ok(status)
            }
            Err(err) => {
                let err_status = SyncStatus {
                    state: "error".to_owned(),
                    last_synced_at: self.get_sync_status().ok().and_then(|s| s.last_synced_at),
                    uploaded_count: 0,
                    downloaded_count: 0,
                    deleted_count: 0,
                    last_error: Some(err.to_string()),
                };
                if let Ok(mut db) = self.db.lock() {
                    let _ = db.save_sync_status(&err_status);
                }
                Err(err)
            }
        }
    }
}

struct SyncFlagGuard<'a>(&'a AtomicBool);

impl Drop for SyncFlagGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::model::SourceAppInfo;
    use tempfile::TempDir;

    #[test]
    fn settings_saved_before_auto_update_existed_keep_their_values() {
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();
        // What an earlier version stored: every field except `auto_update`.
        let stored = r#"{"hotkey":"Alt+Shift+V","stack_hotkey":"Ctrl+Shift+S","direct_paste":false,"plain_text_default":true,"retention_days":7,"max_items":200,"theme":"dark","launch_at_login":true,"update_channel":"beta","sound_effects":false,"display_mode":"cursor"}"#;
        rusqlite::Connection::open(tmp.path().join("apaste.sqlite3"))
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO app_settings(key, value_json, updated_at)
                 VALUES ('app_settings', ?1, 0)",
                [stored],
            )
            .unwrap();

        let loaded = engine.get_settings().unwrap();
        assert!(
            loaded.auto_update,
            "updates are on unless the user turns them off"
        );
        assert_eq!(loaded.update_channel, "beta");
        assert_eq!(loaded.theme, "dark");
        assert_eq!(loaded.retention_days, 7);
        assert!(!loaded.direct_paste && loaded.plain_text_default && loaded.launch_at_login);

        let mut off = loaded;
        off.auto_update = false;
        engine.save_settings(&off).unwrap();
        let reloaded = engine.get_settings().unwrap();
        assert!(!reloaded.auto_update, "turning it off sticks");
        assert_eq!(reloaded.update_channel, "beta");
    }

    #[test]
    fn end_to_end_ingest_privacy_and_paste_stack() {
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();

        // Ignored app skipped
        let skipped = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("secret-password".to_owned()),
                source_app: SourceAppInfo {
                    app_id: Some("1Password.exe".to_owned()),
                    app_name: Some("1Password".to_owned()),
                    app_icon_path: None,
                },
                ..Default::default()
            })
            .unwrap();
        assert!(skipped.is_none());

        // Enable paste stack and capture 2 items
        engine.set_paste_stack_enabled(true).unwrap();
        let first = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("https://gpui-kit.com".to_owned()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        let second = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("#2563EB".to_owned()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();

        assert_eq!(first.item_type, ClipType::Link);
        assert_eq!(second.item_type, ClipType::Color);

        let state = engine.paste_stack_state().unwrap();
        assert!(state.enabled);
        assert_eq!(state.items.len(), 2);

        let p1 = engine.pop_next_paste_stack_item().unwrap().unwrap();
        assert_eq!(p1.id, first.id);
        let p2 = engine.pop_next_paste_stack_item().unwrap().unwrap();
        assert_eq!(p2.id, second.id);
        assert!(engine.pop_next_paste_stack_item().unwrap().is_none());
    }
}
