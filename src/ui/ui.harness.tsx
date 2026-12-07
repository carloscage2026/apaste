import { Image, mount, platform, Scroll, signal, Text, token, View } from "nsh";
import { Window } from "nsh/desktop";
import {
  Badge,
  Button,
  Chip,
  Dialog,
  EmptyState,
  Input,
  Switch,
  Tabs,
} from "./index";
import type { TabItem } from "./index";

const SEARCH_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Ccircle cx='11' cy='11' r='8'/%3E%3Cpath d='m21 21-4.3-4.3'/%3E%3C/svg%3E";

const INFO_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Ccircle cx='12' cy='12' r='10'/%3E%3Cpath d='M12 16v-4'/%3E%3Cpath d='M12 8h.01'/%3E%3C/svg%3E";

function UiHarness() {
  const clickCount = signal(0);
  const secondaryCount = signal(0);
  const dangerCount = signal(0);
  const ghostSelected = signal(false);
  const activeFilter = signal("all");
  const plainPaste = signal(false);
  const activeTab = signal("history");
  const addTabCount = signal(0);
  const emptyActionCount = signal(0);
  const query = signal("");
  const submittedQuery = signal("");
  const dialogOpen = signal(false);

  const pinboards = (): ReadonlyArray<TabItem> => [
    { id: "history", label: "History", count: 12 },
    { id: "work", label: "Work", color: token("warning"), count: 4 },
    { id: "snippets", label: "Snippets", count: 2 },
  ];

  return (
    <Scroll class="flex-1 bg-surface" contentClass="gap-4 p-4">
      <View class="gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <Text class="text-sm font-semibold text-foreground">Buttons</Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <Button
            testID="btn-primary"
            variant="primary"
            size="md"
            title="Primary Action"
            onPress={() => clickCount.update((n) => n + 1)}
          />
          <Button
            testID="btn-secondary"
            variant="secondary"
            size="sm"
            onPress={() => secondaryCount.update((n) => n + 1)}
          >
            Secondary Action
          </Button>
          <Button
            testID="btn-ghost"
            variant="ghost"
            size="md"
            selected={ghostSelected()}
            onPress={() => ghostSelected.update((v) => !v)}
          >
            <Text>Toggle Ghost</Text>
          </Button>
          <Button
            testID="btn-danger"
            variant="danger"
            size="md"
            title="Delete Clip"
            onPress={() => dangerCount.update((n) => n + 1)}
          />
          <Button
            testID="btn-icon"
            variant="secondary"
            size="icon"
            accessibilityLabel="Inspect"
            onPress={() => clickCount.update((n) => n + 1)}
          >
            <Image src={INFO_ICON_SVG} class="size-4 tint-foreground" />
          </Button>
          <Button
            testID="btn-disabled"
            variant="primary"
            disabled
            title="Disabled Action"
            onPress={() => clickCount.update((n) => n + 1)}
          />
        </View>
        <View class="flex-row gap-4">
          <Text testID="btn-count" class="text-xs text-muted-foreground">
            {`Button count: ${clickCount()}`}
          </Text>
          <Text
            testID="btn-secondary-count"
            class="text-xs text-muted-foreground"
          >
            {`Secondary count: ${secondaryCount()}`}
          </Text>
          <Text testID="btn-danger-count" class="text-xs text-muted-foreground">
            {`Danger count: ${dangerCount()}`}
          </Text>
        </View>
      </View>

      <View class="gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <Text class="text-sm font-semibold text-foreground">
          Chips & Badges
        </Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <Chip
            testID="chip-all"
            label="All"
            selected={activeFilter() === "all"}
            count={12}
            onPress={() => activeFilter.set("all")}
          />
          <Chip
            testID="chip-links"
            label="Links"
            selected={activeFilter() === "links"}
            dotColor={token("primary")}
            count={4}
            onPress={() => activeFilter.set("links")}
          />
          <Chip
            testID="chip-disabled"
            label="Locked"
            disabled
            onPress={() => activeFilter.set("locked")}
          />
          <Badge testID="badge-default" label="Text" variant="default" />
          <Badge testID="badge-keycap" label="Ctrl+V" variant="keycap" />
          <Badge testID="badge-primary" label="Pinned" variant="primary" />
          <Badge testID="badge-muted" label="4 items" variant="muted" />
          <Badge testID="badge-danger" label="Blocked" variant="danger" />
        </View>
        <Text testID="chip-status" class="text-xs text-muted-foreground">
          {`Active filter: ${activeFilter()}`}
        </Text>
      </View>

      <View class="gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <Text class="text-sm font-semibold text-foreground">
          Switch & Tabs
        </Text>
        <View class="flex-row flex-wrap items-center justify-between gap-4">
          <Switch
            testID="switch-plain"
            label="Plain text paste"
            description="Strip formatting before pasting"
            checked={plainPaste()}
            onChange={(checked) => plainPaste.set(checked)}
          />
          <Switch
            testID="switch-disabled"
            label="Locked setting"
            checked={true}
            disabled
            onChange={() => {}}
          />
        </View>
        <Text testID="switch-status" class="text-xs text-muted-foreground">
          {plainPaste() ? "Plain paste: ON" : "Plain paste: OFF"}
        </Text>

        <Tabs
          testID="pinboard-tabs"
          items={pinboards()}
          activeId={activeTab()}
          onSelect={(id) => activeTab.set(id)}
          onAdd={() => addTabCount.update((n) => n + 1)}
          addLabel="New Pinboard"
        />
        <Text testID="tab-status" class="text-xs text-muted-foreground">
          {`Active tab: ${activeTab()} (added ${addTabCount()})`}
        </Text>
      </View>

      <View class="gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <Text class="text-sm font-semibold text-foreground">
          Input, Dialog & EmptyState
        </Text>
        <View class="flex-row items-end gap-3">
          <Input
            testID="search-input"
            label="Search"
            placeholder="Search clipboard..."
            value={query()}
            leadingIcon={
              <Image src={SEARCH_ICON_SVG} class="size-4 tint-muted-foreground" />
            }
            onChangeText={(text) => query.set(text)}
            onSubmit={({ text }) => submittedQuery.set(text)}
            class="flex-1"
          />
          <Button
            testID="btn-open-dialog"
            variant="secondary"
            size="md"
            title="Open Dialog"
            onPress={() => dialogOpen.set(true)}
          />
        </View>
        <Text testID="search-submitted" class="text-xs text-muted-foreground">
          {`Submitted: ${submittedQuery()}`}
        </Text>

        <EmptyState
          testID="empty-state"
          title="No clips yet"
          description="Copy text, links, or images to start building your history."
          actionLabel="Reload History"
          onAction={() => emptyActionCount.update((n) => n + 1)}
        />
        <Text testID="empty-status" class="text-xs text-muted-foreground">
          {`Empty actions: ${emptyActionCount()}`}
        </Text>
      </View>

      <Dialog
        testID="sample-dialog"
        open={dialogOpen()}
        title="Pinboard Settings"
        onClose={() => dialogOpen.set(false)}
      >
        <View class="gap-3">
          <Text class="text-sm text-popover-foreground">
            Customize pinboard tags and shortcut bindings.
          </Text>
        </View>
      </Dialog>
    </Scroll>
  );
}

mount(() =>
  platform.desktop ? (
    <Window
      id="main"
      title="aPaste UI Harness"
      defaultSize={{ width: 920, height: 720 }}
    >
      <UiHarness />
    </Window>
  ) : (
    <UiHarness />
  ),
);
