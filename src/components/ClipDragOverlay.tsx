import { computed, Text, View } from "nsh";
import {
  dragPosition,
  dragSourcePinboardId,
  draggingClip,
  hoveredPinboardId,
  pinboards,
} from "../store";
import { getClipTypeLabel } from "./clipFormatters";

/**
 * Floating drag preview shown while dragging a {@link ClipCard} toward a
 * Pinboard tab. Rendered with `pointerEvents="none"` so it never intercepts
 * drop-target hit testing.
 */
export function ClipDragOverlay() {
  const hoveredBoard = computed(() => {
    const id = hoveredPinboardId();
    if (!id) {
      return null;
    }
    return pinboards().find((board) => board.id === id) ?? null;
  });

  const isMoving = () => dragSourcePinboardId() !== "all";

  return (
    <If when={draggingClip() && dragPosition()}>
      <View
        testID="clip-drag-overlay"
        class="absolute z-40 max-w-56 flex-row items-center gap-2 rounded-(--radius) border border-primary bg-popover/95 px-2.5 py-1.5 shadow-lg"
        style={{
          pointerEvents: "none",
          left: Math.max(8, (dragPosition()?.x ?? 0) + 12),
          top: Math.max(8, (dragPosition()?.y ?? 0) - 34),
        }}
      >
        <Text class="line-clamp-1 max-w-32 text-xs font-medium text-popover-foreground select-none">
          {draggingClip()?.custom_title ??
            draggingClip()?.plain_text?.trim() ??
            getClipTypeLabel(draggingClip()?.item_type ?? "text")}
        </Text>

        <If when={hoveredBoard()}>
          {(board) => (
            <View class="flex-row items-center gap-1 rounded-full bg-primary/15 px-1.5 py-0.5">
              <View
                class="size-2 rounded-full"
                style={{ backgroundColor: board().color }}
              />
              <Text class="text-xs font-semibold text-primary select-none">
                {`${isMoving() ? "→" : "+"} ${board().name}`}
              </Text>
            </View>
          )}
        </If>
      </View>
    </If>
  );
}
