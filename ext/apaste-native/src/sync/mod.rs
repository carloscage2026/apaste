//! S3-compatible remote storage, credential isolation, E2E encryption, and incremental sync.

pub mod credentials;
pub mod crypto;
pub mod s3_client;

use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    EngineState,
    db::{DbError, now_ms},
    media::MediaError,
    model::{ClipItem, ClipType, Pinboard, S3Config, S3TestResult, SyncStatus},
};

use self::{
    credentials::{ENCRYPTION_PASSPHRASE, SECRET_ACCESS_KEY},
    s3_client::S3Client,
};

pub const META_LAST_PUSH_MS: &str = "last_push_ms";
pub const META_REMOTE_CACHE: &str = "remote_object_cache";
pub const META_SYNC_STATUS: &str = "sync_status";

/// Errors produced by the S3 sync engine.
#[derive(Debug, Error)]
pub enum SyncError {
    /// Invalid or incomplete S3 configuration.
    #[error("configuration error: {0}")]
    Config(String),
    /// Missing or unreadable credentials.
    #[error("credential error: {0}")]
    Credential(String),
    /// Encryption/decryption failure or wrong passphrase.
    #[error("encryption error: {0}")]
    Crypto(String),
    /// SQLite persistence failure.
    #[error("database error: {0}")]
    Db(#[from] DbError),
    /// Local media store failure.
    #[error("media error: {0}")]
    Media(#[from] MediaError),
    /// JSON serialization or deserialization failure.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// S3 XML parsing failure.
    #[error("XML parse error: {0}")]
    Xml(String),
    /// Non-success HTTP status returned by S3 endpoint.
    #[error("HTTP status {status}: {message}")]
    HttpStatus { status: u16, message: String },
    /// Network or TLS transport failure.
    #[error("S3 transport error: {0}")]
    Transport(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedRemoteObj {
    marker: String,
    updated_at: i64,
}

struct SyncInProgressGuard<'a>(&'a AtomicBool);

impl Drop for SyncInProgressGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Tests connectivity and credentials against an S3-compatible bucket.
pub fn test_connection(config: &S3Config, secret_key: Option<&str>) -> S3TestResult {
    let started = Instant::now();
    let Some(secret) = secret_key.map(str::trim).filter(|s| !s.is_empty()) else {
        return S3TestResult {
            ok: false,
            latency_ms: 0,
            message: "S3 secret access key is missing".to_owned(),
        };
    };

    let client = match S3Client::from_config(config, secret) {
        Ok(c) => c,
        Err(err) => {
            return S3TestResult {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                message: err.to_string(),
            };
        }
    };

    match client.head_bucket_or_list_one() {
        Ok(()) => S3TestResult {
            ok: true,
            latency_ms: started.elapsed().as_millis() as u64,
            message: "Connected to S3 bucket successfully".to_owned(),
        },
        Err(err) => S3TestResult {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            message: err.to_string(),
        },
    }
}

/// Executes an incremental pull + push sync cycle against the configured S3 bucket.
pub fn sync_now(state: &EngineState) -> Result<SyncStatus, String> {
    if state
        .sync_in_progress
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("sync already in progress".to_owned());
    }
    let _guard = SyncInProgressGuard(&state.sync_in_progress);

    let prev_last_synced_at = state
        .sync_status
        .lock()
        .ok()
        .and_then(|guard| guard.last_synced_at);

    update_sync_status(
        state,
        SyncStatus {
            state: "syncing".to_owned(),
            last_synced_at: prev_last_synced_at,
            uploaded_count: 0,
            downloaded_count: 0,
            deleted_count: 0,
            last_error: None,
        },
        false,
    );

    match run_sync_inner(state) {
        Ok(status) => {
            update_sync_status(state, status.clone(), true);
            Ok(status)
        }
        Err(err) => {
            let msg = err.to_string();
            update_sync_status(
                state,
                SyncStatus {
                    state: "error".to_owned(),
                    last_synced_at: prev_last_synced_at,
                    uploaded_count: 0,
                    downloaded_count: 0,
                    deleted_count: 0,
                    last_error: Some(msg.clone()),
                },
                true,
            );
            Err(msg)
        }
    }
}

fn update_sync_status(state: &EngineState, status: SyncStatus, persist: bool) {
    if persist && let Ok(json) = serde_json::to_string(&status) {
        let _ = state.db.set_sync_meta(META_SYNC_STATUS, &json);
    }
    if let Ok(mut guard) = state.sync_status.lock() {
        *guard = status;
    }
}

fn run_sync_inner(state: &EngineState) -> Result<SyncStatus, SyncError> {
    let config = state.db.get_s3_config()?;
    if !config.enabled {
        return Err(SyncError::Config("S3 sync is not enabled".to_owned()));
    }

    let secret_key = state
        .credentials
        .get(SECRET_ACCESS_KEY)
        .map_err(SyncError::Credential)?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| SyncError::Credential("S3 secret access key is missing".to_owned()))?;

    let passphrase = if config.encryption_enabled {
        let pass = state
            .credentials
            .get(ENCRYPTION_PASSPHRASE)
            .map_err(SyncError::Credential)?
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                SyncError::Credential(
                    "encryption is enabled but encryption passphrase is missing".to_owned(),
                )
            })?;
        Some(pass)
    } else {
        None
    };

    let client = S3Client::from_config(&config, &secret_key)?;
    let prefix = config.prefix.clone();

    let last_push_ms = state
        .db
        .get_sync_meta(META_LAST_PUSH_MS)?
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);

    // Snapshot dirty local records before pulling remote updates so concurrent changes
    // captured mid-sync are not silently skipped by watermark advancement.
    let pending_boards = state.db.list_all_pinboards_for_sync(last_push_ms)?;
    let pending_clips = state.db.list_all_clips_for_sync(last_push_ms)?;

    let mut remote_cache: HashMap<String, CachedRemoteObj> = state
        .db
        .get_sync_meta(META_REMOTE_CACHE)?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    let mut downloaded_count = 0u64;
    let mut deleted_count = 0u64;
    let mut applied_local_changes = false;

    let mut pulled_board_versions: HashMap<String, i64> = HashMap::new();
    let mut pulled_clip_versions: HashMap<String, i64> = HashMap::new();
    let mut pulled_clip_hashes: HashMap<String, i64> = HashMap::new();

    // 1. Pull Pinboards first so foreign-key associations on clips exist locally.
    let pinboard_prefix = format!("{prefix}pinboards/");
    let remote_boards = client.list_objects_v2(&pinboard_prefix)?;
    for obj in remote_boards {
        let Some(board_id) = extract_id_from_key(&obj.key, &pinboard_prefix, ".json") else {
            continue;
        };
        let marker_opt = obj
            .etag
            .as_deref()
            .map(|etag| format!("{}|{etag}", obj.last_modified.as_deref().unwrap_or("")));

        if let (Some(marker), Some(cached)) = (marker_opt.as_deref(), remote_cache.get(&obj.key))
            && cached.marker == marker
        {
            pulled_board_versions.insert(board_id, cached.updated_at);
            continue;
        }

        let Some(raw) = client.get_object(&obj.key)? else {
            continue;
        };
        let plain = decode_payload(&raw, passphrase.as_deref())?;
        let board: Pinboard = serde_json::from_slice(&plain)?;
        let eff_updated = board
            .updated_at
            .max(board.created_at)
            .max(board.deleted_at.unwrap_or(0));

        pulled_board_versions.insert(board.id.clone(), eff_updated);
        if state.db.apply_remote_pinboard(&board)? {
            applied_local_changes = true;
            if board.deleted_at.is_some() {
                deleted_count += 1;
            } else {
                downloaded_count += 1;
            }
        }

        if let Some(marker) = marker_opt {
            remote_cache.insert(
                obj.key,
                CachedRemoteObj {
                    marker,
                    updated_at: eff_updated,
                },
            );
        }
    }

    // 2. Pull Clips and reconstruct missing local media blobs + thumbnails.
    let items_prefix = format!("{prefix}items/");
    let remote_clips = client.list_objects_v2(&items_prefix)?;
    for obj in remote_clips {
        let Some(clip_id) = extract_id_from_key(&obj.key, &items_prefix, ".json") else {
            continue;
        };
        let marker_opt = obj
            .etag
            .as_deref()
            .map(|etag| format!("{}|{etag}", obj.last_modified.as_deref().unwrap_or("")));

        if let (Some(marker), Some(cached)) = (marker_opt.as_deref(), remote_cache.get(&obj.key))
            && cached.marker == marker
        {
            pulled_clip_versions.insert(clip_id, cached.updated_at);
            continue;
        }

        let Some(raw) = client.get_object(&obj.key)? else {
            continue;
        };
        let plain = decode_payload(&raw, passphrase.as_deref())?;
        let mut item: ClipItem = serde_json::from_slice(&plain)?;

        if let Some(icon_rel) = item.source_app_icon.as_deref()
            && !state
                .media
                .resolve_rel_path(icon_rel)
                .map(|p| p.exists())
                .unwrap_or(false)
        {
            item.source_app_icon = None;
        }

        pulled_clip_versions.insert(item.id.clone(), item.updated_at);
        pulled_clip_hashes
            .entry(item.content_hash.clone())
            .and_modify(|ts| *ts = (*ts).max(item.updated_at))
            .or_insert(item.updated_at);

        let mut hydrated_local_media = false;
        if item.item_type == ClipType::Image && item.deleted_at.is_none() {
            let has_local_media = item
                .blob_path
                .as_deref()
                .and_then(|p| state.media.resolve_rel_path(p).ok())
                .is_some_and(|p| p.exists())
                && item
                    .thumb_path
                    .as_deref()
                    .and_then(|p| state.media.resolve_rel_path(p).ok())
                    .is_some_and(|p| p.exists());

            if !has_local_media {
                if config.sync_images {
                    let blob_key = format!("{prefix}blobs/{}.bin", item.content_hash);
                    if let Some(raw_blob) = client.get_object(&blob_key)? {
                        let blob_bytes = decode_payload(&raw_blob, passphrase.as_deref())?;
                        let (blob_rel, thumb_rel, width, height, byte_size) = state
                            .media
                            .save_image_and_thumb(&blob_bytes, &item.content_hash)?;
                        item.blob_path = Some(blob_rel);
                        item.thumb_path = Some(thumb_rel);
                        item.metadata.width = Some(width);
                        item.metadata.height = Some(height);
                        item.metadata.byte_size = Some(byte_size);
                        let _ = state.db.mark_blob_uploaded(&item.content_hash);
                        hydrated_local_media = true;
                    } else {
                        item.blob_path = None;
                        item.thumb_path = None;
                    }
                } else {
                    item.blob_path = None;
                    item.thumb_path = None;
                }
            }
        }

        if state.db.apply_remote_clip(&item)? {
            applied_local_changes = true;
            if item.deleted_at.is_some() {
                deleted_count += 1;
            } else {
                downloaded_count += 1;
            }
        } else if hydrated_local_media
            && let Some(existing) = state.db.get_item(&item.id)?
            && (existing.blob_path != item.blob_path || existing.thumb_path != item.thumb_path)
        {
            state.db.update_clip_media_paths(
                &item.id,
                item.blob_path.as_deref(),
                item.thumb_path.as_deref(),
            )?;
            applied_local_changes = true;
            downloaded_count += 1;
        }

        if let Some(marker) = marker_opt {
            remote_cache.insert(
                obj.key,
                CachedRemoteObj {
                    marker,
                    updated_at: item.updated_at,
                },
            );
        }
    }

    // 3. Push locally modified Pinboards, Clips, and un-uploaded Media Blobs.
    let mut uploaded_count = 0u64;
    let mut max_pushed_ts: Option<i64> = None;

    for board in &pending_boards {
        let eff_updated = board
            .updated_at
            .max(board.created_at)
            .max(board.deleted_at.unwrap_or(0));
        if pulled_board_versions
            .get(&board.id)
            .is_some_and(|&remote_ts| remote_ts >= eff_updated)
        {
            continue;
        }

        let json_bytes = serde_json::to_vec(board)?;
        let payload = encode_payload(&json_bytes, passphrase.as_deref())?;
        let key = format!("{prefix}pinboards/{}.json", board.id);
        let content_type = if config.encryption_enabled {
            "application/octet-stream"
        } else {
            "application/json"
        };
        client.put_object(&key, &payload, content_type)?;
        uploaded_count += 1;
        max_pushed_ts = Some(max_pushed_ts.map_or(eff_updated, |m| m.max(eff_updated)));
    }

    for clip in &pending_clips {
        if pulled_clip_versions
            .get(&clip.id)
            .is_some_and(|&remote_ts| remote_ts >= clip.updated_at)
        {
            continue;
        }
        if pulled_clip_hashes
            .get(&clip.content_hash)
            .is_some_and(|&remote_ts| remote_ts >= clip.updated_at)
        {
            continue;
        }

        if clip.item_type == ClipType::Image
            && clip.deleted_at.is_none()
            && config.sync_images
            && let Some(blob_rel) = clip.blob_path.as_deref()
            && !state.db.is_blob_uploaded(&clip.content_hash)?
            && let Ok(blob_bytes) = state.media.read_rel_bytes(blob_rel)
        {
            let within_limit = config.max_blob_mb == 0
                || (blob_bytes.len() as u64) <= u64::from(config.max_blob_mb) * 1024 * 1024;
            if within_limit {
                let blob_key = format!("{prefix}blobs/{}.bin", clip.content_hash);
                if client.head_object(&blob_key)? {
                    state.db.mark_blob_uploaded(&clip.content_hash)?;
                } else {
                    let payload = encode_payload(&blob_bytes, passphrase.as_deref())?;
                    client.put_object(&blob_key, &payload, "application/octet-stream")?;
                    state.db.mark_blob_uploaded(&clip.content_hash)?;
                    uploaded_count += 1;
                }
            }
        }

        let json_bytes = serde_json::to_vec(clip)?;
        let payload = encode_payload(&json_bytes, passphrase.as_deref())?;
        let key = format!("{prefix}items/{}.json", clip.id);
        let content_type = if config.encryption_enabled {
            "application/octet-stream"
        } else {
            "application/json"
        };
        client.put_object(&key, &payload, content_type)?;
        uploaded_count += 1;
        max_pushed_ts = Some(max_pushed_ts.map_or(clip.updated_at, |m| m.max(clip.updated_at)));
    }

    if let Ok(cache_json) = serde_json::to_string(&remote_cache) {
        state.db.set_sync_meta(META_REMOTE_CACHE, &cache_json)?;
    }

    if let Some(max_ts) = max_pushed_ts {
        let next_push_ms = (max_ts + 1).max(last_push_ms);
        state
            .db
            .set_sync_meta(META_LAST_PUSH_MS, &next_push_ms.to_string())?;
    }

    if deleted_count > 0
        && let Ok(refs) = state.db.referenced_media_paths()
    {
        let _ = state.media.cleanup_orphans(&refs);
    }

    if applied_local_changes {
        state.bump_revision();
    }

    Ok(SyncStatus {
        state: "success".to_owned(),
        last_synced_at: Some(now_ms()),
        uploaded_count,
        downloaded_count,
        deleted_count,
        last_error: None,
    })
}

fn encode_payload(plain: &[u8], passphrase: Option<&str>) -> Result<Vec<u8>, SyncError> {
    match passphrase {
        Some(pass) => crypto::encrypt(plain, pass),
        None => Ok(plain.to_vec()),
    }
}

fn decode_payload(raw: &[u8], passphrase: Option<&str>) -> Result<Vec<u8>, SyncError> {
    if crypto::is_encrypted_envelope(raw) {
        let pass = passphrase.ok_or_else(|| {
            SyncError::Crypto(
                "remote payload is encrypted; enable encryption and configure passphrase"
                    .to_owned(),
            )
        })?;
        crypto::decrypt(raw, pass)
    } else {
        Ok(raw.to_vec())
    }
}

fn extract_id_from_key(key: &str, prefix: &str, suffix: &str) -> Option<String> {
    let rest = key.strip_prefix(prefix)?;
    let id = rest.strip_suffix(suffix)?;
    if id.is_empty() || id.contains('/') {
        None
    } else {
        Some(id.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeMap,
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
        sync::{Arc, Mutex, atomic::AtomicU64},
        thread::{self, JoinHandle},
        time::Duration,
    };

    use image::{ImageBuffer, ImageFormat, Rgba};
    use tempfile::tempdir;

    use crate::{
        classifier::sha256_hex,
        model::{IngestClipInput, QueryParams},
    };

    #[derive(Clone)]
    struct MockObject {
        body: Vec<u8>,
        content_type: String,
        etag: String,
        last_modified: String,
    }

    struct MockStore {
        expected_access_key: String,
        expected_bucket: String,
        seq: u64,
        objects: BTreeMap<String, MockObject>,
    }

    struct MockS3Server {
        endpoint: String,
        store: Arc<Mutex<MockStore>>,
        stop: Arc<AtomicBool>,
        addr: std::net::SocketAddr,
        thread: Option<JoinHandle<()>>,
    }

    impl MockS3Server {
        fn start(expected_access_key: &str, expected_bucket: &str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let store = Arc::new(Mutex::new(MockStore {
                expected_access_key: expected_access_key.to_owned(),
                expected_bucket: expected_bucket.to_owned(),
                seq: 0,
                objects: BTreeMap::new(),
            }));
            let stop = Arc::new(AtomicBool::new(false));
            let store_clone = Arc::clone(&store);
            let stop_clone = Arc::clone(&stop);

            let handle = thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        handle_http_connection(stream, &store_clone);
                    }
                }
            });

            Self {
                endpoint: format!("http://{addr}"),
                store,
                stop,
                addr,
                thread: Some(handle),
            }
        }
    }

    impl Drop for MockS3Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        }
    }

    fn percent_decode(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%'
                && i + 2 < bytes.len()
                && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
                && let Ok(val) = u8::from_str_radix(hex_str, 16)
            {
                out.push(val);
                i += 3;
                continue;
            }
            if bytes[i] == b'+' {
                out.push(b' ');
            } else {
                out.push(bytes[i]);
            }
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn xml_escape(input: &str) -> String {
        input
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }

    fn write_http_response(
        stream: &mut TcpStream,
        status: u16,
        reason: &str,
        content_type: &str,
        extra_headers: &[(&str, &str)],
        body: &[u8],
        head_only: bool,
    ) {
        let mut header = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (k, v) in extra_headers {
            header.push_str(&format!("{k}: {v}\r\n"));
        }
        header.push_str("\r\n");
        let _ = stream.write_all(header.as_bytes());
        if !head_only && !body.is_empty() {
            let _ = stream.write_all(body);
        }
        let _ = stream.flush();
    }

    fn handle_http_connection(mut stream: TcpStream, store: &Arc<Mutex<MockStore>>) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).is_err() || request_line.trim().is_empty() {
            return;
        }
        let parts: Vec<&str> = request_line.split_whitespace().collect();
        if parts.len() < 2 {
            return;
        }
        let method = parts[0].to_owned();
        let raw_target = parts[1].to_owned();

        let mut headers = HashMap::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                return;
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
            }
        }

        let content_len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; content_len];
        if content_len > 0 && reader.read_exact(&mut body).is_err() {
            return;
        }

        // Validate SigV4 Authorization header presence & access key ID
        let auth = headers.get("authorization").cloned().unwrap_or_default();
        let cred_key = auth
            .split("Credential=")
            .nth(1)
            .and_then(|s| s.split('/').next())
            .unwrap_or("");

        let (raw_path, raw_query) = raw_target.split_once('?').unwrap_or((&raw_target, ""));
        let query_map: HashMap<String, String> = raw_query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (percent_decode(k), percent_decode(v))
            })
            .collect();

        let mut guard = store.lock().unwrap();
        if !auth.starts_with("AWS4-HMAC-SHA256 ") || cred_key != guard.expected_access_key {
            let err_xml =
                b"<Error><Code>AccessDenied</Code><Message>Invalid Access Key</Message></Error>";
            write_http_response(
                &mut stream,
                403,
                "Forbidden",
                "application/xml",
                &[],
                err_xml,
                method == "HEAD",
            );
            return;
        }

        let clean_path = raw_path.trim_start_matches('/');
        let (bucket, encoded_key) = clean_path.split_once('/').unwrap_or((clean_path, ""));
        if bucket != guard.expected_bucket {
            let err_xml =
                b"<Error><Code>NoSuchBucket</Code><Message>Bucket does not exist</Message></Error>";
            write_http_response(
                &mut stream,
                404,
                "Not Found",
                "application/xml",
                &[],
                err_xml,
                method == "HEAD",
            );
            return;
        }
        let key = percent_decode(encoded_key);

        if method == "GET" && query_map.get("list-type").map(String::as_str) == Some("2") {
            let prefix = query_map.get("prefix").map_or("", String::as_str);
            let max_keys = query_map
                .get("max-keys")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(1000)
                .max(1);
            let start_after = query_map.get("continuation-token").cloned();

            let mut matched: Vec<(&String, &MockObject)> = guard
                .objects
                .iter()
                .filter(|(k, _)| k.starts_with(prefix))
                .filter(|(k, _)| start_after.as_ref().is_none_or(|tok| *k > tok))
                .collect();

            let is_truncated = matched.len() > max_keys;
            matched.truncate(max_keys);
            let next_token = if is_truncated {
                matched.last().map(|(k, _)| (*k).clone())
            } else {
                None
            };

            let mut xml = String::from(
                r#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">"#,
            );
            xml.push_str(&format!("<Name>{}</Name>", xml_escape(bucket)));
            xml.push_str(&format!("<Prefix>{}</Prefix>", xml_escape(prefix)));
            xml.push_str(&format!("<IsTruncated>{is_truncated}</IsTruncated>"));
            if let Some(tok) = next_token {
                xml.push_str(&format!(
                    "<NextContinuationToken>{}</NextContinuationToken>",
                    xml_escape(&tok)
                ));
            }
            for (k, obj) in matched {
                xml.push_str("<Contents>");
                xml.push_str(&format!("<Key>{}</Key>", xml_escape(k)));
                xml.push_str(&format!(
                    "<LastModified>{}</LastModified>",
                    xml_escape(&obj.last_modified)
                ));
                xml.push_str(&format!("<ETag>\"{}\"</ETag>", xml_escape(&obj.etag)));
                xml.push_str(&format!("<Size>{}</Size>", obj.body.len()));
                xml.push_str("</Contents>");
            }
            xml.push_str("</ListBucketResult>");
            write_http_response(
                &mut stream,
                200,
                "OK",
                "application/xml",
                &[],
                xml.as_bytes(),
                false,
            );
            return;
        }

        if key.is_empty() && method == "HEAD" {
            write_http_response(&mut stream, 200, "OK", "application/xml", &[], &[], true);
            return;
        }

        match method.as_str() {
            "PUT" => {
                guard.seq += 1;
                let etag = format!("{}-{}", sha256_hex(&body), guard.seq);
                let ct = headers
                    .get("content-type")
                    .cloned()
                    .unwrap_or_else(|| "application/octet-stream".to_owned());
                let obj = MockObject {
                    body,
                    content_type: ct,
                    etag: etag.clone(),
                    last_modified: format!("2026-12-07T08:00:{:02}.000Z", guard.seq % 60),
                };
                guard.objects.insert(key, obj);
                let etag_hdr = format!("\"{etag}\"");
                write_http_response(
                    &mut stream,
                    200,
                    "OK",
                    "text/plain",
                    &[("ETag", &etag_hdr)],
                    &[],
                    false,
                );
            }
            "HEAD" => {
                if let Some(obj) = guard.objects.get(&key) {
                    let etag_hdr = format!("\"{}\"", obj.etag);
                    write_http_response(
                        &mut stream,
                        200,
                        "OK",
                        &obj.content_type,
                        &[("ETag", &etag_hdr)],
                        &obj.body,
                        true,
                    );
                } else {
                    write_http_response(
                        &mut stream,
                        404,
                        "Not Found",
                        "application/xml",
                        &[],
                        b"<Error><Code>NoSuchKey</Code></Error>",
                        true,
                    );
                }
            }
            "GET" => {
                if let Some(obj) = guard.objects.get(&key) {
                    let etag_hdr = format!("\"{}\"", obj.etag);
                    write_http_response(
                        &mut stream,
                        200,
                        "OK",
                        &obj.content_type,
                        &[("ETag", &etag_hdr)],
                        &obj.body,
                        false,
                    );
                } else {
                    write_http_response(
                        &mut stream,
                        404,
                        "Not Found",
                        "application/xml",
                        &[],
                        b"<Error><Code>NoSuchKey</Code></Error>",
                        false,
                    );
                }
            }
            "DELETE" => {
                guard.objects.remove(&key);
                write_http_response(&mut stream, 204, "No Content", "text/plain", &[], &[], true);
            }
            _ => {
                write_http_response(
                    &mut stream,
                    405,
                    "Method Not Allowed",
                    "text/plain",
                    &[],
                    b"Method Not Allowed",
                    false,
                );
            }
        }
    }

    fn make_png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_fn(w, h, |x, y| Rgba([x as u8, y as u8, 220, 255]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut cursor, ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    fn configure_device(
        state: &EngineState,
        endpoint: &str,
        bucket: &str,
        encryption_enabled: bool,
        passphrase: Option<&str>,
    ) {
        let cfg = S3Config {
            enabled: true,
            endpoint: endpoint.to_owned(),
            region: "us-east-1".to_owned(),
            bucket: bucket.to_owned(),
            prefix: "apaste/".to_owned(),
            access_key_id: "AKIA_TEST".to_owned(),
            force_path_style: true,
            auto_sync_interval_mins: 5,
            sync_on_capture: false,
            sync_images: true,
            max_blob_mb: 10,
            encryption_enabled,
            has_secret_key: false,
            has_passphrase: false,
        };
        state.db.save_s3_config(&cfg).unwrap();
        state
            .credentials
            .set(SECRET_ACCESS_KEY, "SECRET_TEST_KEY")
            .unwrap();
        if let Some(pass) = passphrase {
            state.credentials.set(ENCRYPTION_PASSPHRASE, pass).unwrap();
        }
    }

    #[test]
    fn mock_s3_test_connection_success_and_403_404_failures() {
        let server = MockS3Server::start("AKIA_TEST", "apaste-bucket");

        let ok_cfg = S3Config {
            enabled: true,
            endpoint: server.endpoint.clone(),
            region: "us-east-1".to_owned(),
            bucket: "apaste-bucket".to_owned(),
            prefix: "apaste/".to_owned(),
            access_key_id: "AKIA_TEST".to_owned(),
            force_path_style: true,
            ..S3Config::default()
        };
        let ok_res = test_connection(&ok_cfg, Some("SECRET_TEST_KEY"));
        assert!(ok_res.ok, "expected success, got: {ok_res:?}");

        // 403 Forbidden (wrong access key)
        let mut bad_auth_cfg = ok_cfg.clone();
        bad_auth_cfg.access_key_id = "WRONG_KEY".to_owned();
        let auth_res = test_connection(&bad_auth_cfg, Some("SECRET_TEST_KEY"));
        assert!(!auth_res.ok);
        assert!(auth_res.message.contains("403"), "{}", auth_res.message);

        // 404 Not Found (wrong bucket)
        let mut bad_bucket_cfg = ok_cfg;
        bad_bucket_cfg.bucket = "missing-bucket".to_owned();
        let bucket_res = test_connection(&bad_bucket_cfg, Some("SECRET_TEST_KEY"));
        assert!(!bucket_res.ok);
        assert!(bucket_res.message.contains("404"), "{}", bucket_res.message);
    }

    #[test]
    fn end_to_end_sync_plaintext_images_pinboards_and_soft_deletes() {
        let server = MockS3Server::start("AKIA_TEST", "apaste-bucket");

        let dir_a = tempdir().unwrap();
        let rev_a = Arc::new(AtomicU64::new(1));
        let dev_a = EngineState::open(dir_a.path().to_path_buf(), rev_a).unwrap();
        configure_device(&dev_a, &server.endpoint, "apaste-bucket", false, None);

        let dir_b = tempdir().unwrap();
        let rev_b = Arc::new(AtomicU64::new(1));
        let dev_b = EngineState::open(dir_b.path().to_path_buf(), rev_b).unwrap();
        configure_device(&dev_b, &server.endpoint, "apaste-bucket", false, None);

        // Device A creates a pinboard, a text clip (assigned to pinboard), and a 900x600 image clip
        let board = dev_a
            .db
            .create_pinboard("Design Assets", Some("#2563EB"))
            .unwrap();
        let text_clip = dev_a
            .ingest_input(IngestClipInput {
                text: Some("https://apaste.dev/sync".to_owned()),
                ..IngestClipInput::default()
            })
            .unwrap()
            .unwrap();
        dev_a.db.assign_pinboard(&text_clip.id, &board.id).unwrap();

        let png = make_png_bytes(900, 600);
        let img_clip = dev_a
            .ingest_input(IngestClipInput {
                image_bytes: Some(png),
                ..IngestClipInput::default()
            })
            .unwrap()
            .unwrap();

        // Device A pushes to S3
        let status_a = sync_now(&dev_a).unwrap();
        assert_eq!(status_a.state, "success");
        assert_eq!(status_a.uploaded_count, 4); // 1 pinboard + 2 clips + 1 image blob

        // Device B pulls from S3 and reconstructs clips, blob, thumbnail, and pinboard
        let rev_b_before = dev_b.current_revision();
        let status_b = sync_now(&dev_b).unwrap();
        assert_eq!(status_b.state, "success");
        assert_eq!(status_b.downloaded_count, 3); // 1 pinboard + 2 clips
        assert!(dev_b.current_revision() > rev_b_before);

        let boards_b = dev_b.db.list_pinboards().unwrap();
        assert_eq!(boards_b.len(), 1);
        assert_eq!(boards_b[0].id, board.id);
        assert_eq!(boards_b[0].name, "Design Assets");
        assert_eq!(boards_b[0].item_count, 1);

        let (items_b, total_b) = dev_b.db.query_items(&QueryParams::default()).unwrap();
        assert_eq!(total_b, 2);
        assert_eq!(items_b.len(), 2);

        let pulled_text = dev_b.db.get_item(&text_clip.id).unwrap().unwrap();
        assert_eq!(pulled_text.pinboard_ids, vec![board.id.clone()]);

        let pulled_img = dev_b.db.get_item(&img_clip.id).unwrap().unwrap();
        let b_blob_rel = pulled_img.blob_path.as_deref().unwrap();
        let b_thumb_rel = pulled_img.thumb_path.as_deref().unwrap();
        assert!(dev_b.media.resolve_rel_path(b_blob_rel).unwrap().exists());
        assert!(dev_b.media.resolve_rel_path(b_thumb_rel).unwrap().exists());
        let thumb_img =
            image::load_from_memory(&dev_b.media.read_rel_bytes(b_thumb_rel).unwrap()).unwrap();
        assert_eq!((thumb_img.width(), thumb_img.height()), (480, 320));

        // Repeat sync on Device B should be a no-op
        let status_b2 = sync_now(&dev_b).unwrap();
        assert_eq!(status_b2.uploaded_count, 0);
        assert_eq!(status_b2.downloaded_count, 0);

        // Device A soft-deletes the image clip and syncs -> Device B pulls tombstone and hides it
        assert!(dev_a.db.delete_item(&img_clip.id).unwrap());
        let status_a_del = sync_now(&dev_a).unwrap();
        assert_eq!(status_a_del.uploaded_count, 1);

        let status_b_del = sync_now(&dev_b).unwrap();
        assert_eq!(status_b_del.deleted_count, 1);
        assert!(dev_b.db.get_item(&img_clip.id).unwrap().is_none());
        let (items_after_del, total_after_del) =
            dev_b.db.query_items(&QueryParams::default()).unwrap();
        assert_eq!(total_after_del, 1);
        assert_eq!(items_after_del[0].id, text_clip.id);
        assert!(!dev_b.media.resolve_rel_path(b_blob_rel).unwrap().exists());
        assert!(!dev_b.media.resolve_rel_path(b_thumb_rel).unwrap().exists());
    }

    #[test]
    fn end_to_end_sync_with_e2e_encryption_never_exposes_plaintext_on_s3() {
        let server = MockS3Server::start("AKIA_TEST", "e2e-bucket");
        let secret_text = "TopSecretClipboardPayload_987654";
        let secret_board = "ConfidentialPinboardName";

        let dir_a = tempdir().unwrap();
        let dev_a =
            EngineState::open(dir_a.path().to_path_buf(), Arc::new(AtomicU64::new(1))).unwrap();
        configure_device(
            &dev_a,
            &server.endpoint,
            "e2e-bucket",
            true,
            Some("master-e2e-passphrase"),
        );

        let dir_b = tempdir().unwrap();
        let dev_b =
            EngineState::open(dir_b.path().to_path_buf(), Arc::new(AtomicU64::new(1))).unwrap();
        configure_device(
            &dev_b,
            &server.endpoint,
            "e2e-bucket",
            true,
            Some("master-e2e-passphrase"),
        );

        let board = dev_a.db.create_pinboard(secret_board, None).unwrap();
        let text_clip = dev_a
            .ingest_input(IngestClipInput {
                text: Some(secret_text.to_owned()),
                ..IngestClipInput::default()
            })
            .unwrap()
            .unwrap();
        dev_a.db.assign_pinboard(&text_clip.id, &board.id).unwrap();
        let png = make_png_bytes(640, 480);
        let img_clip = dev_a
            .ingest_input(IngestClipInput {
                image_bytes: Some(png),
                ..IngestClipInput::default()
            })
            .unwrap()
            .unwrap();

        let push_status = sync_now(&dev_a).unwrap();
        assert_eq!(push_status.uploaded_count, 4);

        // Verify mock S3 store contains ONLY APST encrypted envelopes and zero plaintext
        {
            let guard = server.store.lock().unwrap();
            assert_eq!(guard.objects.len(), 4);
            for (k, obj) in &guard.objects {
                assert!(
                    crypto::is_encrypted_envelope(&obj.body),
                    "object {k} is not encrypted with APST envelope!"
                );
                let lossy = String::from_utf8_lossy(&obj.body);
                assert!(!lossy.contains(secret_text), "plaintext text leaked in {k}");
                assert!(
                    !lossy.contains(secret_board),
                    "plaintext board leaked in {k}"
                );
                assert!(!obj.body.starts_with(b"\x89PNG"), "raw PNG leaked in {k}");
            }
        }

        // Wrong passphrase on Device C must fail cleanly without corrupting local state
        let dir_c = tempdir().unwrap();
        let dev_c =
            EngineState::open(dir_c.path().to_path_buf(), Arc::new(AtomicU64::new(1))).unwrap();
        configure_device(
            &dev_c,
            &server.endpoint,
            "e2e-bucket",
            true,
            Some("wrong-passphrase"),
        );
        let err = sync_now(&dev_c).unwrap_err();
        assert!(err.contains("decryption failed"), "unexpected error: {err}");
        assert_eq!(
            dev_c.sync_status.lock().unwrap().state,
            "error",
            "expected error status after failed decrypt"
        );

        // Correct passphrase on Device B reconstructs everything cleanly
        let pull_status = sync_now(&dev_b).unwrap();
        assert_eq!(pull_status.downloaded_count, 3);
        let pulled_text = dev_b.db.get_item(&text_clip.id).unwrap().unwrap();
        assert_eq!(pulled_text.plain_text.as_deref(), Some(secret_text));
        assert_eq!(pulled_text.pinboard_ids, vec![board.id.clone()]);
        let pulled_img = dev_b.db.get_item(&img_clip.id).unwrap().unwrap();
        assert!(
            dev_b
                .media
                .resolve_rel_path(pulled_img.thumb_path.as_deref().unwrap())
                .unwrap()
                .exists()
        );

        // Soft delete propagates under E2EE as well
        assert!(dev_a.db.delete_item(&text_clip.id).unwrap());
        sync_now(&dev_a).unwrap();
        let del_status = sync_now(&dev_b).unwrap();
        assert_eq!(del_status.deleted_count, 1);
        assert!(dev_b.db.get_item(&text_clip.id).unwrap().is_none());
    }

    #[test]
    fn sync_guard_blocks_concurrent_sync() {
        let dir = tempdir().unwrap();
        let state =
            EngineState::open(dir.path().to_path_buf(), Arc::new(AtomicU64::new(1))).unwrap();
        state.sync_in_progress.store(true, Ordering::SeqCst);
        let err = sync_now(&state).unwrap_err();
        assert!(err.contains("already in progress"));
        state.sync_in_progress.store(false, Ordering::SeqCst);
    }

    #[test]
    fn s3_client_crud_head_and_delete_against_mock_server() {
        let server = MockS3Server::start("AKIA_TEST", "crud-bucket");
        let cfg = S3Config {
            enabled: true,
            endpoint: server.endpoint.clone(),
            region: "us-east-1".to_owned(),
            bucket: "crud-bucket".to_owned(),
            prefix: "apaste/".to_owned(),
            access_key_id: "AKIA_TEST".to_owned(),
            force_path_style: true,
            ..S3Config::default()
        };
        let client = S3Client::from_config(&cfg, "SECRET_TEST_KEY").unwrap();

        assert!(!client.head_object("apaste/hello.txt").unwrap());
        assert_eq!(client.get_object("apaste/hello.txt").unwrap(), None);

        client
            .put_object("apaste/hello.txt", b"hello s3", "text/plain")
            .unwrap();
        assert!(client.head_object("apaste/hello.txt").unwrap());
        assert_eq!(
            client.get_object("apaste/hello.txt").unwrap().as_deref(),
            Some(b"hello s3".as_slice())
        );

        let listed = client.list_objects_v2("apaste/").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].key, "apaste/hello.txt");

        client.delete_object("apaste/hello.txt").unwrap();
        assert!(!client.head_object("apaste/hello.txt").unwrap());
        assert!(client.list_objects_v2("apaste/").unwrap().is_empty());
    }
}
