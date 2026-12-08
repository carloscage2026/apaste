import { APasteEngine } from "apaste-native";

/** Settings fields whose shortcut can be served by the native hotkey hook. */
export type NativeHotkeyId = "hotkey" | "stack_hotkey";

/**
 * How often the native hotkey flags are polled while at least one hotkey is registered.
 * The engine cannot call back into JS, so a press is picked up by polling; 50 ms is far below
 * what a person notices when a drawer opens.
 */
const NATIVE_HOTKEY_POLL_MS = 50;

interface NativeHotkeyBinding {
  shortcut: string;
  onTrigger: () => void;
}

// Module-private on purpose: only the bridge functions below read or change it.
const bindings = new Map<NativeHotkeyId, NativeHotkeyBinding>();
let pollTimer: ReturnType<typeof setInterval> | undefined;

// The engine runs each call with `blocking(...)`, a `spawn_blocking` task that starts at once on
// a thread pool, and nothing orders two tasks that are in flight together. Recording a shortcut
// issues an unregister and, a moment later, a register of the same shortcut; if the register ran
// first, the unregister would then remove the binding just made and the hotkey would stay dead.
// Sending the calls one at a time, in the order they were made, rules that out.
let engineQueue: Promise<unknown> = Promise.resolve();

function enqueueEngineCall<T>(call: () => Promise<T>): Promise<T> {
  const result = engineQueue.then(call);
  engineQueue = result.then(
    () => undefined,
    () => undefined,
  );
  return result;
}

function isNativeHotkeyId(value: unknown): value is NativeHotkeyId {
  return value === "hotkey" || value === "stack_hotkey";
}

/** Parses the JSON id list returned by the engine, ignoring anything unexpected. */
function parseFiredIds(raw: string): NativeHotkeyId[] {
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter(isNativeHotkeyId) : [];
  } catch {
    return [];
  }
}

let polling = false;

async function pollOnce(): Promise<void> {
  if (polling || typeof APasteEngine.drainNativeHotkeyEvents !== "function") {
    return;
  }
  polling = true;
  try {
    // The engine answers synchronously, so this await costs one microtask. It keeps the poll
    // working when a bridge answers asynchronously, as the headless test runner's stand-ins do.
    const raw = await APasteEngine.drainNativeHotkeyEvents();
    for (const id of parseFiredIds(raw)) {
      try {
        bindings.get(id)?.onTrigger();
      } catch {
        // A failing handler must not stop the other hotkeys from firing.
      }
    }
  } catch {
    // Ignore transient errors; the next tick polls again.
  } finally {
    polling = false;
  }
}

/** Runs the poll timer exactly while some native hotkey is registered. */
function syncPollTimer(): void {
  if (bindings.size > 0) {
    if (pollTimer === undefined) {
      pollTimer = setInterval(() => {
        void pollOnce();
      }, NATIVE_HOTKEY_POLL_MS);
    }
  } else if (pollTimer !== undefined) {
    clearInterval(pollTimer);
    pollTimer = undefined;
  }
}

/**
 * Registers a global hotkey served by the native low-level keyboard hook, the fallback for
 * Windows-key combinations such as `win+v` that the system shell reserves and `GlobalShortcut`
 * is refused. `onTrigger` runs each time the hotkey is pressed.
 *
 * Resolves `false` when the engine cannot serve the shortcut (no Windows key, taken by another
 * hotkey, or a platform without the hook), so the caller reports it as occupied.
 */
export async function registerNativeHotkey(
  id: NativeHotkeyId,
  shortcut: string,
  onTrigger: () => void,
): Promise<boolean> {
  if (typeof APasteEngine.registerNativeHotkey !== "function") {
    return false;
  }
  return enqueueEngineCall(async () => {
    let registered = false;
    try {
      registered = await APasteEngine.registerNativeHotkey(id, shortcut);
    } catch {
      registered = false;
    }
    if (registered) {
      bindings.set(id, { shortcut, onTrigger });
      syncPollTimer();
    }
    return registered;
  });
}

/**
 * Removes the native hotkey `id`, but only while it still holds `shortcut`: settings changes
 * re-register while the previous unregister is still in flight, and a late call for the old
 * shortcut must not remove its replacement.
 */
export async function unregisterNativeHotkey(
  id: NativeHotkeyId,
  shortcut: string,
): Promise<void> {
  await enqueueEngineCall(async () => {
    // Inside the queue, so a register still in flight has recorded its binding by now.
    if (bindings.get(id)?.shortcut === shortcut) {
      bindings.delete(id);
      syncPollTimer();
    }
    if (typeof APasteEngine.unregisterNativeHotkey !== "function") {
      return;
    }
    try {
      await APasteEngine.unregisterNativeHotkey(id, shortcut);
    } catch {
      // Ignore errors when the engine is unavailable or already shut down.
    }
  });
}

/** Removes every native hotkey and stops the hook; used when the app quits. */
export async function stopNativeHotkeys(): Promise<void> {
  await enqueueEngineCall(async () => {
    bindings.clear();
    syncPollTimer();
    if (typeof APasteEngine.stopNativeHotkeys !== "function") {
      return;
    }
    try {
      await APasteEngine.stopNativeHotkeys();
    } catch {
      // Ignore shutdown errors when the engine is unavailable or already stopped.
    }
  });
}
