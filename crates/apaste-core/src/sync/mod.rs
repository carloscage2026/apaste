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
use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedRemoteObject {
    marker: String,
    updated_at: i64,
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

    let client = match S3Client::new(
        &config.endpoint,
        &config.region,
        &config.bucket,
        &config.access_key_id,
        &secret,
        config.force_path_style,
    ) {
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

/// Execute one incremental Snapshot -> Pull -> Push S3 sync cycle.
pub fn run_sync_cycle(
    db: &mut Database,
    media: &MediaStore,
    creds: &CredentialStore,
) -> Result<(SyncStatus, bool)> {
    let config = db.get_s3_config()?;
    if !config.enabled {
        return Err(CoreError::Sync("Cloud Sync is disabled".to_owned()));
    }

    let secret = creds
        .get(SECRET_KEY_NAME)?
        .ok_or_else(|| CoreError::Sync("S3 Secret Access Key is not configured".to_owned()))?;
    let passphrase = creds.get(PASSPHRASE_KEY_NAME)?;
    if config.encryption_enabled && passphrase.as_ref().is_none_or(|p| p.is_empty()) {
        return Err(CoreError::Sync(
            "End-to-end encryption is enabled but passphrase is missing".to_owned(),
        ));
    }
    let pass_str = passphrase.as_ref().map(|p| p.expose());

    let client = S3Client::new(
        &config.endpoint,
        &config.region,
        &config.bucket,
        &config.access_key_id,
        secret.expose(),
        config.force_path_style,
    )?;

    let prefix = config.normalized_prefix();
    let last_push_ms: i64 = db
        .get_sync_meta("last_push_ms")?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut remote_cache: HashMap<String, CachedRemoteObject> = db
        .get_sync_meta("remote_object_cache")?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    // 1. Snapshot dirty local records BEFORE pulling so concurrent captures aren't skipped.
    let pending_boards = db.list_pinboards_modified_since(last_push_ms)?;
    let pending_clips = db.list_clips_modified_since(last_push_ms)?;

    let mut downloaded = 0u64;
    let mut uploaded = 0u64;
    let mut deleted = 0u64;
    let mut local_mutated = false;

    let mut remote_board_ts: HashMap<String, i64> = HashMap::new();
    let mut remote_clip_ts_by_id: HashMap<String, i64> = HashMap::new();
    let mut remote_clip_ts_by_hash: HashMap<String, i64> = HashMap::new();

    // 2. Pull Pinboards first (FK integrity).
    let boards_prefix = format!("{prefix}pinboards/");
    for obj in client.list_objects_v2(&boards_prefix)? {
        if !obj.key.ends_with(".json") {
            continue;
        }
        let marker = format!("{}|{}", obj.last_modified, obj.etag);
        if let Some(cached) = remote_cache.get(&obj.key)
            && cached.marker == marker
        {
            if let Some(id) = extract_id_from_key(&obj.key, &boards_prefix) {
                remote_board_ts.insert(id, cached.updated_at);
            }
            continue;
        }
        let Some(raw) = client.get_object(&obj.key)? else {
            continue;
        };
        let plain = decode_payload(&raw, pass_str)?;
        let board: Pinboard = serde_json::from_slice(&plain)?;
        let eff_ts = board.updated_at.max(board.created_at);
        remote_board_ts.insert(board.id.clone(), eff_ts);
        remote_cache.insert(
            obj.key.clone(),
            CachedRemoteObject {
                marker,
                updated_at: eff_ts,
            },
        );
        if db.apply_remote_pinboard(&board)? {
            local_mutated = true;
            if board.deleted_at.is_some() {
                deleted += 1;
            } else {
                downloaded += 1;
            }
        }
    }

    // 3. Pull Clips.
    let items_prefix = format!("{prefix}items/");
    for obj in client.list_objects_v2(&items_prefix)? {
        if !obj.key.ends_with(".json") {
            continue;
        }
        let marker = format!("{}|{}", obj.last_modified, obj.etag);
        if let Some(cached) = remote_cache.get(&obj.key)
            && cached.marker == marker
        {
            if let Some(id) = extract_id_from_key(&obj.key, &items_prefix) {
                remote_clip_ts_by_id.insert(id, cached.updated_at);
            }
            continue;
        }
        let Some(raw) = client.get_object(&obj.key)? else {
            continue;
        };
        let plain = decode_payload(&raw, pass_str)?;
        let mut clip: ClipItem = serde_json::from_slice(&plain)?;

        if let Some(ref icon) = clip.source_app_icon
            && !media.exists(icon)
        {
            clip.source_app_icon = None;
        }

        if clip.deleted_at.is_none() && clip.item_type == ClipType::Image {
            let needs_blob = clip.blob_path.as_deref().is_none_or(|p| !media.exists(p));
            if needs_blob {
                if config.sync_images {
                    let blob_key = format!("{prefix}blobs/{}.bin", clip.content_hash);
                    if let Some(blob_raw) = client.get_object(&blob_key)? {
                        let blob_bytes = decode_payload(&blob_raw, pass_str)?;
                        if let Ok(saved) =
                            media.save_image_and_thumb(&blob_bytes, &clip.content_hash)
                        {
                            clip.blob_path = Some(saved.blob_rel_path);
                            clip.thumb_path = Some(saved.thumb_rel_path);
                            let _ = db.mark_blob_uploaded(&clip.content_hash);
                        }
                    } else {
                        clip.blob_path = None;
                        clip.thumb_path = None;
                    }
                } else {
                    clip.blob_path = None;
                    clip.thumb_path = None;
                }
            }
        }

        remote_clip_ts_by_id.insert(clip.id.clone(), clip.updated_at);
        remote_clip_ts_by_hash.insert(clip.content_hash.clone(), clip.updated_at);
        remote_cache.insert(
            obj.key.clone(),
            CachedRemoteObject {
                marker,
                updated_at: clip.updated_at,
            },
        );

        let (changed, was_deleted) = db.apply_remote_clip(&clip)?;
        if changed {
            local_mutated = true;
            if was_deleted {
                deleted += 1;
            } else {
                downloaded += 1;
            }
        }
    }

    // 4. Push dirty Pinboards & Clips.
    let mut max_pushed_ts = last_push_ms;
    for board in pending_boards {
        let eff_ts = board.updated_at.max(board.created_at);
        if remote_board_ts
            .get(&board.id)
            .is_some_and(|&r_ts| r_ts >= eff_ts)
        {
            continue;
        }
        let key = format!("{prefix}pinboards/{}.json", board.id);
        let json = serde_json::to_vec(&board)?;
        let (payload, content_type) = encode_payload(&json, config.encryption_enabled, pass_str)?;
        client.put_object(&key, &payload, content_type)?;
        uploaded += 1;
        max_pushed_ts = max_pushed_ts.max(eff_ts + 1);
    }

    let max_blob_bytes = u64::from(config.max_blob_mb) * 1024 * 1024;
    for clip in pending_clips {
        if remote_clip_ts_by_id
            .get(&clip.id)
            .is_some_and(|&r_ts| r_ts >= clip.updated_at)
            || remote_clip_ts_by_hash
                .get(&clip.content_hash)
                .is_some_and(|&r_ts| r_ts >= clip.updated_at)
        {
            continue;
        }

        if clip.deleted_at.is_none()
            && clip.item_type == ClipType::Image
            && config.sync_images
            && !db.is_blob_uploaded(&clip.content_hash)?
            && let Some(ref blob_path) = clip.blob_path
            && let Ok(blob_bytes) = media.read_bytes(blob_path)
            && (max_blob_bytes == 0 || (blob_bytes.len() as u64) <= max_blob_bytes)
        {
            let blob_key = format!("{prefix}blobs/{}.bin", clip.content_hash);
            if !client.head_object(&blob_key)? {
                let (encoded, _) =
                    encode_payload(&blob_bytes, config.encryption_enabled, pass_str)?;
                client.put_object(&blob_key, &encoded, "application/octet-stream")?;
            }
            db.mark_blob_uploaded(&clip.content_hash)?;
        }

        let key = format!("{prefix}items/{}.json", clip.id);
        let json = serde_json::to_vec(&clip)?;
        let (payload, content_type) = encode_payload(&json, config.encryption_enabled, pass_str)?;
        client.put_object(&key, &payload, content_type)?;
        uploaded += 1;
        max_pushed_ts = max_pushed_ts.max(clip.updated_at + 1);
    }

    // 5. Persist watermarks & cleanup orphans on deletion.
    db.set_sync_meta(
        "remote_object_cache",
        &serde_json::to_string(&remote_cache)?,
    )?;
    if max_pushed_ts > last_push_ms {
        db.set_sync_meta("last_push_ms", &max_pushed_ts.to_string())?;
    }
    if deleted > 0 {
        let referenced = db.referenced_media_paths()?;
        let _ = media.cleanup_orphans(&referenced);
    }

    let status = SyncStatus {
        state: "success".to_owned(),
        last_synced_at: Some(now_ms()),
        uploaded_count: uploaded,
        downloaded_count: downloaded,
        deleted_count: deleted,
        last_error: None,
    };
    db.save_sync_status(&status)?;
    Ok((status, local_mutated))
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
