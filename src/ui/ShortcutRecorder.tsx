import { cleanup, effect, keymap, platform, signal, Text, View } from "nsh";
import type { KeyEvent, OS, ViewRef } from "nsh";
import { Badge } from "./Badge";
import { Button } from "./Button";

/** Reason a captured key event cannot be used as a global shortcut. */
export type ShortcutInvalidReason = "needs_modifier" | "reserved" | "unsupported";

/** Outcome of normalizing a hardware {@link KeyEvent} for shortcut recording. */
export type NormalizedKeyResult =
  | { kind: "cancel" }
  | { kind: "clear" }
  | { kind: "modifier_only"; modifiers: string[] }
  | { kind: "invalid"; reason: ShortcutInvalidReason }
  | { kind: "shortcut"; canonical: string; display: string };

/** Hardware key event delivered by an optional native OS keyboard capture hook. */
export interface CapturedKeyEvent {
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

/** Optional native keyboard hook adapter injected by desktop windows while recording. */
export interface ShortcutCaptureAdapter {
  /** Starts OS-level keyboard interception; returns `true` when active. */
  start: () => Promise<boolean>;
  /** Stops OS-level keyboard interception cleanly. */
  stop: () => Promise<void>;
  /** Drains queued hardware key events captured since the previous poll. */
  drain: () => Promise<CapturedKeyEvent[]>;
}

/** Props for {@link ShortcutRecorder}. */
export interface ShortcutRecorderProps {
  /** Field label displayed above the recorder box. */
  label: string;
  /** Current canonical shortcut string (empty string when unset). */
  value: string;
  /** Optional default shortcut used by the reset button. */
  defaultValue?: string;
  /** Other shortcuts that would conflict if recorded here. */
  conflictValues?: ReadonlyArray<string>;
  /** External registration error (e.g. OS global hotkey already occupied). */
  registrationError?: string | null;
  /** Placeholder shown when no shortcut is set and not recording. */
  placeholder?: string;
  /** Prompt shown inside the recorder while listening for keys. */
  recordingHint?: string;
  /** Label for the clear button. */
  clearLabel?: string;
  /** Label for the reset-to-default button. */
  resetLabel?: string;
  /** Error text when a non-function key is pressed without modifiers. */
  errorNeedsModifier?: string;
  /** Error text when a system-reserved keystroke is pressed. */
  errorReserved?: string;
  /** Error text when the recorded shortcut matches `conflictValues`. */
  errorConflict?: string;
  /** Error text when an unsupported key is pressed. */
  errorUnsupported?: string;
  /** Hint shown when recording was interrupted by OS/external shortcut stealing focus. */
  errorInterrupted?: string;
  /** Whether the host window currently holds OS keyboard focus (defaults to `true`). */
  windowFocused?: boolean;
  /** Optional native low-level keyboard hook adapter to intercept external shortcuts. */
  captureAdapter?: ShortcutCaptureAdapter;
  /** Disables recording, clearing, and resetting. */
  disabled?: boolean;
  /** Accessible name override for screen readers. */
  accessibilityLabel?: string;
  /** Accessible hint override for screen readers. */
  accessibilityHint?: string;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Additional layout classes applied to the outer container. */
  class?: string;
  /** Invoked when a shortcut is recorded, cleared (`""`), or reset. */
  onChange: (shortcut: string) => void;
  /** Invoked when recording starts or stops. */
  onRecordingChange?: (recording: boolean) => void;
}

const DEFAULT_PLACEHOLDER = "Click to record shortcut";
const DEFAULT_RECORDING_HINT = "Press shortcut keys… (Esc to cancel)";
const DEFAULT_CLEAR_LABEL = "Clear";
const DEFAULT_RESET_LABEL = "Reset";
const DEFAULT_ERROR_NEEDS_MODIFIER =
  "Include a modifier key (Ctrl, Alt, Shift, or Cmd/Win) or use a function key";
const DEFAULT_ERROR_RESERVED = "This shortcut is reserved by the system";
const DEFAULT_ERROR_CONFLICT = "This shortcut is already used by another action";
const DEFAULT_ERROR_UNSUPPORTED = "This key cannot be used as a global shortcut";
const DEFAULT_ERROR_INTERRUPTED =
  "Previous shortcut may have been intercepted by the system or another app — press another key combination";
const NATIVE_CAPTURE_POLL_MS = 25;
const BLUR_DEFER_MS = 30;

const APPLE_RESERVED_SHORTCUTS = new Set([
  "cmd+q",
  "cmd+h",
  "cmd+m",
  "ctrl+cmd+f",
]);

const NON_APPLE_RESERVED_SHORTCUTS = new Set([
  "ctrl+q",
  "alt+f4",
  "win+l",
  "f11",
]);

const CODE_KEY_MAP: Record<string, string> = {
  Space: "space",
  Minus: "minus",
  Equal: "plus",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Backquote: "`",
  ArrowUp: "up",
  ArrowDown: "down",
  ArrowLeft: "left",
  ArrowRight: "right",
  Home: "home",
  End: "end",
  PageUp: "pageup",
  PageDown: "pagedown",
  Tab: "tab",
  Enter: "enter",
  Insert: "insert",
  Escape: "escape",
  Backspace: "backspace",
  Delete: "delete",
};

const NAMED_KEY_MAP: Record<string, string> = {
  " ": "space",
  space: "space",
  spacebar: "space",
  arrowup: "up",
  up: "up",
  arrowdown: "down",
  down: "down",
  arrowleft: "left",
  left: "left",
  arrowright: "right",
  right: "right",
  home: "home",
  end: "end",
  pageup: "pageup",
  pagedown: "pagedown",
  tab: "tab",
  enter: "enter",
  return: "enter",
  insert: "insert",
  escape: "escape",
  esc: "escape",
  backspace: "backspace",
  delete: "delete",
  del: "delete",
};

const SHIFTED_US_KEY_MAP: Record<string, string> = {
  "!": "1",
  "@": "2",
  "#": "3",
  "$": "4",
  "%": "5",
  "^": "6",
  "&": "7",
  "*": "8",
  "(": "9",
  ")": "0",
  "_": "minus",
  "+": "plus",
  "{": "[",
  "}": "]",
  "|": "\\",
  ":": ";",
  "\"": "'",
  "<": ",",
  ">": ".",
  "?": "/",
  "~": "`",
};

const UNSHIFTED_PUNCTUATION = new Set([
  "[",
  "]",
  "\\",
  ";",
  "'",
  ",",
  ".",
  "/",
  "`",
]);

const MODIFIER_CODES = new Set([
  "ControlLeft",
  "ControlRight",
  "ShiftLeft",
  "ShiftRight",
  "AltLeft",
  "AltRight",
  "MetaLeft",
  "MetaRight",
  "OSLeft",
  "OSRight",
  "SuperLeft",
  "SuperRight",
  "AltGraph",
]);

const MODIFIER_KEYS = new Set([
  "control",
  "ctrl",
  "shift",
  "alt",
  "option",
  "meta",
  "os",
  "super",
  "win",
  "command",
  "cmd",
  "altgraph",
]);

function isAppleOS(os: OS): boolean {
  return os === "macos" || os === "ios";
}

function platformModifierToken(os: OS): "cmd" | "win" {
  return isAppleOS(os) ? "cmd" : "win";
}

function isCtrlKey(e: KeyEvent): boolean {
  const lowerKey = e.key.toLowerCase();
  return (
    e.code === "ControlLeft" ||
    e.code === "ControlRight" ||
    lowerKey === "control" ||
    lowerKey === "ctrl"
  );
}

function isAltKey(e: KeyEvent): boolean {
  if (e.key.toLowerCase() === "altgraph" || e.code === "AltGraph") {
    return false;
  }
  const lowerKey = e.key.toLowerCase();
  return (
    e.code === "AltLeft" ||
    e.code === "AltRight" ||
    lowerKey === "alt" ||
    lowerKey === "option"
  );
}

function isShiftKey(e: KeyEvent): boolean {
  const lowerKey = e.key.toLowerCase();
  return (
    e.code === "ShiftLeft" ||
    e.code === "ShiftRight" ||
    lowerKey === "shift"
  );
}

function isPlatformKey(e: KeyEvent): boolean {
  const lowerKey = e.key.toLowerCase();
  return (
    e.code === "MetaLeft" ||
    e.code === "MetaRight" ||
    e.code === "OSLeft" ||
    e.code === "OSRight" ||
    e.code === "SuperLeft" ||
    e.code === "SuperRight" ||
    lowerKey === "meta" ||
    lowerKey === "os" ||
    lowerKey === "super" ||
    lowerKey === "win" ||
    lowerKey === "command" ||
    lowerKey === "cmd"
  );
}

function isModifierOnlyKey(e: KeyEvent): boolean {
  if (e.code && MODIFIER_CODES.has(e.code)) {
    return true;
  }
  return MODIFIER_KEYS.has(e.key.toLowerCase());
}

function isFunctionKey(key: string): boolean {
  return /^f([1-9]|1[0-9]|2[0-4])$/.test(key);
}

function buildCanonicalModifiers(
  flags: {
    ctrl: boolean;
    alt: boolean;
    shift: boolean;
    platform: boolean;
  },
  os: OS,
): string[] {
  const modifiers: string[] = [];
  if (flags.ctrl) modifiers.push("ctrl");
  if (flags.alt) modifiers.push("alt");
  if (flags.shift) modifiers.push("shift");
  if (flags.platform) modifiers.push(platformModifierToken(os));
  return modifiers;
}

function mapCodeToKey(code: string): string | null {
  const mapped = CODE_KEY_MAP[code];
  if (mapped !== undefined) {
    return mapped;
  }

  const letterMatch = /^Key([A-Z])$/.exec(code);
  if (letterMatch) {
    return letterMatch[1].toLowerCase();
  }

  const digitMatch = /^Digit([0-9])$/.exec(code);
  if (digitMatch) {
    return digitMatch[1];
  }

  const fnMatch = /^F([1-9]|1[0-9]|2[0-4])$/.exec(code);
  if (fnMatch) {
    return `f${fnMatch[1]}`;
  }

  return null;
}

function mapLogicalKeyToKey(key: string, shiftHeld: boolean): string | null {
  if (!key || key === "Unidentified") {
    return null;
  }

  const lower = key.toLowerCase();
  const named = NAMED_KEY_MAP[lower];
  if (named !== undefined) {
    return named;
  }

  const fnMatch = /^f([1-9]|1[0-9]|2[0-4])$/.exec(lower);
  if (fnMatch) {
    return `f${fnMatch[1]}`;
  }

  if (key.length !== 1) {
    return null;
  }

  if (/^[a-zA-Z0-9]$/.test(key)) {
    return lower;
  }
  if (key === "-") {
    return "minus";
  }
  if (key === "=") {
    return "plus";
  }
  if (UNSHIFTED_PUNCTUATION.has(key)) {
    return key;
  }
  if (shiftHeld) {
    return SHIFTED_US_KEY_MAP[key] ?? null;
  }

  return null;
}

function fallbackTokenDisplay(tokenValue: string): string {
  const lower = tokenValue.toLowerCase();
  switch (lower) {
    case "ctrl":
    case "control":
      return "Ctrl";
    case "alt":
    case "option":
    case "opt":
      return "Alt";
    case "shift":
      return "Shift";
    case "cmd":
    case "command":
    case "meta":
      return "Cmd";
    case "win":
    case "super":
      return "Win";
    case "mod":
    case "cmdorctrl":
      return "Mod";
    case "plus":
      return "=";
    case "minus":
      return "-";
    case "space":
      return "Space";
    case "enter":
      return "Enter";
    case "escape":
      return "Esc";
    case "tab":
      return "Tab";
    case "backspace":
      return "Backspace";
    case "delete":
      return "Delete";
    case "insert":
      return "Insert";
    case "up":
      return "Up";
    case "down":
      return "Down";
    case "left":
      return "Left";
    case "right":
      return "Right";
    case "home":
      return "Home";
    case "end":
      return "End";
    case "pageup":
      return "PageUp";
    case "pagedown":
      return "PageDown";
    default:
      if (lower.length === 1) {
        return lower.toUpperCase();
      }
      if (isFunctionKey(lower)) {
        return lower.toUpperCase();
      }
      return lower.charAt(0).toUpperCase() + lower.slice(1);
  }
}

function fallbackFormatShortcut(shortcut: string): string {
  const parts = shortcut
    .split("+")
    .map((part) => part.trim())
    .filter((part) => part.length > 0);
  return parts.map(fallbackTokenDisplay).join("+");
}

function canonicalizeShortcutString(shortcut: string, os: OS): string {
  const parts = shortcut
    .split("+")
    .map((part) => part.trim().toLowerCase())
    .filter((part) => part.length > 0);
  if (parts.length === 0) {
    return "";
  }

  const keyRaw = parts[parts.length - 1];
  const modsRaw = parts.slice(0, -1);

  let ctrl = false;
  let alt = false;
  let shift = false;
  let platformMod = false;

  for (const mod of modsRaw) {
    if (mod === "ctrl" || mod === "control") {
      ctrl = true;
    } else if (mod === "alt" || mod === "option" || mod === "opt") {
      alt = true;
    } else if (mod === "shift") {
      shift = true;
    } else if (
      mod === "cmd" ||
      mod === "command" ||
      mod === "meta" ||
      mod === "super" ||
      mod === "win"
    ) {
      platformMod = true;
    } else if (mod === "mod" || mod === "cmdorctrl") {
      if (isAppleOS(os)) {
        platformMod = true;
      } else {
        ctrl = true;
      }
    }
  }

  const normalizedKey =
    keyRaw === "="
      ? "plus"
      : keyRaw === "-"
        ? "minus"
        : NAMED_KEY_MAP[keyRaw] ?? keyRaw;

  const mods = buildCanonicalModifiers(
    { ctrl, alt, shift, platform: platformMod },
    os,
  );
  return mods.length > 0 ? `${mods.join("+")}+${normalizedKey}` : normalizedKey;
}

function hasShortcutConflict(
  shortcut: string,
  conflictValues: ReadonlyArray<string> | undefined,
  os: OS,
): boolean {
  if (!conflictValues || conflictValues.length === 0) {
    return false;
  }
  const target = canonicalizeShortcutString(shortcut, os);
  if (!target) {
    return false;
  }
  return conflictValues.some(
    (other) => canonicalizeShortcutString(other, os) === target,
  );
}

function formatModifiersPreview(
  modifiers: ReadonlyArray<string>,
  os: OS,
): string {
  if (modifiers.length === 0) {
    return "";
  }
  if (isAppleOS(os)) {
    const symbols = modifiers.map((mod) => {
      switch (mod) {
        case "ctrl":
          return "⌃";
        case "alt":
          return "⌥";
        case "shift":
          return "⇧";
        case "cmd":
          return "⌘";
        default:
          return fallbackTokenDisplay(mod);
      }
    });
    return `${symbols.join("")}…`;
  }
  return `${modifiers.map(fallbackTokenDisplay).join("+")}+…`;
}

/**
 * Formats a canonical NSH keystroke string (e.g. `"ctrl+shift+v"`) into a
 * platform-native display string using `keymap.label`, falling back safely if
 * `keymap.label` rejects or is unavailable.
 */
export function formatShortcutDisplay(shortcut: string): string {
  const trimmed = shortcut.trim();
  if (!trimmed) {
    return "";
  }
  try {
    return keymap.label(trimmed);
  } catch {
    return fallbackFormatShortcut(trimmed);
  }
}

/**
 * Normalizes a hardware {@link KeyEvent} into a canonical NSH shortcut, a
 * live modifier preview, a cancel/clear action, or a validation error.
 */
export function normalizeKeyEvent(e: KeyEvent, os: OS): NormalizedKeyResult {
  const isAltGraph = e.modifiers.altGraph;

  if (isModifierOnlyKey(e)) {
    const isAltGraphKey =
      e.code === "AltGraph" || e.key.toLowerCase() === "altgraph";
    const modifiers = buildCanonicalModifiers(
      {
        ctrl: !isAltGraph && !isAltGraphKey && (e.modifiers.control || isCtrlKey(e)),
        alt: !isAltGraph && !isAltGraphKey && (e.modifiers.alt || isAltKey(e)),
        shift: e.modifiers.shift || (!isAltGraphKey && isShiftKey(e)),
        platform: e.modifiers.platform || (!isAltGraphKey && isPlatformKey(e)),
      },
      os,
    );
    return { kind: "modifier_only", modifiers };
  }

  // On Windows, AltGr synthesizes Ctrl+Alt to type characters from the AltGr level.
  // Reject it unless another genuine shortcut modifier (Shift or Cmd/Win) is held.
  if (isAltGraph && !e.modifiers.shift && !e.modifiers.platform) {
    return { kind: "invalid", reason: "needs_modifier" };
  }

  const mods = buildCanonicalModifiers(
    {
      ctrl: !isAltGraph && e.modifiers.control,
      alt: !isAltGraph && e.modifiers.alt,
      shift: e.modifiers.shift,
      platform: e.modifiers.platform,
    },
    os,
  );

  const mappedKey = e.code
    ? mapCodeToKey(e.code)
    : mapLogicalKeyToKey(e.key, e.modifiers.shift);

  if (mappedKey === null) {
    return { kind: "invalid", reason: "unsupported" };
  }

  if (mods.length === 0) {
    if (mappedKey === "escape") {
      return { kind: "cancel" };
    }
    if (mappedKey === "backspace" || mappedKey === "delete") {
      return { kind: "clear" };
    }
    if (!isFunctionKey(mappedKey)) {
      return { kind: "invalid", reason: "needs_modifier" };
    }
  }

  const canonical =
    mods.length > 0 ? `${mods.join("+")}+${mappedKey}` : mappedKey;

  const reservedSet = isAppleOS(os)
    ? APPLE_RESERVED_SHORTCUTS
    : NON_APPLE_RESERVED_SHORTCUTS;
  if (reservedSet.has(canonical)) {
    return { kind: "invalid", reason: "reserved" };
  }

  return {
    kind: "shortcut",
    canonical,
    display: formatShortcutDisplay(canonical),
  };
}

/**
 * Accessible keyboard shortcut recorder wrapping a focusable `View` with
 * live modifier preview, validation, conflict detection, and clear/reset actions.
 */
export function ShortcutRecorder(props: ShortcutRecorderProps) {
  const recording = signal(false);
  const suspendedByWindowBlur = signal(false);
  const nativeCaptureActive = signal(false);
  const activeModifiers = signal<string[]>([]);
  const validationError = signal<
    ShortcutInvalidReason | "conflict" | "interrupted" | null
  >(null);

  let recorderRef: ViewRef | undefined;
  let blurTimer: ReturnType<typeof setTimeout> | undefined;
  let lastReportedActive = false;

  const isWindowFocused = () => props.windowFocused !== false;
  const isActivelyRecording = () => recording() && !suspendedByWindowBlur();

  const clearBlurTimer = () => {
    if (blurTimer !== undefined) {
      clearTimeout(blurTimer);
      blurTimer = undefined;
    }
  };

  const syncRecordingChange = () => {
    const active = isActivelyRecording();
    if (active === lastReportedActive) {
      return;
    }
    lastReportedActive = active;
    props.onRecordingChange?.(active);
  };

  const setRecording = (next: boolean) => {
    clearBlurTimer();
    if (!next) {
      suspendedByWindowBlur.set(false);
      activeModifiers.set([]);
    }
    if (recording() !== next) {
      recording.set(next);
    }
    syncRecordingChange();
  };

  const suspendForWindowBlur = () => {
    clearBlurTimer();
    if (!recording()) {
      return;
    }
    activeModifiers.set([]);
    suspendedByWindowBlur.set(true);
    validationError.set("interrupted");
    syncRecordingChange();
  };

  const placeholderText = () => props.placeholder ?? DEFAULT_PLACEHOLDER;
  const recordingHintText = () => props.recordingHint ?? DEFAULT_RECORDING_HINT;
  const clearLabelText = () => props.clearLabel ?? DEFAULT_CLEAR_LABEL;
  const resetLabelText = () => props.resetLabel ?? DEFAULT_RESET_LABEL;

  const displayText = () => formatShortcutDisplay(props.value);
  const modifierPreviewText = () =>
    formatModifiersPreview(activeModifiers(), platform.os);

  const showClear = () =>
    !props.disabled && props.value.trim().length > 0;

  const canReset = () => {
    if (props.disabled || props.defaultValue === undefined) {
      return false;
    }
    return (
      canonicalizeShortcutString(props.value, platform.os) !==
      canonicalizeShortcutString(props.defaultValue, platform.os)
    );
  };

  const errorMessage = (): string | null => {
    const err = validationError();
    if (err === "needs_modifier") {
      return props.errorNeedsModifier ?? DEFAULT_ERROR_NEEDS_MODIFIER;
    }
    if (err === "reserved") {
      return props.errorReserved ?? DEFAULT_ERROR_RESERVED;
    }
    if (err === "conflict") {
      return props.errorConflict ?? DEFAULT_ERROR_CONFLICT;
    }
    if (err === "unsupported") {
      return props.errorUnsupported ?? DEFAULT_ERROR_UNSUPPORTED;
    }
    if (err === "interrupted") {
      return props.errorInterrupted ?? DEFAULT_ERROR_INTERRUPTED;
    }
    if (
      props.value.trim().length > 0 &&
      hasShortcutConflict(props.value, props.conflictValues, platform.os)
    ) {
      return props.errorConflict ?? DEFAULT_ERROR_CONFLICT;
    }
    if (props.registrationError) {
      return props.registrationError;
    }
    return null;
  };

  const startRecording = () => {
    if (props.disabled) {
      return;
    }
    clearBlurTimer();
    validationError.set(null);
    activeModifiers.set([]);
    suspendedByWindowBlur.set(false);
    setRecording(true);
    recorderRef?.focus();
  };

  const handleClear = () => {
    if (props.disabled) {
      return;
    }
    validationError.set(null);
    activeModifiers.set([]);
    setRecording(false);
    props.onChange("");
  };

  const handleReset = () => {
    if (props.disabled || props.defaultValue === undefined) {
      return;
    }
    validationError.set(null);
    activeModifiers.set([]);
    setRecording(false);
    props.onChange(props.defaultValue);
  };

  const processKeyDown = (e: KeyEvent) => {
    if (!isActivelyRecording() || props.disabled || e.repeat) {
      return;
    }

    const result = normalizeKeyEvent(e, platform.os);

    if (result.kind === "modifier_only") {
      validationError.set(null);
      activeModifiers.set(result.modifiers);
      return;
    }

    activeModifiers.set([]);

    if (result.kind === "cancel") {
      validationError.set(null);
      setRecording(false);
      return;
    }

    if (result.kind === "clear") {
      validationError.set(null);
      props.onChange("");
      setRecording(false);
      return;
    }

    if (result.kind === "invalid") {
      validationError.set(result.reason);
      return;
    }

    if (hasShortcutConflict(result.canonical, props.conflictValues, platform.os)) {
      validationError.set("conflict");
      return;
    }

    validationError.set(null);
    props.onChange(result.canonical);
    setRecording(false);
  };

  const processKeyUp = (e: KeyEvent) => {
    if (!isActivelyRecording() || props.disabled) {
      return;
    }

    if (isModifierOnlyKey(e)) {
      const isAltGraph = e.modifiers.altGraph;
      const remaining = buildCanonicalModifiers(
        {
          ctrl: !isAltGraph && e.modifiers.control && !isCtrlKey(e),
          alt: !isAltGraph && e.modifiers.alt && !isAltKey(e),
          shift: e.modifiers.shift && !isShiftKey(e),
          platform: e.modifiers.platform && !isPlatformKey(e),
        },
        platform.os,
      );
      activeModifiers.set(remaining);
      return;
    }

    activeModifiers.set([]);
  };

  const handleKeyDown = (e: KeyEvent) => {
    if (nativeCaptureActive()) {
      return;
    }
    processKeyDown(e);
  };

  const handleKeyUp = (e: KeyEvent) => {
    if (nativeCaptureActive()) {
      return;
    }
    processKeyUp(e);
  };

  const handleBlur = () => {
    if (!recording()) {
      return;
    }
    if (!isWindowFocused()) {
      suspendForWindowBlur();
      return;
    }
    // Defer internal blur slightly so OS window deactivation (which may emit View.onBlur
    // immediately before Window.onFocusChange(false)) suspends cleanly instead of cancelling.
    clearBlurTimer();
    blurTimer = setTimeout(() => {
      blurTimer = undefined;
      if (!recording()) {
        return;
      }
      if (!isWindowFocused()) {
        suspendForWindowBlur();
        return;
      }
      validationError.set(null);
      setRecording(false);
    }, BLUR_DEFER_MS);
  };

  effect(() => {
    const focused = isWindowFocused();
    if (!recording()) {
      return;
    }
    if (!focused) {
      suspendForWindowBlur();
    } else if (suspendedByWindowBlur()) {
      suspendedByWindowBlur.set(false);
      syncRecordingChange();
      recorderRef?.focus();
    }
  });

  effect(() => {
    const adapter = props.captureAdapter;
    if (!adapter || !isActivelyRecording() || props.disabled) {
      nativeCaptureActive.set(false);
      return;
    }

    let disposed = false;
    let draining = false;
    let pollTimer: ReturnType<typeof setInterval> | undefined;

    const toKeyEvent = (ev: CapturedKeyEvent): KeyEvent => ({
      key: ev.key,
      code: ev.code,
      repeat: ev.repeat,
      modifiers: ev.modifiers,
      defaultPrevented: true,
      // NSH 0.9 `KeyEvent` requires `timestamp`/`cancelled`. The native capture
      // hook carries no recorded time, so stamp the conversion time; desktop
      // key releases are never cancelled by the platform.
      timestamp: Date.now(),
      cancelled: false,
    });

    void adapter
      .start()
      .then((started) => {
        if (disposed) {
          if (started) {
            void adapter.stop();
          }
          return;
        }
        if (!started) {
          nativeCaptureActive.set(false);
          return;
        }
        nativeCaptureActive.set(true);
        pollTimer = setInterval(() => {
          if (disposed || draining || !isActivelyRecording()) {
            return;
          }
          draining = true;
          void adapter
            .drain()
            .then((events) => {
              if (disposed) {
                return;
              }
              for (const ev of events) {
                if (!isActivelyRecording()) {
                  break;
                }
                const keyEvent = toKeyEvent(ev);
                if (ev.kind === "keyDown") {
                  processKeyDown(keyEvent);
                } else {
                  processKeyUp(keyEvent);
                }
              }
            })
            .catch(() => {
              // Ignore transient native drain errors and keep fallback active.
            })
            .finally(() => {
              draining = false;
            });
        }, NATIVE_CAPTURE_POLL_MS);
      })
      .catch(() => {
        if (!disposed) {
          nativeCaptureActive.set(false);
        }
      });

    cleanup(() => {
      disposed = true;
      if (pollTimer !== undefined) {
        clearInterval(pollTimer);
      }
      nativeCaptureActive.set(false);
      void adapter.stop();
    });
  });

  cleanup(() => {
    clearBlurTimer();
    if (lastReportedActive) {
      lastReportedActive = false;
      props.onRecordingChange?.(false);
    }
  });

  return (
    <View
      testID={props.testID ? `${props.testID}-container` : undefined}
      class={props.class ? `gap-1.5 ${props.class}` : "gap-1.5"}
    >
      <Text class="text-xs font-medium text-foreground select-none">
        {props.label}
      </Text>

      <View class="flex-row items-center gap-2">
        <View
          ref={(node) => {
            recorderRef = node;
          }}
          testID={props.testID}
          focusable={!props.disabled}
          disabled={props.disabled}
          accessible
          role="button"
          accessibilityLabel={props.accessibilityLabel ?? props.label}
          accessibilityHint={
            props.accessibilityHint ??
            (recording() ? recordingHintText() : placeholderText())
          }
          accessibilityValue={{
            text: recording()
              ? modifierPreviewText() || recordingHintText()
              : displayText() || placeholderText(),
          }}
          captureKeys={isActivelyRecording() ? "all" : "none"}
          onPress={() => startRecording()}
          onKeyDown={(e) => handleKeyDown(e)}
          onKeyUp={(e) => handleKeyUp(e)}
          onBlur={() => handleBlur()}
          class="min-h-9 flex-1 flex-row items-center justify-between gap-2 rounded-(--radius) border bg-surface-elevated px-3 py-1.5 select-none transition-colors focus-visible:outline-2 focus-visible:outline-ring focus-visible:outline-offset-2 disabled:opacity-50"
          classList={{
            "border-danger bg-danger/5":
              Boolean(errorMessage()) && !recording(),
            "border-primary outline-2 outline-ring/30":
              recording() && !errorMessage(),
            "border-danger outline-2 outline-danger/30":
              recording() && Boolean(errorMessage()),
            "border-input hover:border-ring/60":
              !recording() && !errorMessage(),
          }}
        >
          <If
            when={recording()}
            else={
              <If
                when={displayText().length > 0}
                else={
                  <Text class="text-xs text-muted-foreground">
                    {placeholderText()}
                  </Text>
                }
              >
                <Badge
                  testID={props.testID ? `${props.testID}-badge` : undefined}
                  variant="keycap"
                  label={displayText()}
                />
              </If>
            }
          >
            <View class="flex-row items-center gap-2">
              <If
                when={activeModifiers().length > 0}
                else={
                  <Text class="text-xs font-medium text-primary">
                    {recordingHintText()}
                  </Text>
                }
              >
                <Badge
                  testID={props.testID ? `${props.testID}-preview` : undefined}
                  variant="keycap"
                  label={modifierPreviewText()}
                />
                <Text class="text-xs text-primary">{recordingHintText()}</Text>
              </If>
            </View>
          </If>

          <If when={recording()}>
            <View class="size-2 rounded-full bg-primary" />
          </If>
        </View>

        <If when={showClear()}>
          <Button
            testID={props.testID ? `${props.testID}-clear` : undefined}
            variant="ghost"
            size="sm"
            title={clearLabelText()}
            accessibilityLabel={clearLabelText()}
            onPress={() => handleClear()}
          />
        </If>

        <If when={props.defaultValue !== undefined}>
          <Button
            testID={props.testID ? `${props.testID}-reset` : undefined}
            variant="secondary"
            size="sm"
            disabled={!canReset()}
            title={resetLabelText()}
            accessibilityLabel={resetLabelText()}
            onPress={() => handleReset()}
          />
        </If>
      </View>

      <If when={errorMessage() !== null}>
        <Text
          testID={props.testID ? `${props.testID}-error` : undefined}
          accessibilityLiveRegion="polite"
          class="text-xs text-danger"
        >
          {errorMessage() ?? ""}
        </Text>
      </If>
    </View>
  );
}
