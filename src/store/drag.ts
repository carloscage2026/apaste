import { batch, signal } from "nsh";
import type { ClipItem } from "./types";
import { assignToPinboard, moveClipToPinboard } from "./clipboard";

/** Page-space rectangle for a Pinboard tab drop target. */
export interface PinboardDropTargetRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

const DEFAULT_DROP_SLOP_PT = 6;

const _draggingClip = signal<ClipItem | null>(null);
const _dragSourcePinboardId = signal<string>("all");
const _dragPosition = signal<{ x: number; y: number } | null>(null);
const _hoveredPinboardId = signal<string | null>(null);

let dropTargets: ReadonlyMap<string, PinboardDropTargetRect> = new Map();

/**
 * Hit-tests a page-space pointer coordinate against measured Pinboard tab rects.
 * Ignores `"all"` (Clipboard History) and the current `sourcePinboardId` so dropping
 * onto the source tab is never highlighted as a valid target.
 */
export function findPinboardDropTarget(
  rects: ReadonlyMap<string, PinboardDropTargetRect>,
  pageX: number,
  pageY: number,
  sourcePinboardId: string,
  slopPt = DEFAULT_DROP_SLOP_PT,
): string | null {
  for (const [id, rect] of rects) {
    if (id === "all" || id === sourcePinboardId) {
      continue;
    }
    if (
      pageX >= rect.x - slopPt &&
      pageX <= rect.x + rect.width + slopPt &&
      pageY >= rect.y - slopPt &&
      pageY <= rect.y + rect.height + slopPt
    ) {
      return id;
    }
  }
  return null;
}

/** Currently dragged clip item, or `null` when no clip drag is active. */
export function draggingClip(): ClipItem | null {
  return _draggingClip();
}

/** Whether a clip card is currently being dragged toward a Pinboard tab. */
export function isDraggingClip(): boolean {
  return _draggingClip() !== null;
}

/** Active Pinboard ID (`"all"` or pinboard UUID) where the current drag started. */
export function dragSourcePinboardId(): string {
  return _dragSourcePinboardId();
}

/** Current page-space pointer coordinates during a clip drag, or `null`. */
export function dragPosition(): { x: number; y: number } | null {
  return _dragPosition();
}

/** Pinboard ID currently hovered as a valid drop target, or `null`. */
export function hoveredPinboardId(): string | null {
  return _hoveredPinboardId();
}

/** Updates the measured page-space Pinboard tab drop targets and refreshes hit-testing. */
export function setPinboardDropTargets(
  rects: ReadonlyMap<string, PinboardDropTargetRect>,
): void {
  dropTargets = rects;
  const pos = _dragPosition();
  if (_draggingClip() && pos) {
    _hoveredPinboardId.set(
      findPinboardDropTarget(dropTargets, pos.x, pos.y, _dragSourcePinboardId()),
    );
  }
}

/** Starts dragging `clip` from `sourcePinboardId` at `(pageX, pageY)`. */
export function startClipDrag(
  clip: ClipItem,
  sourcePinboardId: string,
  pageX: number,
  pageY: number,
): void {
  const source = sourcePinboardId || "all";
  batch(() => {
    _draggingClip.set(clip);
    _dragSourcePinboardId.set(source);
    _dragPosition.set({ x: pageX, y: pageY });
    _hoveredPinboardId.set(findPinboardDropTarget(dropTargets, pageX, pageY, source));
  });
}

/** Updates pointer coordinates and hovered Pinboard drop target during an active clip drag. */
export function updateClipDrag(pageX: number, pageY: number): void {
  if (!_draggingClip()) {
    return;
  }
  const source = _dragSourcePinboardId();
  batch(() => {
    _dragPosition.set({ x: pageX, y: pageY });
    _hoveredPinboardId.set(findPinboardDropTarget(dropTargets, pageX, pageY, source));
  });
}

/** Cancels the active clip drag without mutating any Pinboard assignments. */
export function cancelClipDrag(): void {
  batch(() => {
    _draggingClip.set(null);
    _dragSourcePinboardId.set("all");
    _dragPosition.set(null);
    _hoveredPinboardId.set(null);
  });
}

/**
 * Finishes the active clip drag. If released over a valid Pinboard tab:
 * - From `"all"` (Clipboard History) -> adds the clip to the target Pinboard.
 * - From Pinboard A -> moves the clip from Pinboard A to Pinboard B.
 */
export async function endClipDrag(): Promise<boolean> {
  const clip = _draggingClip();
  const source = _dragSourcePinboardId();
  const target = _hoveredPinboardId();
  cancelClipDrag();

  if (!clip || !target || target === "all" || target === source) {
    return false;
  }

  if (source === "all") {
    await assignToPinboard(clip.id, target);
  } else {
    await moveClipToPinboard(clip.id, source, target);
  }
  return true;
}
