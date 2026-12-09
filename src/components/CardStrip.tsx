import { effect, keymap, List, View } from "nsh";
import type { ListRef } from "nsh";
import { isAvailable as isDesktopWindowAvailable } from "nsh/desktop";
import { t } from "nsh/i18n";
import {
  activePinboardId,
  clipItems,
  closeDrawer,
  closePreview,
  deleteClip,
  isPreviewOpen,
  openPreview,
  pasteByQuickIndex,
  pasteClip,
  pasteSelected,
  searchQuery,
  selectedClip,
  selectedIndex,
  selectedType,
  selectIndex,
  selectNext,
  selectPrev,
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
  let listRef: ListRef | undefined;

  const hasActiveFilters = () =>
    searchQuery().trim().length > 0 ||
    selectedType() !== "all" ||
    activePinboardId() !== "all";

  effect(() => {
    const idx = selectedIndex();
    const len = clipItems().length;
    if (len > 0 && idx >= 0 && idx < len) {
      listRef?.scrollToIndex({
        index: idx,
        animated: true,
        viewPosition: 0.5,
      });
    }
  });

  const windowScopeOptions = isDesktopWindowAvailable
    ? ({ scope: "window" } as const)
    : undefined;

  const isInlineEditing = () => Boolean(props.editingClipId);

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
    { ...windowScopeOptions, when: "always", overFocused: "pointer" },
  );
  keymap.bind(
    "shift+enter",
    () => {
      if (props.suppressEscape || isInlineEditing()) {
        return;
      }
      void pasteSelected({ plainTextOnly: true });
    },
    { ...windowScopeOptions, when: "always", overFocused: "pointer" },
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
        props.onStartRenameClip?.(clip.id);
      }
    },
    { ...windowScopeOptions, when: "notEditing" },
  );
  keymap.bind(
    "escape",
    () => {
      if (isInlineEditing()) {
        props.onEndRenameClip?.();
      } else if (isPreviewOpen()) {
        closePreview();
      } else if (!props.suppressEscape) {
        closeDrawer();
      }
    },
    { ...windowScopeOptions, when: "always" },
  );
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
      props.onFocusSearch?.();
    },
    { ...windowScopeOptions, when: "always" },
  );

  for (let slot = 0; slot < 9; slot += 1) {
    keymap.bind(
      `mod+${slot + 1}`,
      () => {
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
            listRef = node;
          }}
          testID="drawer-card-list"
          each={clipItems()}
          horizontal
          estimatedItemSize={240}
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
              isEditingTitle={props.editingClipId === item().id}
              onStartRename={
                props.onStartRenameClip
                  ? (clipId) => props.onStartRenameClip?.(clipId)
                  : undefined
              }
              onEndRename={() => props.onEndRenameClip?.()}
            />
          )}
        </List>
      </If>
    </View>
  );
}
