import { describe, expect, open, test } from "nsh/test";

describe("src/components drawer & paste UX", () => {
  test("verifies empty state, search, type filter chips, and ClipCard rendering for text/color/link/code/file/image", async () => {
    const app = await open("./drawer.harness.tsx", {
      platform: "macos",
      width: 1200,
      height: 760,
      locale: "en-US",
    });

    // Empty history state before seeding
    expect(app.shows("id:drawer-empty-history")).toBe(true);
    expect(app.texts()).toContain("Your clipboard history is empty");

    // Seed sample clips
    await app.press("id:btn-seed");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Ready: true | Clips: 6")),
    );
    expect(app.shows("id:drawer-card-list")).toBe(true);

    // Card 0 is newest (pinned text clip), verify shortcut badge & selection
    expect(app.accessibility("id:clip-card-0")?.selected).toBe(true);
    expect(app.shows("id:clip-card-0-pinned")).toBe(true);
    expect(app.texts()).toContain("⌘1");
    expect(app.texts()).toContain("Notes");
    expect(app.texts()).toContain("Clipboard architecture in Rust and NSH");

    // Card 1 is color clip (#2563EB)
    expect(app.shows("id:clip-card-1-color-swatch")).toBe(true);
    expect(
      app
        .viewStyle("id:clip-card-1-color-swatch")
        ?.backgroundColor?.toLowerCase(),
    ).toBe("#2563ebff");
    expect(app.texts()).toContain("#2563EB");

    // Pressing card 1 updates selection
    await app.press("id:clip-card-1");
    expect(app.accessibility("id:clip-card-1")?.selected).toBe(true);
    expect(app.accessibility("id:clip-card-0")?.selected).toBe(false);

    // Type filter: Link
    await app.press("id:drawer-filter-link");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Clips: 1 |")),
    );
    expect(app.texts()).toContain("nsh.dev");
    expect(app.texts()).toContain("https://nsh.dev/docs/getting-started");

    // Type filter: Code
    await app.press("id:drawer-filter-code");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("rust")),
    );
    expect(app.texts()).toContain("VS Code");

    // Type filter: File (3 visible filenames + "+1" overflow)
    await app.press("id:drawer-filter-file");
    await app.waitUntil(() =>
      app.texts().some((line) => line === "alpha.txt"),
    );
    expect(app.texts()).toContain("beta.png");
    expect(app.texts()).toContain("gamma.pdf");
    expect(app.texts()).toContain("+1");
    expect(app.texts()).toContain("4 files");

    // Type filter: Image (loads thumbnail & renders Image + dimensions badge)
    await app.press("id:drawer-filter-image");
    await app.waitFor("id:clip-card-0-image");
    expect(app.texts()).toContain("1 × 1");

    // Reset back to All & verify search + empty no-results state
    await app.press("id:drawer-filter-all");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Clips: 6 |")),
    );

    await app.type("id:drawer-search-input", "architecture");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Clips: 1 |")),
    );
    expect(app.texts()).toContain("Clipboard architecture in Rust and NSH");

    await app.clear("id:drawer-search-input");
    await app.type("id:drawer-search-input", "nonexistent-xyz-query");
    await app.waitFor("id:drawer-empty-no-results");
    expect(app.texts()).toContain("No matching clips");
  });

  test("verifies PinboardDialog creation, PasteStackBar queue & clear, QuickPreview open/close, and keyboard navigation", async () => {
    const app = await open("./drawer.harness.tsx", {
      platform: "windows",
      width: 1200,
      height: 760,
      locale: "en-US",
    });

    await app.press("id:btn-seed");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Ready: true | Clips: 6")),
    );

    // On Windows, quick-paste badges use Ctrl+1..Ctrl+9
    expect(app.texts()).toContain("Ctrl+1");

    // 1. PinboardDialog creation flow
    expect(app.shows("id:pinboard-dialog")).toBe(false);
    await app.press("id:drawer-pinboard-tabs-add");
    await app.waitFor("id:pinboard-dialog");

    await app.press("id:pinboard-color-2");
    await app.type("id:pinboard-name-input", "Design Tokens");
    await app.press("id:pinboard-save-btn");
    await app.waitFor("id:pinboard-dialog", { state: "gone" });
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Pinboards: 1")),
    );
    expect(app.texts()).toContain("Design Tokens");

    // 2. PasteStackBar toggle, queue display, chip removal, and clear
    expect(app.shows("id:paste-stack-bar")).toBe(false);
    await app.press("id:drawer-stack-toggle");
    await app.waitFor("id:paste-stack-bar");
    expect(app.shows("id:stack-empty-label")).toBe(true);

    await app.press("id:btn-queue-stack");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Stack: true:2")),
    );
    expect(app.shows("id:stack-chip-0")).toBe(true);
    expect(app.shows("id:stack-chip-1")).toBe(true);
    expect(app.texts()).toContain("1");
    expect(app.texts()).toContain("2");

    await app.press("id:stack-chip-remove-0");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Stack: true:1")),
    );

    await app.press("id:stack-clear-btn");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Stack: true:0")),
    );
    expect(app.shows("id:stack-empty-label")).toBe(true);

    // 3. Keyboard navigation & QuickPreview open/close
    await app.keyboard.press("right");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Selected: 1:color")),
    );
    await app.keyboard.press("left");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Selected: 0:text")),
    );

    expect(app.shows("id:quick-preview-dialog")).toBe(false);
    await app.press("id:clip-card-0-preview-btn");
    await app.waitFor("id:quick-preview-dialog");
    expect(app.shows("id:preview-paste-btn")).toBe(true);
    expect(app.shows("id:preview-paste-plain-btn")).toBe(true);
    expect(app.shows("id:preview-add-stack-btn")).toBe(true);

    await app.press("id:preview-close-btn");
    await app.waitFor("id:quick-preview-dialog", { state: "gone" });

    // Space opens QuickPreview and Escape closes QuickPreview
    await app.keyboard.press("space");
    await app.waitFor("id:quick-preview-dialog");
    await app.keyboard.press("escape");
    await app.waitFor("id:quick-preview-dialog", { state: "gone" });

    // 4. Settings button updates store state
    await app.press("id:drawer-settings-btn");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Settings: true")),
    );

    // 5. DrawerWindow bottom-docked bounds verification
    await app.press("id:btn-open-drawer-win");
    await app.waitUntil(() => app.window("drawer").state()?.visible === true);
    const statusLine = app.texts().find((line) => line.startsWith("Ready:"));
    const displayMatch = statusLine?.match(/Display: (-?\d+),(-?\d+),(\d+)x(\d+)/);
    expect(displayMatch).not.toBeNull();
    const dispX = Number(displayMatch![1]);
    const dispY = Number(displayMatch![2]);
    const dispW = Number(displayMatch![3]);
    const dispH = Number(displayMatch![4]);

    const drawerState = app.window("drawer").state();
    expect(drawerState?.bounds.origin.x).toBe(dispX);
    expect(drawerState?.bounds.origin.y).toBe(dispY + Math.max(0, dispH - 340));
    expect(drawerState?.bounds.size.width).toBe(dispW);
    expect(drawerState?.bounds.size.height).toBe(340);

    await app.press("id:btn-close-drawer-win");
    await app.waitUntil(() => app.window("drawer").state() === null);
  });

  test("supports inline header renaming without changing order, empty string clearing, searching, and card delete button", async () => {
    const app = await open("./drawer.harness.tsx", {
      platform: "windows",
      width: 1200,
      height: 760,
      locale: "en-US",
    });

    await app.press("id:btn-seed");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Ready: true | Clips: 6")),
    );

    // Card 1 is the color clip (#2563EB). Click header rename icon -> inline input appears.
    await app.press("id:clip-card-1-rename-btn");
    await app.waitFor("id:clip-card-1-rename-input");
    await app.type("id:clip-card-1-rename-input", "品牌主色 Brand Primary");
    await app.submit("id:clip-card-1-rename-input");
    await app.waitFor("id:clip-card-1-rename-input", { state: "gone" });

    // Order must stay intact: Card 1 is STILL the color clip, now showing custom title
    await app.waitFor("id:clip-card-1-custom-title");
    expect(app.texts()).toContain("品牌主色 Brand Primary");
    expect(app.shows("id:clip-card-1-color-swatch")).toBe(true);
    expect(app.shows("id:clip-card-0-custom-title")).toBe(false);

    // Search by 2-char Chinese custom name
    await app.type("id:drawer-search-input", "品牌");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Clips: 1 |")),
    );
    expect(app.texts()).toContain("品牌主色 Brand Primary");

    // Search by 3+ char English custom name
    await app.clear("id:drawer-search-input");
    await app.type("id:drawer-search-input", "Primary");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Clips: 1 |")),
    );
    expect(app.texts()).toContain("品牌主色 Brand Primary");

    // Clear search, open inline editor again, submit empty string -> clears custom name
    await app.clear("id:drawer-search-input");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Clips: 6 |")),
    );

    await app.press("id:clip-card-1-rename-btn");
    await app.waitFor("id:clip-card-1-rename-input");
    await app.clear("id:clip-card-1-rename-input");
    await app.submit("id:clip-card-1-rename-input");
    await app.waitFor("id:clip-card-1-rename-input", { state: "gone" });
    await app.waitUntil(() => !app.shows("id:clip-card-1-custom-title"));

    // Cleared name no longer matches search
    await app.type("id:drawer-search-input", "品牌主色");
    await app.waitFor("id:drawer-empty-no-results");
    await app.clear("id:drawer-search-input");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Clips: 6 |")),
    );

    // Escape cancels inline edit cleanly
    await app.press("id:clip-card-0-rename-btn");
    await app.waitFor("id:clip-card-0-rename-input");
    await app.keyboard.press("escape");
    await app.waitFor("id:clip-card-0-rename-input", { state: "gone" });

    // Card footer delete button removes the clip immediately
    await app.press("id:clip-card-0-delete-btn");
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("Clips: 5 |")),
    );
  });

  test("supports adding, dragging to reorder, and confirming deletion of pinboards in the drawer", async () => {
    const app = await open("./drawer.harness.tsx", {
      platform: "windows",
      width: 1200,
      height: 760,
      locale: "en-US",
    });

    await app.press("id:btn-seed");
    await app.waitUntil(() =>
      app.texts().some((line) => line.startsWith("Ready: true | Clips: 6")),
    );

    // Create 3 pinboards: Alpha, Beta, Gamma
    for (const [idx, name] of [
      [0, "Alpha"],
      [2, "Beta"],
      [4, "Gamma"],
    ] as const) {
      await app.press("id:drawer-pinboard-tabs-add");
      await app.waitFor("id:pinboard-dialog");
      await app.press(`id:pinboard-color-${idx}`);
      await app.type("id:pinboard-name-input", name);
      await app.press("id:pinboard-save-btn");
      await app.waitFor("id:pinboard-dialog", { state: "gone" });
    }

    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("BoardOrder: Alpha,Beta,Gamma")),
    );

    // Drag Alpha past Beta and Gamma to the end
    const alphaBox = app.layout("text:Alpha");
    const gammaBox = app.layout("text:Gamma");
    expect(alphaBox).not.toBeNull();
    expect(gammaBox).not.toBeNull();
    const dragDistanceX =
      gammaBox!.x + gammaBox!.width - alphaBox!.x + 12;

    await app.drag("text:Alpha", { x: dragDistanceX, y: 0 });
    await app.waitUntil(() =>
      app.texts().some((line) => line.includes("BoardOrder: Beta,Gamma,Alpha")),
    );

    // Select Beta, click its inline delete button -> confirmation dialog MUST appear
    await app.press("text:Beta");
    await app.waitUntil(() =>
      app.texts().some((line) => !line.includes("ActiveBoard: all")),
    );

    const betaTabLabel = "Delete Pinboard Beta";
    await app.press(`label:${betaTabLabel}`);
    await app.waitFor("id:delete-pinboard-dialog");

    // Cancel keeps the board intact
    await app.press("id:delete-pinboard-cancel-btn");
    await app.waitFor("id:delete-pinboard-dialog", { state: "gone" });
    expect(
      app.texts().some((line) => line.includes("BoardOrder: Beta,Gamma,Alpha")),
    ).toBe(true);

    // Confirm deletes the board and falls back active tab to "all"
    await app.press(`label:${betaTabLabel}`);
    await app.waitFor("id:delete-pinboard-dialog");
    await app.press("id:delete-pinboard-confirm-btn");
    await app.waitFor("id:delete-pinboard-dialog", { state: "gone" });

    await app.waitUntil(() =>
      app
        .texts()
        .some(
          (line) =>
            line.includes("BoardOrder: Gamma,Alpha") &&
            line.includes("ActiveBoard: all"),
        ),
    );
  });
});
