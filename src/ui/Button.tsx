import { Text } from "nsh";
import type { Edges, JSX } from "nsh";
import { Button as BaseButton } from "nsh/base";

/** Visual style variant for {@link Button}. */
export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";

/** Size preset for {@link Button}. */
export type ButtonSize = "sm" | "md" | "icon";

/** Props for {@link Button}. */
export interface ButtonProps {
  /** Visual variant (`"secondary"` by default). */
  variant?: ButtonVariant;
  /** Size preset (`"md"` by default). */
  size?: ButtonSize;
  /** Disables interaction and applies dimmed styling. */
  disabled?: boolean;
  /** Marks the button as currently selected (e.g. active toggle or filter). */
  selected?: boolean;
  /** Marks an asynchronous action as in progress for assistive technology. */
  busy?: boolean;
  /** Indicates whether an associated popup or disclosure is expanded. */
  expanded?: boolean | null;
  /** Indicates that activating the button opens a popup or menu. */
  hasPopup?: boolean;
  /** Convenience text label rendered inside the button when `children` is omitted. */
  title?: string;
  /** Accessible name for screen readers (required for icon-only buttons). */
  accessibilityLabel?: string;
  /** Explains what activating the button does for screen readers. */
  accessibilityHint?: string;
  /** Extends the press hit area beyond the button's visual bounds. */
  hitSlop?: number | Partial<Edges>;
  /** Whether the button can receive keyboard focus (`true` by default). */
  focusable?: boolean;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Additional layout classes merged after base button styling. */
  class?: string;
  /** Invoked when the button is activated by pointer, touch, or keyboard. */
  onPress?: () => void;
  /** Invoked when a pointer/key press begins on the button. */
  onPressDown?: () => void;
  /** Invoked when a pointer/key press ends or cancels on the button. */
  onPressUp?: () => void;
  /** Custom content or text label. */
  children?: JSX.Element | string;
}

const BUTTON_BASE_CLASS =
  "group flex-row items-center justify-center select-none transition duration-150 active:scale-[0.97] motion-reduce:active:scale-100 focus-visible:outline-2 focus-visible:outline-ring focus-visible:outline-offset-2 disabled:opacity-50";

/**
 * Themed accessible button wrapping `nsh/base` `Button`.
 */
export function Button(props: ButtonProps) {
  const variant = () => props.variant ?? "secondary";
  const size = () => props.size ?? "md";

  const rootClass = () =>
    props.class ? `${BUTTON_BASE_CLASS} ${props.class}` : BUTTON_BASE_CLASS;

  return (
    <BaseButton
      testID={props.testID}
      disabled={props.disabled}
      selected={props.selected}
      busy={props.busy}
      expanded={props.expanded}
      hasPopup={props.hasPopup}
      accessibilityLabel={props.accessibilityLabel}
      accessibilityHint={props.accessibilityHint}
      hitSlop={props.hitSlop}
      focusable={props.focusable}
      onPress={props.onPress}
      onPressDown={props.onPressDown}
      onPressUp={props.onPressUp}
      class={rootClass()}
      classList={{
        "bg-primary text-primary-foreground hover:bg-primary/90 active:bg-primary/80 selected:bg-primary/90":
          variant() === "primary",
        "border border-border bg-secondary text-secondary-foreground hover:bg-accent hover:text-accent-foreground active:bg-accent/80 selected:bg-accent selected:text-accent-foreground":
          variant() === "secondary",
        "bg-transparent text-foreground hover:bg-accent hover:text-accent-foreground active:bg-accent/80 selected:bg-accent selected:text-accent-foreground":
          variant() === "ghost",
        "bg-danger text-destructive-foreground hover:bg-danger/90 active:bg-danger/80 selected:bg-danger/90":
          variant() === "danger",
        "min-h-6 gap-1.5 rounded-(--radius-inset) px-2.5 py-1": size() === "sm",
        "min-h-8 gap-2 rounded-(--radius) px-3.5 py-1.5": size() === "md",
        "size-8 rounded-(--radius) p-0": size() === "icon",
      }}
    >
      <If
        when={props.title !== undefined}
        else={
          <If
            when={
              typeof props.children === "string" ||
              typeof props.children === "number"
            }
            else={props.children}
          >
            <ButtonLabel variant={variant()} size={size()}>
              {props.children as string | number}
            </ButtonLabel>
          </If>
        }
      >
        <ButtonLabel variant={variant()} size={size()}>
          {props.title ?? ""}
        </ButtonLabel>
      </If>
    </BaseButton>
  );
}

function ButtonLabel(props: {
  variant: ButtonVariant;
  size: ButtonSize;
  children: string | number;
}) {
  return (
    <Text
      class="font-medium"
      classList={{
        "text-xs": props.size === "sm",
        "text-sm": props.size !== "sm",
        "text-primary-foreground": props.variant === "primary",
        "text-secondary-foreground group-selected:text-accent-foreground":
          props.variant === "secondary",
        "text-foreground group-selected:text-accent-foreground":
          props.variant === "ghost",
        "text-destructive-foreground": props.variant === "danger",
      }}
    >
      {props.children}
    </Text>
  );
}
