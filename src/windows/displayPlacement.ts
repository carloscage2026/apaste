import type { Bounds } from "nsh";
import type { Display } from "nsh/desktop";
import type {
  ActiveDisplayContext,
  DisplayMode,
  NativeDisplayHint,
  NativePoint,
  NativeRect,
} from "../store";

/** Fixed height in points for the Paste-style bottom floating drawer. */
export const DRAWER_HEIGHT = 340;

const MIN_DRAWER_WIDTH = 320;
const MIN_DRAWER_HEIGHT = 240;
const GEOMETRY_TOLERANCE_PX = 8;

function isFiniteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function parseNativeRect(value: unknown): NativeRect | null {
  if (
    !isRecord(value) ||
    !isFiniteNumber(value.x) ||
    !isFiniteNumber(value.y) ||
    !isFiniteNumber(value.width) ||
    !isFiniteNumber(value.height)
  ) {
    return null;
  }
  return {
    x: value.x,
    y: value.y,
    width: value.width,
    height: value.height,
  };
}

function parseNativePoint(value: unknown): NativePoint | null {
  if (!isRecord(value) || !isFiniteNumber(value.x) || !isFiniteNumber(value.y)) {
    return null;
  }
  return { x: value.x, y: value.y };
}

function parseNativeDisplayHint(value: unknown): NativeDisplayHint | null {
  if (!isRecord(value)) {
    return null;
  }
  return {
    name: typeof value.name === "string" && value.name.trim().length > 0 ? value.name : null,
    primary: Boolean(value.primary),
    bounds: parseNativeRect(value.bounds),
    physical_bounds: parseNativeRect(value.physical_bounds),
    scale_factor:
      isFiniteNumber(value.scale_factor) && value.scale_factor > 0
        ? value.scale_factor
        : null,
    point: parseNativePoint(value.point),
    physical_point: parseNativePoint(value.physical_point),
  };
}

/**
 * Safely parses JSON returned by `APasteEngine.getActiveDisplayContext()`.
 */
export function parseActiveDisplayContext(
  raw: string | null | undefined,
): ActiveDisplayContext | null {
  if (!raw) {
    return null;
  }
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!isRecord(parsed)) {
      return null;
    }
    return {
      foreground_window: parseNativeDisplayHint(parsed.foreground_window),
      cursor: parseNativeDisplayHint(parsed.cursor),
    };
  } catch {
    return null;
  }
}

/** Returns the primary display, or the first available display if none is flagged primary. */
export function findPrimaryDisplay(
  allDisplays: readonly Display[],
): Display | null {
  return allDisplays.find((d) => d.primary) ?? allDisplays[0] ?? null;
}

function rectContainsPoint(
  rect: NativeRect,
  x: number,
  y: number,
  inclusiveEdge: boolean,
): boolean {
  const right = rect.x + rect.width;
  const bottom = rect.y + rect.height;
  if (inclusiveEdge) {
    return x >= rect.x && x <= right && y >= rect.y && y <= bottom;
  }
  return x >= rect.x && x < right && y >= rect.y && y < bottom;
}

function displayLogicalRect(display: Display): NativeRect {
  return {
    x: display.bounds.origin.x,
    y: display.bounds.origin.y,
    width: display.bounds.size.width,
    height: display.bounds.size.height,
  };
}

function displayPhysicalRect(display: Display): NativeRect {
  const scale =
    isFiniteNumber(display.scaleFactor) && display.scaleFactor > 0
      ? display.scaleFactor
      : 1;
  return {
    x: display.bounds.origin.x * scale,
    y: display.bounds.origin.y * scale,
    width: display.bounds.size.width * scale,
    height: display.bounds.size.height * scale,
  };
}

function rectsMatch(a: NativeRect, b: NativeRect, tolerance: number): boolean {
  return (
    Math.abs(a.x - b.x) <= tolerance &&
    Math.abs(a.y - b.y) <= tolerance &&
    Math.abs(a.width - b.width) <= tolerance &&
    Math.abs(a.height - b.height) <= tolerance
  );
}

function squaredDistanceToRectCenter(rect: NativeRect, x: number, y: number): number {
  const cx = rect.x + rect.width / 2;
  const cy = rect.y + rect.height / 2;
  const dx = cx - x;
  const dy = cy - y;
  return dx * dx + dy * dy;
}

/** Finds the display whose logical `bounds` contains `(x, y)`. */
export function findDisplayContainingPoint(
  allDisplays: readonly Display[],
  x: number,
  y: number,
): Display | null {
  for (const display of allDisplays) {
    if (rectContainsPoint(displayLogicalRect(display), x, y, false)) {
      return display;
    }
  }
  for (const display of allDisplays) {
    if (rectContainsPoint(displayLogicalRect(display), x, y, true)) {
      return display;
    }
  }
  return null;
}

/** Finds the display containing `bounds` (such as `TrayClickEvent.bounds`). */
export function findDisplayForBounds(
  allDisplays: readonly Display[],
  bounds: Bounds | null | undefined,
): Display | null {
  if (!bounds || allDisplays.length === 0) {
    return null;
  }
  const cx = bounds.origin.x + bounds.size.width / 2;
  const cy = bounds.origin.y + bounds.size.height / 2;
  const direct = findDisplayContainingPoint(allDisplays, cx, cy);
  if (direct) {
    return direct;
  }

  let best: Display | null = null;
  let bestDist = Number.POSITIVE_INFINITY;
  for (const display of allDisplays) {
    const dist = squaredDistanceToRectCenter(displayLogicalRect(display), cx, cy);
    if (dist < bestDist) {
      bestDist = dist;
      best = display;
    }
  }
  return best;
}

/**
 * Matches an OS-reported {@link NativeDisplayHint} to a `Display` from `nsh/desktop`'s
 * `displays()`, handling mixed-DPI Windows monitors and negative secondary coordinates.
 */
export function matchNativeDisplayHint(
  allDisplays: readonly Display[],
  hint: NativeDisplayHint | null | undefined,
): Display | null {
  if (!hint || allDisplays.length === 0) {
    return null;
  }

  // 1. Primary monitor flag (unambiguous on every OS).
  if (hint.primary) {
    const primary = allDisplays.find((d) => d.primary);
    if (primary) {
      return primary;
    }
  }

  // 2. OS display/device name match (e.g. `\\.\DISPLAY2` on Windows).
  if (hint.name) {
    const targetName = hint.name.trim().toLowerCase();
    const byName = allDisplays.find(
      (d) => d.name.trim().toLowerCase() === targetName,
    );
    if (byName) {
      return byName;
    }
  }

  // 3. Reconstructed physical geometry match (Windows Per-Monitor V2 mixed-DPI safe).
  if (hint.physical_bounds) {
    const byPhysicalBounds = allDisplays.find((d) => {
      const phys = displayPhysicalRect(d);
      if (!rectsMatch(phys, hint.physical_bounds!, GEOMETRY_TOLERANCE_PX)) {
        return false;
      }
      if (hint.scale_factor !== null && d.scaleFactor > 0) {
        return Math.abs(d.scaleFactor - hint.scale_factor) <= 0.1;
      }
      return true;
    });
    if (byPhysicalBounds) {
      return byPhysicalBounds;
    }
  }

  // 4. Physical point hit-test against reconstructed physical monitor rects.
  if (hint.physical_point) {
    const { x, y } = hint.physical_point;
    for (const inclusive of [false, true]) {
      const hit = allDisplays.find((d) =>
        rectContainsPoint(displayPhysicalRect(d), x, y, inclusive),
      );
      if (hit) {
        return hit;
      }
    }
  }

  // 5. Logical point hit-test (macOS CoreGraphics global coordinates & uniform DPI).
  if (hint.point) {
    const byPoint = findDisplayContainingPoint(
      allDisplays,
      hint.point.x,
      hint.point.y,
    );
    if (byPoint) {
      return byPoint;
    }
  }

  // 6. Logical bounds match.
  if (hint.bounds) {
    const byLogicalBounds = allDisplays.find((d) =>
      rectsMatch(displayLogicalRect(d), hint.bounds!, GEOMETRY_TOLERANCE_PX),
    );
    if (byLogicalBounds) {
      return byLogicalBounds;
    }
  }

  // 7. Nearest display center fallback (guards against minor rounding edge cases).
  const refPoint =
    hint.point ??
    (hint.bounds
      ? {
          x: hint.bounds.x + hint.bounds.width / 2,
          y: hint.bounds.y + hint.bounds.height / 2,
        }
      : null);
  if (refPoint) {
    let best: Display | null = null;
    let bestDist = Number.POSITIVE_INFINITY;
    for (const display of allDisplays) {
      const dist = squaredDistanceToRectCenter(
        displayLogicalRect(display),
        refPoint.x,
        refPoint.y,
      );
      if (dist < bestDist) {
        bestDist = dist;
        best = display;
      }
    }
    if (best) {
      return best;
    }
  }

  return null;
}

/** Options for {@link resolveTargetDisplay}. */
export interface ResolveTargetDisplayOptions {
  /** User-selected display placement policy. */
  mode: DisplayMode;
  /** Native OS foreground window and cursor display hints. */
  context?: ActiveDisplayContext | null;
  /** Tray icon screen bounds when opened via tray click. */
  trayBounds?: Bounds | null;
  /** Currently focused app window display, if any. */
  focusedDisplay?: Display | null;
}

/**
 * Selects the target display for opening the drawer or settings window based on
 * the user's {@link DisplayMode} preference and available OS/tray hints.
 */
export function resolveTargetDisplay(
  allDisplays: readonly Display[],
  options: ResolveTargetDisplayOptions,
): Display | null {
  if (allDisplays.length === 0) {
    return null;
  }

  const primary = findPrimaryDisplay(allDisplays);
  if (options.mode === "primary") {
    return primary;
  }

  if (options.trayBounds) {
    const trayDisplay = findDisplayForBounds(allDisplays, options.trayBounds);
    if (trayDisplay) {
      return trayDisplay;
    }
  }

  if (options.mode === "active_window") {
    const fgDisplay = matchNativeDisplayHint(
      allDisplays,
      options.context?.foreground_window,
    );
    if (fgDisplay) {
      return fgDisplay;
    }
    const cursorDisplay = matchNativeDisplayHint(
      allDisplays,
      options.context?.cursor,
    );
    if (cursorDisplay) {
      return cursorDisplay;
    }
  } else if (options.mode === "cursor") {
    const cursorDisplay = matchNativeDisplayHint(
      allDisplays,
      options.context?.cursor,
    );
    if (cursorDisplay) {
      return cursorDisplay;
    }
  }

  if (options.focusedDisplay) {
    const fresh =
      allDisplays.find((d) => d.id === options.focusedDisplay?.id) ??
      options.focusedDisplay;
    return fresh;
  }

  return primary;
}

/**
 * Resolves the live `Display` object for rendering the drawer window, preferring
 * `preferredDisplayId` if it is still attached, then `focusedDisplay`, then primary.
 */
export function resolveDrawerDisplay(
  allDisplays: readonly Display[],
  preferredDisplayId: string | null | undefined,
  focusedDisplay?: Display | null,
): Display | null {
  if (allDisplays.length === 0) {
    return null;
  }
  if (preferredDisplayId) {
    const preferred = allDisplays.find((d) => d.id === preferredDisplayId);
    if (preferred) {
      return preferred;
    }
  }
  if (focusedDisplay) {
    const fresh = allDisplays.find((d) => d.id === focusedDisplay.id);
    if (fresh) {
      return fresh;
    }
  }
  return findPrimaryDisplay(allDisplays);
}

/**
 * Computes full-width bottom-docked screen bounds using the target display's
 * `visibleBounds` so the drawer never overlaps the taskbar or Dock.
 */
export function computeDrawerBoundsForDisplay(target: Display | null): Bounds {
  if (!target) {
    return {
      origin: { x: 0, y: 560 },
      size: { width: 1200, height: DRAWER_HEIGHT },
    };
  }

  const vb = target.visibleBounds;
  const width = Math.max(MIN_DRAWER_WIDTH, Math.round(vb.size.width));
  const height = Math.min(
    DRAWER_HEIGHT,
    Math.max(MIN_DRAWER_HEIGHT, Math.round(vb.size.height)),
  );
  const x = Math.round(vb.origin.x);
  const y = Math.round(vb.origin.y + Math.max(0, vb.size.height - height));

  return {
    origin: { x, y },
    size: { width, height },
  };
}
