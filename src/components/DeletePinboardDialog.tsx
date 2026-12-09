import { effect, signal, Text, View } from "nsh";
import { t } from "nsh/i18n";
import type { Pinboard } from "../store";
import { deletePinboard } from "../store";
import { Button, Dialog } from "../ui";

/** Props for {@link DeletePinboardDialog}. */
export interface DeletePinboardDialogProps {
  /** Pinboard awaiting deletion confirmation, or `null` when closed. */
  board: Pinboard | null;
  /** Invoked when the dialog closes or after deletion completes. */
  onClose: () => void;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
}

/**
 * Confirmation dialog shown before deleting any Pinboard from the drawer.
 * Clarifies that clipboard history items are preserved.
 */
export function DeletePinboardDialog(props: DeletePinboardDialogProps) {
  const deleting = signal(false);

  effect(() => {
    if (props.board) {
      deleting.set(false);
    }
  });

  async function handleConfirm() {
    const board = props.board;
    if (!board || deleting()) {
      return;
    }
    deleting.set(true);
    try {
      await deletePinboard(board.id);
      props.onClose();
    } finally {
      deleting.set(false);
    }
  }

  return (
    <Dialog
      testID={props.testID ?? "delete-pinboard-dialog"}
      role="alertdialog"
      open={props.board !== null}
      title={t("drawer.deletePinboardTitle")}
      width={380}
      onClose={() => props.onClose()}
    >
      <View class="gap-4">
        <Text class="text-sm leading-relaxed text-popover-foreground">
          {t("drawer.deletePinboardConfirm", {
            name: props.board?.name ?? "",
          })}
        </Text>

        <View class="flex-row items-center justify-end gap-2 pt-1">
          <Button
            testID="delete-pinboard-cancel-btn"
            variant="secondary"
            size="md"
            title={t("preview.close")}
            disabled={deleting()}
            onPress={() => props.onClose()}
          />
          <Button
            testID="delete-pinboard-confirm-btn"
            variant="danger"
            size="md"
            title={t("drawer.deletePinboard")}
            disabled={deleting()}
            busy={deleting()}
            onPress={() => void handleConfirm()}
          />
        </View>
      </View>
    </Dialog>
  );
}
