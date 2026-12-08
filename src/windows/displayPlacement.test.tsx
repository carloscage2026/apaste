import { describe, expect, test } from "nsh/test";
import type { Display } from "nsh/desktop";
import type { ActiveDisplayContext, NativeDisplayHint } from "../store";
import {
  computeDrawerBoundsForDisplay,
  DRAWER_HEIGHT,
  findDisplayForBounds,
  matchNativeDisplayHint,
  parseActiveDisplayContext,
  resolveDrawerDisplay,
  resolveTargetDisplay,
} from "./displayPlacement";

function makeDisplay(
  overrides: Partial<Display> & Pick<Display, "id" | "bounds" | "visibleBounds">,
): Display {
  return {
    primary: false,
    name: "",
    scaleFactor: 1,
    cutouts: [],
    ...overrides,
  };
}

/**
 * Simulates a typical Windows mixed-DPI dual-monitor setup:
 * - Primary laptop 3840x2160 @ 150% -> logical 2560x1440 at (0, 0)
 * - Secondary external 1920x1080 @ 100% to the right -> physical (3840, 0, 1920, 1080)
 *   -> logical (3840, 0, 1920, 1080)
 */
const MIXED_DPI_DISPLAYS: Display[] = [
  makeDisplay({
    id: "disp-primary",
    primary: true,
    name: "\\\\.\\DISPLAY1",
    scaleFactor: 1.5,
    bounds: { origin: { x: 0, y: 0 }, size: { width: 2560, height: 1440 } },
    visibleBounds: { origin: { x: 0, y: 0 }, size: { width: 2560, height: 1392 } },
  }),
  makeDisplay({
    id: "disp-secondary",
    primary: false,
    name: "\\\\.\\DISPLAY2",
    scaleFactor: 1.0,
    bounds: { origin: { x: 3840, y: 0 }, size: { width: 1920, height: 1080 } },
    visibleBounds: { origin: { x: 3840, y: 0 }, size: { width: 1920, height: 1040 } },
  }),
];

/** Simulates a secondary monitor positioned to the LEFT of the primary (negative X). */
const LEFT_SECONDARY_DISPLAYS: Display[] = [
  makeDisplay({
    id: "disp-left",
    primary: false,
    name: "LG UltraFine",
    scaleFactor: 2.0,
    bounds: { origin: { x: -1920, y: 0 }, size: { width: 1920, height: 1080 } },
    visibleBounds: {
      origin: { x: -1920, y: 25 },
      size: { width: 1920, height: 1055 },
    },
  }),
  makeDisplay({
    id: "disp-main",
    primary: true,
    name: "Built-in Retina",
    scaleFactor: 2.0,
    bounds: { origin: { x: 0, y: 0 }, size: { width: 1512, height: 982 } },
    visibleBounds: { origin: { x: 0, y: 38 }, size: { width: 1512, height: 874 } },
  }),
];

function hintOnSecondaryMixedDpi(overrides: Partial<NativeDisplayHint> = {}): NativeDisplayHint {
  return {
    name: "\\\\.\\DISPLAY2",
    primary: false,
    bounds: { x: 3840, y: 0, width: 1920, height: 1080 },
    physical_bounds: { x: 3840, y: 0, width: 1920, height: 1080 },
    scale_factor: 1.0,
    point: { x: 4200, y: 500 },
    physical_point: { x: 4200, y: 500 },
    ...overrides,
  };
}

function hintOnPrimaryMixedDpi(overrides: Partial<NativeDisplayHint> = {}): NativeDisplayHint {
  return {
    name: "\\\\.\\DISPLAY1",
    primary: true,
    bounds: { x: 0, y: 0, width: 2560, height: 1440 },
    physical_bounds: { x: 0, y: 0, width: 3840, height: 2160 },
    scale_factor: 1.5,
    point: { x: 800, y: 400 },
    physical_point: { x: 1200, y: 600 },
    ...overrides,
  };
}

describe("displayPlacement", () => {
  test("matches mixed-DPI Windows secondary monitor by name, physical bounds, or physical point", () => {
    // 1. Direct device name match
    expect(
      matchNativeDisplayHint(MIXED_DPI_DISPLAYS, hintOnSecondaryMixedDpi())?.id,
    ).toBe("disp-secondary");

    // 2. Physical bounds match even when OS display name differs
    expect(
      matchNativeDisplayHint(
        MIXED_DPI_DISPLAYS,
        hintOnSecondaryMixedDpi({ name: "Generic PnP Monitor" }),
      )?.id,
    ).toBe("disp-secondary");

    // 3. Physical point hit-test when name and bounds are absent
    expect(
      matchNativeDisplayHint(MIXED_DPI_DISPLAYS, {
        name: null,
        primary: false,
        bounds: null,
        physical_bounds: null,
        scale_factor: null,
        point: null,
        physical_point: { x: 4500, y: 600 },
      })?.id,
    ).toBe("disp-secondary");

    // 4. Primary flag shortcut
    expect(
      matchNativeDisplayHint(MIXED_DPI_DISPLAYS, hintOnPrimaryMixedDpi())?.id,
    ).toBe("disp-primary");
  });

  test("matches negative-coordinate secondary monitor (macOS logical point)", () => {
    const macCursorHint: NativeDisplayHint = {
      name: null,
      primary: false,
      bounds: null,
      physical_bounds: null,
      scale_factor: null,
      point: { x: -640, y: 420 },
      physical_point: null,
    };
    expect(
      matchNativeDisplayHint(LEFT_SECONDARY_DISPLAYS, macCursorHint)?.id,
    ).toBe("disp-left");
  });

  test("respects display_mode: active_window (with cursor fallback), cursor, and primary", () => {
    const fgPrimaryCursorSecondary: ActiveDisplayContext = {
      foreground_window: hintOnPrimaryMixedDpi(),
      cursor: hintOnSecondaryMixedDpi(),
    };

    // active_window follows foreground window
    expect(
      resolveTargetDisplay(MIXED_DPI_DISPLAYS, {
        mode: "active_window",
        context: fgPrimaryCursorSecondary,
      })?.id,
    ).toBe("disp-primary");

    // active_window falls back to cursor when foreground_window is null (e.g. desktop clicked)
    expect(
      resolveTargetDisplay(MIXED_DPI_DISPLAYS, {
        mode: "active_window",
        context: {
          foreground_window: null,
          cursor: hintOnSecondaryMixedDpi(),
        },
      })?.id,
    ).toBe("disp-secondary");

    // cursor ignores foreground window and follows mouse cursor
    expect(
      resolveTargetDisplay(MIXED_DPI_DISPLAYS, {
        mode: "cursor",
        context: fgPrimaryCursorSecondary,
      })?.id,
    ).toBe("disp-secondary");

    // primary always locks to primary display even if trayBounds or cursor are on secondary
    expect(
      resolveTargetDisplay(MIXED_DPI_DISPLAYS, {
        mode: "primary",
        context: {
          foreground_window: hintOnSecondaryMixedDpi(),
          cursor: hintOnSecondaryMixedDpi(),
        },
        trayBounds: {
          origin: { x: 5600, y: 1044 },
          size: { width: 24, height: 24 },
        },
      })?.id,
    ).toBe("disp-primary");
  });

  test("follows TrayClickEvent.bounds on secondary taskbar when not in primary-only mode", () => {
    const secondaryTrayBounds = {
      origin: { x: 5620, y: 1048 },
      size: { width: 24, height: 24 },
    };
    expect(
      findDisplayForBounds(MIXED_DPI_DISPLAYS, secondaryTrayBounds)?.id,
    ).toBe("disp-secondary");

    expect(
      resolveTargetDisplay(MIXED_DPI_DISPLAYS, {
        mode: "active_window",
        context: { foreground_window: hintOnPrimaryMixedDpi(), cursor: null },
        trayBounds: secondaryTrayBounds,
      })?.id,
    ).toBe("disp-secondary");
  });

  test("resolveDrawerDisplay falls back cleanly when preferred display is disconnected", () => {
    expect(
      resolveDrawerDisplay(MIXED_DPI_DISPLAYS, "disp-secondary")?.id,
    ).toBe("disp-secondary");

    // Disconnected display ID falls back to primary
    expect(
      resolveDrawerDisplay(MIXED_DPI_DISPLAYS, "disp-unplugged")?.id,
    ).toBe("disp-primary");
  });

  test("computeDrawerBoundsForDisplay docks cleanly to bottom of target visibleBounds", () => {
    const secondaryBounds = computeDrawerBoundsForDisplay(MIXED_DPI_DISPLAYS[1]);
    expect(secondaryBounds).toEqual({
      origin: { x: 3840, y: 1040 - DRAWER_HEIGHT },
      size: { width: 1920, height: DRAWER_HEIGHT },
    });

    const leftBounds = computeDrawerBoundsForDisplay(LEFT_SECONDARY_DISPLAYS[0]);
    expect(leftBounds).toEqual({
      origin: { x: -1920, y: 25 + 1055 - DRAWER_HEIGHT },
      size: { width: 1920, height: DRAWER_HEIGHT },
    });

    // Small display clamps height down to visible height (min 240)
    const tinyDisplay = makeDisplay({
      id: "tiny",
      bounds: { origin: { x: 0, y: 0 }, size: { width: 800, height: 300 } },
      visibleBounds: { origin: { x: 0, y: 0 }, size: { width: 800, height: 280 } },
    });
    expect(computeDrawerBoundsForDisplay(tinyDisplay)).toEqual({
      origin: { x: 0, y: 0 },
      size: { width: 800, height: 280 },
    });
  });

  test("parseActiveDisplayContext handles valid JSON and rejects malformed payloads", () => {
    const parsed = parseActiveDisplayContext(
      JSON.stringify({
        foreground_window: hintOnSecondaryMixedDpi(),
        cursor: null,
      }),
    );
    expect(parsed?.foreground_window?.name).toBe("\\\\.\\DISPLAY2");
    expect(parsed?.cursor).toBeNull();

    expect(parseActiveDisplayContext("not-json")).toBeNull();
    expect(parseActiveDisplayContext(null)).toBeNull();
  });
});
