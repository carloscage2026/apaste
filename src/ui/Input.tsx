import { Image, Text, View } from "nsh";
import type { InputRef, JSX, KeyEvent, ReturnKeyType, SubmitBehavior } from "nsh";
import { Button as BaseButton, Input as BaseInput } from "nsh/base";

const CLEAR_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.25' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M18 6 6 18'/%3E%3Cpath d='m6 6 12 12'/%3E%3C/svg%3E";

/** Props for {@link Input}. */
export interface InputProps {
  /** Controlled text value. */
  value?: string;
  /** Uncontrolled initial text value. */
  defaultValue?: string;
  /** Placeholder text shown while the field is empty. */
  placeholder?: string;
  /** Optional field label rendered above the input box. */
  label?: string;
  /** Optional leading icon rendered before the text field. */
  leadingIcon?: JSX.Element;
  /** Visual height/density variant (`"md"` by default; `"sm"` for inline compact editing). */
  size?: "md" | "sm";
  /** Shows a clear button when `value` is non-empty (`true` by default). */
  clearable?: boolean;
  /** Disables editing and focus. */
  disabled?: boolean;
  /** Allows selecting and copying without editing. */
  readonly?: boolean;
  /** Masks entered characters for sensitive fields. */
  masked?: boolean;
  /** Allows multiple lines of input. */
  multiline?: boolean;
  /** Maximum Unicode code point length. */
  maxLength?: number;
  /** Automatically focuses the input when mounted. */
  autoFocus?: boolean;
  /** Selects existing text when the input receives focus. */
  selectTextOnFocus?: boolean;
  /** Label of the return key on mobile/virtual keyboards. */
  returnKeyType?: ReturnKeyType;
  /** Return key behavior (`"submit"`, `"blurAndSubmit"`, or `"newline"`). */
  submitBehavior?: SubmitBehavior;
  /** Accessible name for screen readers. */
  accessibilityLabel?: string;
  /** Accessible hint for screen readers. */
  accessibilityHint?: string;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Additional layout classes applied to the outer container. */
  class?: string;
  /** Ref receiving the underlying `InputRef`. */
  ref?: InputRef | ((node: InputRef) => void);
  /** Invoked with the new string value whenever the text changes. */
  onChangeText?: (text: string) => void;
  /** Invoked with `{ value }` matching `nsh/base` `Input`. */
  onChange?: (e: { value: string }) => void;
  /** Invoked when the user submits via the return key. */
  onSubmit?: (e: { text: string }) => void;
  /** Invoked after the clear button clears the field. */
  onClear?: () => void;
  /** Invoked when the input receives focus. */
  onFocus?: () => void;
  /** Invoked when the input loses focus. */
  onBlur?: () => void;
  /** Invoked on hardware keydown while focused. */
  onKeyDown?: (e: KeyEvent) => void;
}

/**
 * Themed text input wrapping `nsh/base` `Input` with optional label, leading icon,
 * and clear affordance.
 */
export function Input(props: InputProps) {
  let localRef: InputRef | undefined;

  const handleRef = (node: InputRef) => {
    localRef = node;
    if (typeof props.ref === "function") {
      props.ref(node);
    }
  };

  const showClear = () =>
    props.clearable !== false &&
    !props.disabled &&
    !props.readonly &&
    (props.value ?? "").length > 0;

  return (
    <View class={props.class ? `gap-1.5 ${props.class}` : "gap-1.5"}>
      <If when={props.label !== undefined}>
        <Text class="text-xs font-medium text-foreground select-none">
          {props.label}
        </Text>
      </If>

      <View
        testID={props.testID ? `${props.testID}-container` : undefined}
        class="min-w-0 flex-row items-center border border-input bg-surface-elevated transition-colors focus-within:border-ring focus-within:outline-2 focus-within:outline-ring/30"
        classList={{
          "min-h-9 gap-2 rounded-(--radius) px-3": props.size !== "sm",
          "min-h-6 gap-1 rounded-(--radius-inset) px-2": props.size === "sm",
          "opacity-50": Boolean(props.disabled),
        }}
      >
        <If when={props.leadingIcon !== undefined}>
          <View class="items-center justify-center">{props.leadingIcon}</View>
        </If>

        <BaseInput
          ref={handleRef}
          testID={props.testID}
          value={props.value}
          defaultValue={props.defaultValue}
          placeholder={props.placeholder}
          disabled={props.disabled}
          readonly={props.readonly}
          masked={props.masked}
          multiline={props.multiline}
          maxLength={props.maxLength}
          autoFocus={props.autoFocus}
          selectTextOnFocus={props.selectTextOnFocus}
          returnKeyType={props.returnKeyType}
          submitBehavior={props.submitBehavior}
          accessibilityLabel={
            props.accessibilityLabel ?? props.label ?? props.placeholder
          }
          accessibilityHint={props.accessibilityHint}
          onChange={({ value }) => {
            props.onChangeText?.(value);
            props.onChange?.({ value });
          }}
          onSubmit={props.onSubmit}
          onFocus={props.onFocus}
          onBlur={props.onBlur}
          onKeyDown={props.onKeyDown}
          class="min-w-0 flex-1 text-foreground placeholder:text-muted-foreground selection:bg-primary/25 caret-primary"
          classList={{
            "py-1.5 text-sm": props.size !== "sm",
            "py-0.5 text-xs": props.size === "sm",
          }}
        />

        <If when={showClear()}>
          <BaseButton
            accessibilityLabel="Clear"
            testID={props.testID ? `${props.testID}-clear` : undefined}
            hitSlop={6}
            onPress={() => {
              props.onChangeText?.("");
              props.onChange?.({ value: "" });
              props.onClear?.();
              localRef?.focus();
            }}
            class="size-5 items-center justify-center rounded-full bg-muted hover:bg-accent active:scale-95 motion-reduce:active:scale-100 focus-visible:outline-2 focus-visible:outline-ring"
          >
            <Image src={CLEAR_ICON_SVG} class="size-3 tint-muted-foreground" />
          </BaseButton>
        </If>
      </View>
    </View>
  );
}
