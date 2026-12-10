import { batch, computed, signal } from "nsh";
import { t } from "nsh/i18n";
import { APasteEngine } from "apaste-native";
import type {
  ClipItem,
  ClipType,
  ClipTypeFilter,
  InitInfo,
  PasteResult,
  Pinboard,
  QueryParams,
  QueryResult,
} from "./types";
import { isRecord, parseJsonSafe, toErrorMessage } from "./utils";
import { refreshPasteStack } from "./stack";
import {
  refreshIgnoredApps,
  refreshPermissionStatus,
  refreshSettings,
} from "./settings";
import { refreshS3Config } from "./sync";

const DEFAULT_QUERY_LIMIT = 100;

// Private reactive signals — never exported directly.
const _items = signal<ClipItem[]>([]);
const _total = signal<number>(0);
const _loading = signal<boolean>(false);
const _revision = signal<number>(0);
const _searchQuery = signal<string>("");
const _selectedType = signal<ClipTypeFilter>("all");
const _activePinboardId = signal<string>("all");
const _selectedIndex = signal<number>(0);
const _pinboards = signal<Pinboard[]>([]);
const _previewItemId = signal<string | null>(null);
const _editingClipId = signal<string | null>(null);
const _renameDraft = signal<string>("");
const _renameInitialTitle = signal<string>("");
const _isSavingRename = signal<boolean>(false);
const _scrollToLatestSeq = signal<number>(0);
const _drawerOpen = signal<boolean>(false);
const _settingsOpen = signal<boolean>(false);
const _capturedTargetHint = signal<string | null>(null);
const _activeDisplayId = signal<string | null>(null);
const _statusMessage = signal<string | null>(null);
const _errorMessage = signal<string | null>(null);
const _mediaCache = signal<Record<string, string>>({});

const _selectedClip = computed<ClipItem | null>(() => {
  const list = _items();
  const idx = _selectedIndex();
  if (idx < 0 || idx >= list.length) {
    return null;
  }
  return list[idx] ?? null;
});

const _previewClip = computed<ClipItem | null>(() => {
  const id = _previewItemId();
  if (!id) {
    return null;
  }
  return _items().find((item) => item.id === id) ?? null;
});

const _isPreviewOpen = computed<boolean>(() => _previewClip() !== null);
const _isEditingClip = computed<boolean>(() => _editingClipId() !== null);

const pendingMediaLoads = new Map<string, Promise<string | null>>();
let querySeq = 0;
let lastExternalDismissAt = 0;
let selectionTouchedSinceOpen = false;

function clampIndex(idx: number, length: number): number {
  if (length <= 0 || !Number.isFinite(idx)) {
    return 0;
  }
  const intIdx = Math.trunc(idx);
  return Math.max(0, Math.min(intIdx, length - 1));
}

function isQueryResult(value: unknown): value is QueryResult {
  return (
    isRecord(value) &&
    Array.isArray(value.items) &&
    typeof value.total === "number"
  );
}

function isPinboard(value: unknown): value is Pinboard {
  return isRecord(value) && typeof value.id === "string" && typeof value.name === "string";
}

function isClipItem(value: unknown): value is ClipItem {
  return isRecord(value) && typeof value.id === "string" && typeof value.item_type === "string";
}

function isPasteResult(value: unknown): value is PasteResult {
  return (
    isRecord(value) &&
    typeof value.status === "string" &&
    typeof value.needs_accessibility === "boolean"
  );
}

function buildStatusFromPasteResult(result: PasteResult): string {
  if (result.status === "pasted") {
    return t("status.pasted");
  }
  if (result.needs_accessibility) {
    return t("status.accessibilityFallback");
  }
  if (result.status === "copied_only") {
    return t("status.copiedOnly");
  }
  return result.message ?? t("status.copiedOnly");
}

// ============================================================================
// Read-only Accessors
// ============================================================================

/** Current filtered and sorted list of clipboard items. */
export function clipItems(): ClipItem[] {
  return _items();
}

/** Total count of matching clips before pagination. */
export function clipTotal(): number {
  return _total();
}

/** Whether a clip history query is currently in flight. */
export function isLoadingClips(): boolean {
  return _loading();
}

/** Current search input query string. */
export function searchQuery(): string {
  return _searchQuery();
}

/** Currently selected content type filter (`"all"` or a {@link ClipType}). */
export function selectedType(): ClipTypeFilter {
  return _selectedType();
}

/** Active tab ID (`"all"` for Clipboard History or a Pinboard UUID). */
export function activePinboardId(): string {
  return _activePinboardId();
}

/** Zero-based index of the currently selected card in {@link clipItems}. */
export function selectedIndex(): number {
  return _selectedIndex();
}

/** Computed accessor returning the currently selected {@link ClipItem}, or `null`. */
export function selectedClip(): ClipItem | null {
  return _selectedClip();
}

/** All configured pinboards ordered by sort order. */
export function pinboards(): Pinboard[] {
  return _pinboards();
}

/** Computed accessor returning the item open in Quick Preview, or `null`. */
export function previewClip(): ClipItem | null {
  return _previewClip();
}

/** Computed accessor indicating whether Quick Preview is currently visible. */
export function isPreviewOpen(): boolean {
  return _isPreviewOpen();
}

/** Clip ID currently undergoing inline title renaming, or `null`. */
export function editingClipId(): string | null {
  return _editingClipId();
}

/** Computed accessor indicating whether any clip is currently being renamed inline. */
export function isEditingClip(): boolean {
  return _isEditingClip();
}

/** Current draft text for the active inline clip rename session. */
export function renameDraft(): string {
  return _renameDraft();
}

/** Whether an inline clip rename save request is currently in flight. */
export function isSavingRename(): boolean {
  return _isSavingRename();
}

/** Monotonic counter incremented whenever the card strip should snap back to index `0`. */
export function scrollToLatestSeq(): number {
  return _scrollToLatestSeq();
}

/** Whether the bottom clipboard drawer is currently open. */
export function isDrawerOpen(): boolean {
  return _drawerOpen();
}

/** Whether the Settings window/dialog is currently open. */
export function isSettingsOpen(): boolean {
  return _settingsOpen();
}

/** Opaque foreground target window identifier captured when opening the drawer. */
export function capturedTargetHint(): string | null {
  return _capturedTargetHint();
}

/** Target display ID resolved when opening the drawer or settings window. */
export function activeDisplayId(): string | null {
  return _activeDisplayId();
}

/** Current transient status/toast message for UI feedback. */
export function statusMessage(): string | null {
  return _statusMessage();
}

/** Last non-fatal store or native engine error message, if any. */
export function errorMessage(): string | null {
  return _errorMessage();
}

/** Current synced native engine revision number. */
export function engineRevision(): number {
  return _revision();
}

/**
 * Returns a cached `data:` URL for a relative media path (`thumbs/...`, `blobs/...`, `icons/...`),
 * or `null` if not yet loaded.
 */
export function getMediaDataUrl(relPath: string | null | undefined): string | null {
  if (!relPath) {
    return null;
  }
  return _mediaCache()[relPath] ?? null;
}

// ============================================================================
// Internal Store Helpers (semantic actions, never writable signals)
// ============================================================================

/** Records a store/native error message in reactive state. */
export function reportStoreError(message: string | null): void {
  _errorMessage.set(message);
}

/** Syncs the stored revision counter when a local mutation bumped it cleanly by 1. */
export function syncRevisionIfExpected(beforeRevision: number): void {
  try {
    const current = APasteEngine.getRevision();
    if (_revision() === beforeRevision && current === beforeRevision + 1) {
      _revision.set(current);
    }
  } catch {
    // Ignore revision inspection errors; next sync will recover.
  }
}

// ============================================================================
// Semantic Actions
// ============================================================================

/** Clears the current {@link errorMessage}. */
export function clearError(): void {
  _errorMessage.set(null);
}

/** Sets or clears the transient {@link statusMessage}. */
export function setStatusMessage(msg: string | null): void {
  _statusMessage.set(msg);
}

/**
 * Initializes or re-binds the native engine storage under an optional `dataDir`,
 * then loads initial clips, pinboards, Paste Stack, settings, ignored apps, and permissions.
 */
export async function initEngine(dataDir?: string): Promise<InitInfo | null> {
  try {
    const raw = await APasteEngine.init(dataDir ?? null);
    const info = parseJsonSafe<InitInfo>(
      raw,
      "initEngine",
      reportStoreError,
      (v): v is InitInfo =>
        isRecord(v) &&
        typeof v.data_dir === "string" &&
        typeof v.revision === "number",
    );
    if (!info) {
      return null;
    }

    batch(() => {
      _revision.set(info.revision);
      _searchQuery.set("");
      _selectedType.set("all");
      _activePinboardId.set("all");
      _selectedIndex.set(0);
      _previewItemId.set(null);
      _editingClipId.set(null);
      _renameDraft.set("");
      _renameInitialTitle.set("");
      _isSavingRename.set(false);
      _scrollToLatestSeq.update((n) => n + 1);
      _mediaCache.set({});
      _errorMessage.set(null);
    });
    pendingMediaLoads.clear();

    await Promise.all([
      refreshClips(),
      refreshPinboards(),
      refreshPasteStack(),
      refreshSettings(),
      refreshIgnoredApps(),
      refreshPermissionStatus(),
      refreshS3Config({ silent: true }).catch(() => undefined),
    ]);

    return info;
  } catch (err) {
    reportStoreError(`initEngine: ${toErrorMessage(err)}`);
    return null;
  }
}

/** Queries the native engine using the active search, type, and pinboard filters. */
export async function refreshClips(): Promise<void> {
  const seq = ++querySeq;
  _loading.set(true);

  try {
    const params: QueryParams = {
      limit: DEFAULT_QUERY_LIMIT,
      offset: 0,
    };

    const query = _searchQuery().trim();
    if (query.length > 0) {
      params.search = query;
    }

    const typeFilter = _selectedType();
    if (typeFilter !== "all") {
      params.item_type = typeFilter;
    }

    const pinboardId = _activePinboardId().trim();
    if (pinboardId.length > 0 && pinboardId !== "all") {
      params.pinboard_id = pinboardId;
    }

    const raw = await APasteEngine.queryItems(JSON.stringify(params));
    if (seq !== querySeq) {
      return;
    }

    const result = parseJsonSafe<QueryResult>(
      raw,
      "refreshClips",
      reportStoreError,
      isQueryResult,
    );
    if (!result) {
      return;
    }

    batch(() => {
      _items.set(result.items);
      _total.set(result.total);
      if (typeof result.revision === "number") {
        _revision.set(result.revision);
      }
      _selectedIndex.update((idx) => clampIndex(idx, result.items.length));
      const previewId = _previewItemId();
      if (previewId && !result.items.some((item) => item.id === previewId)) {
        _previewItemId.set(null);
      }
      const editingId = _editingClipId();
      if (
        editingId &&
        !_isSavingRename() &&
        !result.items.some((item) => item.id === editingId)
      ) {
        _editingClipId.set(null);
        _renameDraft.set("");
        _renameInitialTitle.set("");
      }
      _errorMessage.set(null);
    });
  } catch (err) {
    if (seq === querySeq) {
      reportStoreError(`refreshClips: ${toErrorMessage(err)}`);
    }
  } finally {
    if (seq === querySeq) {
      _loading.set(false);
    }
  }
}

/** Reloads all pinboards and their item counts from the native engine. */
export async function refreshPinboards(): Promise<void> {
  try {
    const raw = await APasteEngine.listPinboards();
    const boards = parseJsonSafe<Pinboard[]>(
      raw,
      "refreshPinboards",
      reportStoreError,
      (v): v is Pinboard[] => Array.isArray(v) && v.every(isPinboard),
    );
    if (!boards) {
      return;
    }

    batch(() => {
      _pinboards.set(boards);
      const activeBoard = _activePinboardId();
      if (activeBoard !== "all" && !boards.some((b) => b.id === activeBoard)) {
        _activePinboardId.set("all");
      }
      _errorMessage.set(null);
    });
  } catch (err) {
    reportStoreError(`refreshPinboards: ${toErrorMessage(err)}`);
  }
}

/**
 * Checks `APasteEngine.getRevision()` against the last synced revision.
 * Refreshes clips, pinboards, and Paste Stack when external changes occurred.
 */
export async function syncIfRevisionChanged(): Promise<boolean> {
  try {
    const latest = APasteEngine.getRevision();
    if (latest === _revision()) {
      return false;
    }
    _revision.set(latest);
    await Promise.all([refreshClips(), refreshPinboards(), refreshPasteStack()]);
    return true;
  } catch (err) {
    reportStoreError(`syncIfRevisionChanged: ${toErrorMessage(err)}`);
    return false;
  }
}

function clearRenameState(): void {
  _editingClipId.set(null);
  _renameDraft.set("");
  _renameInitialTitle.set("");
  _isSavingRename.set(false);
}

function flushRenameIfDirty(): void {
  const activeId = _editingClipId();
  if (!activeId || _isSavingRename()) {
    return;
  }
  const draft = _renameDraft();
  const initial = _renameInitialTitle();
  batch(() => {
    clearRenameState();
  });
  if (draft.trim() !== initial.trim()) {
    void renameClip(activeId, draft, { preserveSelection: true });
  }
}

/** Starts inline renaming for `clipId` (defaults to the currently selected clip). */
export function startRenameClip(clipId?: string): boolean {
  if (_isSavingRename()) {
    return false;
  }
  const list = _items();
  const targetId = clipId ?? _selectedClip()?.id ?? null;
  if (!targetId) {
    return false;
  }
  const idx = list.findIndex((item) => item.id === targetId);
  if (idx < 0) {
    return false;
  }
  const target = list[idx];
  if (!target) {
    return false;
  }

  const prevId = _editingClipId();
  if (prevId === target.id) {
    return true;
  }

  const prevDraft = _renameDraft();
  const prevInitial = _renameInitialTitle();
  const shouldSavePrev =
    prevId !== null && prevDraft.trim() !== prevInitial.trim();

  selectionTouchedSinceOpen = true;
  batch(() => {
    _previewItemId.set(null);
    _selectedIndex.set(idx);
    _editingClipId.set(target.id);
    _renameInitialTitle.set(target.custom_title ?? "");
    _renameDraft.set(target.custom_title ?? "");
    _isSavingRename.set(false);
  });

  if (shouldSavePrev && prevId) {
    void renameClip(prevId, prevDraft, { preserveSelection: true });
  }
  return true;
}

/** Updates the draft text of the active inline clip rename session. */
export function setRenameDraft(value: string): void {
  if (_editingClipId() === null || _isSavingRename()) {
    return;
  }
  _renameDraft.set(value);
}

/** Cancels inline renaming (optionally scoped to `clipId` so stale blurs cannot close another card). */
export function cancelRenameClip(clipId?: string): void {
  const activeId = _editingClipId();
  if (!activeId || (clipId !== undefined && activeId !== clipId)) {
    return;
  }
  batch(() => {
    clearRenameState();
  });
}

/** Commits the active inline clip rename session (skipping redundant writes when unchanged). */
export async function commitRenameClip(clipId?: string): Promise<boolean> {
  const activeId = _editingClipId();
  if (!activeId || (clipId !== undefined && activeId !== clipId)) {
    return false;
  }
  if (_isSavingRename()) {
    return false;
  }

  const draft = _renameDraft();
  const initial = _renameInitialTitle();
  if (draft.trim() === initial.trim()) {
    cancelRenameClip(activeId);
    return true;
  }

  _isSavingRename.set(true);
  try {
    const ok = await renameClip(activeId, draft);
    if (ok && _editingClipId() === activeId) {
      batch(() => {
        _editingClipId.set(null);
        _renameDraft.set("");
        _renameInitialTitle.set("");
      });
    }
    return ok;
  } finally {
    _isSavingRename.set(false);
  }
}

/** Updates the search query, resets selection to index `0`, and refreshes clips. */
export function setSearchQuery(q: string): void {
  flushRenameIfDirty();
  batch(() => {
    _searchQuery.set(q);
    _selectedIndex.set(0);
    _scrollToLatestSeq.update((n) => n + 1);
  });
  void refreshClips();
}

/** Updates the content type filter, resets selection to index `0`, and refreshes clips. */
export function setSelectedType(t: ClipTypeFilter): void {
  flushRenameIfDirty();
  batch(() => {
    _selectedType.set(t);
    _selectedIndex.set(0);
    _scrollToLatestSeq.update((n) => n + 1);
  });
  void refreshClips();
}

/** Selects `"all"` (Clipboard History) or a specific pinboard UUID, resets selection, and refreshes clips. */
export function setActivePinboard(id: string): void {
  flushRenameIfDirty();
  const nextId = id.trim().length > 0 ? id : "all";
  batch(() => {
    _activePinboardId.set(nextId);
    _selectedIndex.set(0);
    _scrollToLatestSeq.update((n) => n + 1);
  });
  void refreshClips();
}

/** Sets the selected card index, clamped cleanly to `[0, items.length - 1]`. */
export function selectIndex(idx: number): void {
  selectionTouchedSinceOpen = true;
  const items = _items();
  const nextIdx = clampIndex(idx, items.length);
  const activeEditId = _editingClipId();
  const nextItemId = items[nextIdx]?.id ?? null;
  if (activeEditId && activeEditId !== nextItemId) {
    flushRenameIfDirty();
  }
  _selectedIndex.set(nextIdx);
}

/** Advances selection to the next card (clamped to the last item). */
export function selectNext(): void {
  const len = _items().length;
  if (len <= 0) {
    selectionTouchedSinceOpen = true;
    _selectedIndex.set(0);
    return;
  }
  selectIndex(_selectedIndex() + 1);
}

/** Moves selection to the previous card (clamped to index `0`). */
export function selectPrev(): void {
  const len = _items().length;
  if (len <= 0) {
    selectionTouchedSinceOpen = true;
    _selectedIndex.set(0);
    return;
  }
  selectIndex(_selectedIndex() - 1);
}

/** Opens the bottom drawer, resets selection and scroll to the latest clip in the current view, and syncs revisions. */
export function openDrawer(
  targetHint?: string | null,
  displayId?: string | null,
): void {
  selectionTouchedSinceOpen = false;
  batch(() => {
    _capturedTargetHint.set(targetHint ?? null);
    if (displayId !== undefined) {
      _activeDisplayId.set(displayId);
    }
    clearRenameState();
    _selectedIndex.set(0);
    _scrollToLatestSeq.update((n) => n + 1);
    _drawerOpen.set(true);
  });
  void syncIfRevisionChanged().then((changed) => {
    if (changed && _drawerOpen() && !selectionTouchedSinceOpen) {
      batch(() => {
        _selectedIndex.set(0);
        _scrollToLatestSeq.update((n) => n + 1);
      });
    }
  });
}

/**
 * Returns `true` if the drawer was dismissed by blur or an outside click within `windowMs`.
 * Used to avoid re-opening the drawer when a tray-icon mousedown dismissed it right before
 * the tray's click callback fires on mouseup.
 */
export function wasRecentlyDismissedExternally(windowMs = 250): boolean {
  return lastExternalDismissAt > 0 && Date.now() - lastExternalDismissAt < windowMs;
}

/** Closes the bottom drawer and dismisses Quick Preview (auto-saving dirty inline rename on external blur). */
export function closeDrawer(reason: "internal" | "external" = "internal"): void {
  if (reason === "external" && _drawerOpen()) {
    lastExternalDismissAt = Date.now();
  }
  if (reason === "external") {
    flushRenameIfDirty();
  }
  batch(() => {
    if (reason !== "external") {
      clearRenameState();
    }
    _drawerOpen.set(false);
    _previewItemId.set(null);
    _capturedTargetHint.set(null);
  });
}

/** Toggles the bottom drawer open/closed. */
export function toggleDrawer(
  targetHint?: string | null,
  displayId?: string | null,
): void {
  if (_drawerOpen()) {
    closeDrawer();
  } else {
    openDrawer(targetHint, displayId);
  }
}

/** Opens the Settings dialog/window state, optionally targeting a specific display ID. */
export function openSettings(displayId?: string | null): void {
  batch(() => {
    if (displayId !== undefined) {
      _activeDisplayId.set(displayId);
    }
    _settingsOpen.set(true);
  });
}

/** Closes the Settings dialog/window state. */
export function closeSettings(): void {
  _settingsOpen.set(false);
}

/** Opens Quick Preview for `itemId`, defaulting to the currently selected clip. */
export function openPreview(itemId?: string): void {
  const targetId = itemId ?? _selectedClip()?.id ?? null;
  _previewItemId.set(targetId);
}

/** Closes Quick Preview. */
export function closePreview(): void {
  _previewItemId.set(null);
}

/** Toggles Quick Preview for the currently selected clip. */
export function togglePreview(): void {
  if (_isPreviewOpen()) {
    closePreview();
  } else {
    openPreview();
  }
}

/**
 * Copies and pastes a clip via `APasteEngine.pasteItem`.
 * Closes the drawer before triggering Direct Paste so focus returns cleanly to the target app.
 */
export async function pasteClip(
  itemId: string,
  options?: { plainTextOnly?: boolean },
): Promise<PasteResult> {
  const targetHint = _capturedTargetHint();
  if (_drawerOpen()) {
    closeDrawer();
  } else if (_editingClipId() !== null) {
    cancelRenameClip();
  }

  try {
    const raw = await APasteEngine.pasteItem(
      itemId,
      options?.plainTextOnly ?? null,
      targetHint,
    );
    const result = parseJsonSafe<PasteResult>(
      raw,
      "pasteClip",
      reportStoreError,
      isPasteResult,
    );
    if (!result) {
      const fallbackMsg = _errorMessage() ?? "Failed to paste clip";
      _statusMessage.set(fallbackMsg);
      return {
        status: "failed",
        message: fallbackMsg,
        needs_accessibility: false,
      };
    }

    const feedback = buildStatusFromPasteResult(result);
    batch(() => {
      _statusMessage.set(feedback);
      if (result.status === "failed") {
        _errorMessage.set(result.message ?? feedback);
      } else {
        _errorMessage.set(null);
      }
    });

    await refreshClips();
    return result;
  } catch (err) {
    const msg = toErrorMessage(err);
    batch(() => {
      _errorMessage.set(`pasteClip: ${msg}`);
      _statusMessage.set(msg);
    });
    return {
      status: "failed",
      message: msg,
      needs_accessibility: false,
    };
  }
}

/** Pastes the currently selected clip, or returns `null` if no clip is selected. */
export async function pasteSelected(
  options?: { plainTextOnly?: boolean },
): Promise<PasteResult | null> {
  const clip = _selectedClip();
  if (!clip) {
    return null;
  }
  return pasteClip(clip.id, options);
}

/** Pastes the clip at a zero-based quick slot index (for `Cmd/Ctrl + 1..9`). */
export async function pasteByQuickIndex(zeroBasedIndex: number): Promise<PasteResult | null> {
  const list = _items();
  if (
    !Number.isInteger(zeroBasedIndex) ||
    zeroBasedIndex < 0 ||
    zeroBasedIndex >= list.length
  ) {
    return null;
  }
  const clip = list[zeroBasedIndex];
  if (!clip) {
    return null;
  }
  _selectedIndex.set(zeroBasedIndex);
  return pasteClip(clip.id);
}

/** Copies a clip to the OS clipboard without injecting paste. */
export async function copyClip(itemId: string, plainTextOnly?: boolean): Promise<void> {
  try {
    const raw = await APasteEngine.copyItem(itemId, plainTextOnly ?? null);
    const item = parseJsonSafe<ClipItem>(raw, "copyClip", reportStoreError, isClipItem);
    if (!item) {
      return;
    }
    batch(() => {
      _statusMessage.set(t("status.copied"));
      _errorMessage.set(null);
    });
    await refreshClips();
  } catch (err) {
    reportStoreError(`copyClip: ${toErrorMessage(err)}`);
  }
}

/** Deletes a clip by ID and updates clips, pinboard counts, and Paste Stack. */
export async function deleteClip(itemId: string): Promise<void> {
  try {
    const deleted = await APasteEngine.deleteItem(itemId);
    if (_previewItemId() === itemId) {
      _previewItemId.set(null);
    }
    if (_editingClipId() === itemId) {
      cancelRenameClip(itemId);
    }
    _errorMessage.set(null);
    if (deleted) {
      await Promise.all([refreshClips(), refreshPinboards(), refreshPasteStack()]);
    }
  } catch (err) {
    reportStoreError(`deleteClip: ${toErrorMessage(err)}`);
  }
}

/** Renames a clip's custom title (or clears it when blank) and refreshes clip lists. */
export async function renameClip(
  itemId: string,
  title: string,
  options?: { preserveSelection?: boolean },
): Promise<boolean> {
  try {
    const raw = await APasteEngine.renameItem(itemId, title);
    const updated = parseJsonSafe<ClipItem>(raw, "renameClip", reportStoreError, isClipItem);
    if (!updated) {
      return false;
    }
    const cleared = title.trim().length === 0;
    batch(() => {
      _errorMessage.set(null);
      _statusMessage.set(cleared ? t("status.nameCleared") : t("status.renamed"));
    });
    await Promise.all([refreshClips(), refreshPasteStack()]);
    if (!options?.preserveSelection) {
      const nextIdx = _items().findIndex((item) => item.id === itemId);
      if (nextIdx >= 0) {
        _selectedIndex.set(nextIdx);
      }
    }
    return true;
  } catch (err) {
    reportStoreError(`renameClip: ${toErrorMessage(err)}`);
    return false;
  }
}

/** Toggles the pinned status of a clip and refreshes clips. */
export async function togglePinClip(itemId: string): Promise<void> {
  try {
    const raw = await APasteEngine.togglePin(itemId);
    const updated = parseJsonSafe<ClipItem>(
      raw,
      "togglePinClip",
      reportStoreError,
      isClipItem,
    );
    if (!updated) {
      return;
    }
    _errorMessage.set(null);
    await refreshClips();
  } catch (err) {
    reportStoreError(`togglePinClip: ${toErrorMessage(err)}`);
  }
}

/** Clears clipboard history (optionally preserving pinned and pinboard-assigned items). */
export async function clearHistory(keepPinned: boolean): Promise<number> {
  try {
    const removed = await APasteEngine.clearHistory(keepPinned);
    batch(() => {
      clearRenameState();
      _selectedIndex.set(0);
      _scrollToLatestSeq.update((n) => n + 1);
      _previewItemId.set(null);
      _statusMessage.set(t("status.historyCleared", { count: removed }));
      _errorMessage.set(null);
    });
    await Promise.all([refreshClips(), refreshPinboards(), refreshPasteStack()]);
    return removed;
  } catch (err) {
    reportStoreError(`clearHistory: ${toErrorMessage(err)}`);
    return 0;
  }
}

/** Creates a new pinboard and refreshes the pinboard list. */
export async function createPinboard(name: string, color?: string): Promise<Pinboard | null> {
  const beforeRev = APasteEngine.getRevision();
  try {
    const raw = await APasteEngine.createPinboard(name, color ?? null);
    const board = parseJsonSafe<Pinboard>(raw, "createPinboard", reportStoreError, isPinboard);
    if (!board) {
      return null;
    }
    _errorMessage.set(null);
    await refreshPinboards();
    syncRevisionIfExpected(beforeRev);
    return board;
  } catch (err) {
    reportStoreError(`createPinboard: ${toErrorMessage(err)}`);
    return null;
  }
}

/** Updates a pinboard's name, accent color, or sort order. */
export async function updatePinboard(
  id: string,
  patch: { name?: string; color?: string; sortOrder?: number },
): Promise<void> {
  const beforeRev = APasteEngine.getRevision();
  try {
    const raw = await APasteEngine.updatePinboard(
      id,
      patch.name ?? null,
      patch.color ?? null,
      patch.sortOrder ?? null,
    );
    const updated = parseJsonSafe<Pinboard>(
      raw,
      "updatePinboard",
      reportStoreError,
      isPinboard,
    );
    if (!updated) {
      return;
    }
    _errorMessage.set(null);
    await refreshPinboards();
    syncRevisionIfExpected(beforeRev);
  } catch (err) {
    reportStoreError(`updatePinboard: ${toErrorMessage(err)}`);
  }
}

/** Atomically reorders pinboards with optimistic UI update and rollback on error. */
export async function reorderPinboards(orderedIds: string[]): Promise<void> {
  const current = _pinboards();
  if (current.length <= 1 || orderedIds.length === 0) {
    return;
  }

  const byId = new Map(current.map((board) => [board.id, board]));
  const seen = new Set<string>();
  const optimistic: Pinboard[] = [];

  for (const id of orderedIds) {
    const board = byId.get(id);
    if (board && !seen.has(id)) {
      seen.add(id);
      optimistic.push({ ...board, sort_order: optimistic.length });
    }
  }
  for (const board of current) {
    if (!seen.has(board.id)) {
      seen.add(board.id);
      optimistic.push({ ...board, sort_order: optimistic.length });
    }
  }

  const unchanged =
    optimistic.length === current.length &&
    optimistic.every((board, idx) => board.id === current[idx]?.id);
  if (unchanged) {
    return;
  }

  _pinboards.set(optimistic);
  const beforeRev = APasteEngine.getRevision();

  try {
    const raw = await APasteEngine.reorderPinboards(
      JSON.stringify(optimistic.map((b) => b.id)),
    );
    const persisted = parseJsonSafe<Pinboard[]>(
      raw,
      "reorderPinboards",
      reportStoreError,
      (v): v is Pinboard[] => Array.isArray(v) && v.every(isPinboard),
    );
    if (persisted) {
      batch(() => {
        _pinboards.set(persisted);
        _errorMessage.set(null);
      });
      syncRevisionIfExpected(beforeRev);
    } else {
      await refreshPinboards();
    }
  } catch (err) {
    reportStoreError(`reorderPinboards: ${toErrorMessage(err)}`);
    await refreshPinboards();
  }
}

/** Deletes a pinboard by ID and resets the active tab to `"all"` if needed. */
export async function deletePinboard(id: string): Promise<void> {
  try {
    const deleted = await APasteEngine.deletePinboard(id);
    if (_activePinboardId() === id) {
      batch(() => {
        clearRenameState();
        _activePinboardId.set("all");
        _selectedIndex.set(0);
        _scrollToLatestSeq.update((n) => n + 1);
      });
    }
    _errorMessage.set(null);
    if (deleted) {
      await Promise.all([refreshPinboards(), refreshClips()]);
    }
  } catch (err) {
    reportStoreError(`deletePinboard: ${toErrorMessage(err)}`);
  }
}

/** Assigns a clip to a pinboard and refreshes clips and pinboard counts. */
export async function assignToPinboard(clipId: string, pinboardId: string): Promise<void> {
  try {
    await APasteEngine.assignPinboard(clipId, pinboardId);
    const board = _pinboards().find((b) => b.id === pinboardId);
    batch(() => {
      _errorMessage.set(null);
      if (board) {
        _statusMessage.set(t("status.addedToPinboard", { name: board.name }));
      }
    });
    await Promise.all([refreshClips(), refreshPinboards()]);
  } catch (err) {
    reportStoreError(`assignToPinboard: ${toErrorMessage(err)}`);
  }
}

/** Removes a clip from a pinboard and refreshes clips and pinboard counts. */
export async function removeFromPinboard(clipId: string, pinboardId: string): Promise<void> {
  try {
    await APasteEngine.removeFromPinboard(clipId, pinboardId);
    batch(() => {
      _errorMessage.set(null);
      _statusMessage.set(t("status.removedFromPinboard"));
    });
    await Promise.all([refreshClips(), refreshPinboards()]);
  } catch (err) {
    reportStoreError(`removeFromPinboard: ${toErrorMessage(err)}`);
  }
}

/** Moves a clip from one pinboard to another and refreshes clips and pinboard counts. */
export async function moveClipToPinboard(
  clipId: string,
  fromPinboardId: string,
  toPinboardId: string,
): Promise<void> {
  if (!toPinboardId || toPinboardId === "all" || fromPinboardId === toPinboardId) {
    return;
  }
  try {
    await APasteEngine.assignPinboard(clipId, toPinboardId);
    if (fromPinboardId && fromPinboardId !== "all") {
      await APasteEngine.removeFromPinboard(clipId, fromPinboardId);
    }
    const board = _pinboards().find((b) => b.id === toPinboardId);
    batch(() => {
      _errorMessage.set(null);
      if (board) {
        _statusMessage.set(t("status.movedToPinboard", { name: board.name }));
      }
    });
    await Promise.all([refreshClips(), refreshPinboards()]);
  } catch (err) {
    reportStoreError(`moveClipToPinboard: ${toErrorMessage(err)}`);
  }
}

/** Lazily reads a relative media asset as a `data:` URI and caches it in reactive state. */
export async function loadMediaDataUrl(relPath: string): Promise<string | null> {
  if (!relPath) {
    return null;
  }
  const cached = _mediaCache()[relPath];
  if (cached) {
    return cached;
  }
  const inFlight = pendingMediaLoads.get(relPath);
  if (inFlight) {
    return inFlight;
  }

  const task = (async (): Promise<string | null> => {
    try {
      const dataUrl = await APasteEngine.readMediaDataUrl(relPath);
      if (dataUrl) {
        _mediaCache.update((prev) => ({ ...prev, [relPath]: dataUrl }));
      }
      return dataUrl || null;
    } catch (err) {
      reportStoreError(`loadMediaDataUrl: ${toErrorMessage(err)}`);
      return null;
    } finally {
      pendingMediaLoads.delete(relPath);
    }
  })();

  pendingMediaLoads.set(relPath, task);
  return task;
}

/**
 * Deterministically ingests a synthetic clip payload (for automated tests and headless validation)
 * and refreshes clips and Paste Stack state.
 */
export async function ingestTestClip(
  payload: Record<string, unknown>,
): Promise<ClipItem | null> {
  try {
    const raw = await APasteEngine.ingestClip(JSON.stringify(payload));
    const item = parseJsonSafe<ClipItem | null>(
      raw,
      "ingestTestClip",
      reportStoreError,
      (v): v is ClipItem | null => v === null || isClipItem(v),
    );
    _errorMessage.set(null);
    await Promise.all([refreshClips(), refreshPasteStack()]);
    return item;
  } catch (err) {
    reportStoreError(`ingestTestClip: ${toErrorMessage(err)}`);
    return null;
  }
}
