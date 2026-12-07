import { Image, Scroll, Text, View } from "nsh";
import { t } from "nsh/i18n";
import {
  clearPasteStack,
  isPasteStackEnabled,
  pasteNextFromStack,
  pasteStackCount,
  pasteStackItems,
  removeFromPasteStack,
} from "../store";
import { Badge, Button } from "../ui";

const CLOSE_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.25' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M18 6 6 18'/%3E%3Cpath d='m6 6 12 12'/%3E%3C/svg%3E";

/** Props for {@link PasteStackBar}. */
export interface PasteStackBarProps {
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
}

/**
 * Compact horizontal FIFO queue bar displayed when Paste Stack capture mode is active
 * or when at least one clip remains queued in the stack.
 */
export function PasteStackBar(props: PasteStackBarProps) {
  return (
    <If when={isPasteStackEnabled() || pasteStackCount() > 0}>
      <View
        testID={props.testID ?? "paste-stack-bar"}
        class="flex-row items-center gap-2 rounded-(--radius) border border-border bg-surface-elevated px-2.5 py-1"
      >
        <View class="flex-row items-center gap-1.5 shrink-0">
          <Text class="text-xs font-semibold text-foreground select-none">
            {t("stack.title")}
          </Text>
          <Badge
            testID="stack-status-badge"
            label={isPasteStackEnabled() ? t("stack.active") : t("stack.inactive")}
            variant={isPasteStackEnabled() ? "primary" : "muted"}
          />
        </View>

        <If
          when={pasteStackItems().length > 0}
          else={
            <Text
              testID="stack-empty-label"
              class="flex-1 text-xs text-muted-foreground select-none"
            >
              {t("stack.empty")}
            </Text>
          }
        >
          <Scroll
            horizontal
            scrollbar={false}
            class="min-w-0 flex-1"
            contentClass="flex-row items-center gap-1.5"
          >
            <Each of={pasteStackItems()} key={(item) => item.id}>
              {(item, idx) => (
                <View
                  testID={`stack-chip-${idx()}`}
                  class="flex-row items-center gap-1 rounded-full border border-border bg-secondary py-0.5 pl-1.5 pr-1"
                >
                  <Badge
                    testID={`stack-chip-index-${idx()}`}
                    label={String(idx() + 1)}
                    variant="keycap"
                  />
                  <Text
                    class="line-clamp-1 max-w-36 text-xs font-medium text-secondary-foreground select-none"
                  >
                    {item().title}
                  </Text>
                  <Button
                    testID={`stack-chip-remove-${idx()}`}
                    variant="ghost"
                    size="icon"
                    accessibilityLabel={`${t("card.delete")} ${item().title}`}
                    onPress={() => void removeFromPasteStack(item().id)}
                    class="size-4 rounded-full p-0"
                  >
                    <Image
                      src={CLOSE_ICON_SVG}
                      class="size-2.5 tint-muted-foreground"
                    />
                  </Button>
                </View>
              )}
            </Each>
          </Scroll>
        </If>

        <View class="flex-row items-center gap-1.5 shrink-0">
          <Button
            testID="stack-paste-next-btn"
            variant="primary"
            size="sm"
            title={t("stack.pasteNext")}
            disabled={pasteStackCount() === 0}
            onPress={() => void pasteNextFromStack()}
          />
          <Button
            testID="stack-clear-btn"
            variant="secondary"
            size="sm"
            title={t("stack.clear")}
            disabled={pasteStackCount() === 0}
            onPress={() => void clearPasteStack()}
          />
        </View>
      </View>
    </If>
  );
}
