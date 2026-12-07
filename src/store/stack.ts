import { batch, computed, signal } from "nsh";
import { t } from "nsh/i18n";
import { APasteEngine } from "apaste-native";
import type { ClipItem, PasteStackState, StackPasteResponse } from "./types";
import { isRecord, parseJsonSafe, toErrorMessage } from "./utils";
import {
  capturedTargetHint,
  closeDrawer,
  isDrawerOpen,
  refreshClips,
  reportStoreError,
  setStatusMessage,
  syncRevisionIfExpected,
} from "./clipboard";

// Private reactive signals — never exported directly.
const _stackEnabled = signal<boolean>(false);
const _stackItems = signal<ClipItem[]>([]);
const _stackCount = computed<number>(() => _stackItems().length);

function isPasteStackState(value: unknown): value is PasteStackState {
  return (
    isRecord(value) &&
    typeof value.enabled === "boolean" &&
    Array.isArray(value.items)
  );
}

function isStackPasteResponse(value: unknown): value is StackPasteResponse {
  return (
    isRecord(value) &&
    isRecord(value.paste_result) &&
    typeof value.paste_result.status === "string" &&
    typeof value.paste_result.needs_accessibility === "boolean" &&
    isPasteStackState(value.stack_state)
  );
}

function applyStackState(state: PasteStackState): void {
  batch(() => {
    _stackEnabled.set(state.enabled);
    _stackItems.set(state.items);
  });
}

function applyStackResponseFromRaw(raw: string, context: string): PasteStackState | null {
  const parsed = parseJsonSafe<PasteStackState>(
    raw,
    context,
    reportStoreError,
    isPasteStackState,
  );
  if (!parsed) {
    return null;
  }
  applyStackState(parsed);
  reportStoreError(null);
  return parsed;
}

// ============================================================================
// Read-only Accessors
// ============================================================================

/** Whether Paste Stack FIFO auto-capture mode is currently active. */
export function isPasteStackEnabled(): boolean {
  return _stackEnabled();
}

/** Ordered FIFO list of clips currently queued in the Paste Stack. */
export function pasteStackItems(): ClipItem[] {
  return _stackItems();
}

/** Computed count of queued items in the Paste Stack. */
export function pasteStackCount(): number {
  return _stackCount();
}

// ============================================================================
// Semantic Actions
// ============================================================================

/** Reloads the current Paste Stack state from the native engine. */
export async function refreshPasteStack(): Promise<void> {
  try {
    const raw = await APasteEngine.getPasteStackState();
    applyStackResponseFromRaw(raw, "refreshPasteStack");
  } catch (err) {
    reportStoreError(`refreshPasteStack: ${toErrorMessage(err)}`);
  }
}

/** Enables or disables Paste Stack auto-capture mode. */
export async function setPasteStackEnabled(enabled: boolean): Promise<void> {
  const beforeRev = APasteEngine.getRevision();
  try {
    const raw = await APasteEngine.setPasteStackEnabled(enabled);
    if (applyStackResponseFromRaw(raw, "setPasteStackEnabled")) {
      syncRevisionIfExpected(beforeRev);
    }
  } catch (err) {
    reportStoreError(`setPasteStackEnabled: ${toErrorMessage(err)}`);
  }
}

/** Toggles Paste Stack auto-capture mode on/off. */
export async function togglePasteStack(): Promise<void> {
  await setPasteStackEnabled(!_stackEnabled());
}

/** Appends an existing clip ID to the back of the Paste Stack queue. */
export async function pushToPasteStack(itemId: string): Promise<void> {
  const beforeRev = APasteEngine.getRevision();
  try {
    const raw = await APasteEngine.pushPasteStack(itemId);
    if (applyStackResponseFromRaw(raw, "pushToPasteStack")) {
      syncRevisionIfExpected(beforeRev);
    }
  } catch (err) {
    reportStoreError(`pushToPasteStack: ${toErrorMessage(err)}`);
  }
}

/** Removes a clip ID from the Paste Stack queue. */
export async function removeFromPasteStack(itemId: string): Promise<void> {
  const beforeRev = APasteEngine.getRevision();
  try {
    const raw = await APasteEngine.removePasteStackItem(itemId);
    if (applyStackResponseFromRaw(raw, "removeFromPasteStack")) {
      syncRevisionIfExpected(beforeRev);
    }
  } catch (err) {
    reportStoreError(`removeFromPasteStack: ${toErrorMessage(err)}`);
  }
}

/** Clears all items currently queued in the Paste Stack. */
export async function clearPasteStack(): Promise<void> {
  const beforeRev = APasteEngine.getRevision();
  try {
    const raw = await APasteEngine.clearPasteStack();
    if (applyStackResponseFromRaw(raw, "clearPasteStack")) {
      syncRevisionIfExpected(beforeRev);
    }
  } catch (err) {
    reportStoreError(`clearPasteStack: ${toErrorMessage(err)}`);
  }
}

/**
 * Pops the next item from the Paste Stack, writes it to the OS clipboard,
 * and injects paste into `targetHint` (falling back to the drawer's captured target).
 */
export async function pasteNextFromStack(
  plainTextOnly?: boolean,
  targetHint?: string | null,
): Promise<StackPasteResponse | null> {
  const effectiveTarget =
    targetHint !== undefined ? targetHint : capturedTargetHint();
  if (isDrawerOpen()) {
    closeDrawer();
  }

  try {
    const raw = await APasteEngine.pasteNextFromStack(
      plainTextOnly ?? null,
      effectiveTarget,
    );
    const response = parseJsonSafe<StackPasteResponse>(
      raw,
      "pasteNextFromStack",
      reportStoreError,
      isStackPasteResponse,
    );
    if (!response) {
      return null;
    }

    applyStackState(response.stack_state);

    if (!response.pasted_item) {
      setStatusMessage(t("status.stackEmpty"));
      reportStoreError(null);
      return response;
    }

    const { paste_result: result } = response;
    if (result.status === "pasted") {
      setStatusMessage(t("status.stackPasted"));
      reportStoreError(null);
    } else if (result.needs_accessibility) {
      setStatusMessage(t("status.accessibilityFallback"));
      reportStoreError(null);
    } else if (result.status === "copied_only") {
      setStatusMessage(t("status.copiedOnly"));
      reportStoreError(null);
    } else {
      const msg = result.message ?? t("status.copiedOnly");
      reportStoreError(msg);
      setStatusMessage(msg);
    }

    await refreshClips();
    return response;
  } catch (err) {
    reportStoreError(`pasteNextFromStack: ${toErrorMessage(err)}`);
    return null;
  }
}
