import {
  appInfo,
  cleanup,
  effect,
  Image,
  platform,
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
  activeDisplayId,
  addIgnoredApp,
  appSettings,
  clearError,
  clearHistory,
  clearS3TestResult,
  closeSettings,
  createPinboard,
  deletePinboard,
  drainNativeShortcutCaptureEvents,
  errorMessage,
  ignoredApps,
  isRecordingShortcut,
  isSettingsOpen,
  isSyncingS3,
  isTestingS3,
  permissionStatus,
  pinboards,
  refreshPermissionStatus,
  removeIgnoredApp,
  requestAccessibilityPermission,
  s3Config,
  s3TestResult,
  saveS3Config,
  setRecordingShortcut,
  shortcutRegistrationStatus,
  startNativeShortcutCapture,
  statusMessage,
  stopNativeShortcutCapture,
  syncStatus,
  testS3Connection,
  triggerSyncNow,
  updatePinboard,
  updateSettings,
  updateState,
} from "../store";
import type {
  DisplayMode,
  Pinboard,
  S3Config,
  SaveS3ConfigInput,
  ThemePreference,
  UpdateChannel,
} from "../store";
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
  ShortcutRecorder,
  Switch,
  Tabs,
} from "../ui";
import type { ShortcutCaptureAdapter, TabItem } from "../ui";

/** Supported tab identifiers in the Settings window. */
export type SettingsTabId =
  | "general"
  | "privacy"
  | "pinboards"
  | "sync"
  | "updates";

/** Props for {@link SettingsContent}. */
export interface SettingsContentProps {
  /** Initial active tab (`"general"` by default). */
  initialTab?: SettingsTabId;
  /** Whether the hosting Settings window currently holds OS focus. */
  windowFocused?: boolean;
  /** Optional override for native shortcut capture adapter (defaults to store bridge). */
  captureAdapter?: ShortcutCaptureAdapter;
  /** Additional classes applied to the outer container. */
  class?: string;
}

const nativeShortcutCaptureAdapter: ShortcutCaptureAdapter = {
  start: startNativeShortcutCapture,
  stop: stopNativeShortcutCapture,
  drain: drainNativeShortcutCaptureEvents,
};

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
    | "settings.tabs.sync"
    | "settings.tabs.updates";
}> = [
  { id: "general", labelKey: "settings.tabs.general" },
  { id: "privacy", labelKey: "settings.tabs.privacy" },
  { id: "pinboards", labelKey: "settings.tabs.pinboards" },
  { id: "sync", labelKey: "settings.tabs.sync" },
  { id: "updates", labelKey: "settings.tabs.updates" },
];

type S3ProviderPreset = "aws" | "r2" | "minio" | "oss" | "cos" | "custom";

interface ProviderPresetOption {
  id: S3ProviderPreset;
  labelKey:
    | "settings.sync.presetAws"
    | "settings.sync.presetR2"
    | "settings.sync.presetMinio"
    | "settings.sync.presetOss"
    | "settings.sync.presetCos"
    | "settings.sync.presetCustom";
  endpoint?: string;
  region?: string;
  forcePathStyle?: boolean;
  testID: string;
}

const S3_PROVIDER_PRESETS: ReadonlyArray<ProviderPresetOption> = [
  {
    id: "aws",
    labelKey: "settings.sync.presetAws",
    endpoint: "https://s3.amazonaws.com",
    region: "us-east-1",
    forcePathStyle: false,
    testID: "settings-sync-preset-aws",
  },
  {
    id: "r2",
    labelKey: "settings.sync.presetR2",
    region: "auto",
    forcePathStyle: true,
    testID: "settings-sync-preset-r2",
  },
  {
    id: "minio",
    labelKey: "settings.sync.presetMinio",
    endpoint: "http://127.0.0.1:9000",
    region: "us-east-1",
    forcePathStyle: true,
    testID: "settings-sync-preset-minio",
  },
  {
    id: "oss",
    labelKey: "settings.sync.presetOss",
    region: "cn-hangzhou",
    forcePathStyle: false,
    testID: "settings-sync-preset-oss",
  },
  {
    id: "cos",
    labelKey: "settings.sync.presetCos",
    region: "ap-guangzhou",
    forcePathStyle: false,
    testID: "settings-sync-preset-cos",
  },
  {
    id: "custom",
    labelKey: "settings.sync.presetCustom",
    testID: "settings-sync-preset-custom",
  },
];

const AUTO_SYNC_INTERVALS: ReadonlyArray<{
  mins: number;
  labelKey:
    | "settings.sync.intervalOff"
    | "settings.sync.interval5m"
    | "settings.sync.interval15m"
    | "settings.sync.interval30m";
  testID: string;
}> = [
  {
    mins: 0,
    labelKey: "settings.sync.intervalOff",
    testID: "settings-sync-interval-0",
  },
  {
    mins: 5,
    labelKey: "settings.sync.interval5m",
    testID: "settings-sync-interval-5",
  },
  {
    mins: 15,
    labelKey: "settings.sync.interval15m",
    testID: "settings-sync-interval-15",
  },
  {
    mins: 30,
    labelKey: "settings.sync.interval30m",
    testID: "settings-sync-interval-30",
  },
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

const DISPLAY_MODE_OPTIONS: ReadonlyArray<{
  value: DisplayMode;
  labelKey:
    | "settings.displayModeActiveWindow"
    | "settings.displayModeCursor"
    | "settings.displayModePrimary";
  testID: string;
}> = [
  {
    value: "active_window",
    labelKey: "settings.displayModeActiveWindow",
    testID: "settings-display-active-window",
  },
  {
    value: "cursor",
    labelKey: "settings.displayModeCursor",
    testID: "settings-display-cursor",
  },
  {
    value: "primary",
    labelKey: "settings.displayModePrimary",
    testID: "settings-display-primary",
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
  launchAtLoginChecked: () => boolean;
  onToggleLaunchAtLogin: (enabled: boolean) => void;
  onSelectTheme: (theme: ThemePreference) => void;
  onSelectDisplayMode: (mode: DisplayMode) => void;
  windowFocused?: boolean;
  captureAdapter?: ShortcutCaptureAdapter;
}) {
  const recordingHotkey = signal(false);
  const recordingStackHotkey = signal(false);

  const updateRecordingState = (
    field: "hotkey" | "stack_hotkey",
    active: boolean,
  ) => {
    if (field === "hotkey") {
      recordingHotkey.set(active);
    } else {
      recordingStackHotkey.set(active);
    }
    setRecordingShortcut(recordingHotkey() || recordingStackHotkey());
  };

  cleanup(() => {
    setRecordingShortcut(false);
    void stopNativeShortcutCapture();
  });

  const defaultHotkey = () =>
    platform.os === "macos" ? "cmd+shift+v" : "alt+shift+v";
  const defaultStackHotkey = () =>
    platform.os === "macos" ? "cmd+shift+s" : "ctrl+shift+s";

  return (
    <View class="gap-4" testID="settings-panel-general">
      <SettingsSection testID="settings-shortcuts-section">
        <View class="gap-3">
          <ShortcutRecorder
            testID="settings-hotkey-recorder"
            label={t("settings.hotkey")}
            value={appSettings().hotkey}
            defaultValue={defaultHotkey()}
            conflictValues={[appSettings().stack_hotkey]}
            registrationError={
              shortcutRegistrationStatus().hotkeyOk
                ? null
                : t("settings.shortcut.occupied")
            }
            placeholder={t("settings.shortcut.empty")}
            recordingHint={t("settings.shortcut.recordHint")}
            clearLabel={t("settings.shortcut.clear")}
            resetLabel={t("settings.shortcut.reset")}
            errorNeedsModifier={t("settings.shortcut.needsModifier")}
            errorReserved={t("settings.shortcut.reserved")}
            errorConflict={t("settings.shortcut.conflict")}
            errorUnsupported={t("settings.shortcut.unsupported")}
            errorInterrupted={t("settings.shortcut.interrupted")}
            windowFocused={props.windowFocused}
            captureAdapter={props.captureAdapter}
            onChange={(hotkey) => void updateSettings({ hotkey })}
            onRecordingChange={(recording) =>
              updateRecordingState("hotkey", recording)
            }
          />
          <ShortcutRecorder
            testID="settings-stack-hotkey-recorder"
            label={t("settings.stackHotkey")}
            value={appSettings().stack_hotkey}
            defaultValue={defaultStackHotkey()}
            conflictValues={[appSettings().hotkey]}
            registrationError={
              shortcutRegistrationStatus().stackHotkeyOk
                ? null
                : t("settings.shortcut.occupied")
            }
            placeholder={t("settings.shortcut.empty")}
            recordingHint={t("settings.shortcut.recordHint")}
            clearLabel={t("settings.shortcut.clear")}
            resetLabel={t("settings.shortcut.reset")}
            errorNeedsModifier={t("settings.shortcut.needsModifier")}
            errorReserved={t("settings.shortcut.reserved")}
            errorConflict={t("settings.shortcut.conflict")}
            errorUnsupported={t("settings.shortcut.unsupported")}
            errorInterrupted={t("settings.shortcut.interrupted")}
            windowFocused={props.windowFocused}
            captureAdapter={props.captureAdapter}
            onChange={(stack_hotkey) => void updateSettings({ stack_hotkey })}
            onRecordingChange={(recording) =>
              updateRecordingState("stack_hotkey", recording)
            }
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

      <SettingsSection testID="settings-display-mode-section">
        <Text class="text-xs font-medium text-foreground select-none">
          {t("settings.displayMode")}
        </Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <Each of={DISPLAY_MODE_OPTIONS} key={(opt) => opt.value}>
            {(opt) => (
              <Chip
                testID={opt().testID}
                label={t(opt().labelKey)}
                selected={appSettings().display_mode === opt().value}
                onPress={() => props.onSelectDisplayMode(opt().value)}
              />
            )}
          </Each>
        </View>
        <Text class="text-xs text-muted-foreground select-none">
          {t("settings.displayModeDesc")}
        </Text>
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

function inferS3ProviderPreset(cfg: S3Config): S3ProviderPreset {
  const endpoint = cfg.endpoint.trim().toLowerCase();
  const region = cfg.region.trim().toLowerCase();

  if (
    endpoint === "https://s3.amazonaws.com" &&
    region === "us-east-1" &&
    !cfg.force_path_style
  ) {
    return "aws";
  }
  if (
    (endpoint.includes("r2.cloudflarestorage.com") || region === "auto") &&
    cfg.force_path_style
  ) {
    return "r2";
  }
  if (
    endpoint === "http://127.0.0.1:9000" &&
    region === "us-east-1" &&
    cfg.force_path_style
  ) {
    return "minio";
  }
  if (
    (endpoint.includes("aliyuncs.com") || region === "cn-hangzhou") &&
    !cfg.force_path_style
  ) {
    return "oss";
  }
  if (
    (endpoint.includes("myqcloud.com") || region === "ap-guangzhou") &&
    !cfg.force_path_style
  ) {
    return "cos";
  }
  return "custom";
}

function formatLastSyncedTimestamp(ts: number | null): string {
  if (ts === null) {
    return t("settings.sync.neverSynced");
  }
  return new Date(ts).toLocaleString();
}

function S3SyncSettingsTab() {
  const initial = s3Config();
  const enabledInput = signal(initial.enabled);
  const selectedPreset = signal<S3ProviderPreset>(
    inferS3ProviderPreset(initial),
  );
  const endpointInput = signal(initial.endpoint);
  const regionInput = signal(initial.region);
  const bucketInput = signal(initial.bucket);
  const prefixInput = signal(initial.prefix);
  const accessKeyIdInput = signal(initial.access_key_id);
  const secretKeyInput = signal("");
  const forcePathStyleInput = signal(initial.force_path_style);
  const autoSyncIntervalInput = signal(initial.auto_sync_interval_mins);
  const syncOnCaptureInput = signal(initial.sync_on_capture);
  const syncImagesInput = signal(initial.sync_images);
  const maxBlobMbInput = signal(String(initial.max_blob_mb));
  const encryptionEnabledInput = signal(initial.encryption_enabled);
  const passphraseInput = signal("");

  effect(() => {
    const cfg = s3Config();
    enabledInput.set(cfg.enabled);
    selectedPreset.set(inferS3ProviderPreset(cfg));
    endpointInput.set(cfg.endpoint);
    regionInput.set(cfg.region);
    bucketInput.set(cfg.bucket);
    prefixInput.set(cfg.prefix);
    accessKeyIdInput.set(cfg.access_key_id);
    forcePathStyleInput.set(cfg.force_path_style);
    autoSyncIntervalInput.set(cfg.auto_sync_interval_mins);
    syncOnCaptureInput.set(cfg.sync_on_capture);
    syncImagesInput.set(cfg.sync_images);
    maxBlobMbInput.set(String(cfg.max_blob_mb));
    encryptionEnabledInput.set(cfg.encryption_enabled);
  });

  function applyPreset(preset: ProviderPresetOption): void {
    selectedPreset.set(preset.id);
    clearS3TestResult();
    if (preset.endpoint !== undefined) {
      endpointInput.set(preset.endpoint);
    } else if (
      preset.id !== "custom" &&
      (endpointInput().trim() === "https://s3.amazonaws.com" ||
        endpointInput().trim() === "http://127.0.0.1:9000")
    ) {
      endpointInput.set("");
    }
    if (preset.region !== undefined) {
      regionInput.set(preset.region);
    }
    if (preset.forcePathStyle !== undefined) {
      forcePathStyleInput.set(preset.forcePathStyle);
    }
  }

  function buildSaveInput(): SaveS3ConfigInput {
    const secretTrimmed = secretKeyInput().trim();
    const parsedMaxBlob = Number.parseInt(maxBlobMbInput().trim(), 10);
    const maxBlobMb =
      Number.isFinite(parsedMaxBlob) && parsedMaxBlob >= 0
        ? parsedMaxBlob
        : s3Config().max_blob_mb;

    return {
      enabled: enabledInput(),
      endpoint: endpointInput().trim(),
      region: regionInput().trim() || "us-east-1",
      bucket: bucketInput().trim(),
      prefix: prefixInput().trim(),
      access_key_id: accessKeyIdInput().trim(),
      force_path_style: forcePathStyleInput(),
      auto_sync_interval_mins: autoSyncIntervalInput(),
      sync_on_capture: syncOnCaptureInput(),
      sync_images: syncImagesInput(),
      max_blob_mb: maxBlobMb,
      encryption_enabled: encryptionEnabledInput(),
      secret_access_key: secretTrimmed.length > 0 ? secretTrimmed : null,
      encryption_passphrase:
        passphraseInput().length > 0 ? passphraseInput() : null,
    };
  }

  async function handleSaveConfig(): Promise<void> {
    const saved = await saveS3Config(buildSaveInput());
    if (saved) {
      secretKeyInput.set("");
      passphraseInput.set("");
    }
  }

  async function handleTestConnection(): Promise<void> {
    await testS3Connection(buildSaveInput());
  }

  const syncBadgeVariant = (): "muted" | "primary" | "danger" => {
    const state = syncStatus().state;
    if (state === "error") return "danger";
    if (state === "syncing" || state === "success") return "primary";
    return "muted";
  };

  const syncStatusLabel = (): string => {
    const state = syncStatus().state;
    if (state === "syncing") return t("settings.sync.syncing");
    if (state === "success") return t("settings.sync.statusSuccess");
    if (state === "error") return t("settings.sync.statusError");
    return t("settings.sync.statusIdle");
  };

  return (
    <View class="gap-4" testID="settings-panel-sync">
      <SettingsSection
        title={t("settings.sync.title")}
        testID="settings-sync-enable-section"
      >
        <Switch
          testID="settings-sync-enable"
          label={t("settings.sync.enable")}
          description={t("settings.sync.enableDesc")}
          checked={enabledInput()}
          onChange={(checked) => enabledInput.set(checked)}
        />
      </SettingsSection>

      <SettingsSection testID="settings-sync-provider-section">
        <Text class="text-xs font-medium text-foreground select-none">
          {t("settings.sync.providerPreset")}
        </Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <Each of={S3_PROVIDER_PRESETS} key={(preset) => preset.id}>
            {(preset) => (
              <Chip
                testID={preset().testID}
                label={t(preset().labelKey)}
                selected={selectedPreset() === preset().id}
                onPress={() => applyPreset(preset())}
              />
            )}
          </Each>
        </View>

        <View class="flex-row gap-3">
          <Input
            testID="settings-sync-endpoint"
            label={t("settings.sync.endpoint")}
            placeholder={t("settings.sync.endpointPlaceholder")}
            value={endpointInput()}
            onChangeText={(v) => {
              endpointInput.set(v);
              clearS3TestResult();
            }}
            class="flex-1"
          />
          <Input
            testID="settings-sync-region"
            label={t("settings.sync.region")}
            value={regionInput()}
            onChangeText={(v) => {
              regionInput.set(v);
              clearS3TestResult();
            }}
            class="w-36"
          />
        </View>

        <View class="flex-row gap-3">
          <Input
            testID="settings-sync-bucket"
            label={t("settings.sync.bucket")}
            value={bucketInput()}
            onChangeText={(v) => {
              bucketInput.set(v);
              clearS3TestResult();
            }}
            class="flex-1"
          />
          <Input
            testID="settings-sync-prefix"
            label={t("settings.sync.prefix")}
            value={prefixInput()}
            onChangeText={(v) => {
              prefixInput.set(v);
              clearS3TestResult();
            }}
            class="w-40"
          />
        </View>

        <View class="flex-row gap-3">
          <Input
            testID="settings-sync-access-key"
            label={t("settings.sync.accessKeyId")}
            value={accessKeyIdInput()}
            onChangeText={(v) => {
              accessKeyIdInput.set(v);
              clearS3TestResult();
            }}
            class="flex-1"
          />
          <Input
            testID="settings-sync-secret-key"
            label={t("settings.sync.secretAccessKey")}
            masked={true}
            clearable={false}
            placeholder={
              s3Config().has_secret_key
                ? t("settings.sync.secretSavedPlaceholder")
                : ""
            }
            value={secretKeyInput()}
            onChangeText={(v) => {
              secretKeyInput.set(v);
              clearS3TestResult();
            }}
            class="flex-1"
          />
        </View>

        <Switch
          testID="settings-sync-force-path-style"
          label={t("settings.sync.forcePathStyle")}
          checked={forcePathStyleInput()}
          onChange={(checked) => {
            forcePathStyleInput.set(checked);
            clearS3TestResult();
          }}
        />
      </SettingsSection>

      <SettingsSection testID="settings-sync-behavior-section">
        <Text class="text-xs font-medium text-foreground select-none">
          {t("settings.sync.autoSync")}
        </Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <Each of={AUTO_SYNC_INTERVALS} key={(opt) => opt.mins}>
            {(opt) => (
              <Chip
                testID={opt().testID}
                label={t(opt().labelKey)}
                selected={autoSyncIntervalInput() === opt().mins}
                onPress={() => autoSyncIntervalInput.set(opt().mins)}
              />
            )}
          </Each>
        </View>

        <View class="h-px bg-border" />

        <Switch
          testID="settings-sync-on-capture"
          label={t("settings.sync.syncOnCapture")}
          checked={syncOnCaptureInput()}
          onChange={(checked) => syncOnCaptureInput.set(checked)}
        />

        <View class="h-px bg-border" />

        <View class="flex-row items-end justify-between gap-3">
          <Switch
            testID="settings-sync-images"
            label={t("settings.sync.syncImages")}
            checked={syncImagesInput()}
            onChange={(checked) => syncImagesInput.set(checked)}
            class="flex-1"
          />
          <Input
            testID="settings-sync-max-blob-mb"
            label={t("settings.sync.maxBlobMb")}
            value={maxBlobMbInput()}
            clearable={false}
            disabled={!syncImagesInput()}
            onChangeText={(v) => maxBlobMbInput.set(v)}
            class="w-40"
          />
        </View>
      </SettingsSection>

      <SettingsSection testID="settings-sync-encryption-section">
        <Switch
          testID="settings-sync-encryption"
          label={t("settings.sync.encryptionEnable")}
          description={t("settings.sync.encryptionDesc")}
          checked={encryptionEnabledInput()}
          onChange={(checked) => encryptionEnabledInput.set(checked)}
        />
        <If when={encryptionEnabledInput()}>
          <Input
            testID="settings-sync-passphrase"
            label={t("settings.sync.encryptionPassphrase")}
            masked={true}
            clearable={false}
            placeholder={
              s3Config().has_passphrase
                ? t("settings.sync.passphraseSavedPlaceholder")
                : ""
            }
            value={passphraseInput()}
            onChangeText={(v) => passphraseInput.set(v)}
          />
        </If>
      </SettingsSection>

      <SettingsSection testID="settings-sync-actions-section">
        <View class="flex-row flex-wrap items-center gap-2">
          <Button
            testID="settings-sync-save"
            variant="primary"
            size="md"
            title={t("settings.sync.saveConfig")}
            onPress={() => void handleSaveConfig()}
          />
          <Button
            testID="settings-sync-test"
            variant="secondary"
            size="md"
            title={
              isTestingS3()
                ? t("settings.sync.testingConnection")
                : t("settings.sync.testConnection")
            }
            busy={isTestingS3()}
            disabled={isTestingS3() || isSyncingS3()}
            onPress={() => void handleTestConnection()}
          />
          <Button
            testID="settings-sync-now"
            variant="secondary"
            size="md"
            title={
              isSyncingS3()
                ? t("settings.sync.syncing")
                : t("settings.sync.syncNow")
            }
            busy={isSyncingS3()}
            disabled={isSyncingS3() || isTestingS3() || !s3Config().enabled}
            onPress={() => void triggerSyncNow()}
          />
        </View>

        <If when={s3TestResult()}>
          {(res) => (
            <View
              testID="settings-sync-test-result"
              class="flex-row items-center gap-2 rounded-(--radius-inset) border px-3 py-2"
              classList={{
                "border-border bg-background": res().ok,
                "border-danger bg-danger/10": !res().ok,
              }}
            >
              <Badge
                variant={res().ok ? "primary" : "danger"}
                label={
                  res().ok
                    ? t("settings.sync.testSuccess")
                    : t("settings.sync.testFailed")
                }
              />
              <Text
                class="flex-1 text-xs"
                classList={{
                  "text-foreground": res().ok,
                  "text-danger": !res().ok,
                }}
              >
                {`${res().message} (${res().latency_ms} ms)`}
              </Text>
            </View>
          )}
        </If>

        <View class="h-px bg-border" />

        <View class="gap-1.5" testID="settings-sync-status-panel">
          <View class="flex-row items-center justify-between gap-2">
            <Badge
              testID="settings-sync-status-badge"
              variant={syncBadgeVariant()}
              label={syncStatusLabel()}
            />
            <Text
              testID="settings-sync-last-synced"
              class="text-xs text-muted-foreground"
            >
              {`${t("settings.sync.lastSynced")}: ${formatLastSyncedTimestamp(syncStatus().last_synced_at)}`}
            </Text>
          </View>

          <Text
            testID="settings-sync-summary"
            class="text-xs text-muted-foreground"
          >
            {t("settings.sync.syncSummary", {
              uploaded: syncStatus().uploaded_count,
              downloaded: syncStatus().downloaded_count,
              deleted: syncStatus().deleted_count,
            })}
          </Text>

          <If when={syncStatus().last_error}>
            {(err) => (
              <Text
                testID="settings-sync-error"
                class="text-xs font-medium text-danger"
              >
                {err()}
              </Text>
            )}
          </If>
        </View>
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
 * Reusable Settings UI body containing General, Privacy, Pinboards, Cloud Sync, and Updates tabs.
 * Rendered inside {@link SettingsWindow} and directly in headless NSH tests.
 */
export function SettingsContent(props: SettingsContentProps) {
  const activeTab = signal<SettingsTabId>(props.initialTab ?? "general");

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
          onSelect={(id) => {
            setRecordingShortcut(false);
            activeTab.set(id as SettingsTabId);
          }}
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
            launchAtLoginChecked={launchAtLoginChecked}
            onToggleLaunchAtLogin={(enabled) =>
              void handleToggleLaunchAtLogin(enabled)
            }
            onSelectTheme={(theme) => void handleThemeChange(theme)}
            onSelectDisplayMode={(mode) =>
              void updateSettings({ display_mode: mode })
            }
            windowFocused={props.windowFocused}
            captureAdapter={props.captureAdapter ?? nativeShortcutCaptureAdapter}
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

        <If when={activeTab() === "sync"}>
          <S3SyncSettingsTab />
        </If>

        <If when={activeTab() === "updates"}>
          <UpdatesSettingsTab />
        </If>
      </Scroll>
    </View>
  );
}

/** Props for {@link SettingsWindow}. */
export interface SettingsWindowProps {
  /** Optional override for native shortcut capture adapter (useful in headless tests). */
  captureAdapter?: ShortcutCaptureAdapter;
}

/**
 * Independent Settings dialog window controlled by {@link isSettingsOpen} and {@link closeSettings}.
 */
export function SettingsWindow(props: SettingsWindowProps = {}) {
  const windowFocused = signal(true);

  effect(() => {
    if (isSettingsOpen()) {
      windowFocused.set(true);
      void refreshPermissionStatus();
    }
  });

  return (
    <Window
      id="settings"
      kind="dialog"
      title={t("settings.title")}
      open={isSettingsOpen()}
      onFocusChange={({ focused }) => {
        windowFocused.set(focused);
      }}
      onOpenChange={({ open }) => {
        if (!open) {
          windowFocused.set(false);
          setRecordingShortcut(false);
          void stopNativeShortcutCapture();
          closeSettings();
        }
      }}
      display={activeDisplayId() ?? undefined}
      defaultSize={{ width: 660, height: 540 }}
      defaultPosition="center"
      resizable={false}
      closeOnEscape={!isRecordingShortcut()}
    >
      <If when={isSettingsOpen()}>
        <SettingsContent
          windowFocused={windowFocused()}
          captureAdapter={props.captureAdapter}
        />
      </If>
    </Window>
  );
}
