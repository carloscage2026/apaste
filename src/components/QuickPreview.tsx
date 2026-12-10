import { cleanup, effect, Image, locale, Scroll, Text, View } from "nsh";
import { t } from "nsh/i18n";
import {
  closePreview,
  getMediaDataUrl,
  isPreviewOpen,
  loadMediaDataUrl,
  pasteClip,
  previewClip,
  pushToPasteStack,
  startRenameClip,
} from "../store";
import { Badge, Button, Dialog } from "../ui";
import {
  formatAbsoluteTime,
  formatByteSize,
  getClipTypeLabel,
} from "./clipFormatters";

/** Props for {@link QuickPreview}. */
export interface QuickPreviewProps {
  /** Optional handler to close preview and start inline renaming for the previewed clip. */
  onStartRenameClip?: (clipId: string) => void;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
}

/**
 * Modal Quick Preview displaying the full content, metadata, and direct paste/stack
 * actions for the currently previewed {@link ClipItem}.
 */
export function QuickPreview(props: QuickPreviewProps) {
  let renameDelayTimer: ReturnType<typeof setTimeout> | undefined;
  cleanup(() => {
    if (renameDelayTimer !== undefined) {
      clearTimeout(renameDelayTimer);
      renameDelayTimer = undefined;
    }
  });

  const fullMediaPath = () => {
    const clip = previewClip();
    if (!clip) {
      return null;
    }
    return clip.blob_path ?? clip.thumb_path;
  };

  effect(() => {
    const clip = previewClip();
    const relPath = clip?.blob_path ?? clip?.thumb_path;
    if (clip?.item_type === "image" && relPath && !getMediaDataUrl(relPath)) {
      void loadMediaDataUrl(relPath);
    }
  });

  return (
    <Dialog
      testID={props.testID ?? "quick-preview-dialog"}
      open={isPreviewOpen()}
      title={previewClip()?.custom_title ?? previewClip()?.title ?? t("preview.title")}
      width={640}
      maxHeight={540}
      onClose={() => closePreview()}
    >
      <If when={previewClip()}>
        {(clip) => (
          <View class="gap-3">
            <View class="flex-row flex-wrap items-center gap-3 rounded-(--radius) border border-border bg-surface-elevated px-3 py-2">
              <Badge
                testID="preview-type-badge"
                label={getClipTypeLabel(clip().item_type)}
                variant="default"
              />

              <If when={clip().source_app_name}>
                {(appName) => (
                  <Text class="text-xs text-muted-foreground">
                    {`${t("preview.sourceApp")}: ${appName()}`}
                  </Text>
                )}
              </If>

              <Text class="text-xs text-muted-foreground">
                {`${t("preview.createdAt")}: ${formatAbsoluteTime(clip().created_at, locale())}`}
              </Text>

              <If when={clip().metadata.byte_size !== null}>
                <Text class="text-xs tabular-nums text-muted-foreground">
                  {`${t("preview.size")}: ${formatByteSize(clip().metadata.byte_size)}`}
                </Text>
              </If>
            </View>

            <View class="overflow-hidden rounded-(--radius) border border-border bg-background">
              <If when={clip().item_type === "image"}>
                <View class="items-center justify-center gap-2 p-3">
                  <If
                    when={getMediaDataUrl(fullMediaPath())}
                    else={
                      <View class="h-52 w-full items-center justify-center rounded-(--radius-inset) bg-muted">
                        <Text class="text-xs text-muted-foreground">
                          {t("types.image")}
                        </Text>
                      </View>
                    }
                  >
                    {(url) => (
                      <Image
                        testID="preview-full-image"
                        src={url()}
                        class="h-64 w-full"
                        style={{ objectFit: "contain" }}
                      />
                    )}
                  </If>
                  <If
                    when={
                      clip().metadata.width != null &&
                      clip().metadata.height != null
                    }
                  >
                    <Badge
                      label={`${clip().metadata.width} × ${clip().metadata.height}`}
                      variant="muted"
                    />
                  </If>
                </View>
              </If>

              <If when={clip().item_type === "color"}>
                <View class="flex-row items-center gap-4 p-4">
                  <View
                    testID="preview-color-swatch"
                    class="size-20 rounded-(--radius) border border-border"
                    style={{
                      backgroundColor:
                        clip().metadata.color_hex ??
                        clip().plain_text ??
                        clip().title,
                    }}
                  />
                  <View class="gap-1">
                    <Text class="font-mono text-lg font-semibold text-foreground">
                      {clip().metadata.color_hex ??
                        clip().plain_text ??
                        clip().title}
                    </Text>
                    <If when={clip().plain_text}>
                      {(raw) => (
                        <Text class="text-xs text-muted-foreground">{raw()}</Text>
                      )}
                    </If>
                  </View>
                </View>
              </If>

              <If when={clip().item_type === "file"}>
                <Scroll class="max-h-64 p-3" contentClass="gap-1.5">
                  <Each of={clip().metadata.file_paths ?? []} key="index">
                    {(filePath) => (
                      <View class="rounded-(--radius-inset) bg-muted px-2.5 py-1.5">
                        <Text class="font-mono text-xs text-foreground">
                          {filePath()}
                        </Text>
                      </View>
                    )}
                  </Each>
                </Scroll>
              </If>

              <If when={clip().item_type === "code"}>
                <Scroll class="max-h-72 p-3" contentClass="gap-2">
                  <If when={clip().metadata.language}>
                    {(lang) => <Badge label={lang()} variant="default" />}
                  </If>
                  <View selectable>
                    <Text class="font-mono text-xs leading-relaxed text-foreground">
                      {clip().plain_text ?? clip().title}
                    </Text>
                  </View>
                </Scroll>
              </If>

              <If
                when={
                  clip().item_type === "text" ||
                  clip().item_type === "link" ||
                  clip().item_type === "rich_text"
                }
              >
                <Scroll class="max-h-72 p-3" contentClass="gap-2">
                  <If
                    when={
                      clip().item_type === "link" && clip().metadata.domain
                    }
                  >
                    {(domain) => (
                      <Text class="text-xs font-semibold text-primary">
                        {domain()}
                      </Text>
                    )}
                  </If>
                  <View selectable>
                    <Text class="text-sm leading-relaxed text-foreground">
                      {clip().plain_text ?? clip().title}
                    </Text>
                  </View>
                </Scroll>
              </If>
            </View>

            <View class="flex-row flex-wrap items-center justify-between gap-2 border-t border-border pt-2">
              <View class="flex-row items-center gap-2">
                <Button
                  testID="preview-add-stack-btn"
                  variant="secondary"
                  size="sm"
                  title={t("card.addToStack")}
                  onPress={() => void pushToPasteStack(clip().id)}
                />
                <Button
                  testID="preview-rename-btn"
                  variant="secondary"
                  size="sm"
                  title={t("card.rename")}
                  onPress={() => {
                    const id = clip().id;
                    closePreview();
                    if (renameDelayTimer !== undefined) {
                      clearTimeout(renameDelayTimer);
                    }
                    renameDelayTimer = setTimeout(() => {
                      renameDelayTimer = undefined;
                      startRenameClip(id);
                      props.onStartRenameClip?.(id);
                    }, 40);
                  }}
                />
              </View>

              <View class="flex-row items-center gap-2">
                <Button
                  testID="preview-close-btn"
                  variant="ghost"
                  size="sm"
                  title={t("preview.close")}
                  onPress={() => closePreview()}
                />
                <Button
                  testID="preview-paste-plain-btn"
                  variant="secondary"
                  size="sm"
                  title={t("card.pastePlain")}
                  onPress={() =>
                    void pasteClip(clip().id, { plainTextOnly: true })
                  }
                />
                <Button
                  testID="preview-paste-btn"
                  variant="primary"
                  size="sm"
                  title={t("preview.pasteNow")}
                  onPress={() => void pasteClip(clip().id)}
                />
              </View>
            </View>
          </View>
        )}
      </If>
    </Dialog>
  );
}
