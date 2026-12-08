import { platform, signal } from "nsh";
import { APasteEngine } from "apaste-native";
import type {
  AppSettings,
  CapturedNativeKeyEvent,
  DisplayMode,
  IgnoredApp,
  PermissionStatus,
  ShortcutRegistrationStatus,
  ThemePreference,
  UpdateChannel,
  UpdateState,
} from "./types";
import { isRecord, parseJsonSafe, toErrorMessage } from "./utils";
import {
  refreshClips,
  reportStoreError,
  syncRevisionIfExpected,
} from "./clipboard";

function createDefaultSettings(): AppSettings {
  const isMac = platform.os === "macos";
  return {
    hotkey: isMac ? "Cmd+Shift+V" : "Alt+Shift+V",
    stack_hotkey: isMac ? "Cmd+Shift+S" : "Ctrl+Shift+S",
    direct_paste: true,
    plain_text_default: false,
    retention_days: 30,
    max_items: 500,
    theme: "system",
    launch_at_login: false,
    update_channel: "stable",
    sound_effects: true,
    display_mode: "active_window",
  };
}

function createDefaultPermissionStatus(): PermissionStatus {
  return {
    platform: platform.os,
    accessibility_granted: false,
    direct_paste_supported: false,
  };
}

function createDefaultUpdateState(): UpdateState {
  return {
    status: "idle",
    version: null,
    notes: null,
    progress: null,
    error: null,
    canInstall: false,
    url: null,
  };
}

// Private reactive signals — never exported directly.
const _appSettings = signal<AppSettings>(createDefaultSettings());
const _ignoredApps = signal<IgnoredApp[]>([]);
const _permissionStatus = signal<PermissionStatus>(createDefaultPermissionStatus());
const _updateState = signal<UpdateState>(createDefaultUpdateState());
const _recordingShortcut = signal<boolean>(false);
const _shortcutRegistration = signal<ShortcutRegistrationStatus>({
  hotkeyOk: true,
  stackHotkeyOk: true,
});

function normalizeTheme(value: unknown): ThemePreference {
  if (typeof value === "string") {
    const lower = value.trim().toLowerCase();
    if (lower === "light") return "light";
    if (lower === "dark") return "dark";
  }
  return "system";
}

function normalizeChannel(value: unknown): UpdateChannel {
  if (typeof value === "string" && value.trim().toLowerCase() === "beta") {
    return "beta";
  }
  return "stable";
}

function normalizeDisplayMode(value: unknown): DisplayMode {
  if (typeof value === "string") {
    const lower = value.trim().toLowerCase();
    if (lower === "cursor") return "cursor";
    if (lower === "primary") return "primary";
  }
  return "active_window";
}

function normalizeSettings(raw: Partial<AppSettings>): AppSettings {
  const defaults = createDefaultSettings();
  const retentionDays =
    typeof raw.retention_days === "number" && Number.isFinite(raw.retention_days)
      ? Math.max(0, Math.trunc(raw.retention_days))
      : defaults.retention_days;
  const maxItems =
    typeof raw.max_items === "number" && Number.isFinite(raw.max_items)
      ? Math.max(0, Math.trunc(raw.max_items))
      : defaults.max_items;

  return {
    hotkey:
      typeof raw.hotkey === "string" && raw.hotkey.trim().length > 0
        ? raw.hotkey
        : defaults.hotkey,
    stack_hotkey:
      typeof raw.stack_hotkey === "string" && raw.stack_hotkey.trim().length > 0
        ? raw.stack_hotkey
        : defaults.stack_hotkey,
    direct_paste:
      typeof raw.direct_paste === "boolean" ? raw.direct_paste : defaults.direct_paste,
    plain_text_default:
      typeof raw.plain_text_default === "boolean"
        ? raw.plain_text_default
        : defaults.plain_text_default,
    retention_days: retentionDays,
    max_items: maxItems,
    theme: normalizeTheme(raw.theme),
    launch_at_login:
      typeof raw.launch_at_login === "boolean"
        ? raw.launch_at_login
        : defaults.launch_at_login,
    update_channel: normalizeChannel(raw.update_channel),
    sound_effects:
      typeof raw.sound_effects === "boolean"
        ? raw.sound_effects
        : defaults.sound_effects,
    display_mode: normalizeDisplayMode(raw.display_mode),
  };
}

function isIgnoredApp(value: unknown): value is IgnoredApp {
  return (
    isRecord(value) &&
    typeof value.app_id === "string" &&
    typeof value.app_name === "string"
  );
}

function isPermissionStatus(value: unknown): value is PermissionStatus {
  return (
    isRecord(value) &&
    typeof value.platform === "string" &&
    typeof value.accessibility_granted === "boolean" &&
    typeof value.direct_paste_supported === "boolean"
  );
}

// ============================================================================
// Read-only Accessors
// ============================================================================

/** Persisted application settings. */
export function appSettings(): AppSettings {
  return _appSettings();
}

/** Configured applications excluded from clipboard capture. */
export function ignoredApps(): IgnoredApp[] {
  return _ignoredApps();
}

/** Current OS Direct Paste / Accessibility permission status. */
export function permissionStatus(): PermissionStatus {
  return _permissionStatus();
}

/** Current auto-update check/download status. */
export function updateState(): UpdateState {
  return _updateState();
}

/** Whether a shortcut recorder input is currently capturing keystrokes. */
export function isRecordingShortcut(): boolean {
  return _recordingShortcut();
}

/** Current OS global shortcut registration status for Drawer and Paste Stack hotkeys. */
export function shortcutRegistrationStatus(): ShortcutRegistrationStatus {
  return _shortcutRegistration();
}

// ============================================================================
// Semantic Actions
// ============================================================================

/** Loads persisted settings from the native engine. */
export async function refreshSettings(): Promise<AppSettings> {
  try {
    const raw = await APasteEngine.getSettings();
    const parsed = parseJsonSafe<Partial<AppSettings>>(
      raw,
      "refreshSettings",
      reportStoreError,
      (v): v is Partial<AppSettings> => isRecord(v),
    );
    if (!parsed) {
      return _appSettings();
    }
    const normalized = normalizeSettings(parsed);
    _appSettings.set(normalized);
    reportStoreError(null);
    return normalized;
  } catch (err) {
    reportStoreError(`refreshSettings: ${toErrorMessage(err)}`);
    return _appSettings();
  }
}

/** Merges `patch` with current settings, validates and persists via native engine, and updates retention. */
export async function updateSettings(
  patch: Partial<AppSettings>,
): Promise<AppSettings> {
  const next = normalizeSettings({ ..._appSettings(), ...patch });
  try {
    const raw = await APasteEngine.saveSettings(JSON.stringify(next));
    const parsed = parseJsonSafe<Partial<AppSettings>>(
      raw,
      "updateSettings",
      reportStoreError,
      (v): v is Partial<AppSettings> => isRecord(v),
    );
    if (!parsed) {
      return _appSettings();
    }
    const saved = normalizeSettings(parsed);
    _appSettings.set(saved);
    reportStoreError(null);
    await refreshClips();
    return saved;
  } catch (err) {
    reportStoreError(`updateSettings: ${toErrorMessage(err)}`);
    return _appSettings();
  }
}

/** Reloads the ignored application blacklist from the native engine. */
export async function refreshIgnoredApps(): Promise<IgnoredApp[]> {
  try {
    const raw = await APasteEngine.listIgnoredApps();
    const list = parseJsonSafe<IgnoredApp[]>(
      raw,
      "refreshIgnoredApps",
      reportStoreError,
      (v): v is IgnoredApp[] => Array.isArray(v) && v.every(isIgnoredApp),
    );
    if (!list) {
      return _ignoredApps();
    }
    _ignoredApps.set(list);
    reportStoreError(null);
    return list;
  } catch (err) {
    reportStoreError(`refreshIgnoredApps: ${toErrorMessage(err)}`);
    return _ignoredApps();
  }
}

/** Adds or updates an ignored application rule and refreshes the list. */
export async function addIgnoredApp(
  appId: string,
  appName: string,
): Promise<IgnoredApp | null> {
  const beforeRev = APasteEngine.getRevision();
  try {
    const raw = await APasteEngine.addIgnoredApp(appId, appName);
    const added = parseJsonSafe<IgnoredApp>(
      raw,
      "addIgnoredApp",
      reportStoreError,
      isIgnoredApp,
    );
    if (!added) {
      return null;
    }
    reportStoreError(null);
    await refreshIgnoredApps();
    syncRevisionIfExpected(beforeRev);
    return added;
  } catch (err) {
    reportStoreError(`addIgnoredApp: ${toErrorMessage(err)}`);
    return null;
  }
}

/** Removes an ignored application rule by `appId` and refreshes the list. */
export async function removeIgnoredApp(appId: string): Promise<boolean> {
  const beforeRev = APasteEngine.getRevision();
  try {
    const removed = await APasteEngine.removeIgnoredApp(appId);
    reportStoreError(null);
    if (removed) {
      await refreshIgnoredApps();
      syncRevisionIfExpected(beforeRev);
    }
    return removed;
  } catch (err) {
    reportStoreError(`removeIgnoredApp: ${toErrorMessage(err)}`);
    return false;
  }
}

/** Queries current Direct Paste / Accessibility permission state from the OS backend. */
export async function refreshPermissionStatus(): Promise<PermissionStatus> {
  try {
    const raw = await APasteEngine.getPermissionStatus();
    const status = parseJsonSafe<PermissionStatus>(
      raw,
      "refreshPermissionStatus",
      reportStoreError,
      isPermissionStatus,
    );
    if (!status) {
      return _permissionStatus();
    }
    _permissionStatus.set(status);
    reportStoreError(null);
    return status;
  } catch (err) {
    reportStoreError(`refreshPermissionStatus: ${toErrorMessage(err)}`);
    return _permissionStatus();
  }
}

/** Prompts the OS for Accessibility permission (macOS) and refreshes {@link permissionStatus}. */
export async function requestAccessibilityPermission(): Promise<boolean> {
  try {
    const granted = await APasteEngine.requestAccessibilityPermission();
    reportStoreError(null);
    await refreshPermissionStatus();
    return granted;
  } catch (err) {
    reportStoreError(`requestAccessibilityPermission: ${toErrorMessage(err)}`);
    return false;
  }
}

/** Overrides the reactive permission status (automated tests / headless validation only). */
export function applyPermissionStatusForTest(
  next: Partial<PermissionStatus>,
): void {
  _permissionStatus.update((prev) => ({ ...prev, ...next }));
}

/** Updates reactive auto-updater status in memory for the Settings Updates tab. */
export function setUpdateState(next: Partial<UpdateState>): void {
  _updateState.update((prev) => ({ ...prev, ...next }));
}

/** Sets whether shortcut recording is active so global shortcuts and Esc closing can pause. */
export function setRecordingShortcut(active: boolean): void {
  _recordingShortcut.set(active);
}

/** Updates OS global shortcut registration health for a specific hotkey field. */
export function setShortcutRegistrationStatus(
  field: "hotkey" | "stack_hotkey",
  ok: boolean,
): void {
  _shortcutRegistration.update((prev) => ({
    ...prev,
    ...(field === "hotkey" ? { hotkeyOk: ok } : { stackHotkeyOk: ok }),
  }));
}

function isCapturedNativeKeyEvent(
  value: unknown,
): value is CapturedNativeKeyEvent {
  if (!isRecord(value) || !isRecord(value.modifiers)) {
    return false;
  }
  const mods = value.modifiers;
  return (
    (value.kind === "keyDown" || value.kind === "keyUp") &&
    typeof value.code === "string" &&
    typeof value.key === "string" &&
    typeof value.repeat === "boolean" &&
    typeof mods.control === "boolean" &&
    typeof mods.alt === "boolean" &&
    typeof mods.shift === "boolean" &&
    typeof mods.platform === "boolean" &&
    typeof mods.altGraph === "boolean"
  );
}

/**
 * Starts the native OS low-level keyboard hook (`WH_KEYBOARD_LL` on Windows,
 * `CGEventTap` on macOS) so external hotkeys cannot steal focus during recording.
 * Returns `false` if unavailable or permission is not granted.
 */
export async function startNativeShortcutCapture(): Promise<boolean> {
  if (typeof APasteEngine.startShortcutCapture !== "function") {
    return false;
  }
  try {
    return await APasteEngine.startShortcutCapture();
  } catch {
    return false;
  }
}

/** Stops any active native OS shortcut capture hook cleanly. */
export async function stopNativeShortcutCapture(): Promise<void> {
  if (typeof APasteEngine.stopShortcutCapture !== "function") {
    return;
  }
  try {
    await APasteEngine.stopShortcutCapture();
  } catch {
    // Ignore shutdown errors when engine is unavailable or already stopped.
  }
}

/** Drains queued hardware key events captured by the active native shortcut hook. */
export async function drainNativeShortcutCaptureEvents(): Promise<
  CapturedNativeKeyEvent[]
> {
  if (typeof APasteEngine.drainShortcutCaptureEvents !== "function") {
    return [];
  }
  try {
    const raw = await APasteEngine.drainShortcutCaptureEvents();
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) {
      return [];
    }
    return parsed.filter(isCapturedNativeKeyEvent);
  } catch {
    return [];
  }
}
