import { computed, effect, Image, signal, Text, View } from "nsh";
import type { ViewRef } from "nsh";
import {
  Button as BaseButton,
  ContextMenu,
  MenuItem,
  MenuSeparator,
  Tab as BaseTab,
  Tabs as BaseTabs,
} from "nsh/base";
import { computeTabDropIndex, moveItemInArray } from "./tabReorder";
import type { TabLayoutRect } from "./tabReorder";

const ADD_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.25' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M5 12h14'/%3E%3Cpath d='M12 5v14'/%3E%3C/svg%3E";

const CLOSE_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.25' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M18 6 6 18'/%3E%3Cpath d='m6 6 12 12'/%3E%3C/svg%3E";

const MENU_ITEM_CLASS =
  "group flex-row items-center justify-between gap-2 rounded-(--radius-inset) px-2.5 py-1.5 select-none hover:bg-accent focus:bg-accent data-destructive:hover:bg-danger/10";

const DRAG_ACTIVATION_THRESHOLD_PT = 6;

/** One tab entry in {@link Tabs}. */
export interface TabItem {
  /** Stable domain identifier for this tab/pinboard. */
  id: string;
  /** Visible tab label. */
  label: string;
  /** Optional user-chosen Pinboard color swatch (data color). */
  color?: string;
  /** Optional item count displayed beside the label. */
  count?: number;
  /** Disables selecting or focusing this tab. */
  disabled?: boolean;
  /** Whether this tab can be dragged to reorder among draggable tabs. */
  draggable?: boolean;
  /** Whether this tab can be edited/deleted directly from the tab strip. */
  deletable?: boolean;
}

/** Page-space rectangle for external drag-and-drop target hit-testing. */
export interface TabDropTargetRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Props for {@link Tabs}. */
export interface TabsProps {
  /** Ordered list of tabs to render. */
  items: ReadonlyArray<TabItem>;
  /** Currently active tab identifier. */
  activeId: string;
  /** Invoked when a tab is selected by press or keyboard navigation. */
  onSelect: (id: string) => void;
  /** Optional handler to create a new Pinboard/tab. */
  onAdd?: () => void;
  /** Optional visible/accessible label for the add button. */
  addLabel?: string;
  /** Optional handler invoked with the new ordered list of draggable tab IDs after reordering. */
  onReorder?: (orderedDraggableIds: string[]) => void;
  /** Optional handler invoked when editing a tab from its context menu. */
  onEdit?: (id: string) => void;
  /** Optional handler invoked when deleting a tab from its context menu or inline close button. */
  onDelete?: (id: string) => void;
  /** Localized label for the edit context menu item. */
  editLabel?: string;
  /** Localized label for the delete context menu item / inline delete button. */
  deleteLabel?: string;
  /** Localized label for moving a tab left in the context menu. */
  moveLeftLabel?: string;
  /** Localized label for moving a tab right in the context menu. */
  moveRightLabel?: string;
  /** Tab identifier currently highlighted as an external drag-and-drop target. */
  dropTargetId?: string | null;
  /** When `true`, measures all tab frames in page coordinates for external drop hit-testing. */
  measureDropTargets?: boolean;
  /** Callback invoked with freshly measured page-space tab rects when `measureDropTargets` activates. */
  onDropTargetsMeasured?: (
    rects: ReadonlyMap<string, TabDropTargetRect>,
  ) => void;
  /** Accessible name for the tab list (`"Pinboards"` by default). */
  accessibilityLabel?: string;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Additional layout classes applied to the outer strip container. */
  class?: string;
}

/**
 * Horizontal Pinboard tab strip wrapping `nsh/base` `Tabs` and `Tab` with a
 * spring-animated selection indicator, optional drag-to-reorder, context menu actions,
 * inline delete button on active removable tabs, and optional add button.
 */
export function Tabs(props: TabsProps) {
  const layouts = new Map<string, TabLayoutRect>();
  const tabRefs = new Map<string, ViewRef>();
  const draggingId = signal<string | null>(null);
  const dragOffsetX = signal<number>(0);
  const dragOriginIndex = signal<number>(-1);
  const dropIndex = signal<number | null>(null);

  let dragStartPageX = 0;
  let dragSnapshotIds: string[] = [];
  let dragSnapshotLayouts = new Map<string, TabLayoutRect>();

  effect(() => {
    const active = Boolean(props.measureDropTargets);
    const ids = props.items.map((item) => item.id);
    if (!active || !props.onDropTargetsMeasured) {
      return;
    }
    let cancelled = false;
    void Promise.all(
      ids.map(async (id): Promise<readonly [string, TabDropTargetRect] | null> => {
        const node = tabRefs.get(id);
        if (!node) {
          return null;
        }
        try {
          const measured = await node.measure();
          if (!measured) {
            return null;
          }
          return [
            id,
            {
              x: measured.pagePosition.x,
              y: measured.pagePosition.y,
              width: measured.bounds.size.width,
              height: measured.bounds.size.height,
            },
          ] as const;
        } catch {
          return null;
        }
      }),
    ).then((entries) => {
      if (cancelled || !props.measureDropTargets) {
        return;
      }
      const next = new Map<string, TabDropTargetRect>();
      for (const entry of entries) {
        if (entry) {
          next.set(entry[0], entry[1]);
        }
      }
      props.onDropTargetsMeasured?.(next);
    });

    return () => {
      cancelled = true;
    };
  });

  const draggableIds = computed<string[]>(() =>
    props.items.filter((item) => Boolean(item.draggable)).map((item) => item.id),
  );

  function resetDragState() {
    draggingId.set(null);
    dragOffsetX.set(0);
    dragOriginIndex.set(-1);
    dropIndex.set(null);
    dragSnapshotIds = [];
    dragSnapshotLayouts = new Map();
  }

  function moveByDelta(id: string, delta: -1 | 1) {
    if (!props.onReorder) {
      return;
    }
    const ids = draggableIds();
    const currentIdx = ids.indexOf(id);
    if (currentIdx < 0) {
      return;
    }
    const nextOrder = moveItemInArray(ids, currentIdx, currentIdx + delta);
    if (nextOrder) {
      props.onReorder(nextOrder);
    }
  }

  return (
    <View
      testID={props.testID}
      class={
        props.class
          ? `flex-row items-center gap-1.5 ${props.class}`
          : "flex-row items-center gap-1.5"
      }
    >
      <BaseTabs
        orientation="horizontal"
        accessibilityLabel={props.accessibilityLabel ?? "Pinboards"}
        testID={props.testID ? `${props.testID}-list` : undefined}
        class="flex-row items-center gap-1 rounded-(--radius) bg-muted p-1"
        indicatorClass="inset-y-1 rounded-(--radius-inset) bg-background shadow-2xs"
      >
        <Each of={props.items} key={(item) => item.id}>
          {(item) => {
            const canDrag = () =>
              Boolean(item().draggable) &&
              Boolean(props.onReorder) &&
              draggableIds().length > 1;
            const isDragging = () => draggingId() === item().id;
            const dragIdx = () => draggableIds().indexOf(item().id);
            const showDropBefore = () => {
              const target = dropIndex();
              const origin = dragOriginIndex();
              const idx = dragIdx();
              return (
                draggingId() !== null &&
                target !== null &&
                origin >= 0 &&
                target < origin &&
                idx === target
              );
            };
            const showDropAfter = () => {
              const target = dropIndex();
              const origin = dragOriginIndex();
              const idx = dragIdx();
              return (
                draggingId() !== null &&
                target !== null &&
                origin >= 0 &&
                target > origin &&
                idx === target
              );
            };
            const hasContextActions = () =>
              Boolean(
                (item().deletable && (props.onDelete || props.onEdit)) ||
                  canDrag(),
              );
            const showInlineDelete = () =>
              Boolean(
                item().deletable &&
                  props.onDelete &&
                  props.activeId === item().id &&
                  !isDragging(),
              );

            const tabContent = (
              <View
                ref={(node) => {
                  const id = item().id;
                  if (node) {
                    tabRefs.set(id, node);
                  } else {
                    tabRefs.delete(id);
                  }
                }}
                testID={
                  props.testID ? `${props.testID}-item-${item().id}` : undefined
                }
                onLayout={({ bounds }) => {
                  layouts.set(item().id, {
                    x: bounds.origin.x,
                    width: bounds.size.width,
                  });
                }}
                onMoveShouldSetResponderCapture={(_e, g) =>
                  canDrag() &&
                  Math.abs(g.dx) > DRAG_ACTIVATION_THRESHOLD_PT &&
                  Math.abs(g.dx) >= Math.abs(g.dy)
                }
                onResponderTerminationRequest={() => false}
                onResponderGrant={(e) => {
                  if (!canDrag()) {
                    return false;
                  }
                  const ids = draggableIds();
                  const origin = ids.indexOf(item().id);
                  if (origin < 0) {
                    return false;
                  }
                  dragStartPageX = e.pageX;
                  dragSnapshotIds = ids.slice();
                  dragSnapshotLayouts = new Map(layouts);
                  draggingId.set(item().id);
                  dragOriginIndex.set(origin);
                  dropIndex.set(origin);
                  dragOffsetX.set(0);
                  return true;
                }}
                onResponderMove={(e) => {
                  const activeDragId = draggingId();
                  if (!activeDragId || activeDragId !== item().id) {
                    return;
                  }
                  const dx = e.pageX - dragStartPageX;
                  dragOffsetX.set(dx);

                  const originRect = dragSnapshotLayouts.get(activeDragId);
                  if (originRect) {
                    const centerX =
                      originRect.x + originRect.width / 2 + dx;
                    const nextTarget = computeTabDropIndex(
                      dragSnapshotIds,
                      dragSnapshotLayouts,
                      activeDragId,
                      centerX,
                    );
                    dropIndex.set(nextTarget);
                  }
                }}
                onResponderRelease={() => {
                  const activeDragId = draggingId();
                  const origin = dragOriginIndex();
                  const target = dropIndex();
                  const snapshot = dragSnapshotIds;
                  resetDragState();

                  if (
                    activeDragId === item().id &&
                    target !== null &&
                    origin >= 0 &&
                    target !== origin &&
                    props.onReorder
                  ) {
                    const nextOrder = moveItemInArray(snapshot, origin, target);
                    if (nextOrder) {
                      props.onReorder(nextOrder);
                    }
                  }
                }}
                onResponderTerminate={() => {
                  resetDragState();
                }}
                class="relative flex-row items-center rounded-(--radius-inset)"
                classList={{
                  "opacity-90 shadow-md": isDragging(),
                  "bg-primary/15 ring-2 ring-primary":
                    !isDragging() && props.dropTargetId === item().id,
                }}
                style={{
                  cursor: isDragging()
                    ? "grabbing"
                    : canDrag()
                      ? "grab"
                      : undefined,
                  zIndex: isDragging() ? 20 : undefined,
                  transform: isDragging()
                    ? [{ translateX: dragOffsetX() }]
                    : undefined,
                }}
              >
                <If when={showDropBefore()}>
                  <View
                    testID={
                      props.testID
                        ? `${props.testID}-drop-indicator`
                        : undefined
                    }
                    class="absolute -left-0.5 inset-y-1 z-30 w-0.5 rounded-full bg-primary"
                  />
                </If>

                <BaseTab
                  testID={
                    props.testID
                      ? `${props.testID}-tab-${item().id}`
                      : undefined
                  }
                  selected={props.activeId === item().id}
                  disabled={item().disabled}
                  onPress={() => {
                    if (draggingId() !== null) {
                      return;
                    }
                    props.onSelect(item().id);
                  }}
                  class="group min-h-7 flex-row items-center gap-1.5 rounded-(--radius-inset) px-2.5 py-1 select-none transition duration-150 active:scale-[0.98] motion-reduce:active:scale-100 focus-visible:outline-2 focus-visible:outline-ring focus-visible:outline-offset-2 disabled:opacity-50"
                  classList={{
                    "pr-6": showInlineDelete(),
                  }}
                >
                  <If when={item().color !== undefined}>
                    <View
                      class="size-2 rounded-full"
                      style={{ backgroundColor: item().color }}
                    />
                  </If>

                  <Text class="text-xs font-medium text-muted-foreground group-hover:text-foreground group-selected:text-foreground">
                    {item().label}
                  </Text>

                  <If when={item().count !== undefined}>
                    <Text class="text-xs tabular-nums text-muted-foreground group-selected:text-foreground/80">
                      {item().count}
                    </Text>
                  </If>
                </BaseTab>

                <If when={showInlineDelete()}>
                  <BaseButton
                    testID={
                      props.testID
                        ? `${props.testID}-delete-${item().id}`
                        : undefined
                    }
                    accessibilityLabel={`${props.deleteLabel ?? "Delete"} ${item().label}`}
                    hitSlop={2}
                    onPress={() => props.onDelete?.(item().id)}
                    class="absolute right-1 size-4 items-center justify-center rounded-full hover:bg-danger/15 active:scale-95 motion-reduce:active:scale-100 focus-visible:outline-2 focus-visible:outline-ring"
                  >
                    <Image
                      src={CLOSE_ICON_SVG}
                      class="size-2.5 tint-muted-foreground"
                    />
                  </BaseButton>
                </If>

                <If when={showDropAfter()}>
                  <View
                    testID={
                      props.testID
                        ? `${props.testID}-drop-indicator`
                        : undefined
                    }
                    class="absolute -right-0.5 inset-y-1 z-30 w-0.5 rounded-full bg-primary"
                  />
                </If>
              </View>
            );

            return (
              <If when={hasContextActions()} else={tabContent}>
                <ContextMenu
                  popupClass="min-w-40 rounded-(--radius) border border-border bg-popover p-1 shadow-lg"
                  trigger={tabContent}
                >
                  <If when={Boolean(item().deletable && props.onEdit)}>
                    <MenuItem
                      class={MENU_ITEM_CLASS}
                      onSelect={() => props.onEdit?.(item().id)}
                    >
                      <Text class="text-xs font-medium text-popover-foreground">
                        {props.editLabel ?? "Edit"}
                      </Text>
                    </MenuItem>
                  </If>

                  <If when={canDrag()}>
                    <MenuItem
                      class={MENU_ITEM_CLASS}
                      disabled={dragIdx() <= 0}
                      onSelect={() => moveByDelta(item().id, -1)}
                    >
                      <Text class="text-xs font-medium text-popover-foreground">
                        {props.moveLeftLabel ?? "Move Left"}
                      </Text>
                    </MenuItem>
                    <MenuItem
                      class={MENU_ITEM_CLASS}
                      disabled={
                        dragIdx() < 0 || dragIdx() >= draggableIds().length - 1
                      }
                      onSelect={() => moveByDelta(item().id, 1)}
                    >
                      <Text class="text-xs font-medium text-popover-foreground">
                        {props.moveRightLabel ?? "Move Right"}
                      </Text>
                    </MenuItem>
                  </If>

                  <If
                    when={Boolean(
                      item().deletable &&
                        props.onDelete &&
                        (props.onEdit || canDrag()),
                    )}
                  >
                    <MenuSeparator class="my-1 h-px bg-border" />
                  </If>

                  <If when={Boolean(item().deletable && props.onDelete)}>
                    <MenuItem
                      destructive
                      class={MENU_ITEM_CLASS}
                      onSelect={() => props.onDelete?.(item().id)}
                    >
                      <Text class="text-xs font-medium text-danger">
                        {props.deleteLabel ?? "Delete"}
                      </Text>
                    </MenuItem>
                  </If>
                </ContextMenu>
              </If>
            );
          }}
        </Each>
      </BaseTabs>

      <If when={props.onAdd !== undefined}>
        <BaseButton
          accessibilityLabel={props.addLabel ?? "Add"}
          testID={props.testID ? `${props.testID}-add` : undefined}
          hitSlop={4}
          onPress={() => props.onAdd?.()}
          class="min-h-7 flex-row items-center gap-1 rounded-(--radius) border border-border bg-secondary px-2 py-1 select-none transition duration-150 hover:bg-accent active:scale-[0.97] motion-reduce:active:scale-100 focus-visible:outline-2 focus-visible:outline-ring focus-visible:outline-offset-2"
        >
          <Image src={ADD_ICON_SVG} class="size-3.5 tint-muted-foreground" />
          <If when={props.addLabel !== undefined}>
            <Text class="text-xs font-medium text-secondary-foreground">
              {props.addLabel}
            </Text>
          </If>
        </BaseButton>
      </If>
    </View>
  );
}
