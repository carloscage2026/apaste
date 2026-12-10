import { describe, expect, open, test } from "nsh/test";
import { findPinboardDropTarget } from "./drag";

describe("src/store reactive state management", () => {
  test("verifies read-only accessors, initEngine, FTS5 search, type filters, pinboards, Paste Stack, and settings", async () => {
    const app = await open("./store.harness.tsx", {
      platform: "macos",
      width: 1200,
      height: 1000,
      locale: "en-US",
    });

    // 1. Verify no writable Signal objects are leaked and initialize engine in a temp dir
    expect(app.texts()).toContain("Ready: false | ReadOnly: true");
    await app.press("id:btn-init");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Ready: true | ReadOnly: true")),
    );
    const dataDirLine = app.texts().find((line) => line.startsWith("DataDir: "));
    expect(dataDirLine).toContain("apaste-store-test-");

    // 2. Ingest test clips (including a concealed clip that privacy filter must skip)
    await app.press("id:btn-ingest");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 4/4")),
    );

    // 3. Selection clamping & preview/drawer toggles
    await app.press("id:btn-select-next");
    expect(app.texts().some((line) => line.includes("SelectedIdx: 1"))).toBe(true);
    await app.press("id:btn-select-oob");
    expect(app.texts().some((line) => line.includes("SelectedIdx: 3"))).toBe(true);
    await app.press("id:btn-select-prev");
    expect(app.texts().some((line) => line.includes("SelectedIdx: 2"))).toBe(true);

    await app.press("id:btn-drawer-open");
    await app.press("id:btn-preview-open");
    expect(app.texts().some((line) => line.includes("SelectedIdx: 0"))).toBe(true);
    expect(app.texts().some((line) => line.includes("Drawer: true | Preview: true:"))).toBe(
      true,
    );
    await app.press("id:btn-drawer-close");
    expect(app.texts().some((line) => line.includes("Drawer: false | Preview: false:none"))).toBe(
      true,
    );

    // 3b. Store-managed inline rename session: scoped cancel, draft persistence across refresh, commit
    await app.press("id:btn-start-rename-1");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Edit: true:")),
    );
    await app.press("id:btn-set-rename-draft");
    expect(
      app.texts().some((line) => line.includes("Store Session Alias")),
    ).toBe(true);
    // Cancel for another clip ID must NOT close the active session
    await app.press("id:btn-cancel-rename-wrong");
    expect(app.texts().some((line) => line.includes("Edit: true:"))).toBe(true);
    // Background refreshClips must preserve in-progress rename draft
    await app.press("id:btn-refresh-clips");
    expect(
      app.texts().some((line) => line.includes("Store Session Alias")),
    ).toBe(true);
    await app.press("id:btn-commit-rename");
    await app.waitUntil(() => {
      const lines = app.texts();
      return (
        lines.some((line) => line.includes("Edit: false:none:")) &&
        lines.some((line) => line.includes("SelectedTitle: Store Session Alias"))
      );
    });
    // Clearing draft restores original title so downstream type-filter checks see the link URL
    await app.press("id:btn-start-rename-1");
    await app.press("id:btn-clear-rename-draft");
    await app.press("id:btn-commit-rename");
    await app.waitUntil(() =>
      app.texts().some((line) =>
        line.includes("SelectedTitle: https://nsh.dev/docs/getting-started"),
      ),
    );

    // 4. FTS5 search (English + Chinese trigram) and selection reset
    await app.type("id:search-input", "architecture");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 1/1") && line.includes("SelectedIdx: 0")),
    );
    expect(
      app.texts().some((line) => line.includes("SelectedTitle: Clipboard architecture in Rust and NSH")),
    ).toBe(true);

    await app.clear("id:search-input");
    await app.type("id:search-input", "剪贴板");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 1/1") && line.includes("跨平台剪贴板管理器")),
    );

    await app.clear("id:search-input");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 4/4")),
    );

    // 5. Type filtering
    await app.press("id:btn-type-link");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 1/1") && line.includes("https://nsh.dev/docs/getting-started")),
    );
    await app.press("id:btn-type-color");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 1/1") && line.includes("#2563EB")),
    );
    await app.press("id:btn-type-all");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 4/4")),
    );

    // 6. Pinboards: createPinboard, assignToPinboard, setActivePinboard, updatePinboard
    await app.press("id:btn-board-create");
    await app.waitUntil(() =>
      app.texts().some((line) => line === "Pinboards: Design:1"),
    );
    await app.press("id:btn-board-filter");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 1/1") && line.includes("#2563EB")),
    );
    await app.press("id:btn-board-rename");
    await app.waitUntil(() =>
      app.texts().some((line) => line === "Pinboards: Brand Tokens:1"),
    );
    await app.press("id:btn-board-all");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 4/4")),
    );

    // 7. Paste Stack: togglePasteStack, pushToPasteStack, removeFromPasteStack, clearPasteStack
    await app.press("id:btn-stack-run");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("StackEnabled: true | StackCount: 2")),
    );
    await app.press("id:btn-stack-remove");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("StackEnabled: true | StackCount: 1")),
    );
    await app.press("id:btn-stack-clear");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("StackEnabled: true | StackCount: 0")),
    );
    await app.press("id:btn-stack-toggle");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("StackEnabled: false | StackCount: 0")),
    );

    // 8. Settings & Ignored Apps (plus privacy filtering on newly added ignored app)
    await app.press("id:btn-settings-update");
    await app.waitUntil(() =>
      app.texts().some(
        (line) =>
          line.includes("Theme: dark | Days: 14 | Max: 250 | Plain: true | IgnoredHasVault: true"),
      ),
    );
    // Secret clip from com.example.secrets must have been ignored
    expect(app.texts().some((line) => line.startsWith("Clips: 4/4"))).toBe(true);

    await app.press("id:btn-ignored-remove");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("IgnoredHasVault: false")),
    );

    // 9. Rename, Pin, Clear unpinned history, External sync, Image media caching, Delete
    await app.press("id:btn-rename-pin");
    await app.waitUntil(() =>
      app.texts().some(
        (line) => line.startsWith("FirstClip: Renamed Brand Blue|pinned=true|boards=1"),
      ),
    );

    await app.press("id:btn-clear-keep-pinned");
    await app.waitUntil(() => {
      const texts = app.texts();
      return (
        texts.some((line) => line.startsWith("Clips: 1/1")) &&
        texts.some((line) => line.includes("StatusMsg: Cleared 3 clips"))
      );
    });

    await app.press("id:btn-sync-ext");
    await app.waitUntil(() => {
      const texts = app.texts();
      return (
        texts.some((line) => line.startsWith("Clips: 2/2")) &&
        texts.some((line) => line.includes("SyncChanged: true"))
      );
    });

    await app.press("id:btn-ingest-img");
    await app.waitUntil(() => {
      const texts = app.texts();
      return (
        texts.some((line) => line.startsWith("Clips: 3/3")) &&
        texts.some((line) => line.includes("MediaReady: true"))
      );
    });

    await app.press("id:btn-delete-first");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 2/2")),
    );

    await app.press("id:btn-board-delete");
    await app.waitUntil(() =>
      app.texts().some((line) => line === "Pinboards: "),
    );

    await app.press("id:btn-update-state");
    expect(app.texts().some((line) => line.includes("UpdateStatus: available"))).toBe(true);

    // 10. Shortcut recording and registration status signals
    expect(app.texts()).toContain("Recording: false | HotkeyOk: true | StackOk: true");
    await app.press("id:btn-toggle-recording");
    expect(app.texts()).toContain("Recording: true | HotkeyOk: true | StackOk: true");
    await app.press("id:btn-set-reg-fail");
    expect(app.texts()).toContain("Recording: true | HotkeyOk: false | StackOk: false");
    await app.press("id:btn-toggle-recording");
    await app.press("id:btn-set-reg-ok");
    expect(app.texts()).toContain("Recording: false | HotkeyOk: true | StackOk: true");

    // 11. S3 config persistence & secret isolation against real Rust engine
    await app.press("id:btn-s3-save");
    await app.waitUntil(() =>
      app.texts().some(
        (line) =>
          line.includes("S3Enabled: true") &&
          line.includes("S3Endpoint: https://s3.example.com") &&
          line.includes("S3Bucket: apaste-store-bucket") &&
          line.includes("S3Secret: true") &&
          line.includes("S3Pass: true"),
      ),
    );
  });

  test("handles pasteClip, pasteSelected, pasteByQuickIndex, copyClip, pasteNextFromStack, and malformed JSON safely", async () => {
    const sampleClip = {
      id: "clip-1",
      content_hash: "hash-1",
      item_type: "text",
      title: "Mock Clip",
      plain_text: "Mock Clip Body",
      rich_content: null,
      blob_path: null,
      thumb_path: null,
      metadata: {
        width: null,
        height: null,
        byte_size: 14,
        file_paths: null,
        color_hex: null,
        domain: null,
        language: null,
        char_count: 14,
        line_count: 1,
      },
      source_app_id: "com.example.App",
      source_app_name: "Example",
      source_app_icon: null,
      source_accent: "#3B82F6",
      is_pinned: false,
      use_count: 1,
      created_at: 1000,
      updated_at: 1000,
      last_used_at: null,
      deleted_at: null,
      pinboard_ids: [],
    };

    let failQuery = false;

    const app = await open("./store.harness.tsx", {
      platform: "macos",
      width: 800,
      height: 600,
      locale: "en-US",
      modules: {
        "apaste-native": {
          "APasteEngine.getRevision": () => 1,
          "APasteEngine.init": async () =>
            JSON.stringify({
              data_dir: "/tmp/apaste-mock",
              revision: 1,
              platform: "macos",
              accessibility_granted: false,
              direct_paste_supported: false,
            }),
          "APasteEngine.queryItems": async () => {
            if (failQuery) {
              return "{malformed-json";
            }
            return JSON.stringify({
              items: [sampleClip],
              total: 1,
              revision: 1,
            });
          },
          "APasteEngine.listPinboards": async () => "[]",
          "APasteEngine.getPasteStackState": async () =>
            JSON.stringify({ enabled: true, items: [sampleClip] }),
          "APasteEngine.getSettings": async () =>
            JSON.stringify({
              hotkey: "Cmd+Shift+V",
              stack_hotkey: "Cmd+Shift+S",
              direct_paste: true,
              plain_text_default: false,
              retention_days: 30,
              max_items: 500,
              theme: "system",
              launch_at_login: false,
              update_channel: "stable",
              sound_effects: true,
            }),
          "APasteEngine.listIgnoredApps": async () => "[]",
          "APasteEngine.getPermissionStatus": async () =>
            JSON.stringify({
              platform: "macos",
              accessibility_granted: false,
              direct_paste_supported: false,
            }),
          "APasteEngine.copyItem": async () => JSON.stringify(sampleClip),
          "APasteEngine.pasteItem": async () =>
            JSON.stringify({
              status: "copied_only",
              message: "Accessibility permission required",
              needs_accessibility: true,
            }),
          "APasteEngine.pasteNextFromStack": async () =>
            JSON.stringify({
              paste_result: {
                status: "pasted",
                message: null,
                needs_accessibility: false,
              },
              pasted_item: sampleClip,
              stack_state: { enabled: true, items: [] },
            }),
        },
      },
    });

    await app.press("id:btn-init");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 1/1")),
    );

    // copyClip sets copied status
    await app.press("id:btn-copy-first");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("StatusMsg: Copied to clipboard")),
    );

    // pasteClip closes drawer and sets accessibility fallback status
    await app.press("id:btn-paste-first");
    await app.waitUntil(() =>
      app.texts().some(
        (line) =>
          line.includes("PasteStatus: copied_only") &&
          line.includes("StatusMsg: Copied to clipboard — grant Accessibility permission for direct paste"),
      ),
    );
    expect(app.texts().some((line) => line.includes("Drawer: false"))).toBe(true);

    // pasteSelected and pasteByQuickIndex delegate cleanly
    await app.press("id:btn-paste-selected");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Drawer: false")),
    );
    await app.press("id:btn-paste-quick0");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("PasteStatus: copied_only")),
    );

    // pasteNextFromStack pops item, closes drawer, and sets stackPasted status
    await app.press("id:btn-paste-stack-next");
    await app.waitUntil(() =>
      app.texts().some(
        (line) =>
          line.includes("PasteStatus: pasted") &&
          line.includes("StackPasted: clip-1") &&
          line.includes("StatusMsg: Pasted next item from stack"),
      ),
    );
    expect(app.texts().some((line) => line.startsWith("StackEnabled: true | StackCount: 0"))).toBe(
      true,
    );

    // Malformed JSON never crashes and sets readable errorMessage
    failQuery = true;
    await app.press("id:btn-refresh-clips");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("ErrorMsg: refreshClips: invalid JSON")),
    );
    await app.press("id:btn-clear-error");
    expect(app.texts().some((line) => line.includes("ErrorMsg: none"))).toBe(true);
  });

  test("handles S3 saveS3Config, testS3Connection, triggerSyncNow refresh, and sync errors", async () => {
    let revision = 1;
    let syncedClips = false;
    let failSync = false;

    const initialClip = {
      id: "clip-local-1",
      content_hash: "hash-local-1",
      item_type: "text",
      title: "Local Clip",
      plain_text: "Local Clip",
      rich_content: null,
      blob_path: null,
      thumb_path: null,
      metadata: {
        width: null,
        height: null,
        byte_size: 10,
        file_paths: null,
        color_hex: null,
        domain: null,
        language: null,
        char_count: 10,
        line_count: 1,
      },
      source_app_id: null,
      source_app_name: null,
      source_app_icon: null,
      source_accent: null,
      is_pinned: false,
      use_count: 1,
      created_at: 1000,
      updated_at: 1000,
      last_used_at: null,
      deleted_at: null,
      pinboard_ids: [],
    };

    const remoteClip = {
      ...initialClip,
      id: "clip-remote-1",
      content_hash: "hash-remote-1",
      title: "Synced Remote Clip",
      plain_text: "Synced Remote Clip",
      created_at: 2000,
      updated_at: 2000,
    };

    const s3Cfg = {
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

    let syncState = {
      state: "idle",
      last_synced_at: null as number | null,
      uploaded_count: 0,
      downloaded_count: 0,
      deleted_count: 0,
      last_error: null as string | null,
    };

    const app = await open("./store.harness.tsx", {
      platform: "macos",
      width: 800,
      height: 600,
      locale: "en-US",
      modules: {
        "apaste-native": {
          "APasteEngine.getRevision": () => revision,
          "APasteEngine.init": async () =>
            JSON.stringify({
              data_dir: "/tmp/apaste-s3-mock",
              revision,
              platform: "macos",
              accessibility_granted: false,
              direct_paste_supported: false,
            }),
          "APasteEngine.queryItems": async () => {
            const list = syncedClips ? [remoteClip, initialClip] : [initialClip];
            return JSON.stringify({
              items: list,
              total: list.length,
              revision,
            });
          },
          "APasteEngine.listPinboards": async () => "[]",
          "APasteEngine.getPasteStackState": async () =>
            JSON.stringify({ enabled: false, items: [] }),
          "APasteEngine.getSettings": async () =>
            JSON.stringify({
              hotkey: "Cmd+Shift+V",
              stack_hotkey: "Cmd+Shift+S",
              direct_paste: true,
              plain_text_default: false,
              retention_days: 30,
              max_items: 500,
              theme: "system",
              launch_at_login: false,
              update_channel: "stable",
              sound_effects: true,
            }),
          "APasteEngine.listIgnoredApps": async () => "[]",
          "APasteEngine.getPermissionStatus": async () =>
            JSON.stringify({
              platform: "macos",
              accessibility_granted: false,
              direct_paste_supported: false,
            }),
          "APasteEngine.getS3Config": async () => JSON.stringify(s3Cfg),
          "APasteEngine.getSyncStatus": async () => JSON.stringify(syncState),
          "APasteEngine.saveS3Config": async (json: string) => {
            const input = JSON.parse(json) as {
              enabled?: boolean;
              endpoint?: string;
              region?: string;
              bucket?: string;
              prefix?: string;
              access_key_id?: string;
              force_path_style?: boolean;
              auto_sync_interval_mins?: number;
              sync_on_capture?: boolean;
              sync_images?: boolean;
              max_blob_mb?: number;
              encryption_enabled?: boolean;
              secret_access_key?: string | null;
              encryption_passphrase?: string | null;
            };
            s3Cfg.enabled = Boolean(input.enabled);
            s3Cfg.endpoint = (input.endpoint ?? "").replace(/\/+$/, "");
            s3Cfg.region = input.region ?? "us-east-1";
            s3Cfg.bucket = input.bucket ?? "";
            s3Cfg.prefix = input.prefix ?? "";
            s3Cfg.access_key_id = input.access_key_id ?? "";
            s3Cfg.force_path_style = Boolean(input.force_path_style);
            s3Cfg.auto_sync_interval_mins = input.auto_sync_interval_mins ?? 0;
            s3Cfg.sync_on_capture = Boolean(input.sync_on_capture);
            s3Cfg.sync_images = Boolean(input.sync_images);
            s3Cfg.max_blob_mb = input.max_blob_mb ?? 10;
            s3Cfg.encryption_enabled = Boolean(input.encryption_enabled);
            if (input.secret_access_key) s3Cfg.has_secret_key = true;
            if (input.encryption_passphrase) s3Cfg.has_passphrase = true;
            revision += 1;
            return JSON.stringify(s3Cfg);
          },
          "APasteEngine.testS3Connection": async () =>
            JSON.stringify({
              ok: true,
              latency_ms: 19,
              message: "Connected to S3 bucket successfully",
            }),
          "APasteEngine.syncNow": async () => {
            if (failSync) {
              throw new Error("S3 network timeout");
            }
            syncedClips = true;
            revision += 1;
            syncState = {
              state: "success",
              last_synced_at: 1700000000000,
              uploaded_count: 1,
              downloaded_count: 1,
              deleted_count: 0,
              last_error: null,
            };
            return JSON.stringify(syncState);
          },
        },
      },
    });

    await app.press("id:btn-init");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Clips: 1/1")),
    );

    await app.press("id:btn-s3-save");
    await app.waitUntil(() =>
      app.texts().some(
        (line) =>
          line.includes("S3Enabled: true") &&
          line.includes("S3Bucket: apaste-store-bucket") &&
          line.includes("S3Secret: true") &&
          line.includes("S3Pass: true"),
      ),
    );

    await app.press("id:btn-s3-test");
    await app.waitUntil(() =>
      app.texts().some((line) =>
        line.includes("TestOk: true:Connected to S3 bucket successfully"),
      ),
    );

    await app.press("id:btn-s3-clear-test");
    expect(app.texts().some((line) => line.includes("TestOk: none"))).toBe(true);

    // triggerSyncNow updates syncStatus AND refreshes clips when downloaded_count > 0
    await app.press("id:btn-s3-sync");
    await app.waitUntil(
      () =>
        app.texts().some((line) => line.startsWith("Clips: 2/2")) &&
        app.texts().some((line) => line.includes("Synced Remote Clip")) &&
        app.texts().some(
          (line) =>
            line.includes("SyncState: success") &&
            line.includes("SyncCounts: 1/1/0"),
        ),
    );

    // Sync failure captures structured error in syncStatus without throwing
    failSync = true;
    await app.press("id:btn-s3-sync");
    await app.waitUntil(() =>
      app.texts().some(
        (line) =>
          line.includes("SyncState: error") &&
          line.includes("SyncErr: S3 network timeout"),
      ),
    );
  });

  test("findPinboardDropTarget hit-tests pinboard tabs with slop and ignores history/source tab", () => {
    const rects = new Map([
      ["all", { x: 10, y: 10, width: 120, height: 28 }],
      ["board-a", { x: 140, y: 10, width: 80, height: 28 }],
      ["board-b", { x: 230, y: 10, width: 80, height: 28 }],
    ]);

    // Never matches "all" (Clipboard History)
    expect(findPinboardDropTarget(rects, 50, 20, "all")).toBeNull();
    // Matches board-a inside bounds and within 6pt slop
    expect(findPinboardDropTarget(rects, 160, 20, "all")).toBe("board-a");
    expect(findPinboardDropTarget(rects, 136, 42, "all")).toBe("board-a");
    // Ignores source pinboard when dragging from board-a, matches board-b
    expect(findPinboardDropTarget(rects, 160, 20, "board-a")).toBeNull();
    expect(findPinboardDropTarget(rects, 260, 20, "board-a")).toBe("board-b");
    // Outside all targets
    expect(findPinboardDropTarget(rects, 260, 120, "all")).toBeNull();
  });
});
