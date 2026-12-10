import { effect, signal, View } from "nsh";
import { t } from "nsh/i18n";
import type { Pinboard } from "../store";
import { createPinboard, updatePinboard } from "../store";
import { Button, Dialog, Input } from "../ui";

/** Preset Pinboard tag colors (user-chosen data colors, not UI chrome). */
const PINBOARD_PRESET_COLORS = [
  "#2563EB",
  "#0891B2",
  "#059669",
  "#D97706",
  "#EA580C",
  "#DC2626",
  "#E11D48",
  "#9333EA",
] as const;

/** Props for {@link PinboardDialog}. */
export interface PinboardDialogProps {
  /** Controls dialog visibility. */
  open: boolean;
  /** Optional existing Pinboard to edit; omit or pass `null` to create a new Pinboard. */
  board?: Pinboard | null;
  /** Invoked when the dialog closes without saving or after saving succeeds. */
  onClose: () => void;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
}

/**
 * Modal dialog for creating or editing a Pinboard's name and preset data color tag.
 */
export function PinboardDialog(props: PinboardDialogProps) {
  const name = signal("");
  const selectedColor = signal<string>(PINBOARD_PRESET_COLORS[0]);
  const saving = signal(false);

  effect(() => {
    if (props.open) {
      const target = props.board ?? null;
      name.set(target?.name ?? "");
      selectedColor.set(target?.color ?? PINBOARD_PRESET_COLORS[0]);
      saving.set(false);
    }
  });

  const isEditing = () => Boolean(props.board);

  async function handleSave() {
    const trimmed = name().trim();
    if (!trimmed || saving()) {
      return;
    }
    saving.set(true);
    try {
      const target = props.board ?? null;
      if (target) {
        await updatePinboard(target.id, {
          name: trimmed,
          color: selectedColor(),
        });
        props.onClose();
      } else {
        const created = await createPinboard(trimmed, selectedColor());
        if (created) {
          props.onClose();
        }
      }
    } finally {
      saving.set(false);
    }
  }

  return (
    <Dialog
      testID={props.testID ?? "pinboard-dialog"}
      open={props.open}
      title={
        isEditing()
          ? t("drawer.editPinboardTitle")
          : t("drawer.newPinboardTitle")
      }
      width={380}
      onClose={() => props.onClose()}
    >
      <View class="gap-4">
        <Input
          testID="pinboard-name-input"
          placeholder={t("drawer.newPinboardPlaceholder")}
          value={name()}
          autoFocus
          submitBehavior="submit"
          onChangeText={(text) => name.set(text)}
          onSubmit={() => void handleSave()}
        />

        <View class="flex-row flex-wrap items-center gap-2">
          <Each of={PINBOARD_PRESET_COLORS} key={(color) => color}>
            {(color, idx) => (
              <Button
                testID={`pinboard-color-${idx()}`}
                variant="ghost"
                size="icon"
                selected={selectedColor() === color()}
                accessibilityLabel={`${t("types.color")} ${color()}`}
                onPress={() => selectedColor.set(color())}
                class="size-8 rounded-full p-0.5 selected:outline-2 selected:outline-primary selected:outline-offset-1"
              >
                <View
                  class="size-6 rounded-full border border-border"
                  style={{ backgroundColor: color() }}
                />
              </Button>
            )}
          </Each>
        </View>

        <View class="flex-row items-center justify-end gap-2 pt-1">
          <Button
            testID="pinboard-cancel-btn"
            variant="secondary"
            size="md"
            title={t("preview.close")}
            onPress={() => props.onClose()}
          />
          <Button
            testID="pinboard-save-btn"
            variant="primary"
            size="md"
            title={
              isEditing() ? t("drawer.savePinboard") : t("drawer.addPinboard")
            }
            disabled={name().trim().length === 0 || saving()}
            busy={saving()}
            onPress={() => void handleSave()}
          />
        </View>
      </View>
    </Dialog>
  );
}
