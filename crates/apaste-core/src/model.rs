use serde::{Deserialize, Serialize};
use std::fmt;

/// Canonical clip content categories persisted in SQLite (`clip_items.item_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipType {
    Text,
    Link,
    Image,
    File,
    Color,
    Code,
    RichText,
}

impl ClipType {
    pub fn as_str(self) -> &'static str {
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

    pub fn parse_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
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

/// Optional structured metadata stored as JSON in `clip_items.metadata_json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_paths: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub char_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_count: Option<u64>,
}

/// Full clip item persisted in SQLite and synced to S3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipItem {
    pub id: String,
    pub content_hash: String,
    pub item_type: ClipType,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rich_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb_path: Option<String>,
    #[serde(default)]
    pub metadata: ClipMetadata,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_app_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_app_icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_accent: Option<String>,
    #[serde(default)]
    pub is_pinned: bool,
    #[serde(default)]
    pub is_masked: bool,
    #[serde(default = "default_use_count")]
    pub use_count: u64,
    pub created_at: i64,
    #[serde(default)]
    pub captured_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    pub pinboard_ids: Vec<String>,
}

fn default_use_count() -> u64 {
    1
}

/// User-defined Pinboard tab grouping clips.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pinboard {
    pub id: String,
    pub name: String,
    pub color: String,
    pub sort_order: i64,
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    pub item_count: u64,
}

/// Privacy blacklist entry for skipping clipboard captures from sensitive apps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgnoredApp {
    pub app_id: String,
    pub app_name: String,
    pub created_at: i64,
}

/// Theme preference persisted in `app_settings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }
}

/// Update release channel preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Beta,
}

impl UpdateChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "beta" => Self::Beta,
            _ => Self::Stable,
        }
    }
}

/// Multi-display drawer placement strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    #[default]
    ActiveWindow,
    Cursor,
    Primary,
}

impl DisplayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ActiveWindow => "active_window",
            Self::Cursor => "cursor",
            Self::Primary => "primary",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cursor" => Self::Cursor,
            "primary" => Self::Primary,
            _ => Self::ActiveWindow,
        }
    }
}

/// Persisted application settings (`app_settings` key `"app_settings"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub hotkey: String,
    pub stack_hotkey: String,
    pub direct_paste: bool,
    pub plain_text_default: bool,
    pub retention_days: u32,
    pub max_items: u32,
    pub theme: String,
    pub launch_at_login: bool,
    pub update_channel: String,
    /// Check for updates in the background and download them for installation on quit.
    pub auto_update: bool,
    pub sound_effects: bool,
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
            theme: ThemePreference::System.as_str().to_owned(),
            launch_at_login: false,
            update_channel: UpdateChannel::Stable.as_str().to_owned(),
            auto_update: true,
            sound_effects: true,
            display_mode: DisplayMode::ActiveWindow.as_str().to_owned(),
        }
    }
}

impl AppSettings {
    pub fn normalized(mut self) -> Self {
        self.theme = ThemePreference::from_str_lossy(&self.theme)
            .as_str()
            .to_owned();
        self.update_channel = UpdateChannel::from_str_lossy(&self.update_channel)
            .as_str()
            .to_owned();
        self.display_mode = DisplayMode::from_str_lossy(&self.display_mode)
            .as_str()
            .to_owned();
        self
    }

    pub fn theme_pref(&self) -> ThemePreference {
        ThemePreference::from_str_lossy(&self.theme)
    }

    pub fn update_channel_pref(&self) -> UpdateChannel {
        UpdateChannel::from_str_lossy(&self.update_channel)
    }

    pub fn display_mode_pref(&self) -> DisplayMode {
        DisplayMode::from_str_lossy(&self.display_mode)
    }
}

/// Query filter and pagination parameters for `CoreEngine::query_items`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryParams {
    pub search: Option<String>,
    pub item_type: Option<String>,
    pub pinboard_id: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

/// Paginated query result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryResult {
    pub items: Vec<ClipItem>,
    pub total: u64,
}

/// Snapshot of Paste Stack state for UI consumption.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasteStackState {
    pub enabled: bool,
    pub item_ids: Vec<String>,
    pub items: Vec<ClipItem>,
}

/// Source application metadata captured alongside a clipboard snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAppInfo {
    pub app_id: Option<String>,
    pub app_name: Option<String>,
    pub app_icon_path: Option<String>,
}

/// Raw OS clipboard capture payload passed into `CoreEngine::ingest_snapshot`.
#[derive(Debug, Clone, Default)]
pub struct ClipboardSnapshot {
    pub plain_text: Option<String>,
    pub html: Option<String>,
    pub image_bytes: Option<Vec<u8>>,
    pub file_paths: Vec<String>,
    pub source_app: SourceAppInfo,
    pub is_concealed: bool,
}

/// S3 cloud sync configuration (secrets stored separately in OS keyring / 0600 file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct S3Config {
    pub enabled: bool,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key_id: String,
    pub force_path_style: bool,
    pub auto_sync_interval_mins: u32,
    pub sync_on_capture: bool,
    pub sync_images: bool,
    pub max_blob_mb: u32,
    pub encryption_enabled: bool,
    #[serde(default)]
    pub has_secret_key: bool,
    #[serde(default)]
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

impl S3Config {
    /// Normalize key prefix to either `""` or a string ending with `'/'` without leading `'/'`.
    pub fn normalized_prefix(&self) -> String {
        let trimmed = self.prefix.trim().trim_start_matches('/');
        if trimmed.is_empty() {
            String::new()
        } else if trimmed.ends_with('/') {
            trimmed.to_owned()
        } else {
            format!("{trimmed}/")
        }
    }
}

/// Last known sync execution status persisted in `sync_meta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncStatus {
    pub state: String,
    pub last_synced_at: Option<i64>,
    pub uploaded_count: u64,
    pub downloaded_count: u64,
    pub deleted_count: u64,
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

/// Result returned by S3 connection test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncTestResult {
    pub ok: bool,
    pub message: String,
    pub latency_ms: u64,
}

/// Current Unix timestamp in milliseconds.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_settings_and_s3_prefix() {
        let settings = AppSettings {
            theme: "DARK".to_owned(),
            update_channel: "unknown".to_owned(),
            display_mode: "Cursor".to_owned(),
            ..AppSettings::default()
        }
        .normalized();
        assert_eq!(settings.theme, "dark");
        assert_eq!(settings.update_channel, "stable");
        assert_eq!(settings.display_mode, "cursor");

        let cfg = |prefix: &str| S3Config {
            prefix: prefix.to_owned(),
            ..S3Config::default()
        };
        assert_eq!(cfg("").normalized_prefix(), "");
        assert_eq!(cfg("///").normalized_prefix(), "");
        assert_eq!(cfg("/apaste").normalized_prefix(), "apaste/");
        assert_eq!(cfg("apaste/clips/").normalized_prefix(), "apaste/clips/");
    }

    #[test]
    fn parses_clip_type_aliases() {
        assert_eq!(ClipType::parse_lossy("URL"), Some(ClipType::Link));
        assert_eq!(ClipType::parse_lossy("files"), Some(ClipType::File));
        assert_eq!(ClipType::parse_lossy("rich-text"), Some(ClipType::RichText));
        assert_eq!(ClipType::parse_lossy("unknown"), None);
    }
}
