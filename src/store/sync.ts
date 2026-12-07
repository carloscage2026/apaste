import { signal } from "nsh";
import { APasteEngine } from "apaste-native";
import type {
  S3Config,
  S3TestResult,
  SaveS3ConfigInput,
  SyncState,
  SyncStatus,
} from "./types";
import { isRecord, parseJsonSafe, toErrorMessage } from "./utils";
import {
  refreshClips,
  refreshPinboards,
  reportStoreError,
  syncRevisionIfExpected,
} from "./clipboard";

function createDefaultS3Config(): S3Config {
  return {
    enabled: false,
    endpoint: "",
    region: "us-east-1",
    bucket: "",
    prefix: "apaste/",
    access_key_id: "",
    force_path_style: true,
    auto_sync_interval_mins: 0,
    sync_on_capture: false,
    sync_images: true,
    max_blob_mb: 10,
    encryption_enabled: false,
    has_secret_key: false,
    has_passphrase: false,
  };
}

function createDefaultSyncStatus(): SyncStatus {
  return {
    state: "idle",
    last_synced_at: null,
    uploaded_count: 0,
    downloaded_count: 0,
    deleted_count: 0,
    last_error: null,
  };
}

// Private reactive signals — never exported directly.
const _s3Config = signal<S3Config>(createDefaultS3Config());
const _syncStatus = signal<SyncStatus>(createDefaultSyncStatus());
const _s3TestResult = signal<S3TestResult | null>(null);
const _testingS3 = signal<boolean>(false);
const _syncingS3 = signal<boolean>(false);

function normalizeSyncState(value: unknown): SyncState {
  if (
    value === "idle" ||
    value === "syncing" ||
    value === "success" ||
    value === "error"
  ) {
    return value;
  }
  return "idle";
}

function normalizeS3Config(raw: Partial<S3Config>): S3Config {
  const defaults = createDefaultS3Config();
  const interval =
    typeof raw.auto_sync_interval_mins === "number" &&
    Number.isFinite(raw.auto_sync_interval_mins)
      ? Math.max(0, Math.trunc(raw.auto_sync_interval_mins))
      : defaults.auto_sync_interval_mins;
  const maxBlob =
    typeof raw.max_blob_mb === "number" && Number.isFinite(raw.max_blob_mb)
      ? Math.max(0, Math.trunc(raw.max_blob_mb))
      : defaults.max_blob_mb;

  return {
    enabled: typeof raw.enabled === "boolean" ? raw.enabled : defaults.enabled,
    endpoint: typeof raw.endpoint === "string" ? raw.endpoint : defaults.endpoint,
    region:
      typeof raw.region === "string" && raw.region.trim().length > 0
        ? raw.region
        : defaults.region,
    bucket: typeof raw.bucket === "string" ? raw.bucket : defaults.bucket,
    prefix: typeof raw.prefix === "string" ? raw.prefix : defaults.prefix,
    access_key_id:
      typeof raw.access_key_id === "string"
        ? raw.access_key_id
        : defaults.access_key_id,
    force_path_style:
      typeof raw.force_path_style === "boolean"
        ? raw.force_path_style
        : defaults.force_path_style,
    auto_sync_interval_mins: interval,
    sync_on_capture:
      typeof raw.sync_on_capture === "boolean"
        ? raw.sync_on_capture
        : defaults.sync_on_capture,
    sync_images:
      typeof raw.sync_images === "boolean"
        ? raw.sync_images
        : defaults.sync_images,
    max_blob_mb: maxBlob,
    encryption_enabled:
      typeof raw.encryption_enabled === "boolean"
        ? raw.encryption_enabled
        : defaults.encryption_enabled,
    has_secret_key:
      typeof raw.has_secret_key === "boolean"
        ? raw.has_secret_key
        : defaults.has_secret_key,
    has_passphrase:
      typeof raw.has_passphrase === "boolean"
        ? raw.has_passphrase
        : defaults.has_passphrase,
  };
}

function normalizeSyncStatus(raw: Partial<SyncStatus>): SyncStatus {
  const defaults = createDefaultSyncStatus();
  return {
    state: normalizeSyncState(raw.state),
    last_synced_at:
      typeof raw.last_synced_at === "number" &&
      Number.isFinite(raw.last_synced_at)
        ? raw.last_synced_at
        : null,
    uploaded_count:
      typeof raw.uploaded_count === "number" &&
      Number.isFinite(raw.uploaded_count)
        ? Math.max(0, Math.trunc(raw.uploaded_count))
        : defaults.uploaded_count,
    downloaded_count:
      typeof raw.downloaded_count === "number" &&
      Number.isFinite(raw.downloaded_count)
        ? Math.max(0, Math.trunc(raw.downloaded_count))
        : defaults.downloaded_count,
    deleted_count:
      typeof raw.deleted_count === "number" &&
      Number.isFinite(raw.deleted_count)
        ? Math.max(0, Math.trunc(raw.deleted_count))
        : defaults.deleted_count,
    last_error: typeof raw.last_error === "string" ? raw.last_error : null,
  };
}

function isS3TestResult(value: unknown): value is S3TestResult {
  return (
    isRecord(value) &&
    typeof value.ok === "boolean" &&
    typeof value.latency_ms === "number" &&
    typeof value.message === "string"
  );
}

// ============================================================================
// Read-only Accessors
// ============================================================================

/** Persisted non-secret S3 synchronization configuration. */
export function s3Config(): S3Config {
  return _s3Config();
}

/** Current S3 synchronization status and counters. */
export function syncStatus(): SyncStatus {
  return _syncStatus();
}

/** Result of the latest S3 connection test, or `null` if cleared/untested. */
export function s3TestResult(): S3TestResult | null {
  return _s3TestResult();
}

/** Whether an S3 connection test is currently running. */
export function isTestingS3(): boolean {
  return _testingS3();
}

/** Whether an S3 sync cycle is currently running. */
export function isSyncingS3(): boolean {
  return _syncingS3();
}

// ============================================================================
// Semantic Actions
// ============================================================================

/** Loads persisted S3 config and latest sync status from the native engine. */
export async function refreshS3Config(options?: {
  silent?: boolean;
}): Promise<void> {
  const silent = options?.silent === true;
  const onError = silent
    ? (_msg: string) => undefined
    : (msg: string) => reportStoreError(msg);

  if (typeof APasteEngine.getS3Config === "function") {
    try {
      const rawCfg = await APasteEngine.getS3Config();
      const parsedCfg = parseJsonSafe<Partial<S3Config>>(
        rawCfg,
        "refreshS3Config",
        onError,
        (v): v is Partial<S3Config> => isRecord(v),
      );
      if (parsedCfg) {
        _s3Config.set(normalizeS3Config(parsedCfg));
        if (!silent) {
          reportStoreError(null);
        }
      }
    } catch (err) {
      if (!silent) {
        reportStoreError(`refreshS3Config: ${toErrorMessage(err)}`);
      }
    }
  }

  if (typeof APasteEngine.getSyncStatus === "function") {
    try {
      const rawStatus = await APasteEngine.getSyncStatus();
      const parsedStatus = parseJsonSafe<Partial<SyncStatus>>(
        rawStatus,
        "refreshS3Config.status",
        onError,
        (v): v is Partial<SyncStatus> => isRecord(v),
      );
      if (parsedStatus) {
        _syncStatus.set(normalizeSyncStatus(parsedStatus));
      }
    } catch (err) {
      if (!silent) {
        reportStoreError(`refreshS3Config: ${toErrorMessage(err)}`);
      }
    }
  }
}

/** Persists S3 settings and secret credentials via the native engine. */
export async function saveS3Config(
  input: SaveS3ConfigInput,
): Promise<S3Config | null> {
  let beforeRev = 0;
  try {
    beforeRev = APasteEngine.getRevision();
  } catch {
    beforeRev = 0;
  }

  try {
    const raw = await APasteEngine.saveS3Config(JSON.stringify(input));
    const parsed = parseJsonSafe<Partial<S3Config>>(
      raw,
      "saveS3Config",
      reportStoreError,
      (v): v is Partial<S3Config> => isRecord(v),
    );
    if (!parsed) {
      return null;
    }
    const saved = normalizeS3Config(parsed);
    _s3Config.set(saved);
    reportStoreError(null);
    syncRevisionIfExpected(beforeRev);
    return saved;
  } catch (err) {
    reportStoreError(`saveS3Config: ${toErrorMessage(err)}`);
    return null;
  }
}

/** Tests S3 connectivity and credentials using `input` or the saved config. */
export async function testS3Connection(
  input?: SaveS3ConfigInput,
): Promise<S3TestResult> {
  _testingS3.set(true);
  _s3TestResult.set(null);
  try {
    const raw = await APasteEngine.testS3Connection(
      input ? JSON.stringify(input) : null,
    );
    const parsed = parseJsonSafe<S3TestResult>(
      raw,
      "testS3Connection",
      reportStoreError,
      isS3TestResult,
    );
    if (!parsed) {
      const fallback: S3TestResult = {
        ok: false,
        latency_ms: 0,
        message: "Invalid S3 connection test response",
      };
      _s3TestResult.set(fallback);
      return fallback;
    }
    _s3TestResult.set(parsed);
    reportStoreError(null);
    return parsed;
  } catch (err) {
    const msg = toErrorMessage(err);
    const failure: S3TestResult = {
      ok: false,
      latency_ms: 0,
      message: msg,
    };
    _s3TestResult.set(failure);
    reportStoreError(`testS3Connection: ${msg}`);
    return failure;
  } finally {
    _testingS3.set(false);
  }
}

/** Runs an immediate S3 pull + push sync cycle and refreshes collections if remote changes applied. */
export async function triggerSyncNow(): Promise<SyncStatus | null> {
  if (_syncingS3()) {
    return null;
  }

  _syncingS3.set(true);
  _syncStatus.update((prev) => ({
    ...prev,
    state: "syncing",
    last_error: null,
  }));

  let beforeRev = 0;
  try {
    beforeRev = APasteEngine.getRevision();
  } catch {
    beforeRev = 0;
  }

  try {
    const raw = await APasteEngine.syncNow();
    const parsed = parseJsonSafe<Partial<SyncStatus>>(
      raw,
      "triggerSyncNow",
      reportStoreError,
      (v): v is Partial<SyncStatus> => isRecord(v),
    );
    if (!parsed) {
      _syncStatus.update((prev) => ({
        ...prev,
        state: "error",
        last_error: "Invalid sync status payload",
      }));
      return null;
    }

    const status = normalizeSyncStatus(parsed);
    _syncStatus.set(status);
    reportStoreError(null);

    let revChanged = false;
    try {
      revChanged = APasteEngine.getRevision() !== beforeRev;
    } catch {
      revChanged = false;
    }

    if (
      status.downloaded_count > 0 ||
      status.deleted_count > 0 ||
      revChanged
    ) {
      await Promise.all([refreshClips(), refreshPinboards()]);
    }

    return status;
  } catch (err) {
    const msg = toErrorMessage(err);
    _syncStatus.update((prev) => ({
      ...prev,
      state: "error",
      last_error: msg,
    }));
    return null;
  } finally {
    _syncingS3.set(false);
  }
}

/** Clears the latest S3 connection test banner result. */
export function clearS3TestResult(): void {
  _s3TestResult.set(null);
}
