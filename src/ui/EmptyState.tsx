import { Text, View } from "nsh";
import type { JSX } from "nsh";
import { Button } from "./Button";

/** Props for {@link EmptyState}. */
export interface EmptyStateProps {
  /** Primary empty-state heading. */
  title: string;
  /** Optional supporting explanation shown below the title. */
  description?: string;
  /** Optional call-to-action button label. */
  actionLabel?: string;
  /** Invoked when the optional action button is pressed. */
  onAction?: () => void;
  /** Optional centered icon element displayed above the heading. */
  icon?: JSX.Element;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Additional layout classes merged on the root container. */
  class?: string;
}

const EMPTY_STATE_CLASS =
  "flex-1 items-center justify-center gap-3 px-6 py-8 select-none";

/**
 * Centered empty-state placeholder for empty clip lists, search misses, or
 * unpopulated pinboards.
 */
export function EmptyState(props: EmptyStateProps) {
  return (
    <View
      testID={props.testID}
      class={
        props.class ? `${EMPTY_STATE_CLASS} ${props.class}` : EMPTY_STATE_CLASS
      }
    >
      <If when={props.icon !== undefined}>
        <View class="size-10 items-center justify-center rounded-full bg-muted">
          {props.icon}
        </View>
      </If>

      <View class="max-w-xs items-center gap-1">
        <Text class="text-center text-sm font-semibold text-foreground">
          {props.title}
        </Text>

        <If when={props.description !== undefined}>
          <Text class="text-center text-xs text-muted-foreground">
            {props.description}
          </Text>
        </If>
      </View>

      <If when={props.actionLabel !== undefined && props.onAction !== undefined}>
        <Button
          variant="secondary"
          size="sm"
          title={props.actionLabel}
          testID={props.testID ? `${props.testID}-action` : undefined}
          onPress={() => props.onAction?.()}
        />
      </If>
    </View>
  );
}
