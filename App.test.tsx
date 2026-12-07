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

function createMockNativeModules(options: {
  platform: "macos" | "windows";
  clips: MockClip[];
}) {
  let initCalls = 0;
  let watcherStartCalls = 0;
  let foregroundCaptureCalls = 0;
  let stackEnabled = false;

  const settings = {
    hotkey: options.platform === "macos" ? "Cmd+Shift+V" : "Alt+Shift+V",
    stack_hotkey: options.platform === "macos" ? "Cmd+Shift+S" : "Ctrl+Shift+S",
    direct_paste: true,
    plain_text_default: false,
    retention_days: 30,
    max_items: 500,
    theme: "system",
    launch_at_login: false,
    update_channel: "stable",
    sound_effects: true,
  };

  let latestTrayOptions: {
    tooltip?: string;
    menu?: Array<{
      type?: string;
      label?: string;
      checked?: boolean;
      onSelect?: () => void;
    }>;
    onClick?: (event: unknown) => void;
  } | null = null;

  const registeredShortcuts = new Map<string, () => void>();
  const unregisteredShortcuts: string[] = [];

  return {
    getState: () => ({
      initCalls,
      watcherStartCalls,
      foregroundCaptureCalls,
      stackEnabled,
      latestTrayOptions,
      registeredShortcuts,
      unregisteredShortcuts,
    }),
    modules: {
      "apaste-native": {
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
      },
      "nsh/desktop": {
        "Tray.set": (opts: typeof latestTrayOptions) => {
          latestTrayOptions = opts;
        },
        "GlobalShortcut.register": async (
          shortcut: string,
          onPress: () => void,
        ) => {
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
    },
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
    const menuLabels = (tray?.menu ?? [])
      .filter((item) => item && item.type !== "separator")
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
    const menuLabels = (tray?.menu ?? [])
      .filter((item) => item && item.type !== "separator")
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
    const initialStackItem = mock
      .getState()
      .latestTrayOptions?.menu?.find((item) => item.label === "Paste Stack");
    expect(initialStackItem?.checked).toBe(false);

    await app.press("id:drawer-stack-toggle");
    await app.waitUntil(() => {
      const updated = mock
        .getState()
        .latestTrayOptions?.menu?.find((item) => item.label === "Paste Stack");
      return mock.getState().stackEnabled && updated?.checked === true;
    });

    // 3. Open SettingsWindow and change drawer hotkey -> unregisters old, registers new
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-hotkey-input");

    await app.clear("id:settings-hotkey-input");
    await app.type("id:settings-hotkey-input", "Cmd+Alt+V");
    await app.press("id:settings-hotkey-save");
    await app.waitUntil(
      () =>
        mock.getState().unregisteredShortcuts.includes("Cmd+Shift+V") &&
        mock.getState().registeredShortcuts.has("Cmd+Alt+V"),
    );
    // Stack hotkey remained registered without unnecessary re-registration
    expect(mock.getState().unregisteredShortcuts).not.toContain("Cmd+Shift+S");
    expect(mock.getState().registeredShortcuts.has("Cmd+Shift+S")).toBe(true);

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
});
