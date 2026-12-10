import { computed, Image, Scroll, Text, View } from "nsh";
import type { InputRef } from "nsh";
import { t } from "nsh/i18n";
import type { ClipTypeFilter, Pinboard } from "../store";
import {
  activePinboardId,
  commitRenameClip,
  hoveredPinboardId,
  isDraggingClip,
  isEditingClip,
  isPasteStackEnabled,
  isPreviewOpen,
  openSettings,
  pasteSelected,
  pasteStackCount,
  pinboards,
  reorderPinboards,
  searchQuery,
  selectedType,
  setActivePinboard,
  setPinboardDropTargets,
  setSearchQuery,
  setSelectedType,
  togglePasteStack,
} from "../store";
import { Badge, Button, Chip, Input, Tabs } from "../ui";
import type { TabItem } from "../ui";

const SEARCH_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Ccircle cx='11' cy='11' r='8'/%3E%3Cpath d='m21 21-4.3-4.3'/%3E%3C/svg%3E";

const SETTINGS_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z'/%3E%3Ccircle cx='12' cy='12' r='3'/%3E%3C/svg%3E";

const TYPE_FILTER_OPTIONS = [
  { value: "all", labelKey: "types.all" },
  { value: "text", labelKey: "types.text" },
  { value: "link", labelKey: "types.link" },
  { value: "image", labelKey: "types.image" },
  { value: "file", labelKey: "types.file" },
  { value: "color", labelKey: "types.color" },
  { value: "code", labelKey: "types.code" },
] as const satisfies ReadonlyArray<{
  value: ClipTypeFilter;
  labelKey:
    | "types.all"
    | "types.text"
    | "types.link"
    | "types.image"
    | "types.file"
    | "types.color"
    | "types.code";
}>;

/** Props for {@link DrawerHeader}. */
export interface DrawerHeaderProps {
  /** Opens the Create Pinboard modal dialog. */
  onOpenCreatePinboard: () => void;
  /** Optional handler invoked to edit an existing Pinboard. */
  onEditPinboard?: (board: Pinboard) => void;
  /** Optional handler invoked to confirm deleting an existing Pinboard. */
  onDeletePinboard?: (board: Pinboard) => void;
  /** Optional ref forwarded to the search {@link Input}. */
  searchInputRef?: InputRef | ((node: InputRef) => void);
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
}

/**
 * Top control strip of the clipboard drawer containing Pinboard tabs,
 * Paste Stack toggle, Settings trigger, instant search input, and content-type filter chips.
 */
export function DrawerHeader(props: DrawerHeaderProps) {
  const tabItems = computed<TabItem[]>(() => [
    {
      id: "all",
      label: t("drawer.historyTab"),
      draggable: false,
      deletable: false,
    },
    ...pinboards().map((board) => ({
      id: board.id,
      label: board.name,
      color: board.color,
      count: board.item_count,
      draggable: true,
      deletable: true,
    })),
  ]);

  function findPinboardById(id: string): Pinboard | undefined {
    return pinboards().find((board) => board.id === id);
  }

  return (
    <View testID={props.testID ?? "drawer-header"} class="gap-1.5">
      <View class="flex-row items-center justify-between gap-2">
        <Scroll
          horizontal
          scrollbar={false}
          class="min-w-0 flex-1"
          contentClass="flex-row items-center"
        >
          <Tabs
            testID="drawer-pinboard-tabs"
            items={tabItems()}
            activeId={activePinboardId()}
            onSelect={(id) => setActivePinboard(id)}
            onAdd={() => props.onOpenCreatePinboard()}
            onReorder={(orderedIds) => void reorderPinboards(orderedIds)}
            onEdit={
              props.onEditPinboard
                ? (id) => {
                    const board = findPinboardById(id);
                    if (board) {
                      props.onEditPinboard?.(board);
                    }
                  }
                : undefined
            }
            onDelete={
              props.onDeletePinboard
                ? (id) => {
                    const board = findPinboardById(id);
                    if (board) {
                      props.onDeletePinboard?.(board);
                    }
                  }
                : undefined
            }
            addLabel={t("drawer.addPinboard")}
            editLabel={t("drawer.editPinboard")}
            deleteLabel={t("drawer.deletePinboard")}
            moveLeftLabel={t("drawer.movePinboardLeft")}
            moveRightLabel={t("drawer.movePinboardRight")}
            dropTargetId={hoveredPinboardId()}
            measureDropTargets={isDraggingClip()}
            onDropTargetsMeasured={(rects) => setPinboardDropTargets(rects)}
            accessibilityLabel={t("settings.tabs.pinboards")}
          />
        </Scroll>

        <View class="flex-row items-center gap-1.5">
          <Button
            testID="drawer-stack-toggle"
            variant={isPasteStackEnabled() ? "primary" : "secondary"}
            size="sm"
            selected={isPasteStackEnabled()}
            accessibilityLabel={t("drawer.pasteStackToggle")}
            onPress={() => void togglePasteStack()}
          >
            <View class="flex-row items-center gap-1.5">
              <Text
                class="text-xs font-medium"
                classList={{
                  "text-primary-foreground": isPasteStackEnabled(),
                  "text-secondary-foreground": !isPasteStackEnabled(),
                }}
              >
                {t("drawer.pasteStackToggle")}
              </Text>
              <If when={pasteStackCount() > 0}>
                <Badge
                  testID="drawer-stack-count"
                  label={String(pasteStackCount())}
                  variant={isPasteStackEnabled() ? "default" : "primary"}
                  class="self-center"
                />
              </If>
            </View>
          </Button>

          <Button
            testID="drawer-settings-btn"
            variant="secondary"
            size="sm"
            accessibilityLabel={t("drawer.openSettings")}
            onPress={() => openSettings()}
          >
            <View class="flex-row items-center gap-1.5">
              <Image
                src={SETTINGS_ICON_SVG}
                class="size-3.5 tint-secondary-foreground"
              />
              <Text class="text-xs font-medium text-secondary-foreground">
                {t("drawer.openSettings")}
              </Text>
            </View>
          </Button>
        </View>
      </View>

      <View class="flex-row items-center gap-2">
        <Input
          ref={props.searchInputRef}
          testID="drawer-search-input"
          placeholder={t("drawer.searchPlaceholder")}
          value={searchQuery()}
          submitBehavior="submit"
          leadingIcon={
            <Image src={SEARCH_ICON_SVG} class="size-4 tint-muted-foreground" />
          }
          onFocus={() => {
            if (isEditingClip()) {
              void commitRenameClip();
            }
          }}
          onChangeText={(text) => setSearchQuery(text)}
          onSubmit={() => {
            if (!isEditingClip() && !isPreviewOpen()) {
              void pasteSelected();
            }
          }}
          class="w-64 shrink-0"
        />

        <Scroll
          horizontal
          scrollbar={false}
          class="min-w-0 flex-1"
          contentClass="flex-row items-center gap-1.5"
        >
          <Each of={TYPE_FILTER_OPTIONS} key={(option) => option.value}>
            {(option) => (
              <Chip
                testID={`drawer-filter-${option().value}`}
                label={t(option().labelKey)}
                selected={selectedType() === option().value}
                onPress={() => setSelectedType(option().value)}
              />
            )}
          </Each>
        </Scroll>
      </View>
    </View>
  );
}
