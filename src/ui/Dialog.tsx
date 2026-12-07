import { Image, Text, View } from "nsh";
import type { JSX } from "nsh";
import { Button as BaseButton, Dialog as BaseDialog } from "nsh/base";

const CLOSE_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.25' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M18 6 6 18'/%3E%3Cpath d='m6 6 12 12'/%3E%3C/svg%3E";

/** Props for {@link Dialog}. */
export interface DialogProps {
  /** Controls whether the modal dialog is visible. */
  open: boolean;
  /** Called when the dialog is dismissed (close button, Escape, or backdrop press). */
  onClose: () => void;
  /** Optional header title and accessible dialog name. */
  title?: string;
  /** Optional width in points (`420` by default, clamped to `90%` of viewport). */
  width?: number;
  /** Optional maximum height in points. */
  maxHeight?: number;
  /** Accessibility role (`"dialog"` by default). */
  role?: "dialog" | "alertdialog";
  /** Dismisses when pressing Escape or system back (`true` by default). */
  closeOnEscape?: boolean;
  /** Dismisses when pressing the backdrop scrim (`true` by default). */
  closeOnBackdropPress?: boolean;
  /** Supporting message read by screen readers after the dialog title. */
  accessibilityDescription?: string;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Identifier for the backdrop layer in UI tests. */
  backdropTestID?: string;
  /** Additional classes applied to the dialog surface container. */
  class?: string;
  /** Dialog body content. */
  children?: JSX.Element;
}

const DIALOG_SURFACE_CLASS =
  "m-auto max-w-[90%] rounded-(--radius-panel) border border-border bg-popover p-4 shadow-xl";

/**
 * Modal dialog surface wrapping `nsh/base` `Dialog` with semantic backdrop,
 * elevated popover surface, and accessible close header.
 */
export function Dialog(props: DialogProps) {
  return (
    <BaseDialog
      open={props.open}
      animation="fade"
      role={props.role ?? "dialog"}
      accessibilityLabel={props.title}
      accessibilityDescription={props.accessibilityDescription}
      closeOnEscape={props.closeOnEscape ?? true}
      closeOnBackdropPress={props.closeOnBackdropPress ?? true}
      onOpenChange={({ open }) => {
        if (!open) {
          props.onClose();
        }
      }}
      testID={props.testID}
      backdropTestID={
        props.backdropTestID ??
        (props.testID ? `${props.testID}-backdrop` : undefined)
      }
      backdropClass="bg-foreground/20 dark:bg-background/75"
      class={
        props.class
          ? `${DIALOG_SURFACE_CLASS} ${props.class}`
          : DIALOG_SURFACE_CLASS
      }
      style={{
        width: props.width ?? 420,
        maxHeight: props.maxHeight,
      }}
    >
      <If when={props.title !== undefined}>
        <View class="mb-3 flex-row items-center justify-between gap-3 border-b border-border pb-2.5">
          <Text
            role="header"
            accessibilityLevel={2}
            class="flex-1 text-base font-semibold text-popover-foreground select-none"
          >
            {props.title}
          </Text>

          <BaseButton
            accessibilityLabel="Close"
            testID={props.testID ? `${props.testID}-close` : undefined}
            hitSlop={8}
            onPress={() => props.onClose()}
            class="size-7 items-center justify-center rounded-(--radius-inset) hover:bg-accent active:scale-95 motion-reduce:active:scale-100 focus-visible:outline-2 focus-visible:outline-ring"
          >
            <Image src={CLOSE_ICON_SVG} class="size-3.5 tint-muted-foreground" />
          </BaseButton>
        </View>
      </If>

      {props.children}
    </BaseDialog>
  );
}
