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
});
