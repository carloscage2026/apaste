/** Horizontal layout bounds of a tab item relative to its tab list container. */
export interface TabLayoutRect {
  x: number;
  width: number;
}

/**
 * Computes the target index within `draggableIds` for `draggingId` based on its
 * dragged horizontal center position relative to the midpoints of all other draggable tabs.
 */
export function computeTabDropIndex(
  draggableIds: readonly string[],
  layouts: ReadonlyMap<string, TabLayoutRect>,
  draggingId: string,
  draggedCenterX: number,
): number {
  const originIndex = draggableIds.indexOf(draggingId);
  if (originIndex < 0 || draggableIds.length <= 1) {
    return Math.max(0, originIndex);
  }

  let targetIndex = 0;
  for (const id of draggableIds) {
    if (id === draggingId) {
      continue;
    }
    const rect = layouts.get(id);
    if (!rect) {
      continue;
    }
    const center = rect.x + rect.width / 2;
    if (draggedCenterX > center) {
      targetIndex += 1;
    }
  }

  return Math.max(0, Math.min(targetIndex, draggableIds.length - 1));
}

/**
 * Returns a new array with the element at `fromIndex` moved to `toIndex`,
 * or `null` if indices are invalid or unchanged.
 */
export function moveItemInArray<T>(
  items: readonly T[],
  fromIndex: number,
  toIndex: number,
): T[] | null {
  if (
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= items.length ||
    toIndex >= items.length ||
    fromIndex === toIndex
  ) {
    return null;
  }

  const next = items.slice();
  const [moved] = next.splice(fromIndex, 1);
  if (moved === undefined) {
    return null;
  }
  next.splice(toIndex, 0, moved);
  return next;
}
