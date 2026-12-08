import { describe, expect, open, test } from "nsh/test";

interface MockClip {
  id: string;
  content_hash: string;
  item_type: "text" | "link" | "image" | "file" | "color" | "code" | "rich_text";
  title: string;
  plain_text: string | null;
  rich_content: string | null;
  blob_path: string | null;
  thumb_path: string | null;
  metadata: {
    width: number | null;
    height: number | null;
    byte_size: number | null;
    file_paths: string[] | null;
    color_hex: string | null;
    domain: string | null;
    language: string | null;
    char_count: number | null;
    line_count: number | null;
  };
  source_app_id: string | null;
  source_app_name: string | null;
  source_app_icon: string | null;
  source_accent: string | null;
  is_pinned: boolean;
  use_count: number;
  created_at: number;
  updated_at: number;
  last_used_at: number | null;
  deleted_at: number | null;
  pinboard_ids: string[];
}

function makeSampleClips(): MockClip[] {
  const now = Date.now();
  return [
    {
      id: "clip-en-1",
      content_hash: "hash-en-1",
      item_type: "text",
      title: "Clipboard architecture in Rust and NSH",
      plain_text: "Clipboard architecture in Rust and NSH",
      rich_content: null,
      blob_path: null,
      thumb_path: null,
      metadata: {
        width: null,
        height: null,
        byte_size: 38,
        file_paths: null,
        color_hex: null,
        domain: null,
        language: null,
        char_count: 38,
        line_count: 1,
      },
      source_app_id: "com.apple.Notes",
      source_app_name: "Notes",
      source_app_icon: null,
      source_accent: "#2563EB",
      is_pinned: true,
      use_count: 1,
      created_at: now - 2000,
      updated_at: now - 2000,
      last_used_at: null,
      deleted_at: null,
      pinboard_ids: [],
    },
    {
      id: "clip-zh-1",
      content_hash: "hash-zh-1",
      item_type: "text",
      title: "跨平台剪贴板管理器",
      plain_text: "跨平台剪贴板管理器",
      rich_content: null,
      blob_path: null,
      thumb_path: null,
      metadata: {
        width: null,
        height: null,
        byte_size: 27,
        file_paths: null,
        color_hex: null,
        domain: null,
        language: null,
        char_count: 9,
        line_count: 1,
      },
      source_app_id: "com.apple.Safari",
      source_app_name: "Safari",
      source_app_icon: null,
      source_accent: "#0891B2",
      is_pinned: false,
      use_count: 1,
      created_at: now - 1000,
      updated_at: now - 1000,
      last_used_at: null,
      deleted_at: null,
      pinboard_ids: [],
    },
  ];
}

type MockTrayMenuItem = {
  type?: string;
  label?: string;
  checked?: boolean;
  onSelect?: () => void;
};

type MockModuleValue = ((...args: any[]) => unknown) | {} | null;

function isTrayMenuItem(
  item: MockTrayMenuItem | false | null | undefined,
): item is MockTrayMenuItem {
  return typeof item === "object" && item !== null;
}

function getTrayMenuItems(
  menu: Array<MockTrayMenuItem | false | null | undefined> | undefined,
): MockTrayMenuItem[] {
  return (menu ?? []).filter(isTrayMenuItem);
}

/** A key transition as the native capture hook reports it (`CapturedNativeKeyEvent`). */
function nativeKeyEvent(
  kind: "keyDown" | "keyUp",
  code: string,
  key: string,
  winHeld: boolean,
) {
  return {
    kind,
    code,
    key,
    repeat: false,
    modifiers: {
      control: false,
      alt: false,
      shift: false,
      platform: winHeld,
      altGraph: false,
    },
  };
}

function createMockNativeModules(options: {
  platform: "macos" | "windows" | "linux";
  clips: MockClip[];
  s3Enabled?: boolean;
  includeS3Mocks?: boolean;
  rejectShortcuts?: Set<string>;
  /** Overrides the saved drawer / Paste Stack shortcuts the app starts with. */
  initialHotkey?: string;
  initialStackHotkey?: string;
  /** Whether the native hotkey hook accepts registrations (it refuses all by default). */
  acceptNativeHotkeys?: boolean;
  /** Whether the native key-capture hook is available to the shortcut recorder. */
  nativeCapture?: boolean;
  /** Initial multi-display placement policy (`"active_window"` by default). */
  initialDisplayMode?: "active_window" | "cursor" | "primary";
  /** JSON-serializable active display context returned by `APasteEngine.getActiveDisplayContext`. */
  activeDisplayContext?: Record<string, unknown>;
  /** Whether the mock outside-click monitor reports itself as active. */
  outsideClickMonitor?: boolean;
}) {
  let initCalls = 0;
  let watcherStartCalls = 0;
  let foregroundCaptureCalls = 0;
  let activeDisplayCalls = 0;
  let activateDrawerCalls = 0;
  let outsideClickStartCalls = 0;
  let outsideClickStopCalls = 0;
  let outsideClickPending = false;
  let saveS3Calls = 0;
  let syncNowCalls = 0;
  let traySetCalls = 0;
  let stackEnabled = false;

  const settings = {
    hotkey:
      options.initialHotkey ??
      (options.platform === "macos" ? "Cmd+Shift+V" : "Alt+Shift+V"),
    stack_hotkey:
      options.initialStackHotkey ??
      (options.platform === "macos" ? "Cmd+Shift+S" : "Ctrl+Shift+S"),
    direct_paste: true,
    plain_text_default: false,
    retention_days: 30,
    max_items: 500,
    theme: "system",
    launch_at_login: false,
    update_channel: "stable",
    sound_effects: true,
    display_mode: options.initialDisplayMode ?? "active_window",
  };

  const s3Cfg = {
    enabled: Boolean(options.s3Enabled),
    endpoint: "https://s3.amazonaws.com",
    region: "us-east-1",
    bucket: "apaste-bucket",
    prefix: "apaste/",
    access_key_id: "AKIA_MOCK",
    force_path_style: false,
    auto_sync_interval_mins: 0,
    sync_on_capture: false,
    sync_images: true,
    max_blob_mb: 10,
    encryption_enabled: false,
    has_secret_key: Boolean(options.s3Enabled),
    has_passphrase: false,
  };

  let syncStatus = {
    state: "idle",
    last_synced_at: null as number | null,
    uploaded_count: 0,
    downloaded_count: 0,
    deleted_count: 0,
    last_error: null as string | null,
  };

  let latestTrayOptions: {
    tooltip?: string;
    menu?: Array<MockTrayMenuItem | false | null | undefined>;
    onClick?: (event: unknown) => void;
  } | null = null;

  const registeredShortcuts = new Map<string, () => void>();
  const unregisteredShortcuts: string[] = [];

  // Native hotkey hook: id -> shortcut it currently serves, every call it received, and the ids
  // of presses waiting to be drained (what the Windows hook raises when a hotkey fires).
  const nativeHotkeys = new Map<string, string>();
  const nativeRegisterCalls: Array<{ id: string; shortcut: string }> = [];
  const nativeUnregisterCalls: Array<{ id: string; shortcut: string }> = [];
  let nativeStopCalls = 0;
  const firedNativeIds: string[] = [];
  // Key events the native capture hook reports to the shortcut recorder while recording.
  const capturedKeyEvents: unknown[] = [];

  const apasteNative: Record<string, MockModuleValue> = {
    "APasteEngine.getRevision": 1,
    "APasteEngine.init": async () => {
      initCalls += 1;
      return JSON.stringify({
        data_dir: "/tmp/apaste-app-test-isolated",
        revision: 1,
        platform: options.platform,
        accessibility_granted: options.platform === "windows",
        direct_paste_supported: options.platform === "windows",
      });
    },
    "APasteEngine.startWatcher": async () => {
      watcherStartCalls += 1;
      return true;
    },
    "APasteEngine.stopWatcher": async () => true,
    "APasteEngine.captureForegroundTarget": async () => {
      foregroundCaptureCalls += 1;
      return "mock-foreground-target";
    },
    "APasteEngine.getActiveDisplayContext": async () => {
      activeDisplayCalls += 1;
      return JSON.stringify(
        options.activeDisplayContext ?? {
          foreground_window: null,
          cursor: null,
        },
      );
    },
    "APasteEngine.queryItems": async (paramsJson: string) => {
      const params = JSON.parse(paramsJson) as {
        search?: string;
        item_type?: string;
      };
      let filtered = [...options.clips];
      if (params.item_type) {
        filtered = filtered.filter((c) => c.item_type === params.item_type);
      }
      if (params.search) {
        const q = params.search.toLowerCase();
        filtered = filtered.filter(
          (c) =>
            c.title.toLowerCase().includes(q) ||
            (c.plain_text ?? "").toLowerCase().includes(q),
        );
      }
      return JSON.stringify({
        items: filtered,
        total: filtered.length,
        revision: 1,
      });
    },
    "APasteEngine.listPinboards": async () => "[]",
    "APasteEngine.getPasteStackState": async () =>
      JSON.stringify({ enabled: stackEnabled, items: [] }),
    "APasteEngine.setPasteStackEnabled": async (enabled: boolean) => {
      stackEnabled = enabled;
      return JSON.stringify({ enabled: stackEnabled, items: [] });
    },
    "APasteEngine.getSettings": async () => JSON.stringify(settings),
    "APasteEngine.saveSettings": async (json: string) => {
      Object.assign(settings, JSON.parse(json));
      return JSON.stringify(settings);
    },
    "APasteEngine.listIgnoredApps": async () => "[]",
    "APasteEngine.getPermissionStatus": async () =>
      JSON.stringify({
        platform: options.platform,
        accessibility_granted: options.platform === "windows",
        direct_paste_supported: options.platform === "windows",
      }),
    "APasteEngine.startShortcutCapture": async () =>
      Boolean(options.nativeCapture),
    "APasteEngine.stopShortcutCapture": async () => undefined,
    "APasteEngine.drainShortcutCaptureEvents": async () =>
      JSON.stringify(capturedKeyEvents.splice(0)),
    "APasteEngine.registerNativeHotkey": async (id: string, shortcut: string) => {
      nativeRegisterCalls.push({ id, shortcut });
      if (!options.acceptNativeHotkeys) {
        return false;
      }
      nativeHotkeys.set(id, shortcut);
      return true;
    },
    "APasteEngine.unregisterNativeHotkey": async (
      id: string,
      shortcut: string,
    ) => {
      nativeUnregisterCalls.push({ id, shortcut });
      if (nativeHotkeys.get(id) !== shortcut) {
        return false;
      }
      nativeHotkeys.delete(id);
      return true;
    },
    "APasteEngine.stopNativeHotkeys": async () => {
      nativeStopCalls += 1;
      const wasActive = nativeHotkeys.size > 0;
      nativeHotkeys.clear();
      return wasActive;
    },
    "APasteEngine.drainNativeHotkeyEvents": () =>
      JSON.stringify(firedNativeIds.splice(0)),
    "APasteEngine.activateDrawerWindow": async () => {
      activateDrawerCalls += 1;
      return true;
    },
    "APasteEngine.startOutsideClickMonitor": async () => {
      outsideClickStartCalls += 1;
      outsideClickPending = false;
      return Boolean(options.outsideClickMonitor);
    },
    "APasteEngine.stopOutsideClickMonitor": async () => {
      outsideClickStopCalls += 1;
      outsideClickPending = false;
      return Boolean(options.outsideClickMonitor);
    },
    "APasteEngine.drainOutsideClickDismiss": () => {
      const wasPending = outsideClickPending;
      outsideClickPending = false;
      return wasPending;
    },
  };

  if (options.includeS3Mocks !== false) {
    apasteNative["APasteEngine.getS3Config"] = async () => JSON.stringify(s3Cfg);
    apasteNative["APasteEngine.saveS3Config"] = async (json: string) => {
      saveS3Calls += 1;
      const input = JSON.parse(json) as Record<string, unknown>;
      s3Cfg.enabled = Boolean(input.enabled);
      s3Cfg.endpoint = String(input.endpoint ?? "");
      s3Cfg.region = String(input.region ?? "us-east-1");
      s3Cfg.bucket = String(input.bucket ?? "");
      s3Cfg.prefix = String(input.prefix ?? "apaste/");
      s3Cfg.access_key_id = String(input.access_key_id ?? "");
      s3Cfg.force_path_style = Boolean(input.force_path_style);
      s3Cfg.auto_sync_interval_mins = Number(
        input.auto_sync_interval_mins ?? 0,
      );
      s3Cfg.sync_on_capture = Boolean(input.sync_on_capture);
      s3Cfg.sync_images = Boolean(input.sync_images);
      s3Cfg.max_blob_mb = Number(input.max_blob_mb ?? 10);
      s3Cfg.encryption_enabled = Boolean(input.encryption_enabled);
      if (
        typeof input.secret_access_key === "string" &&
        input.secret_access_key.length > 0
      ) {
        s3Cfg.has_secret_key = true;
      }
      if (
        typeof input.encryption_passphrase === "string" &&
        input.encryption_passphrase.length > 0
      ) {
        s3Cfg.has_passphrase = true;
      }
      return JSON.stringify(s3Cfg);
    };
    apasteNative["APasteEngine.getSyncStatus"] = async () =>
      JSON.stringify(syncStatus);
    apasteNative["APasteEngine.syncNow"] = async () => {
      syncNowCalls += 1;
      syncStatus = {
        state: "success",
        last_synced_at: 1700000000000,
        uploaded_count: 1,
        downloaded_count: 0,
        deleted_count: 0,
        last_error: null,
      };
      return JSON.stringify(syncStatus);
    };
  }

  return {
    getState: () => ({
      initCalls,
      watcherStartCalls,
      foregroundCaptureCalls,
      activeDisplayCalls,
      activateDrawerCalls,
      outsideClickStartCalls,
      outsideClickStopCalls,
      displayMode: settings.display_mode,
      saveS3Calls,
      s3Enabled: s3Cfg.enabled,
      syncNowCalls,
      traySetCalls,
      stackEnabled,
      latestTrayOptions,
      registeredShortcuts,
      unregisteredShortcuts,
      nativeHotkeys,
      nativeRegisterCalls,
      nativeUnregisterCalls,
      nativeStopCalls,
    }),
    /** Simulates the user pressing a hotkey that the native hook serves. */
    fireNative: (id: string) => {
      firedNativeIds.push(id);
    },
    /** Queues key events as the native capture hook reports them to the recorder. */
    queueCapturedKeys: (...events: unknown[]) => {
      capturedKeyEvents.push(...events);
    },
    /** Simulates a mouse click outside aPaste's windows reported by the native monitor. */
    triggerOutsideClick: () => {
      outsideClickPending = true;
    },
    modules: {
      "apaste-native": apasteNative,
      "nsh/desktop": {
        "Tray.set": (opts: typeof latestTrayOptions) => {
          traySetCalls += 1;
          latestTrayOptions = opts;
        },
        "GlobalShortcut.register": async (
          shortcut: string,
          onPress: () => void,
        ) => {
          if (options.rejectShortcuts?.has(shortcut)) {
            return false;
          }
          registeredShortcuts.set(shortcut, onPress);
          return true;
        },
        "GlobalShortcut.unregister": (shortcut: string) => {
          registeredShortcuts.delete(shortcut);
          unregisteredShortcuts.push(shortcut);
        },
      },
      "nsh/updater": {
        checkForUpdate: async () => null,
      },
    } satisfies Record<string, Record<string, MockModuleValue>>,
  };
}

describe("aPaste integrated App shell", () => {
  test("initializes engine, Tray, GlobalShortcut, opens DrawerWindow with clips, and opens SettingsWindow (en-US)", async () => {
    const mock = createMockNativeModules({
      platform: "macos",
      clips: makeSampleClips(),
    });

    const app = await open("./App.tsx", {
      platform: "macos",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    await app.waitUntil(() => {
      const s = mock.getState();
      return (
        s.initCalls === 1 &&
        s.watcherStartCalls === 1 &&
        s.latestTrayOptions !== null &&
        s.registeredShortcuts.has("Cmd+Shift+V") &&
        s.registeredShortcuts.has("Cmd+Shift+S")
      );
    });

    // Explicit quit mode keeps background tray app alive with 0 open windows initially.
    expect(app.windowIds()).toEqual([]);
    expect(app.quit()).toBe(false);

    const tray = mock.getState().latestTrayOptions;
    expect(tray?.tooltip).toBe("aPaste");
    const menuLabels = getTrayMenuItems(tray?.menu)
      .filter((item) => item.type !== "separator")
      .map((item) => item.label);
    expect(menuLabels).toEqual([
      "Show aPaste",
      "Paste Stack",
      "Settings",
      "Check for Updates",
      "Quit aPaste",
    ]);

    // Triggering reopen opens DrawerWindow and renders ingested clips
    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    expect(app.window("drawer").state()?.visible).toBe(true);
    expect(mock.getState().foregroundCaptureCalls).toBe(1);

    await app.waitFor("id:drawer-card-list");
    expect(app.texts()).toContain("Clipboard architecture in Rust and NSH");
    expect(app.texts()).toContain("跨平台剪贴板管理器");

    // Search inside integrated DrawerWindow filters clips cleanly
    await app.type("id:drawer-search-input", "architecture");
    await app.waitUntil(
      () =>
        app.texts().includes("Clipboard architecture in Rust and NSH") &&
        !app.texts().includes("跨平台剪贴板管理器"),
    );
    await app.press("id:drawer-search-input-clear");
    await app.waitUntil(() => app.texts().includes("跨平台剪贴板管理器"));

    // Open SettingsWindow from the drawer header button
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    expect(app.window("settings").state()?.visible).toBe(true);
    await app.waitFor("id:settings-panel-general");
    expect(app.texts()).toContain("General");

    // Close SettingsWindow cleanly
    await app.window("settings").pressClose();
    await app.waitUntil(() => !app.windowIds().includes("settings"));
  });

  test("renders zh-CN localization in Tray, DrawerWindow, and SettingsWindow on Windows", async () => {
    const mock = createMockNativeModules({
      platform: "windows",
      clips: makeSampleClips(),
    });

    const app = await open("./App.tsx", {
      platform: "windows",
      width: 1200,
      height: 800,
      locale: "zh-CN",
      modules: mock.modules,
    });

    await app.waitUntil(() => {
      const s = mock.getState();
      return (
        s.initCalls === 1 &&
        s.watcherStartCalls === 1 &&
        s.latestTrayOptions !== null &&
        s.registeredShortcuts.has("Alt+Shift+V") &&
        s.registeredShortcuts.has("Ctrl+Shift+S")
      );
    });

    const tray = mock.getState().latestTrayOptions;
    expect(tray?.tooltip).toBe("aPaste");
    const menuLabels = getTrayMenuItems(tray?.menu)
      .filter((item) => item.type !== "separator")
      .map((item) => item.label);
    expect(menuLabels).toEqual([
      "显示 aPaste",
      "顺序粘贴栈",
      "设置",
      "检查更新",
      "退出 aPaste",
    ]);

    // Open DrawerWindow via reopen
    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    await app.waitFor("id:drawer-card-list");
    expect(app.texts()).toContain("剪贴板历史");
    expect(app.texts()).toContain("顺序粘贴栈");
    expect(app.texts()).toContain("跨平台剪贴板管理器");

    // Open SettingsWindow via drawer button and check zh-CN tabs
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-tabs");
    expect(app.texts()).toContain("通用");
    expect(app.texts()).toContain("隐私");
    expect(app.texts()).toContain("看板");
    expect(app.texts()).toContain("云同步");
    expect(app.texts()).toContain("更新");
  });

  test("updates Tray menu checked state, re-registers GlobalShortcut on settings change, and handles quitRequest", async () => {
    const clips = makeSampleClips();
    const mock = createMockNativeModules({
      platform: "macos",
      clips,
    });

    const app = await open("./App.tsx", {
      platform: "macos",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    await app.waitUntil(() => {
      const s = mock.getState();
      return (
        s.initCalls === 1 &&
        s.watcherStartCalls === 1 &&
        s.latestTrayOptions !== null &&
        s.registeredShortcuts.has("Cmd+Shift+V") &&
        s.registeredShortcuts.has("Cmd+Shift+S")
      );
    });

    // 1. Open DrawerWindow via reopen
    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    await app.waitFor("id:drawer-stack-toggle");

    // 2. Toggle Paste Stack in Drawer -> updates Tray menu checked state reactively
    const initialStackItem = getTrayMenuItems(
      mock.getState().latestTrayOptions?.menu,
    ).find((item) => item.label === "Paste Stack");
    expect(initialStackItem?.checked).toBe(false);

    await app.press("id:drawer-stack-toggle");
    await app.waitUntil(() => {
      const updated = getTrayMenuItems(
        mock.getState().latestTrayOptions?.menu,
      ).find((item) => item.label === "Paste Stack");
      return mock.getState().stackEnabled && updated?.checked === true;
    });

    // 3. Open SettingsWindow and verify ShortcutRecorder pauses GlobalShortcut while recording
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-hotkey-recorder");

    await app.press("id:settings-hotkey-recorder");
    await app.waitUntil(
      () =>
        !mock.getState().registeredShortcuts.has("Cmd+Shift+V") &&
        !mock.getState().registeredShortcuts.has("Cmd+Shift+S"),
    );

    // Stopping recording (switching tab) restores previous GlobalShortcuts
    await app.press("id:settings-tabs-tab-privacy");
    await app.waitUntil(
      () =>
        mock.getState().registeredShortcuts.has("Cmd+Shift+V") &&
        mock.getState().registeredShortcuts.has("Cmd+Shift+S"),
    );
    await app.press("id:settings-tabs-tab-general");
    await app.waitFor("id:settings-theme-dark");

    // 4. Switch theme to dark and close SettingsWindow
    await app.press("id:settings-theme-dark");
    await app.waitUntil(
      () => app.accessibility("id:settings-theme-dark")?.selected === true,
    );
    await app.window("settings").pressClose();
    await app.waitUntil(() => !app.windowIds().includes("settings"));

    // 5. Quit request approves quit via Application.quit()
    await app.quitRequest();
    expect(app.quit()).toBe(true);
  });

  test("shows Tray Sync Now when S3 is enabled, triggers syncNow, and surfaces occupied shortcut status", async () => {
    const mock = createMockNativeModules({
      platform: "macos",
      clips: makeSampleClips(),
      s3Enabled: false,
      rejectShortcuts: new Set(["Cmd+Shift+V"]),
    });

    const app = await open("./App.tsx", {
      platform: "macos",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    await app.waitUntil(() => mock.getState().initCalls === 1);

    // Initially S3 is disabled so Tray has no "Sync Now"
    const initialLabels = getTrayMenuItems(
      mock.getState().latestTrayOptions?.menu,
    )
      .filter((item) => item.type !== "separator")
      .map((item) => item.label);
    expect(initialLabels).not.toContain("Sync Now");

    // Open SettingsWindow via reopen -> drawer -> settings and verify occupied shortcut error
    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-hotkey-recorder-error");
    expect(app.texts()).toContain(
      "Shortcut could not be registered — it may be in use by another app",
    );

    // Enable S3 Sync in Cloud Sync tab -> Tray menu reactively adds "Sync Now"
    await app.press("id:settings-tabs-tab-sync");
    await app.waitFor("id:settings-panel-sync");
    await app.press("id:settings-sync-enable");
    expect(app.accessibility("id:settings-sync-enable")?.checked).toBe("true");
    await app.press("id:settings-sync-save");
    await app.waitUntil(
      () =>
        mock.getState().saveS3Calls === 1 &&
        mock.getState().s3Enabled === true &&
        app.enabled("id:settings-sync-now") === true,
    );

    await app.waitUntil(() => {
      const labels = getTrayMenuItems(mock.getState().latestTrayOptions?.menu)
        .filter((item) => item.type !== "separator")
        .map((item) => item.label);
      return labels.includes("Sync Now");
    });
    const enabledTrayLabels = getTrayMenuItems(
      mock.getState().latestTrayOptions?.menu,
    )
      .filter((item) => item.type !== "separator")
      .map((item) => item.label);
    expect(enabledTrayLabels).toEqual([
      "Show aPaste",
      "Paste Stack",
      "Sync Now",
      "Settings",
      "Check for Updates",
      "Quit aPaste",
    ]);

    // Trigger Sync Now in Settings -> executes APasteEngine.syncNow()
    await app.press("id:settings-sync-now");
    await app.waitUntil(() => mock.getState().syncNowCalls === 1);

    // Disable S3 Sync -> Tray menu reactively removes "Sync Now"
    await app.press("id:settings-sync-enable");
    await app.press("id:settings-sync-save");
    await app.waitUntil(() => {
      const labels = getTrayMenuItems(mock.getState().latestTrayOptions?.menu)
        .filter((item) => item.type !== "separator")
        .map((item) => item.label);
      return !labels.includes("Sync Now");
    });
  });

  test("pauses/restores GlobalShortcut on Escape and re-registers on newly recorded shortcut (linux)", async () => {
    const mock = createMockNativeModules({
      platform: "linux",
      clips: makeSampleClips(),
    });

    const app = await open("./App.tsx", {
      platform: "linux",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    await app.waitUntil(() => {
      const s = mock.getState();
      return (
        s.initCalls === 1 &&
        s.registeredShortcuts.has("Alt+Shift+V") &&
        s.registeredShortcuts.has("Ctrl+Shift+S")
      );
    });

    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-hotkey-recorder");

    // Start recording -> pauses both GlobalShortcuts
    await app.press("id:settings-hotkey-recorder");
    await app.waitUntil(
      () =>
        !mock.getState().registeredShortcuts.has("Alt+Shift+V") &&
        !mock.getState().registeredShortcuts.has("Ctrl+Shift+S"),
    );

    // Escape cancels recording, restores both GlobalShortcuts, and keeps SettingsWindow open
    await app.keyboard.press("escape");
    await app.waitUntil(
      () =>
        mock.getState().registeredShortcuts.has("Alt+Shift+V") &&
        mock.getState().registeredShortcuts.has("Ctrl+Shift+S"),
    );
    expect(app.windowIds()).toContain("settings");

    // Record new shortcut ("ctrl+alt+v") -> unregisters old, registers new
    await app.press("id:settings-hotkey-recorder");
    await app.waitUntil(
      () => !mock.getState().registeredShortcuts.has("Alt+Shift+V"),
    );
    await app.keyboard.press("ctrl+alt+v");
    await app.waitUntil(
      () =>
        mock.getState().unregisteredShortcuts.includes("Alt+Shift+V") &&
        mock.getState().registeredShortcuts.has("ctrl+alt+v") &&
        mock.getState().registeredShortcuts.has("Ctrl+Shift+S"),
    );
  });

  test("serves Win+V through the native hotkey hook when GlobalShortcut refuses it, and opens the drawer when it fires (windows)", async () => {
    const mock = createMockNativeModules({
      platform: "windows",
      clips: makeSampleClips(),
      initialHotkey: "win+v",
      rejectShortcuts: new Set(["win+v"]),
      acceptNativeHotkeys: true,
    });

    const app = await open("./App.tsx", {
      platform: "windows",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    // GlobalShortcut is tried first and refused. The hook then serves Win+V, while the Paste
    // Stack shortcut, which GlobalShortcut accepts, never reaches the hook.
    await app.waitUntil(() => {
      const s = mock.getState();
      return (
        s.initCalls === 1 &&
        s.nativeHotkeys.get("hotkey") === "win+v" &&
        s.registeredShortcuts.has("Ctrl+Shift+S")
      );
    });
    expect(mock.getState().registeredShortcuts.has("win+v")).toBe(false);
    expect(mock.getState().nativeRegisterCalls).toEqual([
      { id: "hotkey", shortcut: "win+v" },
    ]);

    // Nothing opens until the hook reports a press of Win+V.
    expect(app.windowIds()).not.toContain("drawer");
    mock.fireNative("hotkey");
    await app.waitUntil(() => app.windowIds().includes("drawer"));

    // Settings shows no "occupied" error for a shortcut the hook serves.
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-hotkey-recorder");
    expect(app.texts()).not.toContain(
      "Shortcut could not be registered — it may be in use by another app",
    );
  });

  test("serves the Paste Stack hotkey through the native hook and toggles Paste Stack (windows)", async () => {
    const mock = createMockNativeModules({
      platform: "windows",
      clips: makeSampleClips(),
      initialHotkey: "win+v",
      initialStackHotkey: "ctrl+win+s",
      rejectShortcuts: new Set(["win+v", "ctrl+win+s"]),
      acceptNativeHotkeys: true,
    });

    const app = await open("./App.tsx", {
      platform: "windows",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    await app.waitUntil(() => {
      const s = mock.getState();
      return (
        s.nativeHotkeys.get("hotkey") === "win+v" &&
        s.nativeHotkeys.get("stack_hotkey") === "ctrl+win+s"
      );
    });
    expect(mock.getState().stackEnabled).toBe(false);

    mock.fireNative("stack_hotkey");
    await app.waitUntil(() => mock.getState().stackEnabled);
    expect(app.windowIds()).not.toContain("drawer");
  });

  test("reports Win+V as occupied when both GlobalShortcut and the native hook refuse it (windows)", async () => {
    const mock = createMockNativeModules({
      platform: "windows",
      clips: makeSampleClips(),
      initialHotkey: "win+v",
      rejectShortcuts: new Set(["win+v"]),
    });

    const app = await open("./App.tsx", {
      platform: "windows",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    await app.waitUntil(
      () => mock.getState().nativeRegisterCalls.length === 1,
    );
    expect(mock.getState().nativeRegisterCalls[0]).toEqual({
      id: "hotkey",
      shortcut: "win+v",
    });

    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-hotkey-recorder-error");
    expect(app.texts()).toContain(
      "Shortcut could not be registered — it may be in use by another app",
    );
    expect(mock.getState().nativeHotkeys.size).toBe(0);
  });

  test("pauses the native hotkey while recording and restores it when recording stops (windows)", async () => {
    const mock = createMockNativeModules({
      platform: "windows",
      clips: makeSampleClips(),
      initialHotkey: "win+v",
      rejectShortcuts: new Set(["win+v"]),
      acceptNativeHotkeys: true,
    });

    const app = await open("./App.tsx", {
      platform: "windows",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    await app.waitUntil(
      () => mock.getState().nativeHotkeys.get("hotkey") === "win+v",
    );

    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-hotkey-recorder");

    // Recording pauses every registration, so the hook is released too.
    await app.press("id:settings-hotkey-recorder");
    await app.waitUntil(() => !mock.getState().nativeHotkeys.has("hotkey"));
    expect(mock.getState().nativeUnregisterCalls).toContainEqual({
      id: "hotkey",
      shortcut: "win+v",
    });

    // Switching tab ends the recording without a new shortcut: the hook serves Win+V again.
    await app.press("id:settings-tabs-tab-privacy");
    await app.waitUntil(
      () => mock.getState().nativeHotkeys.get("hotkey") === "win+v",
    );

    // The recording left the hook serving exactly the shortcut it served before.
    expect(mock.getState().nativeHotkeys.size).toBe(1);
  });

  test("records Win+V from native capture events and serves it through the native hook (windows)", async () => {
    // The capture hook reports the Win key press with the platform modifier set, then V with it
    // still set. GlobalShortcut refuses the combination, as the Windows shell holds Win+V.
    const mock = createMockNativeModules({
      platform: "windows",
      clips: makeSampleClips(),
      rejectShortcuts: new Set(["win+v"]),
      acceptNativeHotkeys: true,
      nativeCapture: true,
    });

    const app = await open("./App.tsx", {
      platform: "windows",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    await app.waitUntil(() =>
      mock.getState().registeredShortcuts.has("Alt+Shift+V"),
    );
    expect(mock.getState().nativeRegisterCalls).toEqual([]);

    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-hotkey-recorder");

    await app.press("id:settings-hotkey-recorder");
    await app.waitUntil(
      () => !mock.getState().registeredShortcuts.has("Alt+Shift+V"),
    );

    mock.queueCapturedKeys(
      nativeKeyEvent("keyDown", "MetaLeft", "Meta", true),
      nativeKeyEvent("keyDown", "KeyV", "v", true),
      nativeKeyEvent("keyUp", "KeyV", "v", true),
      nativeKeyEvent("keyUp", "MetaLeft", "Meta", false),
    );

    // The recorder accepts Win+V, GlobalShortcut refuses it, and the native hook takes over.
    await app.waitUntil(
      () => mock.getState().nativeHotkeys.get("hotkey") === "win+v",
    );
    expect(mock.getState().nativeRegisterCalls).toContainEqual({
      id: "hotkey",
      shortcut: "win+v",
    });
    expect(mock.getState().registeredShortcuts.has("win+v")).toBe(false);
    expect(app.texts()).not.toContain(
      "Shortcut could not be registered — it may be in use by another app",
    );
    // The recording error this fix removes: V arriving without its Win modifier.
    expect(app.texts()).not.toContain(
      "Include a modifier key (Ctrl, Alt, Shift, or Cmd/Win) or use a function key",
    );
  });

  test("runs cleanly with real nsh/desktop Tray, GlobalShortcut, and Window lifecycle", async () => {
    const mock = createMockNativeModules({
      platform: "macos",
      clips: makeSampleClips(),
    });

    const app = await open("./App.tsx", {
      platform: "macos",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: {
        "apaste-native": mock.modules["apaste-native"],
        "nsh/updater": mock.modules["nsh/updater"],
      },
    });

    await app.waitUntil(
      () => mock.getState().initCalls === 1 && mock.getState().watcherStartCalls === 1,
    );
    expect(app.windowIds()).toEqual([]);
    expect(app.quit()).toBe(false);

    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    expect(app.window("drawer").state()?.visible).toBe(true);
    await app.waitFor("id:drawer-card-list");
    expect(app.texts()).toContain("Clipboard architecture in Rust and NSH");

    await app.quitRequest();
    expect(app.quit()).toBe(true);
  });

  test("queries native active display context on drawer open and persists display_mode changes in Settings", async () => {
    const mock = createMockNativeModules({
      platform: "windows",
      clips: makeSampleClips(),
      activeDisplayContext: {
        foreground_window: {
          name: "\\\\.\\DISPLAY2",
          primary: false,
          bounds: { x: 1920, y: 0, width: 1920, height: 1080 },
          physical_bounds: { x: 1920, y: 0, width: 1920, height: 1080 },
          scale_factor: 1.0,
          point: { x: 2400, y: 400 },
          physical_point: { x: 2400, y: 400 },
        },
        cursor: null,
      },
    });

    const app = await open("./App.tsx", {
      platform: "windows",
      width: 1200,
      height: 800,
      locale: "zh-CN",
      modules: mock.modules,
    });

    await app.waitUntil(() => mock.getState().initCalls === 1);

    // Opening drawer queries active display context in active_window mode
    await app.reopen();
    await app.waitUntil(() => app.windowIds().includes("drawer"));
    expect(mock.getState().activeDisplayCalls).toBe(1);

    // Open Settings and switch display_mode from active_window -> cursor -> primary
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-display-mode-section");
    expect(
      app.accessibility("id:settings-display-active-window")?.selected,
    ).toBe(true);

    await app.press("id:settings-display-cursor");
    await app.waitUntil(() => mock.getState().displayMode === "cursor");
    expect(app.accessibility("id:settings-display-cursor")?.selected).toBe(
      true,
    );

    await app.press("id:settings-display-primary");
    await app.waitUntil(() => mock.getState().displayMode === "primary");
    expect(app.accessibility("id:settings-display-primary")?.selected).toBe(
      true,
    );
  });

  test("activates drawer on open, dismisses on outside click, and restarts monitor on reopen", async () => {
    const mock = createMockNativeModules({
      platform: "windows",
      clips: makeSampleClips(),
      outsideClickMonitor: true,
    });

    const app = await open("./App.tsx", {
      platform: "windows",
      width: 1200,
      height: 800,
      locale: "en-US",
      modules: mock.modules,
    });

    await app.waitUntil(
      () =>
        mock.getState().initCalls === 1 &&
        mock.getState().latestTrayOptions !== null,
    );

    // Open drawer -> activates drawer window and starts outside-click monitor
    await app.reopen();
    await app.waitUntil(
      () =>
        app.windowIds().includes("drawer") &&
        mock.getState().activateDrawerCalls >= 1 &&
        mock.getState().outsideClickStartCalls === 1,
    );

    // Simulate clicking outside aPaste -> drawer closes and monitor stops cleanly
    mock.triggerOutsideClick();
    await app.waitUntil(
      () =>
        !app.windowIds().includes("drawer") &&
        mock.getState().outsideClickStopCalls >= 1,
    );

    // Reopening the drawer starts the outside-click monitor again
    await app.reopen();
    await app.waitUntil(
      () =>
        app.windowIds().includes("drawer") &&
        mock.getState().outsideClickStartCalls === 2,
    );
  });
});
