import { Image, Text, View } from "nsh";
import { Button as BaseButton, Tab as BaseTab, Tabs as BaseTabs } from "nsh/base";

const ADD_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.25' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M5 12h14'/%3E%3Cpath d='M12 5v14'/%3E%3C/svg%3E";

/** One tab entry in {@link Tabs}. */
export interface TabItem {
  /** Stable domain identifier for this tab/pinboard. */
  id: string;
  /** Visible tab label. */
  label: string;
  /** Optional user-chosen Pinboard color swatch (data color). */
  color?: string;
  /** Optional item count displayed beside the label. */
  count?: number;
  /** Disables selecting or focusing this tab. */
  disabled?: boolean;
}

/** Props for {@link Tabs}. */
export interface TabsProps {
  /** Ordered list of tabs to render. */
  items: ReadonlyArray<TabItem>;
  /** Currently active tab identifier. */
  activeId: string;
  /** Invoked when a tab is selected by press or keyboard navigation. */
  onSelect: (id: string) => void;
  /** Optional handler to create a new Pinboard/tab. */
  onAdd?: () => void;
  /** Optional visible/accessible label for the add button. */
  addLabel?: string;
  /** Accessible name for the tab list (`"Pinboards"` by default). */
  accessibilityLabel?: string;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Additional layout classes applied to the outer strip container. */
  class?: string;
}

/**
 * Horizontal Pinboard tab strip wrapping `nsh/base` `Tabs` and `Tab` with a
 * spring-animated selection indicator and optional add button.
 */
export function Tabs(props: TabsProps) {
  return (
    <View
      testID={props.testID}
      class={
        props.class
          ? `flex-row items-center gap-1.5 ${props.class}`
          : "flex-row items-center gap-1.5"
      }
    >
      <BaseTabs
        orientation="horizontal"
        accessibilityLabel={props.accessibilityLabel ?? "Pinboards"}
        testID={props.testID ? `${props.testID}-list` : undefined}
        class="flex-row items-center gap-1 rounded-(--radius) bg-muted p-1"
        indicatorClass="inset-y-1 rounded-(--radius-inset) bg-background shadow-2xs"
      >
        <Each of={props.items} key={(item) => item.id}>
          {(item) => (
            <BaseTab
              testID={
                props.testID ? `${props.testID}-tab-${item().id}` : undefined
              }
              selected={props.activeId === item().id}
              disabled={item().disabled}
              onPress={() => props.onSelect(item().id)}
              class="group min-h-7 flex-row items-center gap-1.5 rounded-(--radius-inset) px-2.5 py-1 select-none transition duration-150 active:scale-[0.98] motion-reduce:active:scale-100 focus-visible:outline-2 focus-visible:outline-ring focus-visible:outline-offset-2 disabled:opacity-50"
            >
              <If when={item().color !== undefined}>
                <View
                  class="size-2 rounded-full"
                  style={{ backgroundColor: item().color }}
                />
              </If>

              <Text class="text-xs font-medium text-muted-foreground group-hover:text-foreground group-selected:text-foreground">
                {item().label}
              </Text>

              <If when={item().count !== undefined}>
                <Text class="text-xs tabular-nums text-muted-foreground group-selected:text-foreground/80">
                  {item().count}
                </Text>
              </If>
            </BaseTab>
          )}
        </Each>
      </BaseTabs>

      <If when={props.onAdd !== undefined}>
        <BaseButton
          accessibilityLabel={props.addLabel ?? "Add"}
          testID={props.testID ? `${props.testID}-add` : undefined}
          hitSlop={4}
          onPress={() => props.onAdd?.()}
          class="min-h-7 flex-row items-center gap-1 rounded-(--radius) border border-border bg-secondary px-2 py-1 select-none transition duration-150 hover:bg-accent active:scale-[0.97] motion-reduce:active:scale-100 focus-visible:outline-2 focus-visible:outline-ring focus-visible:outline-offset-2"
        >
          <Image src={ADD_ICON_SVG} class="size-3.5 tint-muted-foreground" />
          <If when={props.addLabel !== undefined}>
            <Text class="text-xs font-medium text-secondary-foreground">
              {props.addLabel}
            </Text>
          </If>
        </BaseButton>
      </If>
    </View>
  );
}
