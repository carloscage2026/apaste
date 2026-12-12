pub mod credentials;
pub mod crypto;
pub mod s3_client;

use crate::db::Database;
use crate::error::{CoreError, Result};
use crate::media::MediaStore;
use crate::model::{ClipItem, ClipType, Pinboard, S3Config, SyncStatus, SyncTestResult, now_ms};
use credentials::{CredentialStore, PASSPHRASE_KEY_NAME, SECRET_KEY_NAME};
use crypto::{decrypt_envelope, encrypt_envelope, is_encrypted_envelope};
use s3_client::S3Client;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedRemoteObject {
    marker: String,
    updated_at: i64,
    #[serde(default)]
    content_hash: Option<String>,
}

/// Optional secret updates submitted when saving S3 configuration.
#[derive(Debug, Clone, Default)]
pub struct S3SecretUpdate {
    pub secret_access_key: Option<String>,
    pub encryption_passphrase: Option<String>,
}

/// Test connectivity to an S3 bucket using provided config & optional unsaved secret.
pub fn test_connection(
    config: &S3Config,
    creds: &CredentialStore,
    override_secret: Option<&str>,
) -> SyncTestResult {
    let started = Instant::now();
    let secret = match override_secret.filter(|s| !s.is_empty()) {
        Some(s) => s.to_owned(),
        None => match creds.get(SECRET_KEY_NAME) {
            Ok(Some(s)) => s.expose().to_owned(),
            _ => {
                return SyncTestResult {
                    ok: false,
                    message: "Secret Access Key is missing".to_owned(),
                    latency_ms: started.elapsed().as_millis() as u64,
                };
            }
        },
    };

    let client = match S3Client::from_config(config, &secret) {
        Ok(c) => c,
        Err(err) => {
            return SyncTestResult {
                ok: false,
                message: err.to_string(),
                latency_ms: started.elapsed().as_millis() as u64,
            };
        }
    };

    let prefix = config.normalized_prefix();
    match client.head_bucket_or_list_one(&prefix) {
        Ok(()) => SyncTestResult {
            ok: true,
            message: "Bucket reachable".to_owned(),
            latency_ms: started.elapsed().as_millis() as u64,
        },
        Err(err) => SyncTestResult {
            ok: false,
            message: err.to_string(),
            latency_ms: started.elapsed().as_millis() as u64,
        },
    }
}

struct LocalSnapshot {
    config: S3Config,
    last_push_ms: i64,
    remote_cache: HashMap<String, CachedRemoteObject>,
    pending_boards: Vec<Pinboard>,
    pending_clips: Vec<ClipItem>,
}

struct SyncCycle<'a> {
    db_mutex: &'a Mutex<Database>,
    media: &'a MediaStore,
    client: S3Client,
    config: S3Config,
    prefix: String,
    passphrase: Option<&'a str>,
    remote_cache: HashMap<String, CachedRemoteObject>,
    seen_remote_keys: HashSet<String>,
    remote_board_ts: HashMap<String, i64>,
    remote_clip_ts_by_id: HashMap<String, i64>,
    remote_clip_ts_by_hash: HashMap<String, i64>,
    downloaded: u64,
    uploaded: u64,
    deleted: u64,
    local_mutated: bool,
}

/// Execute one incremental Snapshot -> Pull -> Push S3 sync cycle without holding
/// the `Database` lock across S3 network I/O.
///
/// Returns `(status, local_mutated, any_deleted)`.
pub fn run_sync_cycle(
    db_mutex: &Mutex<Database>,
    media: &MediaStore,
    creds: &CredentialStore,
) -> Result<(SyncStatus, bool, bool)> {
    // 1. Snapshot dirty local records BEFORE pulling so concurrent captures aren't skipped.
    let snapshot = snapshot_local_state(db_mutex)?;

    let secret = creds
        .get(SECRET_KEY_NAME)?
        .ok_or_else(|| CoreError::Sync("S3 Secret Access Key is not configured".to_owned()))?;
    let passphrase = creds.get(PASSPHRASE_KEY_NAME)?;
    if snapshot.config.encryption_enabled && passphrase.as_ref().is_none_or(|p| p.is_empty()) {
        return Err(CoreError::Sync(
            "End-to-end encryption is enabled but passphrase is missing".to_owned(),
        ));
    }

    let client = S3Client::from_config(&snapshot.config, secret.expose())?;
    let prefix = snapshot.config.normalized_prefix();
    let mut cycle = SyncCycle {
        db_mutex,
        media,
        client,
        config: snapshot.config,
        prefix,
        passphrase: passphrase.as_ref().map(|p| p.expose()),
        remote_cache: snapshot.remote_cache,
        seen_remote_keys: HashSet::new(),
        remote_board_ts: HashMap::new(),
        remote_clip_ts_by_id: HashMap::new(),
        remote_clip_ts_by_hash: HashMap::new(),
        downloaded: 0,
        uploaded: 0,
        deleted: 0,
        local_mutated: false,
    };

    // 2. Pull Pinboards first (FK integrity), then Clips.
    cycle.pull_pinboards()?;
    cycle.pull_clips()?;

    // 3. Push dirty Pinboards & Clips.
    let mut max_pushed_ts = snapshot.last_push_ms;
    max_pushed_ts = cycle.push_pinboards(snapshot.pending_boards, max_pushed_ts)?;
    max_pushed_ts = cycle.push_clips(snapshot.pending_clips, max_pushed_ts)?;

    // 4. Prune cache, persist watermarks & status, and GC orphan media on deletion.
    cycle.finish(snapshot.last_push_ms, max_pushed_ts)
}

fn snapshot_local_state(db_mutex: &Mutex<Database>) -> Result<LocalSnapshot> {
    let db = db_mutex.lock().map_err(|_| CoreError::LockPoisoned)?;
    let config = db.get_s3_config()?;
    if !config.enabled {
        return Err(CoreError::Sync("Cloud Sync is disabled".to_owned()));
    }
    let last_push_ms: i64 = db
        .get_sync_meta("last_push_ms")?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let remote_cache: HashMap<String, CachedRemoteObject> = db
        .get_sync_meta("remote_object_cache")?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let pending_boards = db.list_pinboards_modified_since(last_push_ms)?;
    let pending_clips = db.list_clips_modified_since(last_push_ms)?;
    Ok(LocalSnapshot {
        config,
        last_push_ms,
        remote_cache,
        pending_boards,
        pending_clips,
    })
}

impl SyncCycle<'_> {
    fn pull_pinboards(&mut self) -> Result<()> {
        let boards_prefix = format!("{}pinboards/", self.prefix);
        for obj in self.client.list_objects_v2(&boards_prefix)? {
            if !obj.key.ends_with(".json") {
                continue;
            }
            self.seen_remote_keys.insert(obj.key.clone());
            let marker = format!("{}|{}", obj.last_modified, obj.etag);
            if let Some(cached) = self.remote_cache.get(&obj.key)
                && cached.marker == marker
            {
                if let Some(id) = extract_id_from_key(&obj.key, &boards_prefix) {
                    self.remote_board_ts.insert(id, cached.updated_at);
                }
                continue;
            }
            let Some(raw) = self.client.get_object(&obj.key)? else {
                continue;
            };
            let plain = decode_payload(&raw, self.passphrase)?;
            let Ok(board) = serde_json::from_slice::<Pinboard>(&plain) else {
                continue;
            };
            let eff_ts = board.updated_at.max(board.created_at);
            self.remote_board_ts.insert(board.id.clone(), eff_ts);
            self.remote_cache.insert(
                obj.key.clone(),
                CachedRemoteObject {
                    marker,
                    updated_at: eff_ts,
                    content_hash: None,
                },
            );
            let applied = {
                let mut db = self.db_mutex.lock().map_err(|_| CoreError::LockPoisoned)?;
                db.apply_remote_pinboard(&board)?
            };
            if applied {
                self.local_mutated = true;
                if board.deleted_at.is_some() {
                    self.deleted += 1;
                } else {
                    self.downloaded += 1;
                }
            }
        }
        Ok(())
    }

    fn pull_clips(&mut self) -> Result<()> {
        let items_prefix = format!("{}items/", self.prefix);
        for obj in self.client.list_objects_v2(&items_prefix)? {
            if !obj.key.ends_with(".json") {
                continue;
            }
            self.seen_remote_keys.insert(obj.key.clone());
            let marker = format!("{}|{}", obj.last_modified, obj.etag);
            if let Some(cached) = self.remote_cache.get(&obj.key)
                && cached.marker == marker
            {
                if let Some(id) = extract_id_from_key(&obj.key, &items_prefix) {
                    self.remote_clip_ts_by_id.insert(id, cached.updated_at);
                }
                if let Some(ref hash) = cached.content_hash {
                    self.remote_clip_ts_by_hash
                        .insert(hash.clone(), cached.updated_at);
                }
                continue;
            }
            let Some(raw) = self.client.get_object(&obj.key)? else {
                continue;
            };
            let plain = decode_payload(&raw, self.passphrase)?;
            let Ok(mut clip) = serde_json::from_slice::<ClipItem>(&plain) else {
                continue;
            };

            if let Some(ref icon) = clip.source_app_icon
                && !self.media.exists(icon)
            {
                clip.source_app_icon = None;
            }

            let downloaded_blob_hash = self.hydrate_remote_image(&mut clip)?;

            self.remote_clip_ts_by_id
                .insert(clip.id.clone(), clip.updated_at);
            self.remote_clip_ts_by_hash
                .insert(clip.content_hash.clone(), clip.updated_at);
            self.remote_cache.insert(
                obj.key.clone(),
                CachedRemoteObject {
                    marker,
                    updated_at: clip.updated_at,
                    content_hash: Some(clip.content_hash.clone()),
                },
            );

            let (changed, was_deleted) = {
                let mut db = self.db_mutex.lock().map_err(|_| CoreError::LockPoisoned)?;
                if let Some(ref hash) = downloaded_blob_hash {
                    let _ = db.mark_blob_uploaded(hash);
                }
                db.apply_remote_clip(&clip)?
            };
            if changed {
                self.local_mutated = true;
                if was_deleted {
                    self.deleted += 1;
                } else {
                    self.downloaded += 1;
                }
            }
        }
        Ok(())
    }

    fn hydrate_remote_image(&self, clip: &mut ClipItem) -> Result<Option<String>> {
        if clip.deleted_at.is_some() || clip.item_type != ClipType::Image {
            return Ok(None);
        }
        let needs_blob = clip
            .blob_path
            .as_deref()
            .is_none_or(|p| !self.media.exists(p));
        if !needs_blob {
            return Ok(None);
        }
        if !self.config.sync_images {
            clip.blob_path = None;
            clip.thumb_path = None;
            return Ok(None);
        }
        let blob_key = format!("{}blobs/{}.bin", self.prefix, clip.content_hash);
        if let Some(blob_raw) = self.client.get_object(&blob_key)? {
            let blob_bytes = decode_payload(&blob_raw, self.passphrase)?;
            if let Ok(saved) = self
                .media
                .save_image_and_thumb(&blob_bytes, &clip.content_hash)
            {
                clip.blob_path = Some(saved.blob_rel_path);
                clip.thumb_path = Some(saved.thumb_rel_path);
                return Ok(Some(clip.content_hash.clone()));
            }
        }
        clip.blob_path = None;
        clip.thumb_path = None;
        Ok(None)
    }

    fn push_pinboards(
        &mut self,
        pending_boards: Vec<Pinboard>,
        mut max_pushed_ts: i64,
    ) -> Result<i64> {
        for board in pending_boards {
            let eff_ts = board.updated_at.max(board.created_at);
            if self
                .remote_board_ts
                .get(&board.id)
                .is_some_and(|&r_ts| r_ts >= eff_ts)
            {
                continue;
            }
            let key = format!("{}pinboards/{}.json", self.prefix, board.id);
            let json = serde_json::to_vec(&board)?;
            let (payload, content_type) =
                encode_payload(&json, self.config.encryption_enabled, self.passphrase)?;
            self.client.put_object(&key, &payload, content_type)?;
            self.uploaded += 1;
            max_pushed_ts = max_pushed_ts.max(eff_ts + 1);
        }
        Ok(max_pushed_ts)
    }

    fn push_clips(&mut self, pending_clips: Vec<ClipItem>, mut max_pushed_ts: i64) -> Result<i64> {
        let max_blob_bytes = u64::from(self.config.max_blob_mb) * 1024 * 1024;
        for clip in pending_clips {
            if self
                .remote_clip_ts_by_id
                .get(&clip.id)
                .is_some_and(|&r_ts| r_ts >= clip.updated_at)
                || self
                    .remote_clip_ts_by_hash
                    .get(&clip.content_hash)
                    .is_some_and(|&r_ts| r_ts >= clip.updated_at)
            {
                continue;
            }

            if clip.deleted_at.is_none()
                && clip.item_type == ClipType::Image
                && !self.upload_clip_blob(&clip, max_blob_bytes)?
            {
                continue;
            }

            let key = format!("{}items/{}.json", self.prefix, clip.id);
            let json = serde_json::to_vec(&clip)?;
            let (payload, content_type) =
                encode_payload(&json, self.config.encryption_enabled, self.passphrase)?;
            self.client.put_object(&key, &payload, content_type)?;
            self.uploaded += 1;
            max_pushed_ts = max_pushed_ts.max(clip.updated_at + 1);
        }
        Ok(max_pushed_ts)
    }

    /// Ensure an image clip's binary blob is present in S3. Returns `false` if the clip should
    /// be skipped (image sync disabled, local blob missing, or exceeds `max_blob_bytes`).
    fn upload_clip_blob(&self, clip: &ClipItem, max_blob_bytes: u64) -> Result<bool> {
        if !self.config.sync_images {
            return Ok(false);
        }
        let Some(ref blob_path) = clip.blob_path else {
            return Ok(false);
        };
        let Ok(blob_bytes) = self.media.read_bytes(blob_path) else {
            return Ok(false);
        };
        if max_blob_bytes > 0 && (blob_bytes.len() as u64) > max_blob_bytes {
            return Ok(false);
        }
        let already_uploaded = {
            let db = self.db_mutex.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.is_blob_uploaded(&clip.content_hash)?
        };
        if !already_uploaded {
            let blob_key = format!("{}blobs/{}.bin", self.prefix, clip.content_hash);
            // When encryption is enabled, always overwrite so previously unencrypted
            // blobs are re-uploaded encrypted after `clear_uploaded_blobs`.
            let must_put = self.config.encryption_enabled || !self.client.head_object(&blob_key)?;
            if must_put {
                let (encoded, _) =
                    encode_payload(&blob_bytes, self.config.encryption_enabled, self.passphrase)?;
                self.client
                    .put_object(&blob_key, &encoded, "application/octet-stream")?;
            }
            let mut db = self.db_mutex.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.mark_blob_uploaded(&clip.content_hash)?;
        }
        Ok(true)
    }

    fn finish(mut self, last_push_ms: i64, max_pushed_ts: i64) -> Result<(SyncStatus, bool, bool)> {
        // Prune stale keys removed from remote bucket so cache remains bounded.
        self.remote_cache
            .retain(|k, _| self.seen_remote_keys.contains(k));

        let status = SyncStatus {
            state: "success".to_owned(),
            last_synced_at: Some(now_ms()),
            uploaded_count: self.uploaded,
            downloaded_count: self.downloaded,
            deleted_count: self.deleted,
            last_error: None,
        };
        let referenced_for_gc = {
            let mut db = self.db_mutex.lock().map_err(|_| CoreError::LockPoisoned)?;
            db.set_sync_meta(
                "remote_object_cache",
                &serde_json::to_string(&self.remote_cache)?,
            )?;
            if max_pushed_ts > last_push_ms {
                db.set_sync_meta("last_push_ms", &max_pushed_ts.to_string())?;
            }
            db.save_sync_status(&status)?;
            if self.deleted > 0 {
                Some(db.referenced_media_paths()?)
            } else {
                None
            }
        };
        if let Some(referenced) = referenced_for_gc {
            let _ = self.media.cleanup_orphans(&referenced);
        }

        Ok((status, self.local_mutated, self.deleted > 0))
    }
}

fn encode_payload(
    plain: &[u8],
    encrypt: bool,
    passphrase: Option<&str>,
) -> Result<(Vec<u8>, &'static str)> {
    if encrypt {
        let pass = passphrase
            .filter(|p| !p.is_empty())
            .ok_or_else(|| CoreError::Crypto("encryption passphrase is required".to_owned()))?;
        Ok((encrypt_envelope(plain, pass)?, "application/octet-stream"))
    } else {
        Ok((plain.to_vec(), "application/json"))
    }
}

fn decode_payload(raw: &[u8], passphrase: Option<&str>) -> Result<Vec<u8>> {
    if is_encrypted_envelope(raw) {
        let pass = passphrase.filter(|p| !p.is_empty()).ok_or_else(|| {
            CoreError::Crypto(
                "remote object is encrypted; please provide your encryption passphrase".to_owned(),
            )
        })?;
        decrypt_envelope(raw, pass)
    } else {
        Ok(raw.to_vec())
    }
}

fn extract_id_from_key(key: &str, prefix: &str) -> Option<String> {
    key.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(".json"))
        .map(str::to_owned)
}
