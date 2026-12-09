import { Image, mount, platform, Scroll, signal, Text, token, View } from "nsh";
import type { KeyEvent, Modifiers, OS } from "nsh";
import { Window } from "nsh/desktop";
import {
  Badge,
  Button,
  Chip,
  Dialog,
  EmptyState,
  Input,
  ShortcutRecorder,
  Switch,
  Tabs,
  formatShortcutDisplay,
  normalizeKeyEvent,
} from "./index";
import type {
  CapturedKeyEvent,
  ShortcutCaptureAdapter,
  TabItem,
} from "./index";

const SEARCH_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Ccircle cx='11' cy='11' r='8'/%3E%3Cpath d='m21 21-4.3-4.3'/%3E%3C/svg%3E";

const INFO_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Ccircle cx='12' cy='12' r='10'/%3E%3Cpath d='M12 16v-4'/%3E%3Cpath d='M12 8h.01'/%3E%3C/svg%3E";

function makeKeyEvent(
  key: string,
  code: string,
  overrides?: Partial<Modifiers>,
): KeyEvent {
  return {
    key,
    code,
    modifiers: {
      control: false,
      alt: false,
      shift: false,
      platform: false,
      altGraph: false,
      ...overrides,
    },
    repeat: false,
    defaultPrevented: false,
    timestamp: 0,
    cancelled: false,
  };
}

function runNormalizeKeyEventChecks(): string {
  const failures: string[] = [];
  const check = (name: string, ok: boolean) => {
    if (!ok) {
      failures.push(name);
    }
  };

  const checkShortcut = (
    name: string,
    event: KeyEvent,
    os: OS,
    expectedCanonical: string,
  ) => {
    const res = normalizeKeyEvent(event, os);
    check(
      name,
      res.kind === "shortcut" &&
        res.canonical === expectedCanonical &&
        res.display.length > 0,
    );
  };

  checkShortcut(
    "ctrl+shift+v",
    makeKeyEvent("V", "KeyV", { control: true, shift: true }),
    "windows",
    "ctrl+shift+v",
  );
  checkShortcut(
    "cmd+shift+k",
    makeKeyEvent("k", "KeyK", { platform: true, shift: true }),
    "macos",
    "shift+cmd+k",
  );
  checkShortcut(
    "f8 standalone",
    makeKeyEvent("F8", "F8"),
    "windows",
    "f8",
  );
  checkShortcut(
    "code punctuation",
    makeKeyEvent("+", "Equal", { control: true }),
    "windows",
    "ctrl+plus",
  );
  checkShortcut(
    "synthetic empty code",
    makeKeyEvent("V", "", { control: true, shift: true }),
    "windows",
    "ctrl+shift+v",
  );

  // Windows-key combinations: the capture hook reports V with the platform modifier set.
  checkShortcut(
    "win+v",
    makeKeyEvent("v", "KeyV", { platform: true }),
    "windows",
    "win+v",
  );
  checkShortcut(
    "win+shift+v",
    makeKeyEvent("V", "KeyV", { platform: true, shift: true }),
    "windows",
    "shift+win+v",
  );
  checkShortcut(
    "ctrl+win+s",
    makeKeyEvent("s", "KeyS", { control: true, platform: true }),
    "windows",
    "ctrl+win+s",
  );
  // The same V without its Win modifier is what a capture hook that lost the Win state reports:
  // it must read as a bare key, never as Win+V.
  const bareV = normalizeKeyEvent(makeKeyEvent("v", "KeyV"), "windows");
  check(
    "v without win needs_modifier",
    bareV.kind === "invalid" && bareV.reason === "needs_modifier",
  );

  const esc = normalizeKeyEvent(makeKeyEvent("Escape", "Escape"), "windows");
  check("escape cancel", esc.kind === "cancel");

  const bs = normalizeKeyEvent(makeKeyEvent("Backspace", "Backspace"), "windows");
  check("backspace clear", bs.kind === "clear");

  const del = normalizeKeyEvent(makeKeyEvent("Delete", "Delete"), "macos");
  check("delete clear", del.kind === "clear");

  const singleLetter = normalizeKeyEvent(makeKeyEvent("a", "KeyA"), "windows");
  check(
    "single letter needs_modifier",
    singleLetter.kind === "invalid" && singleLetter.reason === "needs_modifier",
  );

  const altF4 = normalizeKeyEvent(
    makeKeyEvent("F4", "F4", { alt: true }),
    "windows",
  );
  check(
    "alt+f4 reserved",
    altF4.kind === "invalid" && altF4.reason === "reserved",
  );

  const winL = normalizeKeyEvent(
    makeKeyEvent("l", "KeyL", { platform: true }),
    "windows",
  );
  check("win+l reserved", winL.kind === "invalid" && winL.reason === "reserved");

  const cmdQ = normalizeKeyEvent(
    makeKeyEvent("q", "KeyQ", { platform: true }),
    "macos",
  );
  check("cmd+q reserved", cmdQ.kind === "invalid" && cmdQ.reason === "reserved");

  const altGraphChar = normalizeKeyEvent(
    makeKeyEvent("€", "KeyE", { control: true, alt: true, altGraph: true }),
    "windows",
  );
  check(
    "altGraph char ignored",
    altGraphChar.kind === "invalid" && altGraphChar.reason === "needs_modifier",
  );

  const altGraphKey = normalizeKeyEvent(
    makeKeyEvent("AltGraph", "AltRight", {
      control: true,
      alt: true,
      altGraph: true,
    }),
    "windows",
  );
  check(
    "altGraph modifier ignored",
    altGraphKey.kind === "modifier_only" && altGraphKey.modifiers.length === 0,
  );

  const modPreview = normalizeKeyEvent(
    makeKeyEvent("Shift", "ShiftLeft", { control: true, shift: true }),
    "windows",
  );
  check(
    "modifier_only preview",
    modPreview.kind === "modifier_only" &&
      modPreview.modifiers.join("+") === "ctrl+shift",
  );

  const unsupported = normalizeKeyEvent(
    makeKeyEvent("CapsLock", "CapsLock"),
    "windows",
  );
  check(
    "unsupported key",
    unsupported.kind === "invalid" && unsupported.reason === "unsupported",
  );

  check(
    "formatShortcutDisplay fallback",
    formatShortcutDisplay("ctrl+shift+v").length > 0 &&
      formatShortcutDisplay("") === "",
  );

  return failures.length === 0
    ? "Normalize: PASS (21/21)"
    : `Normalize: FAIL (${failures.join(", ")})`;
}

function UiHarness() {
  const clickCount = signal(0);
  const secondaryCount = signal(0);
  const dangerCount = signal(0);
  const ghostSelected = signal(false);
  const activeFilter = signal("all");
  const plainPaste = signal(false);
  const activeTab = signal("history");
  const addTabCount = signal(0);
  const emptyActionCount = signal(0);
  const query = signal("");
  const submittedQuery = signal("");
  const dialogOpen = signal(false);
  const shortcutValue = signal("Alt+Shift+V");
  const recordingActive = signal(false);
  const registrationError = signal<string | null>(null);
  const windowFocused = signal(true);
  const nativeCaptureEnabled = signal(false);
  const nativeCaptureStarts = signal(0);
  const nativeCaptureStops = signal(0);
  const queuedNativeEvents: CapturedKeyEvent[] = [];
  const normalizeSummary = runNormalizeKeyEventChecks();

  const mockCaptureAdapter: ShortcutCaptureAdapter = {
    start: async () => {
      if (!nativeCaptureEnabled()) {
        return false;
      }
      nativeCaptureStarts.update((n) => n + 1);
      return true;
    },
    stop: async () => {
      if (nativeCaptureEnabled()) {
        nativeCaptureStops.update((n) => n + 1);
      }
    },
    drain: async () => {
      if (queuedNativeEvents.length === 0) {
        return [];
      }
      return queuedNativeEvents.splice(0, queuedNativeEvents.length);
    },
  };

  const pinboards = (): ReadonlyArray<TabItem> => [
    { id: "history", label: "History", count: 12 },
    { id: "work", label: "Work", color: token("warning"), count: 4 },
    { id: "snippets", label: "Snippets", count: 2 },
  ];

  return (
    <Scroll class="flex-1 bg-surface" contentClass="gap-4 p-4">
      <View class="gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <Text class="text-sm font-semibold text-foreground">Buttons</Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <Button
            testID="btn-primary"
            variant="primary"
            size="md"
            title="Primary Action"
            onPress={() => clickCount.update((n) => n + 1)}
          />
          <Button
            testID="btn-secondary"
            variant="secondary"
            size="sm"
            onPress={() => secondaryCount.update((n) => n + 1)}
          >
            Secondary Action
          </Button>
          <Button
            testID="btn-ghost"
            variant="ghost"
            size="md"
            selected={ghostSelected()}
            onPress={() => ghostSelected.update((v) => !v)}
          >
            <Text>Toggle Ghost</Text>
          </Button>
          <Button
            testID="btn-danger"
            variant="danger"
            size="md"
            title="Delete Clip"
            onPress={() => dangerCount.update((n) => n + 1)}
          />
          <Button
            testID="btn-icon"
            variant="secondary"
            size="icon"
            accessibilityLabel="Inspect"
            onPress={() => clickCount.update((n) => n + 1)}
          >
            <Image src={INFO_ICON_SVG} class="size-4 tint-foreground" />
          </Button>
          <Button
            testID="btn-disabled"
            variant="primary"
            disabled
            title="Disabled Action"
            onPress={() => clickCount.update((n) => n + 1)}
          />
        </View>
        <View class="flex-row gap-4">
          <Text testID="btn-count" class="text-xs text-muted-foreground">
            {`Button count: ${clickCount()}`}
          </Text>
          <Text
            testID="btn-secondary-count"
            class="text-xs text-muted-foreground"
          >
            {`Secondary count: ${secondaryCount()}`}
          </Text>
          <Text testID="btn-danger-count" class="text-xs text-muted-foreground">
            {`Danger count: ${dangerCount()}`}
          </Text>
        </View>
      </View>

      <View class="gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <Text class="text-sm font-semibold text-foreground">
          Chips & Badges
        </Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <Chip
            testID="chip-all"
            label="All"
            selected={activeFilter() === "all"}
            count={12}
            onPress={() => activeFilter.set("all")}
          />
          <Chip
            testID="chip-links"
            label="Links"
            selected={activeFilter() === "links"}
            dotColor={token("primary")}
            count={4}
            onPress={() => activeFilter.set("links")}
          />
          <Chip
            testID="chip-disabled"
            label="Locked"
            disabled
            onPress={() => activeFilter.set("locked")}
          />
          <Badge testID="badge-default" label="Text" variant="default" />
          <Badge testID="badge-keycap" label="Ctrl+V" variant="keycap" />
          <Badge testID="badge-primary" label="Pinned" variant="primary" />
          <Badge testID="badge-muted" label="4 items" variant="muted" />
          <Badge testID="badge-danger" label="Blocked" variant="danger" />
        </View>
        <Text testID="chip-status" class="text-xs text-muted-foreground">
          {`Active filter: ${activeFilter()}`}
        </Text>
      </View>

      <View class="gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <Text class="text-sm font-semibold text-foreground">
          Switch & Tabs
        </Text>
        <View class="flex-row flex-wrap items-center justify-between gap-4">
          <Switch
            testID="switch-plain"
            label="Plain text paste"
            description="Strip formatting before pasting"
            checked={plainPaste()}
            onChange={(checked) => plainPaste.set(checked)}
          />
          <Switch
            testID="switch-disabled"
            label="Locked setting"
            checked={true}
            disabled
            onChange={() => {}}
          />
        </View>
        <Text testID="switch-status" class="text-xs text-muted-foreground">
          {plainPaste() ? "Plain paste: ON" : "Plain paste: OFF"}
        </Text>

        <Tabs
          testID="pinboard-tabs"
          items={pinboards()}
          activeId={activeTab()}
          onSelect={(id) => activeTab.set(id)}
          onAdd={() => addTabCount.update((n) => n + 1)}
          addLabel="New Pinboard"
        />
        <Text testID="tab-status" class="text-xs text-muted-foreground">
          {`Active tab: ${activeTab()} (added ${addTabCount()})`}
        </Text>
      </View>

      <View class="gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <Text class="text-sm font-semibold text-foreground">
          Input, Dialog & EmptyState
        </Text>
        <View class="flex-row items-end gap-3">
          <Input
            testID="search-input"
            label="Search"
            placeholder="Search clipboard..."
            value={query()}
            leadingIcon={
              <Image src={SEARCH_ICON_SVG} class="size-4 tint-muted-foreground" />
            }
            onChangeText={(text) => query.set(text)}
            onSubmit={({ text }) => submittedQuery.set(text)}
            class="flex-1"
          />
          <Button
            testID="btn-open-dialog"
            variant="secondary"
            size="md"
            title="Open Dialog"
            onPress={() => dialogOpen.set(true)}
          />
        </View>
        <Text testID="search-submitted" class="text-xs text-muted-foreground">
          {`Submitted: ${submittedQuery()}`}
        </Text>

        <EmptyState
          testID="empty-state"
          title="No clips yet"
          description="Copy text, links, or images to start building your history."
          actionLabel="Reload History"
          onAction={() => emptyActionCount.update((n) => n + 1)}
        />
        <Text testID="empty-status" class="text-xs text-muted-foreground">
          {`Empty actions: ${emptyActionCount()}`}
        </Text>
      </View>

      <View class="gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <View class="flex-row flex-wrap items-center justify-between gap-2">
          <Text class="text-sm font-semibold text-foreground">
            ShortcutRecorder
          </Text>
          <View class="flex-row flex-wrap items-center gap-1.5">
            <Button
              testID="btn-toggle-reg-error"
              variant="ghost"
              size="sm"
              title="Toggle Reg Error"
              onPress={() =>
                registrationError.update((err) =>
                  err ? null : "Shortcut could not be registered",
                )
              }
            />
            <Button
              testID="btn-toggle-window-focus"
              variant="ghost"
              size="sm"
              title="Toggle Window Focus"
              onPress={() => windowFocused.update((v) => !v)}
            />
            <Button
              testID="btn-toggle-native-capture"
              variant="ghost"
              size="sm"
              title="Toggle Native Capture"
              onPress={() => nativeCaptureEnabled.update((v) => !v)}
            />
            <View
              testID="btn-emit-native-shortcut"
              focusable={false}
              onPress={() => {
                queuedNativeEvents.push({
                  kind: "keyDown",
                  code: "KeyP",
                  key: "p",
                  repeat: false,
                  modifiers: {
                    control: true,
                    alt: true,
                    shift: false,
                    platform: false,
                    altGraph: false,
                  },
                });
              }}
              class="rounded-(--radius) border border-border bg-surface px-2 py-1"
            >
              <Text class="text-xs text-foreground">Emit Native Shortcut</Text>
            </View>
            <View
              testID="btn-emit-native-win-v"
              focusable={false}
              onPress={() => {
                // What the Windows capture hook reports for Win+V: the Win key goes down with
                // the platform modifier set, then V goes down while it is still held.
                const withWin = {
                  control: false,
                  alt: false,
                  shift: false,
                  platform: true,
                  altGraph: false,
                };
                queuedNativeEvents.push(
                  {
                    kind: "keyDown",
                    code: "MetaLeft",
                    key: "Meta",
                    repeat: false,
                    modifiers: withWin,
                  },
                  {
                    kind: "keyDown",
                    code: "KeyV",
                    key: "v",
                    repeat: false,
                    modifiers: withWin,
                  },
                );
              }}
              class="rounded-(--radius) border border-border bg-surface px-2 py-1"
            >
              <Text class="text-xs text-foreground">Emit Native Win+V</Text>
            </View>
          </View>
        </View>
        <ShortcutRecorder
          testID="shortcut-recorder"
          label="Drawer Shortcut"
          value={shortcutValue()}
          defaultValue="Alt+Shift+V"
          conflictValues={["ctrl+shift+s"]}
          registrationError={registrationError()}
          windowFocused={windowFocused()}
          captureAdapter={mockCaptureAdapter}
          onChange={(next) => {
            registrationError.set(null);
            shortcutValue.set(next);
          }}
          onRecordingChange={(active) => recordingActive.set(active)}
        />
        <Text testID="shortcut-status" class="text-xs text-muted-foreground">
          {`Shortcut: ${shortcutValue() || "empty"} | Recording: ${recordingActive()}`}
        </Text>
        <Text
          testID="shortcut-native-status"
          class="text-xs text-muted-foreground"
        >
          {`WinFocused: ${windowFocused()} | NativeOn: ${nativeCaptureEnabled()} | Starts: ${nativeCaptureStarts()} | Stops: ${nativeCaptureStops()}`}
        </Text>
        <Text testID="normalize-summary" class="text-xs text-muted-foreground">
          {normalizeSummary}
        </Text>
      </View>

      <Dialog
        testID="sample-dialog"
        open={dialogOpen()}
        title="Pinboard Settings"
        onClose={() => dialogOpen.set(false)}
      >
        <View class="gap-3">
          <Text class="text-sm text-popover-foreground">
            Customize pinboard tags and shortcut bindings.
          </Text>
        </View>
      </Dialog>
    </Scroll>
  );
}

mount(() =>
  platform.desktop ? (
    <Window
      id="main"
      title="aPaste UI Harness"
      defaultSize={{ width: 920, height: 720 }}
    >
      <UiHarness />
    </Window>
  ) : (
    <UiHarness />
  ),
);
