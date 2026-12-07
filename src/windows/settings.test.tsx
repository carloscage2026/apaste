import { describe, expect, open, test } from "nsh/test";

describe("SettingsWindow and updater integration", () => {
  test("navigates across all four tabs and persists General preferences and theme chips", async () => {
    const app = await open("./settings.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 860,
      locale: "en-US",
      colorScheme: "light",
    });

    await app.waitFor("id:settings-tabs");

    // Verify all 4 tabs navigate cleanly
    expect(app.accessibility("id:settings-tabs-tab-general")?.selected).toBe(true);
    expect(app.shows("id:settings-panel-general")).toBe(true);

    await app.press("id:settings-tabs-tab-privacy");
    await app.waitFor("id:settings-panel-privacy");
    expect(app.accessibility("id:settings-tabs-tab-privacy")?.selected).toBe(true);

    await app.press("id:settings-tabs-tab-pinboards");
    await app.waitFor("id:settings-panel-pinboards");
    expect(app.accessibility("id:settings-tabs-tab-pinboards")?.selected).toBe(true);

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

    // Save Drawer and Paste Stack hotkeys
    await app.clear("id:settings-hotkey-input");
    await app.type("id:settings-hotkey-input", "Ctrl+Alt+V");
    await app.press("id:settings-hotkey-save");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Hotkey:Ctrl+Alt+V")),
    );

    await app.clear("id:settings-stack-hotkey-input");
    await app.type("id:settings-stack-hotkey-input", "Ctrl+Alt+S");
    await app.press("id:settings-stack-hotkey-save");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("StackHotkey:Ctrl+Alt+S")),
    );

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

  test("opens/closes SettingsWindow and renders zh-CN localization", async () => {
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
    expect(texts).toContain("更新");

    // Open and close independent SettingsWindow
    expect(app.windowIds()).not.toContain("settings");
    await app.press("id:btn-open-settings-window");
    await app.waitUntil(() => app.windowIds().includes("settings"));
    expect(app.window("settings").state()?.visible).toBe(true);

    await app.window("settings").pressClose();
    await app.waitUntil(() => !app.windowIds().includes("settings"));
  });
});
