import { Text, View } from "nsh";

/** Semantic visual style for {@link Badge}. */
export type BadgeVariant = "default" | "keycap" | "primary" | "muted" | "danger";

/** Props for {@link Badge}. */
export interface BadgeProps {
  /** Text shown inside the badge. */
  label: string;
  /** Visual variant (`"default"` by default). */
  variant?: BadgeVariant;
  /** Identifier for UI tests (`id:<testID>`). */
  testID?: string;
  /** Additional layout classes applied to the badge container. */
  class?: string;
}

const BADGE_BASE_CLASS = "items-center justify-center select-none";

/**
 * Compact pill or keycap badge rendered purely with semantic theme tokens.
 */
export function Badge(props: BadgeProps) {
  const variant = () => props.variant ?? "default";
  const containerClass = () => {
    const hasExplicitSelf = Boolean(props.class && /\bself-/.test(props.class));
    const base = hasExplicitSelf
      ? BADGE_BASE_CLASS
      : `${BADGE_BASE_CLASS} self-start`;
    return props.class ? `${base} ${props.class}` : base;
  };

  return (
    <View
      testID={props.testID}
      class={containerClass()}
      classList={{
        "rounded-full border border-border bg-secondary px-2 py-0.5":
          variant() === "default",
        "rounded-(--radius-inset) border border-border bg-surface-elevated px-1.5 py-0.5 shadow-2xs":
          variant() === "keycap",
        "rounded-full bg-primary px-2 py-0.5": variant() === "primary",
        "rounded-full bg-muted px-2 py-0.5": variant() === "muted",
        "rounded-full bg-danger px-2 py-0.5": variant() === "danger",
      }}
    >
      <Text
        class="text-xs font-medium"
        classList={{
          "text-secondary-foreground": variant() === "default",
          "font-mono leading-none text-muted-foreground":
            variant() === "keycap",
          "text-primary-foreground": variant() === "primary",
          "text-muted-foreground": variant() === "muted",
          "text-destructive-foreground": variant() === "danger",
        }}
      >
        {props.label}
      </Text>
    </View>
  );
}
