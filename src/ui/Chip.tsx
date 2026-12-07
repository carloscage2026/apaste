import { Text, View } from "nsh";
import { Button as BaseButton } from "nsh/base";

/** Props for {@link Chip}. */
export interface ChipProps {
  /** Visible chip label. */
  label: string;
  /** Marks the chip as actively selected. */
  selected?: boolean;
  /** Optional user-chosen tag/pinboard color swatch (data color). */
  dotColor?: string;
  /** Optional item count displayed after the label. */
  count?: number;
  /** Disables interaction and applies dimmed styling. */
  disabled?: boolean;
  /** Accessible name override for screen readers. */
  accessibilityLabel?: string;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Additional layout classes merged after base chip styling. */
  class?: string;
  /** Invoked when the chip is activated. */
  onPress?: () => void;
}

const CHIP_BASE_CLASS =
  "group min-h-7 flex-row items-center gap-1.5 rounded-full border border-border bg-secondary px-3 py-1 select-none transition duration-150 hover:bg-accent active:scale-[0.97] motion-reduce:active:scale-100 focus-visible:outline-2 focus-visible:outline-ring focus-visible:outline-offset-2 selected:border-primary selected:bg-primary disabled:opacity-50";

/**
 * Selectable filter or tag chip wrapping `nsh/base` `Button`.
 */
export function Chip(props: ChipProps) {
  return (
    <BaseButton
      testID={props.testID}
      selected={Boolean(props.selected)}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel}
      onPress={props.onPress}
      class={props.class ? `${CHIP_BASE_CLASS} ${props.class}` : CHIP_BASE_CLASS}
    >
      <If when={props.dotColor !== undefined}>
        <View
          class="size-2 rounded-full"
          style={{ backgroundColor: props.dotColor }}
        />
      </If>

      <Text class="text-xs font-medium text-secondary-foreground group-selected:text-primary-foreground">
        {props.label}
      </Text>

      <If when={props.count !== undefined}>
        <Text class="text-xs tabular-nums text-muted-foreground group-selected:text-primary-foreground/80">
          {props.count}
        </Text>
      </If>
    </BaseButton>
  );
}
