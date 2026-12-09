//! Shared data models and JSON transfer types for aPaste.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Semantic content category of a captured clipboard entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipType {
    /// Plain unformatted text.
    Text,
    /// Single-line HTTP/HTTPS URL.
    Link,
    /// Raster image stored in the content-addressed media store.
    Image,
    /// One or more filesystem paths.
    File,
    /// Color literal (`#RGB`, `#RRGGBB`, `rgb(...)`, `hsl(...)`, etc.).
    Color,
    /// Source code or structured configuration snippet.
    Code,
    /// Rich HTML payload paired with a plain-text fallback.
    RichText,
}

impl ClipType {
    /// Stable lowercase snake_case representation stored in SQLite and JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Link => "link",
            Self::Image => "image",
            Self::File => "file",
            Self::Color => "color",
            Self::Code => "code",
            Self::RichText => "rich_text",
        }
    }

    /// Parses a clip type string (case-insensitive, supports `rich_text` / `richtext`).
    #[must_use]
    pub fn from_str_lossy(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "text" => Some(Self::Text),
            "link" | "url" => Some(Self::Link),
            "image" => Some(Self::Image),
            "file" | "files" => Some(Self::File),
            "color" => Some(Self::Color),
            "code" => Some(Self::Code),
            "rich_text" | "richtext" | "rich-text" | "html" => Some(Self::RichText),
            _ => None,
        }
    }
}

impl fmt::Display for ClipType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Optional type-specific metadata attached to a [`ClipItem`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipMetadata {
    /// Pixel width for image items.
    pub width: Option<u32>,
    /// Pixel height for image items.
    pub height: Option<u32>,
    /// Payload size in bytes (UTF-8 length for text, file size for images).
    pub byte_size: Option<u64>,
    /// File paths for file-list clipboard items.
    pub file_paths: Option<Vec<String>>,
    /// Normalized `#RRGGBB` uppercase color hex string for color items.
    pub color_hex: Option<String>,
    /// Extracted host/domain for link items.
    pub domain: Option<String>,
    /// Estimated programming/markup language for code items.
    pub language: Option<String>,
    /// Character count for text-bearing items.
    pub char_count: Option<u64>,
    /// Line count for text-bearing items.
    pub line_count: Option<u64>,
}

/// A persisted clipboard history record returned to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipItem {
    /// Unique UUID v7 identifier.
    pub id: String,
    /// SHA-256 content hash used for deduplication.
    pub content_hash: String,
    /// Detected content category.
    pub item_type: ClipType,
    /// Concise display title shown in card headers and previews.
    pub title: String,
    /// User-assigned custom name, if explicitly renamed (`None` when using auto-generated title).
    #[serde(default)]
    pub custom_title: Option<String>,
    /// Plain-text representation (or newline-joined paths for file items).
    pub plain_text: Option<String>,
    /// Optional HTML payload for rich text / formatted snippets.
    pub rich_content: Option<String>,
    /// Relative path inside `<data_dir>` to the original media blob.
    pub blob_path: Option<String>,
    /// Relative path inside `<data_dir>` to the `<= 480px` thumbnail image.
    pub thumb_path: Option<String>,
    /// Structured metadata for rendering cards and previews.
    pub metadata: ClipMetadata,
    /// Source application bundle ID (macOS) or process/executable name (Windows/Linux).
    pub source_app_id: Option<String>,
    /// Human-readable source application name.
    pub source_app_name: Option<String>,
    /// Relative path inside `<data_dir>` to the cached source app icon PNG.
    pub source_app_icon: Option<String>,
    /// Hex accent color associated with the source application (data color).
    pub source_accent: Option<String>,
    /// Whether this item is pinned against automatic eviction.
    pub is_pinned: bool,
    /// Number of times this item was captured or pasted.
    pub use_count: u64,
    /// Creation timestamp in Unix milliseconds.
    pub created_at: i64,
    /// Last capture/re-capture timestamp in Unix milliseconds (used for chronological ordering).
    #[serde(default)]
    pub captured_at: i64,
    /// Last modification/re-capture timestamp in Unix milliseconds.
    pub updated_at: i64,
    /// Last paste/copy timestamp in Unix milliseconds.
    pub last_used_at: Option<i64>,
    /// Soft-delete timestamp in Unix milliseconds, if any.
    pub deleted_at: Option<i64>,
    /// Pinboard IDs containing this item.
    pub pinboard_ids: Vec<String>,
}

/// A user-defined category board for organizing pinned clips.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pinboard {
    /// Unique UUID v7 identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Hex accent color (`#RRGGBB`).
    pub color: String,
    /// Display ordering index.
    pub sort_order: i64,
    /// Creation timestamp in Unix milliseconds.
    pub created_at: i64,
    /// Last modification timestamp in Unix milliseconds.
    #[serde(default)]
    pub updated_at: i64,
    /// Soft-delete timestamp in Unix milliseconds, if any.
    #[serde(default)]
    pub deleted_at: Option<i64>,
    /// Number of active clips assigned to this pinboard.
    #[serde(default)]
    pub item_count: u64,
}

/// Snapshot of the Paste Stack FIFO queue and active mode.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasteStackState {
    /// Whether newly captured clips automatically append to the stack.
    pub enabled: bool,
    /// Ordered FIFO items currently queued in the stack.
    pub items: Vec<ClipItem>,
}

/// An ignored application entry excluded from clipboard capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgnoredApp {
    /// Bundle identifier, process name, or executable name.
    pub app_id: String,
    /// Human-readable application name.
    pub app_name: String,
    /// Creation timestamp in Unix milliseconds.
    pub created_at: i64,
}

/// Persistent user configuration for aPaste.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Global shortcut for toggling the clipboard drawer.
    #[serde(alias = "hotkey")]
    pub hotkey: String,
    /// Global shortcut for toggling Paste Stack collection mode.
    #[serde(alias = "stackHotkey")]
    pub stack_hotkey: String,
    /// Whether selecting an item automatically injects paste (`Ctrl+V` / `Cmd+V`).
    #[serde(alias = "directPaste")]
    pub direct_paste: bool,
    /// Whether pasting strips rich formatting by default.
    #[serde(alias = "plainTextDefault")]
    pub plain_text_default: bool,
    /// Maximum age in days for unpinned history items (`0` disables age pruning).
    #[serde(alias = "retentionDays")]
    pub retention_days: u32,
    /// Maximum number of unpinned history items (`0` disables count pruning).
    #[serde(alias = "maxItems")]
    pub max_items: u32,
    /// UI theme preference: `"system"`, `"light"`, or `"dark"`.
    pub theme: String,
    /// Whether the app should launch automatically on user login.
    #[serde(alias = "launchAtLogin")]
    pub launch_at_login: bool,
    /// Auto-updater release channel: `"stable"` or `"beta"`.
    #[serde(alias = "updateChannel")]
    pub update_channel: String,
    /// Whether subtle UI sound effects are enabled.
    #[serde(alias = "soundEffects")]
    pub sound_effects: bool,
    /// Multi-display placement strategy: `"active_window"`, `"cursor"`, or `"primary"`.
    #[serde(alias = "displayMode")]
    pub display_mode: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        let (hotkey, stack_hotkey) = if cfg!(target_os = "macos") {
            ("Cmd+Shift+V".to_owned(), "Cmd+Shift+S".to_owned())
        } else {
            ("Alt+Shift+V".to_owned(), "Ctrl+Shift+S".to_owned())
        };
        Self {
            hotkey,
            stack_hotkey,
            direct_paste: true,
            plain_text_default: false,
            retention_days: 30,
            max_items: 500,
            theme: "system".to_owned(),
            launch_at_login: false,
            update_channel: "stable".to_owned(),
            sound_effects: true,
            display_mode: "active_window".to_owned(),
        }
    }
}

/// 2D rectangle in screen coordinates (logical points or physical pixels).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeRect {
    /// Left X coordinate.
    pub x: f64,
    /// Top Y coordinate.
    pub y: f64,
    /// Rectangle width.
    pub width: f64,
    /// Rectangle height.
    pub height: f64,
}

/// 2D point in screen coordinates (logical points or physical pixels).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativePoint {
    /// Horizontal X coordinate.
    pub x: f64,
    /// Vertical Y coordinate.
    pub y: f64,
}

/// OS-reported monitor hint used to match an active display against `nsh/desktop`'s `displays()`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeDisplayHint {
    /// OS display/device name if available (e.g. `\\.\DISPLAY2` on Windows).
    pub name: Option<String>,
    /// Whether the OS marks this monitor as the primary display.
    pub primary: bool,
    /// Monitor bounds in logical points (primary top-left origin, y growing down), when known.
    pub bounds: Option<NativeRect>,
    /// Raw physical pixel bounds (Windows `rcMonitor`), for exact mixed-DPI matching.
    pub physical_bounds: Option<NativeRect>,
    /// Effective display scale factor (device pixels per logical point), when known.
    pub scale_factor: Option<f64>,
    /// Reference point in logical screen coordinates (e.g. cursor or window center).
    pub point: Option<NativePoint>,
    /// Reference point in physical pixels (Windows cursor or window center).
    pub physical_point: Option<NativePoint>,
}

/// Active display context captured immediately before opening a window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActiveDisplayContext {
    /// Monitor hosting the active foreground window (excluding desktop shell and own process).
    pub foreground_window: Option<NativeDisplayHint>,
    /// Monitor currently hosting the mouse cursor.
    pub cursor: Option<NativeDisplayHint>,
}

/// Filter and pagination parameters for querying clipboard history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QueryParams {
    /// Optional search query matched via FTS5 + short-term fallback.
    pub search: Option<String>,
    /// Optional clip type filter (`"text"`, `"link"`, `"image"`, `"file"`, `"color"`, `"code"`, `"rich_text"`).
    #[serde(alias = "itemType")]
    pub item_type: Option<String>,
    /// Optional pinboard ID filter.
    #[serde(alias = "pinboardId")]
    pub pinboard_id: Option<String>,
    /// Maximum number of rows to return (default `100`).
    pub limit: Option<u32>,
    /// Offset for pagination (default `0`).
    pub offset: Option<u32>,
}

/// Paginated history query response including the engine mutation revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryResult {
    /// Matching clipboard items sorted most-recent first.
    pub items: Vec<ClipItem>,
    /// Total count matching the filter before pagination.
    pub total: u64,
    /// Current engine state revision counter.
    pub revision: u64,
}

/// Outcome of a copy/direct-paste action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasteResult {
    /// `"pasted"`, `"copied_only"`, or `"failed"`.
    pub status: String,
    /// Optional explanatory message (e.g. why direct paste fell back).
    pub message: Option<String>,
    /// True on macOS when Accessibility permission is required for key injection.
    pub needs_accessibility: bool,
}

/// Platform capabilities and permission state for Direct Paste.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionStatus {
    /// Host platform identifier (`"windows"`, `"macos"`, `"linux"`, etc.).
    pub platform: String,
    /// Whether required OS permission (e.g. macOS Accessibility) is granted.
    pub accessibility_granted: bool,
    /// Whether Direct Paste keystroke injection is currently usable.
    pub direct_paste_supported: bool,
}

/// Payload accepted by `APasteEngine::ingest_clip` for deterministic tests and automation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IngestClipInput {
    /// Plain text content.
    #[serde(alias = "plainText", alias = "plain_text")]
    pub text: Option<String>,
    /// HTML content for rich text clips.
    #[serde(alias = "richContent", alias = "rich_content")]
    pub html: Option<String>,
    /// Base64-encoded PNG/JPEG/WebP image bytes.
    #[serde(alias = "imageBase64")]
    pub image_base64: Option<String>,
    /// Raw encoded image bytes (alternative to `image_base64`).
    #[serde(alias = "imageBytes")]
    pub image_bytes: Option<Vec<u8>>,
    /// File system paths for file clips.
    #[serde(alias = "filePaths")]
    pub file_paths: Option<Vec<String>>,
    /// Source application bundle ID / process name.
    #[serde(alias = "sourceAppId")]
    pub source_app_id: Option<String>,
    /// Source application human-readable name.
    #[serde(alias = "sourceAppName")]
    pub source_app_name: Option<String>,
    /// Optional relative icon path.
    #[serde(alias = "sourceAppIcon")]
    pub source_app_icon: Option<String>,
    /// Optional explicit accent hex color.
    #[serde(alias = "sourceAccent")]
    pub source_accent: Option<String>,
    /// Simulates a concealed/transient clipboard payload (skipped by privacy filter).
    #[serde(alias = "isConcealed")]
    pub is_concealed: bool,
    /// Optional initial pin state.
    #[serde(alias = "isPinned")]
    pub is_pinned: bool,
    /// Optional Unix millisecond timestamp override (defaults to current clock).
    #[serde(alias = "createdAt")]
    pub created_at: Option<i64>,
}

/// Internal classified clip record prepared for database insertion/upsert.
#[derive(Debug, Clone)]
pub struct NewClipRecord {
    pub content_hash: String,
    pub item_type: ClipType,
    pub title: String,
    pub plain_text: Option<String>,
    pub rich_content: Option<String>,
    pub blob_path: Option<String>,
    pub thumb_path: Option<String>,
    pub metadata: ClipMetadata,
    pub source_app_id: Option<String>,
    pub source_app_name: Option<String>,
    pub source_app_icon: Option<String>,
    pub source_accent: Option<String>,
    pub is_pinned: bool,
    pub timestamp_ms: i64,
}

/// Non-secret S3-compatible sync configuration returned to the UI and persisted in SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct S3Config {
    /// Whether S3 remote sync is enabled.
    pub enabled: bool,
    /// S3-compatible endpoint URL (e.g. `https://s3.amazonaws.com` or `http://127.0.0.1:9000`).
    pub endpoint: String,
    /// AWS/S3 region identifier (e.g. `"us-east-1"` or `"auto"` for Cloudflare R2).
    pub region: String,
    /// Target S3 bucket name.
    pub bucket: String,
    /// Optional object key prefix (default `"apaste/"`).
    pub prefix: String,
    /// S3 access key ID.
    #[serde(alias = "accessKeyId")]
    pub access_key_id: String,
    /// Use path-style URLs (`endpoint/bucket/key`) rather than virtual-hosted (`bucket.endpoint/key`).
    #[serde(alias = "forcePathStyle")]
    pub force_path_style: bool,
    /// Automatic background sync interval in minutes (`0` = manual only).
    #[serde(alias = "autoSyncIntervalMins")]
    pub auto_sync_interval_mins: u32,
    /// Whether to trigger sync automatically after capturing a new clip.
    #[serde(alias = "syncOnCapture")]
    pub sync_on_capture: bool,
    /// Whether image blobs should be synced to/from S3.
    #[serde(alias = "syncImages")]
    pub sync_images: bool,
    /// Maximum media blob size in MiB allowed for upload (`0` = unlimited).
    #[serde(alias = "maxBlobMb")]
    pub max_blob_mb: u32,
    /// Whether end-to-end AES-256-GCM encryption is enabled for remote payloads.
    #[serde(alias = "encryptionEnabled")]
    pub encryption_enabled: bool,
    /// Read-only indicator showing whether a secret access key is stored securely.
    #[serde(alias = "hasSecretKey")]
    pub has_secret_key: bool,
    /// Read-only indicator showing whether an E2E encryption passphrase is stored securely.
    #[serde(alias = "hasPassphrase")]
    pub has_passphrase: bool,
}

impl Default for S3Config {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: String::new(),
            region: "us-east-1".to_owned(),
            bucket: String::new(),
            prefix: "apaste/".to_owned(),
            access_key_id: String::new(),
            force_path_style: true,
            auto_sync_interval_mins: 0,
            sync_on_capture: false,
            sync_images: true,
            max_blob_mb: 10,
            encryption_enabled: false,
            has_secret_key: false,
            has_passphrase: false,
        }
    }
}

/// Input payload accepted by `APasteEngine::save_s3_config` and `test_s3_connection`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveS3ConfigInput {
    pub enabled: bool,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    #[serde(alias = "accessKeyId")]
    pub access_key_id: String,
    #[serde(alias = "forcePathStyle")]
    pub force_path_style: bool,
    #[serde(alias = "autoSyncIntervalMins")]
    pub auto_sync_interval_mins: u32,
    #[serde(alias = "syncOnCapture")]
    pub sync_on_capture: bool,
    #[serde(alias = "syncImages")]
    pub sync_images: bool,
    #[serde(alias = "maxBlobMb")]
    pub max_blob_mb: u32,
    #[serde(alias = "encryptionEnabled")]
    pub encryption_enabled: bool,
    #[serde(alias = "secretAccessKey")]
    pub secret_access_key: Option<String>,
    #[serde(alias = "clearSecretKey")]
    pub clear_secret_key: Option<bool>,
    #[serde(alias = "encryptionPassphrase")]
    pub encryption_passphrase: Option<String>,
    #[serde(alias = "clearPassphrase")]
    pub clear_passphrase: Option<bool>,
}

impl Default for SaveS3ConfigInput {
    fn default() -> Self {
        let base = S3Config::default();
        Self {
            enabled: base.enabled,
            endpoint: base.endpoint,
            region: base.region,
            bucket: base.bucket,
            prefix: base.prefix,
            access_key_id: base.access_key_id,
            force_path_style: base.force_path_style,
            auto_sync_interval_mins: base.auto_sync_interval_mins,
            sync_on_capture: base.sync_on_capture,
            sync_images: base.sync_images,
            max_blob_mb: base.max_blob_mb,
            encryption_enabled: base.encryption_enabled,
            secret_access_key: None,
            clear_secret_key: None,
            encryption_passphrase: None,
            clear_passphrase: None,
        }
    }
}

impl fmt::Debug for SaveS3ConfigInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaveS3ConfigInput")
            .field("enabled", &self.enabled)
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("access_key_id", &self.access_key_id)
            .field("force_path_style", &self.force_path_style)
            .field("auto_sync_interval_mins", &self.auto_sync_interval_mins)
            .field("sync_on_capture", &self.sync_on_capture)
            .field("sync_images", &self.sync_images)
            .field("max_blob_mb", &self.max_blob_mb)
            .field("encryption_enabled", &self.encryption_enabled)
            .field(
                "secret_access_key",
                &self.secret_access_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("clear_secret_key", &self.clear_secret_key)
            .field(
                "encryption_passphrase",
                &self.encryption_passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .field("clear_passphrase", &self.clear_passphrase)
            .finish()
    }
}

impl SaveS3ConfigInput {
    /// Converts this input DTO into an [`S3Config`] (without secret fields).
    #[must_use]
    pub fn to_s3_config(&self) -> S3Config {
        S3Config {
            enabled: self.enabled,
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            bucket: self.bucket.clone(),
            prefix: self.prefix.clone(),
            access_key_id: self.access_key_id.clone(),
            force_path_style: self.force_path_style,
            auto_sync_interval_mins: self.auto_sync_interval_mins,
            sync_on_capture: self.sync_on_capture,
            sync_images: self.sync_images,
            max_blob_mb: self.max_blob_mb,
            encryption_enabled: self.encryption_enabled,
            has_secret_key: false,
            has_passphrase: false,
        }
    }
}

/// Outcome of `APasteEngine::test_s3_connection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3TestResult {
    /// Whether the S3 endpoint and credentials passed verification.
    pub ok: bool,
    /// Round-trip latency in milliseconds.
    pub latency_ms: u64,
    /// Human-readable status or error message.
    pub message: String,
}

/// Current state and summary metrics of S3 synchronization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatus {
    /// Sync lifecycle state: `"idle"`, `"syncing"`, `"success"`, or `"error"`.
    pub state: String,
    /// Unix millisecond timestamp of the last successful sync.
    pub last_synced_at: Option<i64>,
    /// Number of objects uploaded during the last/current sync run.
    pub uploaded_count: u64,
    /// Number of objects downloaded and applied during the last/current sync run.
    pub downloaded_count: u64,
    /// Number of remote tombstones applied locally during the last/current sync run.
    pub deleted_count: u64,
    /// Error message from the most recent failed sync, if any.
    pub last_error: Option<String>,
}

impl Default for SyncStatus {
    fn default() -> Self {
        Self {
            state: "idle".to_owned(),
            last_synced_at: None,
            uploaded_count: 0,
            downloaded_count: 0,
            deleted_count: 0,
            last_error: None,
        }
    }
}
