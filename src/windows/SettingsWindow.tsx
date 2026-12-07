import {
  appInfo,
  effect,
  Image,
  Scroll,
  setColorScheme,
  signal,
  Text,
  View,
} from "nsh";
import type { JSX } from "nsh";
import { Application, Window } from "nsh/desktop";
import { t } from "nsh/i18n";
import {
  addIgnoredApp,
  appSettings,
  clearError,
  clearHistory,
  closeSettings,
  createPinboard,
  deletePinboard,
  errorMessage,
  ignoredApps,
  isSettingsOpen,
  permissionStatus,
  pinboards,
  refreshPermissionStatus,
  removeIgnoredApp,
  requestAccessibilityPermission,
  statusMessage,
  updatePinboard,
  updateSettings,
  updateState,
} from "../store";
import type { Pinboard, ThemePreference, UpdateChannel } from "../store";
import {
  applyUpdateNow,
  applyUpdateOnQuit,
  checkAppUpdate,
  downloadAppUpdate,
  openReleasePage,
} from "../services/updater";
import {
  Badge,
  Button,
  Chip,
  EmptyState,
  Input,
  Switch,
  Tabs,
} from "../ui";
import type { TabItem } from "../ui";

/** Supported tab identifiers in the Settings window. */
export type SettingsTabId = "general" | "privacy" | "pinboards" | "updates";

/** Props for {@link SettingsContent}. */
export interface SettingsContentProps {
  /** Initial active tab (`"general"` by default). */
  initialTab?: SettingsTabId;
  /** Additional classes applied to the outer container. */
  class?: string;
}

const CHECK_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.25' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M20 6 9 17l-5-5'/%3E%3C/svg%3E";

// User-selectable Pinboard tag swatches (data colors, not UI chrome).
const PINBOARD_SWATCHES = [
  "#3B82F6",
  "#10B981",
  "#F59E0B",
  "#EF4444",
  "#8B5CF6",
  "#EC4899",
] as const;

const SETTINGS_TABS: ReadonlyArray<{
  id: SettingsTabId;
  labelKey:
    | "settings.tabs.general"
    | "settings.tabs.privacy"
    | "settings.tabs.pinboards"
    | "settings.tabs.updates";
}> = [
  { id: "general", labelKey: "settings.tabs.general" },
  { id: "privacy", labelKey: "settings.tabs.privacy" },
  { id: "pinboards", labelKey: "settings.tabs.pinboards" },
  { id: "updates", labelKey: "settings.tabs.updates" },
];

const THEME_OPTIONS: ReadonlyArray<{
  value: ThemePreference;
  labelKey: "settings.themeSystem" | "settings.themeLight" | "settings.themeDark";
  testID: string;
}> = [
  {
    value: "system",
    labelKey: "settings.themeSystem",
    testID: "settings-theme-system",
  },
  {
    value: "light",
    labelKey: "settings.themeLight",
    testID: "settings-theme-light",
  },
  {
    value: "dark",
    labelKey: "settings.themeDark",
    testID: "settings-theme-dark",
  },
];

const CHANNEL_OPTIONS: ReadonlyArray<{
  value: UpdateChannel;
  labelKey: "settings.channelStable" | "settings.channelBeta";
  testID: string;
}> = [
  {
    value: "stable",
    labelKey: "settings.channelStable",
    testID: "settings-channel-stable",
  },
  {
    value: "beta",
    labelKey: "settings.channelBeta",
    testID: "settings-channel-beta",
  },
];

function SettingsSection(props: {
  title?: string;
  testID?: string;
  children?: JSX.Element;
}) {
  return (
    <View
      testID={props.testID}
      class="gap-3 rounded-(--radius) border border-border bg-surface-elevated p-4"
    >
      <If when={props.title !== undefined}>
        <Text class="text-sm font-semibold text-foreground select-none">
          {props.title}
        </Text>
      </If>
      {props.children}
    </View>
  );
}

function SettingInputField(props: {
  testID: string;
  saveTestID: string;
  label: string;
  value: string;
  savedValue: string;
  placeholder?: string;
  onChangeText: (text: string) => void;
  onSave: () => void;
}) {
  const isDirty = () => props.value.trim() !== props.savedValue;

  return (
    <View class="flex-1 flex-row items-end gap-2">
      <Input
        testID={props.testID}
        label={props.label}
        value={props.value}
        placeholder={props.placeholder}
        clearable={false}
        onChangeText={props.onChangeText}
        onSubmit={() => props.onSave()}
        class="flex-1"
      />
      <Button
        testID={props.saveTestID}
        variant={isDirty() ? "primary" : "secondary"}
        size="icon"
        accessibilityLabel={props.label}
        onPress={() => props.onSave()}
        class="size-9"
      >
        <Image
          src={CHECK_ICON_SVG}
          class={
            isDirty()
              ? "size-4 tint-primary-foreground"
              : "size-4 tint-foreground"
          }
        />
      </Button>
    </View>
  );
}

function GeneralSettingsTab(props: {
  hotkeyInput: () => string;
  onHotkeyChange: (value: string) => void;
  onSaveHotkey: () => void;
  stackHotkeyInput: () => string;
  onStackHotkeyChange: (value: string) => void;
  onSaveStackHotkey: () => void;
  launchAtLoginChecked: () => boolean;
  onToggleLaunchAtLogin: (enabled: boolean) => void;
  onSelectTheme: (theme: ThemePreference) => void;
}) {
  return (
    <View class="gap-4" testID="settings-panel-general">
      <SettingsSection testID="settings-shortcuts-section">
        <View class="flex-row gap-3">
          <SettingInputField
            testID="settings-hotkey-input"
            saveTestID="settings-hotkey-save"
            label={t("settings.hotkey")}
            value={props.hotkeyInput()}
            savedValue={appSettings().hotkey}
            onChangeText={props.onHotkeyChange}
            onSave={props.onSaveHotkey}
          />
          <SettingInputField
            testID="settings-stack-hotkey-input"
            saveTestID="settings-stack-hotkey-save"
            label={t("settings.stackHotkey")}
            value={props.stackHotkeyInput()}
            savedValue={appSettings().stack_hotkey}
            onChangeText={props.onStackHotkeyChange}
            onSave={props.onSaveStackHotkey}
          />
        </View>
      </SettingsSection>

      <SettingsSection testID="settings-behavior-section">
        <Switch
          testID="settings-direct-paste"
          label={t("settings.directPaste")}
          description={t("settings.directPasteDesc")}
          checked={appSettings().direct_paste}
          onChange={(checked) => void updateSettings({ direct_paste: checked })}
        />

        <View
          testID="settings-accessibility-card"
          class="flex-row items-center justify-between gap-3 rounded-(--radius-inset) border border-border bg-background px-3 py-2.5"
        >
          <View class="flex-row items-center gap-2">
            <Text class="text-xs font-medium text-foreground select-none">
              {t("settings.accessibilityStatus")}
            </Text>
            <Badge
              testID="settings-accessibility-badge"
              variant={
                permissionStatus().accessibility_granted ? "primary" : "danger"
              }
              label={
                permissionStatus().accessibility_granted
                  ? t("settings.accessibilityGranted")
                  : t("settings.accessibilityMissing")
              }
            />
          </View>

          <If when={!permissionStatus().accessibility_granted}>
            <Button
              testID="settings-accessibility-request"
              variant="secondary"
              size="sm"
              title={t("settings.accessibilityRequest")}
              onPress={() => void requestAccessibilityPermission()}
            />
          </If>
        </View>

        <View class="h-px bg-border" />

        <Switch
          testID="settings-plain-text"
          label={t("settings.plainTextDefault")}
          checked={appSettings().plain_text_default}
          onChange={(checked) =>
            void updateSettings({ plain_text_default: checked })
          }
        />

        <View class="h-px bg-border" />

        <Switch
          testID="settings-launch-at-login"
          label={t("settings.launchAtLogin")}
          checked={props.launchAtLoginChecked()}
          onChange={(checked) => props.onToggleLaunchAtLogin(checked)}
        />
      </SettingsSection>

      <SettingsSection testID="settings-appearance-section">
        <Text class="text-xs font-medium text-foreground select-none">
          {t("settings.theme")}
        </Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <Each of={THEME_OPTIONS} key={(opt) => opt.value}>
            {(opt) => (
              <Chip
                testID={opt().testID}
                label={t(opt().labelKey)}
                selected={appSettings().theme === opt().value}
                onPress={() => props.onSelectTheme(opt().value)}
              />
            )}
          </Each>
        </View>
      </SettingsSection>
    </View>
  );
}

function PrivacySettingsTab(props: {
  retentionDaysInput: () => string;
  onRetentionDaysChange: (value: string) => void;
  onSaveRetentionDays: () => void;
  maxItemsInput: () => string;
  onMaxItemsChange: (value: string) => void;
  onSaveMaxItems: () => void;
  newAppId: () => string;
  onNewAppIdChange: (value: string) => void;
  newAppName: () => string;
  onNewAppNameChange: (value: string) => void;
  onAddIgnoredApp: () => void;
}) {
  return (
    <View class="gap-4" testID="settings-panel-privacy">
      <SettingsSection testID="settings-retention-section">
        <View class="flex-row gap-3">
          <SettingInputField
            testID="settings-retention-days-input"
            saveTestID="settings-retention-days-save"
            label={t("settings.retentionDays")}
            value={props.retentionDaysInput()}
            savedValue={String(appSettings().retention_days)}
            onChangeText={props.onRetentionDaysChange}
            onSave={props.onSaveRetentionDays}
          />
          <SettingInputField
            testID="settings-max-items-input"
            saveTestID="settings-max-items-save"
            label={t("settings.maxItems")}
            value={props.maxItemsInput()}
            savedValue={String(appSettings().max_items)}
            onChangeText={props.onMaxItemsChange}
            onSave={props.onSaveMaxItems}
          />
        </View>

        <View class="h-px bg-border" />

        <View class="flex-row items-center justify-between gap-3">
          <Text class="flex-1 text-xs text-muted-foreground">
            {t("settings.clearHistoryConfirm")}
          </Text>
          <Button
            testID="settings-clear-history"
            variant="danger"
            size="sm"
            title={t("settings.clearHistory")}
            onPress={() => void clearHistory(true)}
          />
        </View>

        <If when={statusMessage() !== null}>
          <Text
            testID="settings-privacy-status"
            class="text-xs font-medium text-primary"
          >
            {statusMessage()}
          </Text>
        </If>
      </SettingsSection>

      <SettingsSection testID="settings-ignored-apps-section">
        <View class="flex-row items-center justify-between gap-2">
          <Text class="text-sm font-semibold text-foreground select-none">
            {t("settings.ignoredApps")}
          </Text>
          <Badge
            testID="ignored-apps-count"
            variant="muted"
            label={String(ignoredApps().length)}
          />
        </View>

        <View class="flex-row items-end gap-2">
          <Input
            testID="ignored-app-id-input"
            label={t("settings.addAppId")}
            placeholder={t("settings.addAppId")}
            value={props.newAppId()}
            onChangeText={props.onNewAppIdChange}
            class="flex-1"
          />
          <Input
            testID="ignored-app-name-input"
            label={t("settings.addAppName")}
            placeholder={t("settings.addAppName")}
            value={props.newAppName()}
            onChangeText={props.onNewAppNameChange}
            onSubmit={() => props.onAddIgnoredApp()}
            class="flex-1"
          />
          <Button
            testID="ignored-app-add-btn"
            variant="primary"
            size="md"
            title={t("settings.addApp")}
            disabled={props.newAppId().trim().length === 0}
            onPress={() => props.onAddIgnoredApp()}
            class="min-h-9"
          />
        </View>

        <If
          when={ignoredApps().length > 0}
          else={
            <EmptyState
              testID="ignored-apps-empty"
              title={t("settings.ignoredApps")}
              description={t("settings.addAppId")}
              class="py-4"
            />
          }
        >
          <View class="gap-2" testID="ignored-apps-list">
            <Each of={ignoredApps()} key={(app) => app.app_id}>
              {(app) => (
                <View
                  testID={`ignored-app-row-${app().app_id}`}
                  class="flex-row items-center justify-between gap-3 rounded-(--radius-inset) border border-border bg-background px-3 py-2"
                >
                  <View class="flex-1 gap-0.5">
                    <Text class="text-sm font-medium text-foreground">
                      {app().app_name}
                    </Text>
                    <Text class="font-mono text-xs text-muted-foreground">
                      {app().app_id}
                    </Text>
                  </View>
                  <Button
                    testID={`ignored-app-remove-${app().app_id}`}
                    variant="ghost"
                    size="sm"
                    title={t("common.delete")}
                    accessibilityLabel={`${t("common.delete")} ${app().app_name}`}
                    onPress={() => void removeIgnoredApp(app().app_id)}
                  />
                </View>
              )}
            </Each>
          </View>
        </If>
      </SettingsSection>
    </View>
  );
}

function PinboardsSettingsTab(props: {
  newPinboardName: () => string;
  onNewPinboardNameChange: (value: string) => void;
  selectedColor: () => string;
  onSelectColor: (color: string) => void;
  onCreatePinboard: () => void;
  editingPinboardId: () => string | null;
  editingPinboardName: () => string;
  onEditingPinboardNameChange: (value: string) => void;
  onStartEdit: (board: Pinboard) => void;
  onSaveRename: (id: string) => void;
  onCancelEdit: () => void;
}) {
  return (
    <View class="gap-4" testID="settings-panel-pinboards">
      <SettingsSection
        title={t("drawer.newPinboardTitle")}
        testID="settings-pinboard-create-section"
      >
        <View class="flex-row items-center gap-2">
          <Input
            testID="pinboard-create-input"
            placeholder={t("drawer.newPinboardPlaceholder")}
            value={props.newPinboardName()}
            onChangeText={props.onNewPinboardNameChange}
            onSubmit={() => props.onCreatePinboard()}
            class="flex-1"
          />
          <Button
            testID="pinboard-create-btn"
            variant="primary"
            size="md"
            title={t("drawer.addPinboard")}
            disabled={props.newPinboardName().trim().length === 0}
            onPress={() => props.onCreatePinboard()}
            class="min-h-9"
          />
        </View>

        <View class="flex-row items-center gap-2">
          <Each of={PINBOARD_SWATCHES} key={(color) => color}>
            {(color, index) => (
              <Button
                testID={`pinboard-color-${index()}`}
                variant="ghost"
                size="icon"
                selected={props.selectedColor() === color()}
                accessibilityLabel={color()}
                onPress={() => props.onSelectColor(color())}
                class="size-7 rounded-full border border-border p-0 selected:border-primary"
              >
                <View
                  class="size-4 rounded-full"
                  style={{ backgroundColor: color() }}
                />
              </Button>
            )}
          </Each>
        </View>
      </SettingsSection>

      <SettingsSection testID="settings-pinboard-list-section">
        <View class="flex-row items-center justify-between gap-2">
          <Text class="text-sm font-semibold text-foreground select-none">
            {t("settings.tabs.pinboards")}
          </Text>
          <Badge
            testID="pinboards-count"
            variant="muted"
            label={String(pinboards().length)}
          />
        </View>

        <If
          when={pinboards().length > 0}
          else={
            <EmptyState
              testID="pinboards-empty"
              title={t("settings.tabs.pinboards")}
              description={t("drawer.newPinboardTitle")}
              class="py-4"
            />
          }
        >
          <View class="gap-2" testID="pinboards-list">
            <Each of={pinboards()} key={(board) => board.id}>
              {(board) => (
                <View
                  testID={`pinboard-row-${board().id}`}
                  class="flex-row items-center gap-3 rounded-(--radius-inset) border border-border bg-background px-3 py-2"
                >
                  <View
                    class="size-3 rounded-full"
                    style={{ backgroundColor: board().color }}
                  />

                  <If
                    when={props.editingPinboardId() === board().id}
                    else={
                      <View class="flex-1 flex-row items-center gap-2">
                        <Text class="flex-1 text-sm font-medium text-foreground">
                          {board().name}
                        </Text>
                        <Badge
                          testID={`pinboard-count-${board().id}`}
                          variant="muted"
                          label={String(board().item_count)}
                        />
                        <Button
                          testID={`pinboard-rename-${board().id}`}
                          variant="ghost"
                          size="sm"
                          title={t("card.rename")}
                          accessibilityLabel={`${t("card.rename")} ${board().name}`}
                          onPress={() => props.onStartEdit(board())}
                        />
                        <Button
                          testID={`pinboard-delete-${board().id}`}
                          variant="danger"
                          size="sm"
                          title={t("common.delete")}
                          accessibilityLabel={`${t("common.delete")} ${board().name}`}
                          onPress={() => void deletePinboard(board().id)}
                        />
                      </View>
                    }
                  >
                    <View class="flex-1 flex-row items-center gap-2">
                      <Input
                        testID="pinboard-edit-input"
                        value={props.editingPinboardName()}
                        onChangeText={props.onEditingPinboardNameChange}
                        onSubmit={() => props.onSaveRename(board().id)}
                        clearable={false}
                        class="flex-1"
                      />
                      <Button
                        testID="pinboard-rename-save"
                        variant="primary"
                        size="sm"
                        title={t("card.rename")}
                        disabled={props.editingPinboardName().trim().length === 0}
                        onPress={() => props.onSaveRename(board().id)}
                      />
                      <Button
                        testID="pinboard-rename-cancel"
                        variant="ghost"
                        size="sm"
                        title={t("preview.close")}
                        onPress={() => props.onCancelEdit()}
                      />
                    </View>
                  </If>
                </View>
              )}
            </Each>
          </View>
        </If>
      </SettingsSection>
    </View>
  );
}

function UpdatesSettingsTab() {
  const progressPercent = () =>
    Math.round(Math.max(0, Math.min(1, updateState().progress ?? 0)) * 100);

  const progressWidth = (): `${number}%` => `${progressPercent()}%`;

  const isBusy = () =>
    updateState().status === "checking" ||
    updateState().status === "downloading";

  return (
    <View class="gap-4" testID="settings-panel-updates">
      <SettingsSection testID="settings-channel-section">
        <Text class="text-xs font-medium text-foreground select-none">
          {t("settings.updateChannel")}
        </Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <Each of={CHANNEL_OPTIONS} key={(opt) => opt.value}>
            {(opt) => (
              <Chip
                testID={opt().testID}
                label={t(opt().labelKey)}
                selected={appSettings().update_channel === opt().value}
                onPress={() =>
                  void updateSettings({ update_channel: opt().value })
                }
              />
            )}
          </Each>
        </View>
      </SettingsSection>

      <SettingsSection testID="settings-updates-status-section">
        <View class="flex-row items-center justify-between gap-2">
          <View class="flex-row items-center gap-2">
            <Text class="text-sm font-semibold text-foreground select-none">
              {t("app.name")}
            </Text>
            <Badge
              testID="settings-current-version"
              variant="muted"
              label={`v${appInfo().version ?? "0.1.0"}`}
            />
          </View>

          <If when={updateState().status === "available"}>
            <Badge
              testID="settings-update-version"
              variant="primary"
              label={updateState().version ?? ""}
            />
          </If>
          <If
            when={
              updateState().status === "ready" && Boolean(updateState().version)
            }
          >
            <Badge
              testID="settings-update-version"
              variant="primary"
              label={updateState().version ?? ""}
            />
          </If>
        </View>

        <If when={updateState().status === "checking"}>
          <Text
            testID="settings-update-status"
            class="text-xs text-muted-foreground"
          >
            {t("settings.checkingUpdates")}
          </Text>
        </If>

        <If when={updateState().status === "upToDate"}>
          <Text
            testID="settings-update-status"
            class="text-xs font-medium text-foreground"
          >
            {t("settings.upToDate")}
          </Text>
        </If>

        <If when={updateState().status === "available"}>
          <View class="gap-1.5">
            <Text
              testID="settings-update-status"
              class="text-xs font-medium text-foreground"
            >
              {t("settings.updateAvailable")}
            </Text>
            <If when={Boolean(updateState().notes)}>
              <Text
                testID="settings-update-notes"
                class="text-xs text-muted-foreground"
              >
                {updateState().notes}
              </Text>
            </If>
          </View>
        </If>

        <If when={updateState().status === "downloading"}>
          <View class="gap-1.5" testID="settings-download-progress">
            <View class="flex-row items-center justify-between">
              <Text class="text-xs font-medium text-foreground">
                {t("settings.downloading")}
              </Text>
              <Text class="text-xs tabular-nums text-muted-foreground">
                {`${progressPercent()}%`}
              </Text>
            </View>
            <View class="h-2 w-full overflow-hidden rounded-full bg-muted">
              <View
                testID="settings-download-progress-bar"
                class="h-full rounded-full bg-primary transition-all"
                style={{ width: progressWidth() }}
              />
            </View>
          </View>
        </If>

        <If when={updateState().status === "ready"}>
          <Text
            testID="settings-update-status"
            class="text-xs font-medium text-foreground"
          >
            {t("settings.updateAvailable")}
          </Text>
        </If>

        <If when={updateState().status === "error" && Boolean(updateState().error)}>
          <Text
            testID="settings-update-error"
            class="text-xs font-medium text-danger"
          >
            {updateState().error}
          </Text>
        </If>

        <View class="flex-row flex-wrap items-center gap-2">
          <Button
            testID="settings-check-updates"
            variant={
              updateState().status === "available" ||
              updateState().status === "ready"
                ? "secondary"
                : "primary"
            }
            size="md"
            title={
              updateState().status === "checking"
                ? t("settings.checkingUpdates")
                : t("settings.checkUpdates")
            }
            busy={updateState().status === "checking"}
            disabled={isBusy()}
            onPress={() => void checkAppUpdate()}
          />

          <If when={updateState().status === "available"}>
            <If
              when={updateState().canInstall !== false}
              else={
                <Button
                  testID="settings-open-release"
                  variant="primary"
                  size="md"
                  title={t("settings.downloadUpdate")}
                  disabled={!updateState().url}
                  onPress={() => void openReleasePage()}
                />
              }
            >
              <Button
                testID="settings-download-update"
                variant="primary"
                size="md"
                title={t("settings.downloadUpdate")}
                onPress={() => void downloadAppUpdate()}
              />
            </If>
          </If>

          <If when={updateState().status === "ready"}>
            <View class="flex-row items-center gap-2">
              <Button
                testID="settings-install-restart"
                variant="primary"
                size="md"
                title={t("settings.installAndRestart")}
                onPress={() => void applyUpdateNow()}
              />
              <Button
                testID="settings-install-on-quit"
                variant="secondary"
                size="md"
                title={t("settings.installOnQuit")}
                onPress={() => void applyUpdateOnQuit()}
              />
            </View>
          </If>
        </View>
      </SettingsSection>
    </View>
  );
}

/**
 * Reusable Settings UI body containing General, Privacy, Pinboards, and Updates tabs.
 * Rendered inside {@link SettingsWindow} and directly in headless NSH tests.
 */
export function SettingsContent(props: SettingsContentProps) {
  const activeTab = signal<SettingsTabId>(props.initialTab ?? "general");

  const hotkeyInput = signal(appSettings().hotkey);
  const stackHotkeyInput = signal(appSettings().stack_hotkey);
  const retentionDaysInput = signal(String(appSettings().retention_days));
  const maxItemsInput = signal(String(appSettings().max_items));

  const launchAtLoginOverride = signal<boolean | null>(null);
  const newAppId = signal("");
  const newAppName = signal("");

  const newPinboardName = signal("");
  const selectedPinboardColor = signal<string>(PINBOARD_SWATCHES[0]);
  const editingPinboardId = signal<string | null>(null);
  const editingPinboardName = signal("");

  effect(() => {
    const s = appSettings();
    hotkeyInput.set(s.hotkey);
    stackHotkeyInput.set(s.stack_hotkey);
    retentionDaysInput.set(String(s.retention_days));
    maxItemsInput.set(String(s.max_items));
  });

  let userToggledLaunch = false;

  // Sync launch-at-login state from OS login items without overriding test/dev defaults.
  void Application.launchAtLogin()
    .then((enabled) => {
      if (!userToggledLaunch && (enabled || !appInfo().development)) {
        launchAtLoginOverride.set(enabled);
      }
    })
    .catch(() => {
      // Ignore unavailable platform errors in development/headless environments.
    });

  const launchAtLoginChecked = () =>
    launchAtLoginOverride() ?? appSettings().launch_at_login;

  const tabItems = (): ReadonlyArray<TabItem> =>
    SETTINGS_TABS.map((tab) => ({
      id: tab.id,
      label: t(tab.labelKey),
    }));

  async function saveHotkey(): Promise<void> {
    const trimmed = hotkeyInput().trim();
    if (!trimmed) {
      hotkeyInput.set(appSettings().hotkey);
      return;
    }
    const saved = await updateSettings({ hotkey: trimmed });
    hotkeyInput.set(saved.hotkey);
  }

  async function saveStackHotkey(): Promise<void> {
    const trimmed = stackHotkeyInput().trim();
    if (!trimmed) {
      stackHotkeyInput.set(appSettings().stack_hotkey);
      return;
    }
    const saved = await updateSettings({ stack_hotkey: trimmed });
    stackHotkeyInput.set(saved.stack_hotkey);
  }

  async function saveRetentionDays(): Promise<void> {
    const parsed = Number.parseInt(retentionDaysInput().trim(), 10);
    if (!Number.isFinite(parsed) || parsed < 0) {
      retentionDaysInput.set(String(appSettings().retention_days));
      return;
    }
    const saved = await updateSettings({ retention_days: parsed });
    retentionDaysInput.set(String(saved.retention_days));
  }

  async function saveMaxItems(): Promise<void> {
    const parsed = Number.parseInt(maxItemsInput().trim(), 10);
    if (!Number.isFinite(parsed) || parsed < 0) {
      maxItemsInput.set(String(appSettings().max_items));
      return;
    }
    const saved = await updateSettings({ max_items: parsed });
    maxItemsInput.set(String(saved.max_items));
  }

  async function handleToggleLaunchAtLogin(enabled: boolean): Promise<void> {
    userToggledLaunch = true;
    launchAtLoginOverride.set(enabled);
    try {
      await Application.setLaunchAtLogin(enabled);
    } catch {
      // Headless / `nsh run` platforms reject setLaunchAtLogin with ERR_FEATURE_UNAVAILABLE_ON_PLATFORM.
    }
    await updateSettings({ launch_at_login: enabled });
  }

  async function handleThemeChange(theme: ThemePreference): Promise<void> {
    setColorScheme(theme);
    await updateSettings({ theme });
  }

  async function handleAddIgnoredApp(): Promise<void> {
    const appId = newAppId().trim();
    if (!appId) {
      return;
    }
    const appName = newAppName().trim() || appId;
    const added = await addIgnoredApp(appId, appName);
    if (added) {
      newAppId.set("");
      newAppName.set("");
    }
  }

  async function handleCreatePinboard(): Promise<void> {
    const name = newPinboardName().trim();
    if (!name) {
      return;
    }
    const created = await createPinboard(name, selectedPinboardColor());
    if (created) {
      newPinboardName.set("");
    }
  }

  function startEditingPinboard(board: Pinboard): void {
    editingPinboardId.set(board.id);
    editingPinboardName.set(board.name);
  }

  async function savePinboardRename(id: string): Promise<void> {
    const trimmed = editingPinboardName().trim();
    if (!trimmed) {
      return;
    }
    await updatePinboard(id, { name: trimmed });
    editingPinboardId.set(null);
    editingPinboardName.set("");
  }

  return (
    <View
      testID="settings-content"
      class={props.class ? `flex-1 bg-surface ${props.class}` : "flex-1 bg-surface"}
    >
      <View class="border-b border-border bg-surface-elevated px-5 pt-4 pb-3">
        <Tabs
          testID="settings-tabs"
          items={tabItems()}
          activeId={activeTab()}
          onSelect={(id) => activeTab.set(id as SettingsTabId)}
          accessibilityLabel={t("settings.title")}
        />
      </View>

      <If when={errorMessage() !== null}>
        <View class="flex-row items-center justify-between gap-2 border-b border-danger bg-danger/10 px-5 py-2">
          <Text testID="settings-error-banner" class="flex-1 text-xs text-danger">
            {errorMessage()}
          </Text>
          <Button
            testID="settings-error-dismiss"
            variant="ghost"
            size="sm"
            title={t("preview.close")}
            onPress={() => clearError()}
          />
        </View>
      </If>

      <Scroll class="flex-1 bg-surface" contentClass="gap-4 p-5">
        <If when={activeTab() === "general"}>
          <GeneralSettingsTab
            hotkeyInput={hotkeyInput}
            onHotkeyChange={(v) => hotkeyInput.set(v)}
            onSaveHotkey={() => void saveHotkey()}
            stackHotkeyInput={stackHotkeyInput}
            onStackHotkeyChange={(v) => stackHotkeyInput.set(v)}
            onSaveStackHotkey={() => void saveStackHotkey()}
            launchAtLoginChecked={launchAtLoginChecked}
            onToggleLaunchAtLogin={(enabled) =>
              void handleToggleLaunchAtLogin(enabled)
            }
            onSelectTheme={(theme) => void handleThemeChange(theme)}
          />
        </If>

        <If when={activeTab() === "privacy"}>
          <PrivacySettingsTab
            retentionDaysInput={retentionDaysInput}
            onRetentionDaysChange={(v) => retentionDaysInput.set(v)}
            onSaveRetentionDays={() => void saveRetentionDays()}
            maxItemsInput={maxItemsInput}
            onMaxItemsChange={(v) => maxItemsInput.set(v)}
            onSaveMaxItems={() => void saveMaxItems()}
            newAppId={newAppId}
            onNewAppIdChange={(v) => newAppId.set(v)}
            newAppName={newAppName}
            onNewAppNameChange={(v) => newAppName.set(v)}
            onAddIgnoredApp={() => void handleAddIgnoredApp()}
          />
        </If>

        <If when={activeTab() === "pinboards"}>
          <PinboardsSettingsTab
            newPinboardName={newPinboardName}
            onNewPinboardNameChange={(v) => newPinboardName.set(v)}
            selectedColor={selectedPinboardColor}
            onSelectColor={(color) => selectedPinboardColor.set(color)}
            onCreatePinboard={() => void handleCreatePinboard()}
            editingPinboardId={editingPinboardId}
            editingPinboardName={editingPinboardName}
            onEditingPinboardNameChange={(v) => editingPinboardName.set(v)}
            onStartEdit={startEditingPinboard}
            onSaveRename={(id) => void savePinboardRename(id)}
            onCancelEdit={() => editingPinboardId.set(null)}
          />
        </If>

        <If when={activeTab() === "updates"}>
          <UpdatesSettingsTab />
        </If>
      </Scroll>
    </View>
  );
}

/**
 * Independent Settings dialog window controlled by {@link isSettingsOpen} and {@link closeSettings}.
 */
export function SettingsWindow() {
  effect(() => {
    if (isSettingsOpen()) {
      void refreshPermissionStatus();
    }
  });

  return (
    <Window
      id="settings"
      kind="dialog"
      title={t("settings.title")}
      open={isSettingsOpen()}
      onOpenChange={({ open }) => {
        if (!open) {
          closeSettings();
        }
      }}
      defaultSize={{ width: 660, height: 540 }}
      defaultPosition="center"
      resizable={false}
      closeOnEscape
    >
      <If when={isSettingsOpen()}>
        <SettingsContent />
      </If>
    </Window>
  );
}
