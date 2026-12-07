import { describe, expect, open, test } from "nsh/test";

describe("SettingsWindow and updater integration", () => {
  test("navigates across all five tabs and persists General preferences, ShortcutRecorder, and theme chips", async () => {
    const app = await open("./settings.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 860,
      locale: "en-US",
      colorScheme: "light",
    });

    await app.waitFor("id:settings-tabs");

    // Verify all 5 tabs navigate cleanly
    expect(app.accessibility("id:settings-tabs-tab-general")?.selected).toBe(true);
    expect(app.shows("id:settings-panel-general")).toBe(true);

    await app.press("id:settings-tabs-tab-privacy");
    await app.waitFor("id:settings-panel-privacy");
    expect(app.accessibility("id:settings-tabs-tab-privacy")?.selected).toBe(true);

    await app.press("id:settings-tabs-tab-pinboards");
    await app.waitFor("id:settings-panel-pinboards");
    expect(app.accessibility("id:settings-tabs-tab-pinboards")?.selected).toBe(true);

    await app.press("id:settings-tabs-tab-sync");
    await app.waitFor("id:settings-panel-sync");
    expect(app.accessibility("id:settings-tabs-tab-sync")?.selected).toBe(true);

    await app.press("id:settings-tabs-tab-updates");
    await app.waitFor("id:settings-panel-updates");
    expect(app.accessibility("id:settings-tabs-tab-updates")?.selected).toBe(true);

    await app.press("id:settings-tabs-tab-general");
    await app.waitFor("id:settings-panel-general");

    // Toggle Direct Paste switch (default true -> false)
    expect(app.accessibility("id:settings-direct-paste")?.checked).toBe("true");
    await app.press("id:settings-direct-paste");
    await app.waitUntil(
      () =>
        app.accessibility("id:settings-direct-paste")?.checked === "false" &&
        app.texts().some((line) => line.includes("DirectPaste:false")),
    );

    // Toggle Plain Text by Default switch (default false -> true)
    expect(app.accessibility("id:settings-plain-text")?.checked).toBe("false");
    await app.press("id:settings-plain-text");
    await app.waitUntil(
      () =>
        app.accessibility("id:settings-plain-text")?.checked === "true" &&
        app.texts().some((line) => line.includes("Plain:true")),
    );

    // Toggle Launch at Login switch (default false -> true)
    expect(app.accessibility("id:settings-launch-at-login")?.checked).toBe("false");
    await app.press("id:settings-launch-at-login");
    await app.waitUntil(
      () =>
        app.accessibility("id:settings-launch-at-login")?.checked === "true" &&
        app.texts().some((line) => line.includes("Login:true")),
    );

    // Verify ShortcutRecorder renders, enters recording mode, surfaces occupied error, and resets to default
    expect(app.shows("id:settings-hotkey-recorder")).toBe(true);
    expect(app.shows("id:settings-stack-hotkey-recorder")).toBe(true);

    await app.press("id:settings-hotkey-recorder");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("RecordingShortcut:true")),
    );

    // Switching tabs cancels active shortcut recording
    await app.press("id:settings-tabs-tab-privacy");
    await app.waitFor("id:settings-panel-privacy");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("RecordingShortcut:false")),
    );
    await app.press("id:settings-tabs-tab-general");
    await app.waitFor("id:settings-panel-general");

    // Occupied OS global registration error displays inline
    await app.press("id:btn-toggle-hotkey-occupied");
    expect(app.shows("id:settings-hotkey-recorder-error")).toBe(true);
    expect(app.texts()).toContain(
      "Shortcut could not be registered — it may be in use by another app",
    );
    await app.press("id:btn-toggle-hotkey-occupied");
    expect(app.shows("id:settings-hotkey-recorder-error")).toBe(false);

    // Reset Drawer hotkey to Windows default ("alt+shift+v").
    // Host-dependent: the Rust engine seeds its own per-host default (e.g. "Alt+Shift+V" on a
    // Windows host), in which case Reset is correctly disabled already. Only press it when enabled.
    // (The enabled Reset path is exercised with real key recording in the Linux test below.)
    if (app.enabled("id:settings-hotkey-recorder-reset")) {
      await app.press("id:settings-hotkey-recorder-reset");
    }
    await app.waitUntil(() =>
      app.texts().some((line) => line.toLowerCase().includes("|hotkey:alt+shift+v|")),
    );
    expect(app.enabled("id:settings-hotkey-recorder-reset")).toBe(false);

    // Switch appearance theme chips: system -> dark -> light -> system
    expect(app.accessibility("id:settings-theme-system")?.selected).toBe(true);

    await app.press("id:settings-theme-dark");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Theme:dark|Scheme:dark")),
    );
    expect(app.accessibility("id:settings-theme-dark")?.selected).toBe(true);

    await app.press("id:settings-theme-light");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Theme:light|Scheme:light")),
    );
    expect(app.accessibility("id:settings-theme-light")?.selected).toBe(true);

    await app.press("id:settings-theme-system");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Theme:system|")),
    );
    expect(app.accessibility("id:settings-theme-system")?.selected).toBe(true);
  });

  test("manages retention settings, Clear History (keep pinned), and ignored apps in Privacy tab", async () => {
    const app = await open("./settings.harness.tsx", {
      platform: "macos",
      width: 920,
      height: 860,
      locale: "en-US",
    });

    await app.waitFor("id:settings-tabs");

    // Accessibility card shows missing status and Request Permission action
    expect(app.shows("id:settings-accessibility-card")).toBe(true);
    expect(app.shows("id:settings-accessibility-request")).toBe(true);

    // Seed 1 pinned clip and 1 unpinned clip
    await app.press("id:btn-seed-clips");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Clips:2|Seeded:true")),
    );

    // Navigate to Privacy tab
    await app.press("id:settings-tabs-tab-privacy");
    await app.waitFor("id:settings-panel-privacy");

    // Update retention days & max items
    await app.clear("id:settings-retention-days-input");
    await app.type("id:settings-retention-days-input", "14");
    await app.press("id:settings-retention-days-save");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Days:14")),
    );

    await app.clear("id:settings-max-items-input");
    await app.type("id:settings-max-items-input", "250");
    await app.press("id:settings-max-items-save");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Max:250")),
    );

    // Clear unpinned history while preserving pinned clip
    await app.press("id:settings-clear-history");
    await app.waitUntil(
      () =>
        app.texts().some((line) => line.includes("Clips:1|")) &&
        app.texts().includes("Cleared 1 clips"),
    );

    // Default seeded password managers are already populated in Privacy -> Ignored Apps
    expect(app.shows("id:ignored-apps-empty")).toBe(false);
    expect(app.shows("id:ignored-apps-list")).toBe(true);
    expect(app.shows("id:ignored-app-row-com.1password.1password")).toBe(true);

    // Add a custom ignored app
    await app.type("id:ignored-app-id-input", "com.example.secretvault");
    await app.type("id:ignored-app-name-input", "Secret Vault");
    await app.press("id:ignored-app-add-btn");
    await app.waitFor("id:ignored-app-row-com.example.secretvault");
    expect(app.texts()).toContain("Secret Vault");
    expect(app.texts()).toContain("com.example.secretvault");
    expect(
      app.texts().some((line) => line.includes("Ignored:") && line.includes("com.example.secretvault")),
    ).toBe(true);

    // Remove the custom ignored app
    await app.press("id:ignored-app-remove-com.example.secretvault");
    await app.waitFor("id:ignored-app-row-com.example.secretvault", {
      state: "gone",
    });
    expect(
      app.texts().some((line) => line.includes("Ignored:") && line.includes("com.example.secretvault")),
    ).toBe(false);
  });

  test("creates, renames, and deletes a pinboard in Pinboards tab", async () => {
    const app = await open("./settings.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 860,
      locale: "en-US",
    });

    await app.waitFor("id:settings-tabs");
    await app.press("id:settings-tabs-tab-pinboards");
    await app.waitFor("id:settings-panel-pinboards");
    expect(app.shows("id:pinboards-empty")).toBe(true);

    // Select a data color swatch and create a pinboard
    await app.press("id:pinboard-color-1");
    await app.type("id:pinboard-create-input", "Work");
    await app.press("id:pinboard-create-btn");
    await app.waitUntil(
      () =>
        app.texts().includes("Work") &&
        app.texts().some((line) => line.includes("Pinboards:Work:0")),
    );

    // Rename the pinboard
    await app.press("label:Rename Work");
    await app.waitFor("id:pinboard-edit-input");
    await app.clear("id:pinboard-edit-input");
    await app.type("id:pinboard-edit-input", "Projects");
    await app.press("id:pinboard-rename-save");
    await app.waitUntil(
      () =>
        app.texts().includes("Projects") &&
        app.texts().some((line) => line.includes("Pinboards:Projects:0")),
    );

    // Delete the pinboard
    await app.press("label:Delete Projects");
    await app.waitUntil(
      () =>
        !app.texts().includes("Projects") && app.shows("id:pinboards-empty"),
    );
  });

  test("switches update channel and executes nsh/updater check, download, install, fallback, and error flows", async () => {
    let checkCallCount = 0;
    let lastCheckedChannel: string | null | undefined = undefined;
    let installNowCalls = 0;
    let installOnQuitCalls = 0;

    let nextUpdateMode: "installable" | "manual" | "upToDate" | "error" =
      "installable";

    const app = await open("./settings.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 860,
      locale: "en-US",
      modules: {
        "nsh/updater": {
          checkForUpdate: async (options?: { channel?: string | null }) => {
            checkCallCount += 1;
            lastCheckedChannel = options?.channel ?? null;
            if (nextUpdateMode === "error") {
              throw new Error("Update feed unreachable");
            }
            if (nextUpdateMode === "upToDate") {
              return null;
            }
            if (nextUpdateMode === "manual") {
              return {
                version: "0.3.0",
                notes: "Manual installer required",
                url: "https://github.com/apaste-app/apaste/releases/tag/v0.3.0",
                canInstall: false,
                shell: false,
              };
            }
            return {
              version: "0.2.0",
              notes: "Faster FTS5 search and Paste Stack polish",
              url: "https://github.com/apaste-app/apaste/releases/tag/v0.2.0",
              canInstall: true,
              shell: false,
            };
          },
          downloadUpdate: async () => undefined,
          installAndRestart: async () => {
            installNowCalls += 1;
          },
          installOnQuit: async () => {
            installOnQuitCalls += 1;
          },
        },
      },
    });

    await app.waitFor("id:settings-tabs");
    await app.press("id:settings-tabs-tab-updates");
    await app.waitFor("id:settings-panel-updates");

    // Switch channel stable -> beta
    expect(app.accessibility("id:settings-channel-stable")?.selected).toBe(true);
    await app.press("id:settings-channel-beta");
    await app.waitUntil(
      () =>
        app.accessibility("id:settings-channel-beta")?.selected === true &&
        app.texts().some((line) => line.includes("Channel:beta")),
    );

    // Check for update on beta channel -> available (canInstall: true)
    await app.press("id:settings-check-updates");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Update:available:0.2.0")),
    );
    expect(checkCallCount).toBe(1);
    expect(lastCheckedChannel).toBe("beta");
    expect(app.texts()).toContain("0.2.0");
    expect(app.texts()).toContain("Faster FTS5 search and Paste Stack polish");

    // Download update -> transitions to ready
    await app.press("id:settings-download-update");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Update:ready:0.2.0")),
    );
    await app.waitFor("id:settings-install-restart");
    await app.waitFor("id:settings-install-on-quit");

    await app.press("id:settings-install-on-quit");
    await app.waitUntil(() => installOnQuitCalls === 1);

    await app.press("id:settings-install-restart");
    await app.waitUntil(() => installNowCalls === 1);

    // Switch back to stable and test canInstall: false fallback (openUrl)
    await app.press("id:settings-channel-stable");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Channel:stable")),
    );
    nextUpdateMode = "manual";
    await app.press("id:settings-check-updates");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Update:available:0.3.0")),
    );
    await app.waitFor("id:settings-open-release");
    expect(app.shows("id:settings-download-update")).toBe(false);

    await app.press("id:settings-open-release");
    await app.waitUntil(() =>
      app
        .openedUrls()
        .includes("https://github.com/apaste-app/apaste/releases/tag/v0.3.0"),
    );
    expect(lastCheckedChannel).toBeNull();

    // Up-to-date path
    nextUpdateMode = "upToDate";
    await app.press("id:settings-check-updates");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Update:upToDate:none")),
    );
    expect(app.texts()).toContain("You're up to date");

    // Error path
    nextUpdateMode = "error";
    await app.press("id:settings-check-updates");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Update:error:")),
    );
    expect(app.texts()).toContain("Update feed unreachable");
  });

  test("configures S3 provider presets, saves credentials, tests connection, and triggers sync in Cloud Sync tab", async () => {
    let savedPayload: Record<string, unknown> | null = null;
    let testConnCalls = 0;
    let syncNowCalls = 0;
    let nextTestOk = true;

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

    let syncStatusState = {
      state: "idle",
      last_synced_at: null as number | null,
      uploaded_count: 0,
      downloaded_count: 0,
      deleted_count: 0,
      last_error: null as string | null,
    };

    const app = await open("./settings.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 860,
      locale: "en-US",
      modules: {
        "apaste-native": {
          "APasteEngine.getRevision": () => 1,
          "APasteEngine.init": async () =>
            JSON.stringify({
              data_dir: "/tmp/apaste-settings-s3-mock",
              revision: 1,
              platform: "windows",
              accessibility_granted: true,
              direct_paste_supported: true,
            }),
          "APasteEngine.queryItems": async () =>
            JSON.stringify({ items: [], total: 0, revision: 1 }),
          "APasteEngine.listPinboards": async () => "[]",
          "APasteEngine.getPasteStackState": async () =>
            JSON.stringify({ enabled: false, items: [] }),
          "APasteEngine.getSettings": async () =>
            JSON.stringify({
              hotkey: "Alt+Shift+V",
              stack_hotkey: "Ctrl+Shift+S",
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
              platform: "windows",
              accessibility_granted: true,
              direct_paste_supported: true,
            }),
          "APasteEngine.getS3Config": async () => JSON.stringify(s3Cfg),
          "APasteEngine.getSyncStatus": async () => JSON.stringify(syncStatusState),
          "APasteEngine.saveS3Config": async (json: string) => {
            const input = JSON.parse(json) as Record<string, unknown>;
            savedPayload = input;
            s3Cfg.enabled = Boolean(input.enabled);
            s3Cfg.endpoint = String(input.endpoint ?? "").replace(/\/+$/, "");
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
            if (typeof input.secret_access_key === "string" && input.secret_access_key.length > 0) {
              s3Cfg.has_secret_key = true;
            }
            if (typeof input.encryption_passphrase === "string" && input.encryption_passphrase.length > 0) {
              s3Cfg.has_passphrase = true;
            }
            return JSON.stringify(s3Cfg);
          },
          "APasteEngine.testS3Connection": async () => {
            testConnCalls += 1;
            if (!nextTestOk) {
              return JSON.stringify({
                ok: false,
                latency_ms: 85,
                message: "Access denied for bucket",
              });
            }
            return JSON.stringify({
              ok: true,
              latency_ms: 24,
              message: "Connected to S3 bucket successfully",
            });
          },
          "APasteEngine.syncNow": async () => {
            syncNowCalls += 1;
            syncStatusState = {
              state: "success",
              last_synced_at: 1700000000000,
              uploaded_count: 3,
              downloaded_count: 2,
              deleted_count: 1,
              last_error: null,
            };
            return JSON.stringify(syncStatusState);
          },
        },
      },
    });

    await app.waitFor("id:settings-tabs");
    await app.press("id:settings-tabs-tab-sync");
    await app.waitFor("id:settings-panel-sync");

    // Initially Sync Now is disabled and status is Idle / Never
    expect(app.enabled("id:settings-sync-now")).toBe(false);
    expect(app.texts()).toContain("Idle");
    expect(app.texts()).toContain("Last Synced: Never");

    // Select Cloudflare R2 preset -> region auto, path-style on
    await app.press("id:settings-sync-preset-r2");
    expect(app.accessibility("id:settings-sync-preset-r2")?.selected).toBe(true);
    expect(app.value("id:settings-sync-region")).toBe("auto");
    expect(app.accessibility("id:settings-sync-force-path-style")?.checked).toBe("true");

    // Select AWS S3 preset -> AWS endpoint, us-east-1, path-style off
    await app.press("id:settings-sync-preset-aws");
    expect(app.value("id:settings-sync-endpoint")).toBe("https://s3.amazonaws.com");
    expect(app.value("id:settings-sync-region")).toBe("us-east-1");
    expect(app.accessibility("id:settings-sync-force-path-style")?.checked).toBe("false");

    // Select MinIO preset -> 127.0.0.1:9000, us-east-1, path-style on
    await app.press("id:settings-sync-preset-minio");
    expect(app.value("id:settings-sync-endpoint")).toBe("http://127.0.0.1:9000");
    expect(app.value("id:settings-sync-region")).toBe("us-east-1");
    expect(app.accessibility("id:settings-sync-force-path-style")?.checked).toBe("true");

    // Fill S3 config, enable cloud sync, auto-sync 15m, sync on capture, E2EE passphrase
    await app.press("id:settings-sync-enable");
    await app.type("id:settings-sync-bucket", "apaste-sync");
    await app.clear("id:settings-sync-prefix");
    await app.type("id:settings-sync-prefix", "team/");
    await app.type("id:settings-sync-access-key", "minioadmin");
    await app.type("id:settings-sync-secret-key", "miniosecret");
    await app.press("id:settings-sync-interval-15");
    await app.press("id:settings-sync-on-capture");

    expect(app.shows("id:settings-sync-passphrase")).toBe(false);
    await app.press("id:settings-sync-encryption");
    await app.waitFor("id:settings-sync-passphrase");
    await app.type("id:settings-sync-passphrase", "e2e-pass-123");

    // Save Config persists payload and clears raw secret/passphrase inputs
    await app.press("id:settings-sync-save");
    await app.waitUntil(
      () =>
        savedPayload !== null &&
        app.texts().some((line) => line.includes("S3Enabled:true|S3Bucket:apaste-sync")) &&
        app.enabled("id:settings-sync-now") === true,
    );
    expect(savedPayload).toMatchObject({
      enabled: true,
      endpoint: "http://127.0.0.1:9000",
      region: "us-east-1",
      bucket: "apaste-sync",
      prefix: "team/",
      access_key_id: "minioadmin",
      force_path_style: true,
      auto_sync_interval_mins: 15,
      sync_on_capture: true,
      encryption_enabled: true,
      secret_access_key: "miniosecret",
      encryption_passphrase: "e2e-pass-123",
    });
    expect(app.value("id:settings-sync-secret-key")).toBe("");
    expect(app.value("id:settings-sync-passphrase")).toBe("");

    // Test Connection (success then failure)
    await app.press("id:settings-sync-test");
    await app.waitFor("id:settings-sync-test-result");
    expect(testConnCalls).toBe(1);
    expect(app.texts()).toContain("Connection succeeded");
    expect(app.texts()).toContain("Connected to S3 bucket successfully (24 ms)");

    nextTestOk = false;
    await app.press("id:settings-sync-test");
    await app.waitUntil(() => app.texts().includes("Connection failed"));
    expect(app.texts()).toContain("Access denied for bucket (85 ms)");

    // Trigger Sync Now and verify summary counters
    await app.press("id:settings-sync-now");
    await app.waitUntil(
      () =>
        syncNowCalls === 1 &&
        app.texts().some((line) => line.includes("SyncState:success")),
    );
    expect(app.texts()).toContain("Synced");
    expect(app.texts()).toContain("Uploaded 3, downloaded 2, deleted 1");
  });

  test("records shortcuts with conflict detection and keeps SettingsWindow open on Escape while recording", async () => {
    const app = await open("./settings.harness.tsx", {
      platform: "linux",
      width: 920,
      height: 860,
      locale: "en-US",
    });

    await app.waitFor("id:settings-panel-general");

    // Record stack hotkey as "ctrl+shift+s" so the conflict check is independent of host engine defaults
    // (the engine default may already be "Ctrl+Shift+S", which leaves Reset disabled).
    await app.press("id:settings-stack-hotkey-recorder");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("RecordingShortcut:true")),
    );
    await app.keyboard.press("ctrl+shift+s");
    await app.waitUntil(
      () =>
        app
          .texts()
          .some((line) => line.toLowerCase().includes("stackhotkey:ctrl+shift+s")) &&
        app.texts().some((line) => line.includes("RecordingShortcut:false")),
    );

    // Conflict check: pressing stack_hotkey ("ctrl+shift+s") on drawer hotkey shows conflict error
    await app.press("id:settings-hotkey-recorder");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("RecordingShortcut:true")),
    );
    await app.keyboard.press("ctrl+shift+s");
    expect(app.shows("id:settings-hotkey-recorder-error")).toBe(true);
    expect(app.texts()).toContain(
      "This shortcut is already used by another action",
    );

    // Record valid non-conflicting shortcuts ("ctrl+alt+v" and "ctrl+alt+s")
    await app.keyboard.press("ctrl+alt+v");
    await app.waitUntil(
      () =>
        app.texts().some((line) => line.includes("Hotkey:ctrl+alt+v")) &&
        app.texts().some((line) => line.includes("RecordingShortcut:false")),
    );

    await app.press("id:settings-stack-hotkey-recorder");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("RecordingShortcut:true")),
    );
    await app.keyboard.press("ctrl+alt+s");
    await app.waitUntil(
      () =>
        app.texts().some((line) => line.includes("StackHotkey:ctrl+alt+s")) &&
        app.texts().some((line) => line.includes("RecordingShortcut:false")),
    );

    // Reset is enabled for a non-default shortcut and restores the platform default
    expect(app.enabled("id:settings-stack-hotkey-recorder-reset")).toBe(true);
    await app.press("id:settings-stack-hotkey-recorder-reset");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("StackHotkey:ctrl+shift+s")),
    );
    expect(app.enabled("id:settings-stack-hotkey-recorder-reset")).toBe(false);

    // Open SettingsWindow: Escape cancels recording without closing SettingsWindow
    await app.press("id:btn-open-settings-window");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    await app.waitFor("id:settings-hotkey-recorder");

    await app.press("id:settings-hotkey-recorder");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("RecordingShortcut:true")),
    );
    await app.keyboard.press("escape");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("RecordingShortcut:false")),
    );
    expect(app.windowIds()).toContain("settings");

    // Close SettingsWindow cleanly
    await app.window("settings").pressClose();
    await app.waitUntil(() => !app.windowIds().includes("settings"));
  });

  test("opens/closes SettingsWindow, resets recording flag on window close, and renders zh-CN localization", async () => {
    const app = await open("./settings.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 860,
      locale: "zh-CN",
    });

    await app.waitFor("id:settings-tabs");
    const texts = app.texts();
    expect(texts).toContain("通用");
    expect(texts).toContain("隐私");
    expect(texts).toContain("看板");
    expect(texts).toContain("云同步");
    expect(texts).toContain("更新");

    // Open independent SettingsWindow
    expect(app.windowIds()).not.toContain("settings");
    await app.press("id:btn-open-settings-window");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    expect(app.window("settings").state()?.visible).toBe(true);

    // Start recording, then close SettingsWindow via close button -> RecordingShortcut resets to false
    await app.waitFor("id:settings-hotkey-recorder");
    await app.press("id:settings-hotkey-recorder");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("RecordingShortcut:true")),
    );

    await app.window("settings").pressClose();
    await app.waitUntil(() => !app.windowIds().includes("settings"));
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("RecordingShortcut:false")),
    );
  });
});
