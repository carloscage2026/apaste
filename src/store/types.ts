/** Semantic content category of a captured clipboard entry. */
export type ClipType =
  | "text"
  | "link"
  | "image"
  | "file"
  | "color"
  | "code"
  | "rich_text";

/** Filter value for clip type selection in the drawer header. */
export type ClipTypeFilter = ClipType | "all";

/** Supported UI theme preferences persisted in {@link AppSettings}. */
export type ThemePreference = "system" | "light" | "dark";

/** Supported auto-updater release channels persisted in {@link AppSettings}. */
export type UpdateChannel = "stable" | "beta";

/** Outcome status returned by copy/paste operations. */
export type PasteStatus = "pasted" | "copied_only" | "failed";

/** Lifecycle status for application update checks and downloads. */
export type UpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "downloading"
  | "ready"
  | "upToDate"
  | "error";

/** Type-specific metadata attached to a {@link ClipItem}. */
export interface ClipMetadata {
  width: number | null;
  height: number | null;
  byte_size: number | null;
  file_paths: string[] | null;
  color_hex: string | null;
  domain: string | null;
  language: string | null;
  char_count: number | null;
  line_count: number | null;
}

/** A persisted clipboard history record returned by the native engine. */
export interface ClipItem {
  id: string;
  content_hash: string;
  item_type: ClipType;
  title: string;
  custom_title: string | null;
  plain_text: string | null;
  rich_content: string | null;
  blob_path: string | null;
  thumb_path: string | null;
  metadata: ClipMetadata;
  source_app_id: string | null;
  source_app_name: string | null;
  source_app_icon: string | null;
  source_accent: string | null;
  is_pinned: boolean;
  use_count: number;
  created_at: number;
  captured_at: number;
  updated_at: number;
  last_used_at: number | null;
  deleted_at: number | null;
  pinboard_ids: string[];
}

/** A user-defined pinboard for organizing clips. */
export interface Pinboard {
  id: string;
  name: string;
  color: string;
  sort_order: number;
  created_at: number;
  item_count: number;
}

/** Snapshot of the Paste Stack FIFO queue and collection mode. */
export interface PasteStackState {
  enabled: boolean;
  items: ClipItem[];
}

/** An application excluded from clipboard history capture. */
export interface IgnoredApp {
  app_id: string;
  app_name: string;
  created_at: number;
}

/** Multi-display placement strategy for opening the drawer and settings window. */
export type DisplayMode = "active_window" | "cursor" | "primary";

/** 2D rectangle reported by the native OS backend. */
export interface NativeRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 2D screen coordinate reported by the native OS backend. */
export interface NativePoint {
  x: number;
  y: number;
}

/** OS-reported monitor hint used to match against `nsh/desktop`'s `displays()`. */
export interface NativeDisplayHint {
  name: string | null;
  primary: boolean;
  bounds: NativeRect | null;
  physical_bounds: NativeRect | null;
  scale_factor: number | null;
  point: NativePoint | null;
  physical_point: NativePoint | null;
}

/** Active display context captured right before opening a window. */
export interface ActiveDisplayContext {
  foreground_window: NativeDisplayHint | null;
  cursor: NativeDisplayHint | null;
}

/** Persistent user preferences stored by the native engine. */
export interface AppSettings {
  hotkey: string;
  stack_hotkey: string;
  direct_paste: boolean;
  plain_text_default: boolean;
  retention_days: number;
  max_items: number;
  theme: ThemePreference;
  launch_at_login: boolean;
  update_channel: UpdateChannel;
  sound_effects: boolean;
  display_mode: DisplayMode;
}

/** Filter and pagination parameters sent to `APasteEngine.queryItems`. */
export interface QueryParams {
  search?: string | null;
  item_type?: string | null;
  pinboard_id?: string | null;
  limit?: number | null;
  offset?: number | null;
}

/** Paginated clipboard history query response including engine revision. */
export interface QueryResult {
  items: ClipItem[];
  total: number;
  revision: number;
}

/** Outcome of a copy or Direct Paste action. */
export interface PasteResult {
  status: PasteStatus;
  message: string | null;
  needs_accessibility: boolean;
}

/** Platform capability and OS permission status for Direct Paste. */
export interface PermissionStatus {
  platform: string;
  accessibility_granted: boolean;
  direct_paste_supported: boolean;
}

/** Runtime details returned by `APasteEngine.init`. */
export interface InitInfo {
  data_dir: string;
  revision: number;
  platform: string;
  accessibility_granted: boolean;
  direct_paste_supported: boolean;
}

/** Response returned by `APasteEngine.pasteNextFromStack`. */
export interface StackPasteResponse {
  paste_result: PasteResult;
  pasted_item: ClipItem | null;
  stack_state: PasteStackState;
}

/** Reactive updater state exposed to the Settings Updates panel. */
export interface UpdateState {
  status: UpdateStatus;
  version: string | null;
  notes: string | null;
  progress: number | null;
  error: string | null;
  canInstall?: boolean;
  url?: string | null;
}

/** Non-secret S3-compatible sync configuration persisted by the native engine. */
export interface S3Config {
  enabled: boolean;
  endpoint: string;
  region: string;
  bucket: string;
  prefix: string;
  access_key_id: string;
  force_path_style: boolean;
  auto_sync_interval_mins: number;
  sync_on_capture: boolean;
  sync_images: boolean;
  max_blob_mb: number;
  encryption_enabled: boolean;
  has_secret_key: boolean;
  has_passphrase: boolean;
}

/** Input payload accepted by `APasteEngine.saveS3Config` and `testS3Connection`. */
export interface SaveS3ConfigInput {
  enabled: boolean;
  endpoint: string;
  region: string;
  bucket: string;
  prefix: string;
  access_key_id: string;
  force_path_style: boolean;
  auto_sync_interval_mins: number;
  sync_on_capture: boolean;
  sync_images: boolean;
  max_blob_mb: number;
  encryption_enabled: boolean;
  secret_access_key?: string | null;
  clear_secret_key?: boolean | null;
  encryption_passphrase?: string | null;
  clear_passphrase?: boolean | null;
}

/** Outcome returned by `APasteEngine.testS3Connection`. */
export interface S3TestResult {
  ok: boolean;
  latency_ms: number;
  message: string;
}

/** Lifecycle status for S3 remote synchronization. */
export type SyncState = "idle" | "syncing" | "success" | "error";

/** Current state and summary metrics of S3 synchronization. */
export interface SyncStatus {
  state: SyncState;
  last_synced_at: number | null;
  uploaded_count: number;
  downloaded_count: number;
  deleted_count: number;
  last_error: string | null;
}

/** OS global shortcut registration health for Drawer and Paste Stack hotkeys. */
export interface ShortcutRegistrationStatus {
  hotkeyOk: boolean;
  stackHotkeyOk: boolean;
}

/** Hardware key transition captured by the native OS keyboard hook while recording a shortcut. */
export interface CapturedNativeKeyEvent {
  kind: "keyDown" | "keyUp";
  code: string;
  key: string;
  repeat: boolean;
  modifiers: {
    control: boolean;
    alt: boolean;
    shift: boolean;
    platform: boolean;
    altGraph: boolean;
  };
}
