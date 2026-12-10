import { cleanup, effect, keymap, List, signal, View } from "nsh";
import type { ListRef } from "nsh";
import { isAvailable as isDesktopWindowAvailable } from "nsh/desktop";
import { t } from "nsh/i18n";
import {
  activePinboardId,
  cancelRenameClip,
  clipItems,
  closeDrawer,
  closePreview,
  commitRenameClip,
  deleteClip,
  editingClipId,
  isDrawerOpen,
  isEditingClip,
  isPreviewOpen,
  openPreview,
  pasteByQuickIndex,
  pasteClip,
  pasteSelected,
  scrollToLatestSeq,
  searchQuery,
  selectedClip,
  selectedIndex,
  selectedType,
  selectIndex,
  selectNext,
  selectPrev,
  startRenameClip,
  togglePreview,
} from "../store";
import { EmptyState } from "../ui";
import { ClipCard } from "./ClipCard";

/** Props for {@link CardStrip}. */
export interface CardStripProps {
  /** Prevents Escape and card shortcuts from firing when a modal dialog is open. */
  suppressEscape?: boolean;
  /** Optional handler invoked when `mod+f` is pressed to focus the drawer search input. */
  onFocusSearch?: () => void;
  /** Clip ID currently undergoing inline title editing inside its card header. */
  editingClipId?: string | null;
  /** Optional handler invoked to enter inline rename mode for a clip (button, context menu, or `F2`). */
  onStartRenameClip?: (clipId: string) => void;
  /** Optional handler invoked to exit inline rename mode. */
  onEndRenameClip?: () => void;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
}

/**
 * Horizontal virtualized clipboard card strip with empty-state differentiation
 * and window-scoped keyboard navigation & quick-paste shortcuts.
 */
export function CardStrip(props: CardStripProps) {
  const listRef = signal<ListRef | undefined>(undefined);
  let visibleKeys = new Set<string>();

  const hasActiveFilters = () =>
    searchQuery().trim().length > 0 ||
    selectedType() !== "all" ||
    activePinboardId() !== "all";

  const activeEditingId = () => props.editingClipId ?? editingClipId();
  const isInlineEditing = () => Boolean(activeEditingId()) || isEditingClip();

  function scrollListToLatest(list: ListRef | undefined): void {
    if (!list) {
      return;
    }
    list.scrollToOffset({ offset: 0, animated: false });
    list.scrollToIndex({ index: 0, animated: false, viewPosition: 0 });
  }

  effect(() => {
    if (clipItems().length === 0) {
      listRef.set(undefined);
      visibleKeys = new Set<string>();
    }
  });

  effect(() => {
    const seq = scrollToLatestSeq();
    const list = listRef();
    const len = clipItems().length;
    if (seq > 0 && list && len > 0) {
      scrollListToLatest(list);
    }
  });

  effect(() => {
    const open = isDrawerOpen();
    const seq = scrollToLatestSeq();
    const list = listRef();
    const len = clipItems().length;
    if (!open || seq <= 0 || !list || len <= 0) {
      return;
    }
    const timer = setTimeout(() => {
      if (isDrawerOpen() && selectedIndex() === 0 && clipItems().length > 0) {
        scrollListToLatest(listRef());
      }
    }, 32);
    cleanup(() => clearTimeout(timer));
  });

  let skipNextSelectionScroll = false;

  effect(() => {
    const idx = selectedIndex();
    const list = listRef();
    const items = clipItems();
    if (skipNextSelectionScroll) {
      skipNextSelectionScroll = false;
      return;
    }
    if (!list || items.length === 0 || idx < 0 || idx >= items.length) {
      return;
    }
    const target = items[idx];
    if (target && visibleKeys.has(target.id)) {
      return;
    }
    list.scrollToIndex({
      index: idx,
      animated: !isInlineEditing(),
      viewPosition: idx === 0 ? 0 : 0.5,
    });
  });

  const windowScopeOptions = isDesktopWindowAvailable
    ? ({ scope: "window" } as const)
    : undefined;

  keymap.bind(
    "left",
    () => {
      if (props.suppressEscape || isInlineEditing()) {
        return;
      }
      selectPrev();
    },
    { ...windowScopeOptions, when: "notEditing" },
  );
  keymap.bind(
    "right",
    () => {
      if (props.suppressEscape || isInlineEditing()) {
        return;
      }
      selectNext();
    },
    { ...windowScopeOptions, when: "notEditing" },
  );
  keymap.bind(
    "enter",
    () => {
      if (props.suppressEscape || isInlineEditing()) {
        return;
      }
      void pasteSelected();
    },
    { ...windowScopeOptions, when: "notEditing", overFocused: "pointer" },
  );
  keymap.bind(
    "shift+enter",
    () => {
      if (props.suppressEscape || isInlineEditing()) {
        return;
      }
      void pasteSelected({ plainTextOnly: true });
    },
    { ...windowScopeOptions, when: "notEditing", overFocused: "pointer" },
  );
  keymap.bind(
    "space",
    () => {
      if (props.suppressEscape || isInlineEditing()) {
        return;
      }
      togglePreview();
    },
    { ...windowScopeOptions, when: "notEditing", overFocused: "pointer" },
  );
  keymap.bind(
    "f2",
    () => {
      if (props.suppressEscape || isInlineEditing() || isPreviewOpen()) {
        return;
      }
      const clip = selectedClip();
      if (clip) {
        startRenameClip(clip.id);
        props.onStartRenameClip?.(clip.id);
      }
    },
    { ...windowScopeOptions, when: "notEditing" },
  );
  effect(() => {
    if (props.suppressEscape) {
      return;
    }
    const unbind = keymap.bind(
      "escape",
      () => {
        if (isInlineEditing()) {
          cancelRenameClip();
          props.onEndRenameClip?.();
        } else if (isPreviewOpen()) {
          closePreview();
        } else {
          closeDrawer();
        }
      },
      { ...windowScopeOptions, when: "always" },
    );
    cleanup(unbind);
  });
  keymap.bind(
    "backspace",
    () => {
      if (props.suppressEscape || isInlineEditing() || isPreviewOpen()) {
        return;
      }
      const clip = selectedClip();
      if (clip) {
        void deleteClip(clip.id);
      }
    },
    { ...windowScopeOptions, when: "notEditing" },
  );
  keymap.bind(
    "delete",
    () => {
      if (props.suppressEscape || isInlineEditing() || isPreviewOpen()) {
        return;
      }
      const clip = selectedClip();
      if (clip) {
        void deleteClip(clip.id);
      }
    },
    { ...windowScopeOptions, when: "notEditing" },
  );
  keymap.bind(
    "mod+f",
    () => {
      if (props.suppressEscape) {
        return;
      }
      if (isInlineEditing()) {
        void commitRenameClip();
      }
      props.onFocusSearch?.();
    },
    { ...windowScopeOptions, when: "always" },
  );

  for (let slot = 0; slot < 9; slot += 1) {
    keymap.bind(
      `mod+${slot + 1}`,
      () => {
        if (props.suppressEscape || isInlineEditing()) {
          return;
        }
        void pasteByQuickIndex(slot);
      },
      { ...windowScopeOptions, when: "always" },
    );
  }

  return (
    <View testID={props.testID ?? "drawer-card-strip"} class="flex-1">
      <If
        when={clipItems().length > 0}
        else={
          <EmptyState
            testID={
              hasActiveFilters()
                ? "drawer-empty-no-results"
                : "drawer-empty-history"
            }
            title={
              hasActiveFilters()
                ? t("drawer.noResultsTitle")
                : t("drawer.emptyTitle")
            }
            description={
              hasActiveFilters()
                ? t("drawer.noResultsDescription")
                : t("drawer.emptyDescription")
            }
          />
        }
      >
        <List
          ref={(node) => {
            listRef.set(node);
          }}
          testID="drawer-card-list"
          each={clipItems()}
          horizontal
          estimatedItemSize={240}
          keyboardShouldPersistTaps="handled"
          viewabilityConfig={{ itemVisibleThreshold: 0.95 }}
          onViewableItemsChange={({ viewableItems }) => {
            visibleKeys = new Set(
              viewableItems.filter((v) => v.isViewable).map((v) => v.key),
            );
          }}
          keyExtractor={(item) => item.id}
          class="flex-1 w-full"
          contentStyle={{
            paddingHorizontal: 4,
            paddingVertical: 2,
            gap: 12,
            alignItems: "center",
          }}
        >
          {(item, index) => (
            <ClipCard
              clip={item()}
              index={index()}
              selected={selectedIndex() === index()}
              testID={`clip-card-${index()}`}
              onSelect={(idx) => selectIndex(idx)}
              onPaste={(clipId, opts) => void pasteClip(clipId, opts)}
              onPreview={(clipId) => openPreview(clipId)}
              isEditingTitle={activeEditingId() === item().id}
              onStartRename={(clipId) => {
                if (clipItems()[selectedIndex()]?.id !== clipId) {
                  skipNextSelectionScroll = true;
                  queueMicrotask(() => {
                    skipNextSelectionScroll = false;
                  });
                }
                startRenameClip(clipId);
                props.onStartRenameClip?.(clipId);
              }}
              onEndRename={() => {
                props.onEndRenameClip?.();
              }}
            />
          )}
        </List>
      </If>
    </View>
  );
}
