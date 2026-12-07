import { Text, View } from "nsh";
import { Switch as BaseSwitch } from "nsh/base";

/** Props for {@link Switch}. */
export interface SwitchProps {
  /** Primary setting label. */
  label: string;
  /** Optional supporting description shown below the label. */
  description?: string;
  /** Controlled on/off state. */
  checked: boolean;
  /** Disables toggling and dims the control. */
  disabled?: boolean;
  /** Accessible name override for screen readers. */
  accessibilityLabel?: string;
  /** Explains the effect of toggling for screen readers. */
  accessibilityHint?: string;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Additional layout classes applied to the switch row. */
  class?: string;
  /** Invoked with the requested next checked state. */
  onChange: (checked: boolean) => void;
}

const SWITCH_BASE_CLASS =
  "group flex-row items-center gap-3 select-none focus-visible:outline-2 focus-visible:outline-ring focus-visible:outline-offset-2 disabled:opacity-50";

/**
 * Accessible labeled toggle switch wrapping `nsh/base` `Switch`.
 */
export function Switch(props: SwitchProps) {
  return (
    <BaseSwitch
      testID={props.testID}
      checked={props.checked}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      accessibilityHint={props.accessibilityHint}
      accessibilityDescription={props.description}
      hitSlop={{ top: 4, bottom: 4 }}
      onChange={({ checked }) => props.onChange(checked)}
      class={props.class ? `${SWITCH_BASE_CLASS} ${props.class}` : SWITCH_BASE_CLASS}
      trackClass="w-10 rounded-full bg-muted p-0.5 transition-colors checked:bg-primary disabled:bg-muted"
      thumbClass="size-4 rounded-full bg-background shadow-sm transition-transform origin-left active:scale-x-125 motion-reduce:active:scale-100 checked:bg-primary-foreground checked:translate-x-5 checked:origin-right"
    >
      <View class="gap-0.5">
        <Text class="text-sm font-medium text-foreground">{props.label}</Text>
        <If when={props.description !== undefined}>
          <Text class="text-xs text-muted-foreground">{props.description}</Text>
        </If>
      </View>
    </BaseSwitch>
  );
}
