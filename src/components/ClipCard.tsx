import { cleanup, effect, Image, locale, platform, Text, View } from "nsh";
import type { InputRef } from "nsh";
import { ContextMenu, MenuItem, MenuSeparator, Submenu } from "nsh/base";
import { t } from "nsh/i18n";
import type { ClipItem } from "../store";
import {
  activePinboardId,
  assignToPinboard,
  cancelClipDrag,
  cancelRenameClip,
  commitRenameClip,
  copyClip,
  deleteClip,
  draggingClip,
  endClipDrag,
  getMediaDataUrl,
  isSavingRename,
  loadMediaDataUrl,
  openPreview,
  pasteClip,
  pinboards,
  pushToPasteStack,
  removeFromPinboard,
  renameDraft,
  selectIndex,
  setRenameDraft,
  startClipDrag,
  startRenameClip,
  togglePinClip,
  updateClipDrag,
} from "../store";
import { Badge, Button, Input } from "../ui";
import {
  basenameFromPath,
  formatByteSize,
  formatRelativeTime,
  getClipTypeLabel,
} from "./clipFormatters";

const PIN_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M12 17v5'/%3E%3Cpath d='M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z'/%3E%3C/svg%3E";

const EYE_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0'/%3E%3Ccircle cx='12' cy='12' r='3'/%3E%3C/svg%3E";

const PENCIL_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z'/%3E%3C/svg%3E";

const CHECK_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.5' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M20 6 9 17l-5-5'/%3E%3C/svg%3E";

const CLOSE_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.5' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M18 6 6 18'/%3E%3Cpath d='m6 6 12 12'/%3E%3C/svg%3E";

const TRASH_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M3 6h18'/%3E%3Cpath d='M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6'/%3E%3Cpath d='M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2'/%3E%3C/svg%3E";

const REMOVE_PINBOARD_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='m19 21-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z'/%3E%3Cline x1='15' x2='9' y1='10' y2='10'/%3E%3C/svg%3E";

const DRAG_TO_PINBOARD_THRESHOLD_Y = -8;

const LINK_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71'/%3E%3Cpath d='M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71'/%3E%3C/svg%3E";

const FILE_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z'/%3E%3Cpath d='M14 2v4a2 2 0 0 0 2 2h4'/%3E%3C/svg%3E";

const MENU_ITEM_CLASS =
  "group flex-row items-center justify-between gap-2 rounded-(--radius-inset) px-2.5 py-1.5 select-none hover:bg-accent focus:bg-accent data-destructive:hover:bg-danger/10";

/** Props for {@link ClipCard}. */
export interface ClipCardProps {
  /** Clipboard entry rendered by this card. */
  clip: ClipItem;
  /** Zero-based position in the current visible strip. */
  index: number;
  /** Whether this card currently holds keyboard/strip selection. */
  selected: boolean;
  /** Invoked when the card is selected. */
  onSelect?: (index: number) => void;
  /** Invoked when the user triggers pasting this clip. */
  onPaste?: (clipId: string, options?: { plainTextOnly?: boolean }) => void;
  /** Invoked when the user opens Quick Preview for this clip. */
  onPreview?: (clipId: string) => void;
  /** Whether this card's header title is currently in inline rename mode. */
  isEditingTitle?: boolean;
  /** Invoked when the user triggers inline renaming for this clip. */
  onStartRename?: (clipId: string) => void;
  /** Invoked when inline renaming finishes (saved or cancelled). */
  onEndRename?: () => void;
  /** Invoked when the user deletes this clip from the card footer or context menu. */
  onDelete?: (clipId: string) => void;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
}

function quickShortcutLabel(index: number): string {
  const slot = index + 1;
  return platform.os === "macos" ? `⌘${slot}` : `Ctrl+${slot}`;
}

/**
 * Paste-style clipboard card (`240 × 212` pt) with a source-accented header,
 * type-specific body preview, quick-paste shortcut keycap, and context menu.
 */
export function ClipCard(props: ClipCardProps) {
  let lastPressAt = 0;
  let renameInputRef: InputRef | undefined;
  let inputCurrentlyFocused = false;
  let pendingRenameAfterMenuClose = false;
  let menuCloseFallbackTimer: ReturnType<typeof setTimeout> | undefined;

  cleanup(() => {
    if (menuCloseFallbackTimer !== undefined) {
      clearTimeout(menuCloseFallbackTimer);
      menuCloseFallbackTimer = undefined;
    }
  });

  const thumbPath = () => props.clip.thumb_path ?? props.clip.blob_path;
  const imageDataUrl = () => getMediaDataUrl(thumbPath());

  effect(() => {
    if (!props.isEditingTitle) {
      renameInputRef = undefined;
      inputCurrentlyFocused = false;
      return;
    }

    inputCurrentlyFocused = false;

    const focusIfNeeded = () => {
      if (props.isEditingTitle && !inputCurrentlyFocused) {
        renameInputRef?.focus();
      }
    };
    const t0 = setTimeout(focusIfNeeded, 0);
    const t1 = setTimeout(focusIfNeeded, 40);
    const t2 = setTimeout(focusIfNeeded, 100);
    cleanup(() => {
      clearTimeout(t0);
      clearTimeout(t1);
      clearTimeout(t2);
    });
  });

  const triggerStartRename = () => {
    if (props.onStartRename) {
      props.onStartRename(props.clip.id);
    } else {
      startRenameClip(props.clip.id);
    }
  };

  async function commitInlineRename() {
    const clipId = props.clip.id;
    const ok = await commitRenameClip(clipId);
    if (ok) {
      props.onEndRename?.();
    }
  }

  function cancelInlineRename() {
    cancelRenameClip(props.clip.id);
    props.onEndRename?.();
  }

  const handleDelete = () => {
    if (props.onDelete) {
      props.onDelete(props.clip.id);
    } else {
      void deleteClip(props.clip.id);
    }
  };

  effect(() => {
    const clip = props.clip;
    const relPath = clip.thumb_path ?? clip.blob_path;
    if (clip.item_type === "image" && relPath && !getMediaDataUrl(relPath)) {
      void loadMediaDataUrl(relPath);
    }
  });

  const resolvedColorHex = () =>
    props.clip.metadata.color_hex ??
    props.clip.plain_text?.trim() ??
    props.clip.title;

  const filePaths = () => props.clip.metadata.file_paths ?? [];
  const visibleFileNames = () =>
    filePaths()
      .slice(0, 3)
      .map((p) => basenameFromPath(p))
      .filter((name) => name.length > 0);
  const overflowFileCount = () => Math.max(0, filePaths().length - 3);

  const imageResolution = () => {
    const { width, height } = props.clip.metadata;
    if (width != null && height != null && width > 0 && height > 0) {
      return `${width} × ${height}`;
    }
    return null;
  };

  const footerCountText = () => {
    const clip = props.clip;
    if (clip.item_type === "file") {
      const count = clip.metadata.file_paths?.length ?? 0;
      return t("card.files", { count });
    }
    if (clip.item_type === "code" && clip.metadata.line_count != null) {
      return t("card.lines", { count: clip.metadata.line_count });
    }
    if (clip.item_type === "image") {
      if (clip.metadata.byte_size != null) {
        return formatByteSize(clip.metadata.byte_size);
      }
      return imageResolution() ?? "";
    }
    const chars =
      clip.metadata.char_count ?? (clip.plain_text ?? clip.title).length;
    return t("card.chars", { count: chars });
  };

  const handleSelect = () => {
    if (props.onSelect) {
      props.onSelect(props.index);
    } else {
      selectIndex(props.index);
    }
  };

  const handlePaste = (plainTextOnly?: boolean) => {
    const opts = plainTextOnly ? { plainTextOnly: true } : undefined;
    if (props.onPaste) {
      props.onPaste(props.clip.id, opts);
    } else {
      void pasteClip(props.clip.id, opts);
    }
  };

  const handlePreview = () => {
    if (props.onPreview) {
      props.onPreview(props.clip.id);
    } else {
      openPreview(props.clip.id);
    }
  };

  const cardSurface = (
    <View
      testID={props.testID ?? `clip-card-${props.index}`}
      role="button"
      focusable={!props.isEditingTitle}
      accessibilityLabel={props.clip.title}
      accessibilityState={{ selected: props.selected }}
      onPress={(e) => {
        if (props.isEditingTitle) {
          return;
        }
        const now = Date.now();
        const isRapidRepeat = props.selected && now - lastPressAt < 350;
        lastPressAt = now;
        handleSelect();
        if (e.clickCount >= 2 || isRapidRepeat) {
          handlePaste();
        }
      }}
      onMoveShouldSetResponderCapture={(_e, g) =>
        !props.isEditingTitle &&
        pinboards().length > 0 &&
        g.dy < DRAG_TO_PINBOARD_THRESHOLD_Y &&
        Math.abs(g.dy) >= Math.abs(g.dx) * 0.5
      }
      onResponderTerminationRequest={() => false}
      onResponderGrant={(e) => {
        if (props.isEditingTitle || pinboards().length === 0) {
          return false;
        }
        startClipDrag(props.clip, activePinboardId(), e.pageX, e.pageY);
        return true;
      }}
      onResponderMove={(e) => {
        if (draggingClip()?.id === props.clip.id) {
          updateClipDrag(e.pageX, e.pageY);
        }
      }}
      onResponderRelease={() => {
        if (draggingClip()?.id === props.clip.id) {
          void endClipDrag();
        }
      }}
      onResponderTerminate={() => {
        if (draggingClip()?.id === props.clip.id) {
          cancelClipDrag();
        }
      }}
      class="h-[212px] w-[240px] shrink-0 overflow-hidden rounded-(--radius-panel) border-2 bg-card transition duration-150 focus-visible:outline-2 focus-visible:outline-ring focus-visible:outline-offset-2"
      classList={{
        "border-primary outline-2 outline-primary/30 shadow-md": props.selected,
        "border-border shadow-xs hover:border-ring/60": !props.selected,
        "opacity-50": draggingClip()?.id === props.clip.id,
      }}
    >
      <View
        testID={props.testID ? `${props.testID}-header` : undefined}
        class="gap-0.5 px-2.5 py-1.5"
        classList={{
          "bg-primary": !props.clip.source_accent,
        }}
        style={
          props.clip.source_accent
            ? { backgroundColor: props.clip.source_accent }
            : undefined
        }
      >
        <If
          when={Boolean(props.isEditingTitle)}
          else={
            <View class="flex-row items-center justify-between gap-1.5">
              <View class="flex-row items-center gap-1 min-w-0 flex-1">
                <Text
                  testID={
                    props.testID && props.clip.custom_title
                      ? `${props.testID}-custom-title`
                      : undefined
                  }
                  class="line-clamp-1 shrink text-xs font-semibold text-primary-foreground select-none"
                >
                  {props.clip.custom_title ??
                    getClipTypeLabel(props.clip.item_type)}
                </Text>
                <If when={props.onStartRename !== undefined}>
                  <Button
                    testID={
                      props.testID ? `${props.testID}-rename-btn` : undefined
                    }
                    variant="ghost"
                    size="icon"
                    focusable={false}
                    accessibilityLabel={t("card.rename")}
                    onPress={() => {
                      triggerStartRename();
                    }}
                    class="size-5 shrink-0 rounded-(--radius-inset) p-0 hover:bg-primary-foreground/15"
                  >
                    <Image
                      src={PENCIL_ICON_SVG}
                      class="size-3 tint-primary-foreground/90"
                    />
                  </Button>
                </If>
                <If when={props.clip.is_pinned}>
                  <Image
                    testID={props.testID ? `${props.testID}-pinned` : undefined}
                    src={PIN_ICON_SVG}
                    class="size-3 shrink-0 tint-primary-foreground"
                  />
                </If>
              </View>

              <Text class="shrink-0 text-xs tabular-nums text-primary-foreground/85 select-none">
                {formatRelativeTime(
                  props.clip.captured_at ||
                    props.clip.created_at ||
                    props.clip.updated_at,
                  locale(),
                )}
              </Text>
            </View>
          }
        >
          <View
            testID={props.testID ? `${props.testID}-rename-box` : undefined}
            class="flex-row items-center gap-1"
          >
            <Input
              ref={(node) => {
                renameInputRef = node;
              }}
              testID={props.testID ? `${props.testID}-rename-input` : undefined}
              size="sm"
              clearable={false}
              autoFocus
              selectTextOnFocus
              submitBehavior="submit"
              maxLength={120}
              placeholder={t("card.renamePlaceholder")}
              value={renameDraft()}
              disabled={isSavingRename()}
              onFocus={() => {
                inputCurrentlyFocused = true;
              }}
              onBlur={() => {
                inputCurrentlyFocused = false;
              }}
              onChangeText={(text) => {
                setRenameDraft(text);
              }}
              onSubmit={() => void commitInlineRename()}
              class="min-w-0 flex-1"
            />
            <Button
              testID={
                props.testID ? `${props.testID}-rename-save-btn` : undefined
              }
              variant="ghost"
              size="icon"
              focusable={false}
              disabled={isSavingRename()}
              accessibilityLabel={t("card.renameSave")}
              onPress={() => void commitInlineRename()}
              class="size-6 shrink-0 rounded-(--radius-inset) bg-primary-foreground/15 p-0 hover:bg-primary-foreground/25"
            >
              <Image
                src={CHECK_ICON_SVG}
                class="size-3.5 tint-primary-foreground"
              />
            </Button>
            <Button
              testID={
                props.testID ? `${props.testID}-rename-cancel-btn` : undefined
              }
              variant="ghost"
              size="icon"
              focusable={false}
              disabled={isSavingRename()}
              accessibilityLabel={t("card.renameCancel")}
              onPress={() => cancelInlineRename()}
              class="size-6 shrink-0 rounded-(--radius-inset) p-0 hover:bg-primary-foreground/20"
            >
              <Image
                src={CLOSE_ICON_SVG}
                class="size-3.5 tint-primary-foreground/90"
              />
            </Button>
          </View>
        </If>

        <If when={props.clip.custom_title || props.clip.source_app_name}>
          <Text class="line-clamp-1 text-xs text-primary-foreground/85 select-none">
            {props.clip.custom_title
              ? props.clip.source_app_name
                ? `${getClipTypeLabel(props.clip.item_type)} · ${props.clip.source_app_name}`
                : getClipTypeLabel(props.clip.item_type)
              : (props.clip.source_app_name ?? "")}
          </Text>
        </If>
      </View>

      <View class="flex-1 overflow-hidden px-2.5 py-2">
        <If when={props.clip.item_type === "color"}>
          <View class="flex-1 flex-row items-center gap-3">
            <View
              testID={props.testID ? `${props.testID}-color-swatch` : undefined}
              class="size-14 shrink-0 rounded-(--radius) border border-border"
              style={{ backgroundColor: resolvedColorHex() }}
            />
            <View class="min-w-0 flex-1 gap-0.5">
              <Text class="font-mono text-sm font-semibold text-card-foreground select-none">
                {resolvedColorHex()}
              </Text>
              <If
                when={
                  props.clip.plain_text &&
                  props.clip.plain_text.trim().toLowerCase() !==
                    resolvedColorHex().toLowerCase()
                }
              >
                <Text
                  class="line-clamp-2 text-xs text-muted-foreground select-none"
                >
                  {props.clip.plain_text ?? ""}
                </Text>
              </If>
            </View>
          </View>
        </If>

        <If when={props.clip.item_type === "image"}>
          <View class="flex-1 gap-1.5 overflow-hidden">
            <View class="flex-1 items-center justify-center overflow-hidden rounded-(--radius-inset) bg-muted">
              <If
                when={imageDataUrl()}
                else={
                  <Text class="text-xs text-muted-foreground select-none">
                    {t("types.image")}
                  </Text>
                }
              >
                {(url) => (
                  <Image
                    testID={props.testID ? `${props.testID}-image` : undefined}
                    src={url()}
                    class="h-full w-full"
                    style={{ objectFit: "cover" }}
                  />
                )}
              </If>
            </View>
            <If when={imageResolution()}>
              {(res) => <Badge label={res()} variant="muted" />}
            </If>
          </View>
        </If>

        <If when={props.clip.item_type === "link"}>
          <View class="flex-1 justify-between gap-1.5 overflow-hidden">
            <If when={props.clip.metadata.domain}>
              {(domain) => (
                <View class="flex-row items-center gap-1.5">
                  <Image
                    src={LINK_ICON_SVG}
                    class="size-3.5 shrink-0 tint-primary"
                  />
                  <Text
                    class="line-clamp-1 flex-1 text-xs font-semibold text-primary select-none"
                  >
                    {domain()}
                  </Text>
                </View>
              )}
            </If>
            <Text
              class="line-clamp-3 text-xs leading-relaxed text-card-foreground select-none"
            >
              {props.clip.plain_text ?? props.clip.title}
            </Text>
          </View>
        </If>

        <If when={props.clip.item_type === "code"}>
          <View class="flex-1 gap-1.5 overflow-hidden">
            <If when={props.clip.metadata.language}>
              {(lang) => <Badge label={lang()} variant="default" />}
            </If>
            <View class="flex-1 overflow-hidden rounded-(--radius-inset) bg-muted p-2">
              <Text
                class="line-clamp-4 font-mono text-xs leading-snug text-card-foreground select-none"
              >
                {props.clip.plain_text ?? props.clip.title}
              </Text>
            </View>
          </View>
        </If>

        <If when={props.clip.item_type === "file"}>
          <View class="flex-1 justify-center gap-1 overflow-hidden">
            <Each of={visibleFileNames()} key="index">
              {(fileName) => (
                <View class="flex-row items-center gap-1.5 rounded-(--radius-inset) bg-muted px-2 py-1">
                  <Image
                    src={FILE_ICON_SVG}
                    class="size-3 shrink-0 tint-muted-foreground"
                  />
                  <Text
                    class="line-clamp-1 flex-1 text-xs text-card-foreground select-none"
                  >
                    {fileName()}
                  </Text>
                </View>
              )}
            </Each>
            <If when={overflowFileCount() > 0}>
              <Text class="px-1 text-xs font-medium text-muted-foreground select-none">
                {`+${overflowFileCount()}`}
              </Text>
            </If>
          </View>
        </If>

        <If
          when={
            props.clip.item_type === "text" ||
            props.clip.item_type === "rich_text"
          }
        >
          <View class="flex-1 overflow-hidden">
            <Text
              class="line-clamp-5 text-xs leading-relaxed text-card-foreground select-none"
            >
              {props.clip.plain_text ?? props.clip.title}
            </Text>
          </View>
        </If>
      </View>

      <View class="flex-row items-center justify-between gap-1.5 border-t border-border px-2.5 py-1.5">
        <Text
          class="line-clamp-1 min-w-0 flex-1 text-xs tabular-nums text-muted-foreground select-none"
        >
          {footerCountText()}
        </Text>

        <View class="flex-row items-center gap-1 shrink-0">
          <Button
            testID={props.testID ? `${props.testID}-pin-btn` : undefined}
            variant="ghost"
            size="icon"
            selected={props.clip.is_pinned}
            accessibilityLabel={
              props.clip.is_pinned ? t("card.unpin") : t("card.pin")
            }
            onPress={() => void togglePinClip(props.clip.id)}
            class="size-6 rounded-(--radius-inset) p-0"
          >
            <Image
              src={PIN_ICON_SVG}
              class="size-3.5"
              classList={{
                "tint-primary": props.clip.is_pinned,
                "tint-muted-foreground": !props.clip.is_pinned,
              }}
            />
          </Button>

          <Button
            testID={props.testID ? `${props.testID}-preview-btn` : undefined}
            variant="ghost"
            size="icon"
            accessibilityLabel={t("card.preview")}
            onPress={() => handlePreview()}
            class="size-6 rounded-(--radius-inset) p-0"
          >
            <Image src={EYE_ICON_SVG} class="size-3.5 tint-muted-foreground" />
          </Button>

          <If
            when={activePinboardId() !== "all"}
            else={
              <Button
                testID={props.testID ? `${props.testID}-delete-btn` : undefined}
                variant="ghost"
                size="icon"
                accessibilityLabel={t("card.delete")}
                onPress={() => handleDelete()}
                class="size-6 rounded-(--radius-inset) p-0 hover:bg-danger/15"
              >
                <Image
                  src={TRASH_ICON_SVG}
                  class="size-3.5 tint-muted-foreground"
                />
              </Button>
            }
          >
            <Button
              testID={
                props.testID ? `${props.testID}-remove-pinboard-btn` : undefined
              }
              variant="ghost"
              size="icon"
              accessibilityLabel={t("card.removeFromPinboard")}
              onPress={() =>
                void removeFromPinboard(props.clip.id, activePinboardId())
              }
              class="size-6 rounded-(--radius-inset) p-0 hover:bg-danger/15"
            >
              <Image
                src={REMOVE_PINBOARD_ICON_SVG}
                class="size-3.5 tint-muted-foreground"
              />
            </Button>
          </If>

          <If when={props.index < 9}>
            <Badge
              testID={props.testID ? `${props.testID}-shortcut` : undefined}
              variant="keycap"
              label={quickShortcutLabel(props.index)}
              class="h-6 self-center py-0"
            />
          </If>
        </View>
      </View>
    </View>
  );

  return (
    <ContextMenu
      popupClass="min-w-48 rounded-(--radius) border border-border bg-popover p-1 shadow-lg"
      trigger={cardSurface}
      onClose={() => {
        if (pendingRenameAfterMenuClose) {
          pendingRenameAfterMenuClose = false;
          if (menuCloseFallbackTimer !== undefined) {
            clearTimeout(menuCloseFallbackTimer);
            menuCloseFallbackTimer = undefined;
          }
          triggerStartRename();
        }
      }}
    >
      <MenuItem
        class={MENU_ITEM_CLASS}
        onSelect={() => handlePaste()}
      >
        <Text class="text-xs font-medium text-popover-foreground">
          {t("card.paste")}
        </Text>
      </MenuItem>

      <MenuItem
        class={MENU_ITEM_CLASS}
        onSelect={() => handlePaste(true)}
      >
        <Text class="text-xs font-medium text-popover-foreground">
          {t("card.pastePlain")}
        </Text>
      </MenuItem>

      <MenuItem
        class={MENU_ITEM_CLASS}
        onSelect={() => void copyClip(props.clip.id)}
      >
        <Text class="text-xs font-medium text-popover-foreground">
          {t("card.copy")}
        </Text>
      </MenuItem>

      <MenuSeparator class="my-1 h-px bg-border" />

      <MenuItem
        class={MENU_ITEM_CLASS}
        onSelect={() => handlePreview()}
      >
        <Text class="text-xs font-medium text-popover-foreground">
          {t("card.preview")}
        </Text>
      </MenuItem>

      <If when={props.onStartRename !== undefined}>
        <MenuItem
          class={MENU_ITEM_CLASS}
          onSelect={() => {
            pendingRenameAfterMenuClose = true;
            if (menuCloseFallbackTimer !== undefined) {
              clearTimeout(menuCloseFallbackTimer);
            }
            menuCloseFallbackTimer = setTimeout(() => {
              menuCloseFallbackTimer = undefined;
              if (pendingRenameAfterMenuClose) {
                pendingRenameAfterMenuClose = false;
                triggerStartRename();
              }
            }, 60);
          }}
        >
          <Text class="text-xs font-medium text-popover-foreground">
            {t("card.rename")}
          </Text>
        </MenuItem>
      </If>

      <MenuItem
        class={MENU_ITEM_CLASS}
        onSelect={() => void togglePinClip(props.clip.id)}
      >
        <Text class="text-xs font-medium text-popover-foreground">
          {props.clip.is_pinned ? t("card.unpin") : t("card.pin")}
        </Text>
      </MenuItem>

      <MenuItem
        class={MENU_ITEM_CLASS}
        onSelect={() => void pushToPasteStack(props.clip.id)}
      >
        <Text class="text-xs font-medium text-popover-foreground">
          {t("card.addToStack")}
        </Text>
      </MenuItem>

      <If when={activePinboardId() !== "all"}>
        <MenuItem
          class={MENU_ITEM_CLASS}
          onSelect={() =>
            void removeFromPinboard(props.clip.id, activePinboardId())
          }
        >
          <Text class="text-xs font-medium text-popover-foreground">
            {t("card.removeFromPinboard")}
          </Text>
        </MenuItem>
      </If>

      <If when={pinboards().length > 0}>
        <Submenu
          trigger={
            <MenuItem closeOnSelect={false} class={MENU_ITEM_CLASS}>
              <Text class="text-xs font-medium text-popover-foreground">
                {t("card.addToPinboard")}
              </Text>
              <Text class="text-xs text-muted-foreground">›</Text>
            </MenuItem>
          }
        >
          <Each of={pinboards()} key={(board) => board.id}>
            {(board) => (
              <MenuItem
                class={MENU_ITEM_CLASS}
                indicatorClass="group size-3 items-center justify-center"
                checked={props.clip.pinboard_ids.includes(board().id)}
                indicator={
                  <View
                    class="size-2 rounded-full opacity-0 group-checked:opacity-100"
                    style={{ backgroundColor: board().color }}
                  />
                }
                onSelect={() => {
                  const boardId = board().id;
                  if (props.clip.pinboard_ids.includes(boardId)) {
                    void removeFromPinboard(props.clip.id, boardId);
                  } else {
                    void assignToPinboard(props.clip.id, boardId);
                  }
                }}
              >
                <Text class="text-xs font-medium text-popover-foreground">
                  {board().name}
                </Text>
              </MenuItem>
            )}
          </Each>
        </Submenu>
      </If>

      <MenuSeparator class="my-1 h-px bg-border" />

      <MenuItem
        destructive
        class={MENU_ITEM_CLASS}
        onSelect={() => handleDelete()}
      >
        <Text class="text-xs font-medium text-danger">{t("card.delete")}</Text>
      </MenuItem>
    </ContextMenu>
  );
}
