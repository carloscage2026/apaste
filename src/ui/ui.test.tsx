import { describe, expect, open, test } from "nsh/test";

describe("src/ui design system", () => {
  test("Button supports variants, selection, string/element children, and disabled state", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 720,
    });

    expect(app.texts()).toContain("Button count: 0");
    await app.press("id:btn-primary");
    expect(app.texts()).toContain("Button count: 1");

    await app.press("id:btn-secondary");
    expect(app.texts()).toContain("Secondary count: 1");

    await app.press("id:btn-danger");
    expect(app.texts()).toContain("Danger count: 1");

    expect(app.accessibility("id:btn-ghost")?.selected).toBe(false);
    await app.press("id:btn-ghost");
    expect(app.accessibility("id:btn-ghost")?.selected).toBe(true);

    expect(app.accessibility("id:btn-icon")?.name).toBe("Inspect");
    await app.press("id:btn-icon");
    expect(app.texts()).toContain("Button count: 2");

    expect(app.enabled("id:btn-disabled")).toBe(false);
    await expect(app.press("id:btn-disabled")).rejects.toMatchObject({
      code: "ERR_NSH_TEST_DISABLED",
    });
    expect(app.texts()).toContain("Button count: 2");
  });

  test("Chip updates selected filter state and respects disabled state", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 720,
    });

    expect(app.texts()).toContain("Active filter: all");
    expect(app.accessibility("id:chip-all")?.selected).toBe(true);
    expect(app.accessibility("id:chip-links")?.selected).toBe(false);

    await app.press("id:chip-links");
    expect(app.texts()).toContain("Active filter: links");
    expect(app.accessibility("id:chip-all")?.selected).toBe(false);
    expect(app.accessibility("id:chip-links")?.selected).toBe(true);

    expect(app.enabled("id:chip-disabled")).toBe(false);
    await expect(app.press("id:chip-disabled")).rejects.toMatchObject({
      code: "ERR_NSH_TEST_DISABLED",
    });
  });

  test("Badge renders default, keycap, primary, muted, and danger variants", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 720,
    });

    expect(app.shows("id:badge-default")).toBe(true);
    expect(app.shows("id:badge-keycap")).toBe(true);
    expect(app.shows("id:badge-primary")).toBe(true);
    expect(app.shows("id:badge-muted")).toBe(true);
    expect(app.shows("id:badge-danger")).toBe(true);

    const texts = app.texts();
    expect(texts).toContain("Text");
    expect(texts).toContain("Ctrl+V");
    expect(texts).toContain("Pinned");
    expect(texts).toContain("4 items");
    expect(texts).toContain("Blocked");
  });

  test("Switch toggles checked state and honors disabled state", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 720,
    });

    expect(app.texts()).toContain("Plain paste: OFF");
    expect(app.texts()).toContain("Strip formatting before pasting");
    expect(app.accessibility("id:switch-plain")?.role).toBe("switch");
    expect(app.accessibility("id:switch-plain")?.checked).toBe("false");

    await app.press("id:switch-plain");
    expect(app.texts()).toContain("Plain paste: ON");
    expect(app.accessibility("id:switch-plain")?.checked).toBe("true");

    expect(app.enabled("id:switch-disabled")).toBe(false);
    expect(app.accessibility("id:switch-disabled")?.checked).toBe("true");
  });

  test("Tabs switches active tab and triggers add callback", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 720,
    });

    expect(app.accessibility("id:pinboard-tabs-list")?.role).toBe("tablist");
    expect(app.accessibility("id:pinboard-tabs-tab-history")?.selected).toBe(
      true,
    );
    expect(app.accessibility("id:pinboard-tabs-tab-work")?.selected).toBe(
      false,
    );
    expect(app.texts()).toContain("Active tab: history (added 0)");

    await app.press("id:pinboard-tabs-tab-work");
    expect(app.accessibility("id:pinboard-tabs-tab-history")?.selected).toBe(
      false,
    );
    expect(app.accessibility("id:pinboard-tabs-tab-work")?.selected).toBe(true);
    expect(app.texts()).toContain("Active tab: work (added 0)");

    await app.press("id:pinboard-tabs-add");
    expect(app.texts()).toContain("Active tab: work (added 1)");
  });

  test("EmptyState renders copy and invokes action callback", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 720,
    });

    expect(app.shows("id:empty-state")).toBe(true);
    expect(app.texts()).toContain("No clips yet");
    expect(app.texts()).toContain(
      "Copy text, links, or images to start building your history.",
    );
    expect(app.texts()).toContain("Empty actions: 0");

    await app.press("id:empty-state-action");
    expect(app.texts()).toContain("Empty actions: 1");
  });

  test("Input typing, submit, clear button, and Dialog open/close work", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 720,
    });

    expect(app.shows("id:search-input-clear")).toBe(false);
    await app.type("id:search-input", "apaste");
    expect(app.value("id:search-input")).toBe("apaste");
    expect(app.shows("id:search-input-clear")).toBe(true);

    await app.submit("id:search-input");
    expect(app.texts()).toContain("Submitted: apaste");

    await app.press("id:search-input-clear");
    expect(app.value("id:search-input")).toBe("");
    expect(app.shows("id:search-input-clear")).toBe(false);

    expect(app.shows("id:sample-dialog")).toBe(false);
    await app.press("id:btn-open-dialog");
    await app.waitFor("id:sample-dialog");
    expect(app.texts()).toContain("Pinboard Settings");
    expect(app.texts()).toContain(
      "Customize pinboard tags and shortcut bindings.",
    );

    await app.press("id:sample-dialog-close");
    await app.waitFor("id:sample-dialog", { state: "gone" });
  });

  test("normalizeKeyEvent pure helper validates shortcuts, special keys, reserved strokes, and AltGraph", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "windows",
      width: 920,
      height: 1000,
    });

    expect(app.texts()).toContain("Normalize: PASS (21/21)");
  });

  test("ShortcutRecorder supports recording, conflict detection, validation, clear, and reset to default", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "linux",
      width: 920,
      height: 1000,
    });

    expect(app.shows("id:shortcut-recorder")).toBe(true);
    expect(app.shows("id:shortcut-recorder-badge")).toBe(true);
    expect(app.shows("id:shortcut-recorder-clear")).toBe(true);
    expect(app.enabled("id:shortcut-recorder-reset")).toBe(false);
    expect(app.texts()).toContain("Shortcut: Alt+Shift+V | Recording: false");

    // Start recording, then cancel with Escape
    await app.press("id:shortcut-recorder");
    expect(app.texts()).toContain("Shortcut: Alt+Shift+V | Recording: true");
    expect(app.texts()).toContain("Press shortcut keys… (Esc to cancel)");
    await app.keyboard.press("escape");
    expect(app.texts()).toContain("Shortcut: Alt+Shift+V | Recording: false");

    // Start recording and test single letter without modifier error
    await app.press("id:shortcut-recorder");
    await app.keyboard.press("a");
    expect(app.shows("id:shortcut-recorder-error")).toBe(true);
    expect(app.texts()).toContain(
      "Include a modifier key (Ctrl, Alt, Shift, or Cmd/Win) or use a function key",
    );
    expect(app.texts()).toContain("Shortcut: Alt+Shift+V | Recording: true");

    // Press conflicting shortcut ("ctrl+shift+s")
    await app.keyboard.press("ctrl+shift+s");
    expect(app.shows("id:shortcut-recorder-error")).toBe(true);
    expect(app.texts()).toContain(
      "This shortcut is already used by another action",
    );
    expect(app.texts()).toContain("Shortcut: Alt+Shift+V | Recording: true");

    // Record valid non-conflicting shortcut ("ctrl+alt+k")
    await app.keyboard.press("ctrl+alt+k");
    expect(app.texts()).toContain("Shortcut: ctrl+alt+k | Recording: false");
    expect(app.shows("id:shortcut-recorder-error")).toBe(false);
    expect(app.enabled("id:shortcut-recorder-reset")).toBe(true);

    // Reset back to default
    await app.press("id:shortcut-recorder-reset");
    expect(app.texts()).toContain("Shortcut: Alt+Shift+V | Recording: false");
    expect(app.enabled("id:shortcut-recorder-reset")).toBe(false);

    // Clear shortcut via Clear button
    await app.press("id:shortcut-recorder-clear");
    expect(app.texts()).toContain("Shortcut: empty | Recording: false");
    expect(app.shows("id:shortcut-recorder-clear")).toBe(false);
    expect(app.texts()).toContain("Click to record shortcut");
    expect(app.enabled("id:shortcut-recorder-reset")).toBe(true);

    // Record standalone F8, then clear with Backspace while recording
    await app.press("id:shortcut-recorder");
    await app.keyboard.press("f8");
    expect(app.texts()).toContain("Shortcut: f8 | Recording: false");
    expect(app.shows("id:shortcut-recorder-clear")).toBe(true);

    await app.press("id:shortcut-recorder");
    await app.keyboard.press("backspace");
    expect(app.texts()).toContain("Shortcut: empty | Recording: false");

    // External registration error display
    await app.press("id:btn-toggle-reg-error");
    expect(app.shows("id:shortcut-recorder-error")).toBe(true);
    expect(app.texts()).toContain("Shortcut could not be registered");
  });

  test("ShortcutRecorder suspends on window focus loss, auto-resumes on refocus, and consumes native capture adapter events", async () => {
    const app = await open("./ui.harness.tsx", {
      platform: "linux",
      width: 920,
      height: 1000,
    });

    // Start recording, then simulate external OS shortcut stealing window focus
    await app.press("id:shortcut-recorder");
    expect(app.texts()).toContain("Shortcut: Alt+Shift+V | Recording: true");

    await app.press("id:btn-toggle-window-focus");
    await app.waitUntil(() =>
      app.texts().includes("Shortcut: Alt+Shift+V | Recording: false"),
    );
    expect(app.shows("id:shortcut-recorder-error")).toBe(true);
    expect(app.texts()).toContain(
      "Previous shortcut may have been intercepted by the system or another app — press another key combination",
    );

    // Returning focus to the window automatically resumes recording & refocuses the recorder
    await app.press("id:btn-toggle-window-focus");
    await app.waitUntil(() =>
      app.texts().includes("Shortcut: Alt+Shift+V | Recording: true"),
    );
    await app.keyboard.press("ctrl+alt+j");
    await app.waitUntil(() =>
      app.texts().includes("Shortcut: ctrl+alt+j | Recording: false"),
    );
    expect(app.shows("id:shortcut-recorder-error")).toBe(false);

    // Enable mock native capture adapter, start recording, emit native key event, verify stop cleanup
    await app.press("id:btn-toggle-native-capture");
    await app.press("id:shortcut-recorder");
    await app.waitUntil(() =>
      app
        .texts()
        .some((line) => line.includes("NativeOn: true | Starts: 1")),
    );

    await app.press("id:btn-emit-native-shortcut");
    await app.waitUntil(
      () =>
        app.texts().includes("Shortcut: ctrl+alt+p | Recording: false") &&
        app
          .texts()
          .some((line) => line.includes("Starts: 1 | Stops: 1")),
    );

    // Win+V arrives as the native hook reports it: the Win key goes down with the platform
    // modifier, then V. The recorder previews the modifier and then stores Win+V.
    await app.press("id:shortcut-recorder");
    await app.waitUntil(() =>
      app
        .texts()
        .some((line) => line.includes("Starts: 2 | Stops: 1")),
    );
    await app.press("id:btn-emit-native-win-v");
    await app.waitUntil(
      () =>
        app.texts().includes("Shortcut: win+v | Recording: false") &&
        app
          .texts()
          .some((line) => line.includes("Starts: 2 | Stops: 2")),
    );
    expect(app.shows("id:shortcut-recorder-error")).toBe(false);
  });
});
