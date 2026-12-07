import path from "path";
import { colorScheme, mount, platform, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import {
  appSettings,
  applyPermissionStatusForTest,
  clipTotal,
  closeSettings,
  ignoredApps,
  ingestTestClip,
  initEngine,
  isRecordingShortcut,
  isSettingsOpen,
  openSettings,
  permissionStatus,
  pinboards,
  refreshClips,
  s3Config,
  setShortcutRegistrationStatus,
  shortcutRegistrationStatus,
  syncStatus,
  togglePinClip,
  updateState,
} from "../store";
import { Button } from "../ui";
import type { ShortcutCaptureAdapter } from "../ui";
import { SettingsContent, SettingsWindow } from "./SettingsWindow";

const disabledCaptureAdapter: ShortcutCaptureAdapter = {
  start: async () => false,
  stop: async () => undefined,
  drain: async () => [],
};

function makeTempDataDir(): string {
  const tmpRoot =
    process.env.TMPDIR ||
    process.env.TEMP ||
    process.env.TMP ||
    "/tmp";
  return path.join(tmpRoot, `apaste-settings-test-${crypto.randomUUID()}`);
}

function SettingsHarness() {
  const ready = signal(false);
  const seeded = signal(false);

  async function bootstrap(): Promise<void> {
    const info = await initEngine(makeTempDataDir());
    if (info) {
      // Deterministic: simulate missing Accessibility permission regardless of host OS.
      applyPermissionStatusForTest({
        platform: platform.os,
        accessibility_granted: false,
        direct_paste_supported: false,
      });
      ready.set(true);
    }
  }

  async function handleSeedClips(): Promise<void> {
    const now = Date.now();
    const pinnedClip = await ingestTestClip({
      text: "Pinned important snippet",
      sourceAppId: "com.apple.Notes",
      sourceAppName: "Notes",
      createdAt: now - 1000,
    });
    if (pinnedClip) {
      await togglePinClip(pinnedClip.id);
    }
    await ingestTestClip({
      text: "Temporary unpinned snippet",
      sourceAppId: "com.apple.Safari",
      sourceAppName: "Safari",
      createdAt: now,
    });
    await refreshClips();
    seeded.set(true);
  }

  void bootstrap();

  return (
    <View class="flex-1 bg-surface">
      <If when={ready()}>
        <View class="flex-1">
          <If when={!isSettingsOpen()}>
            <SettingsContent captureAdapter={disabledCaptureAdapter} />
          </If>
          <SettingsWindow captureAdapter={disabledCaptureAdapter} />

          <View class="gap-1.5 border-t border-border bg-surface-elevated px-4 py-2">
            <Text
              testID="harness-settings-summary"
              class="text-xs text-muted-foreground"
            >
              {`Theme:${appSettings().theme}|Scheme:${colorScheme()}|DirectPaste:${appSettings().direct_paste}|Plain:${appSettings().plain_text_default}|Login:${appSettings().launch_at_login}|Channel:${appSettings().update_channel}|Days:${appSettings().retention_days}|Max:${appSettings().max_items}|Hotkey:${appSettings().hotkey}|StackHotkey:${appSettings().stack_hotkey}|RecordingShortcut:${isRecordingShortcut()}|HotkeyOk:${shortcutRegistrationStatus().hotkeyOk}|A11y:${permissionStatus().accessibility_granted}`}
            </Text>
            <Text
              testID="harness-collections-summary"
              class="text-xs text-muted-foreground"
            >
              {`Ignored:${ignoredApps().map((a) => a.app_id).join(",")}|Pinboards:${pinboards().map((b) => `${b.name}:${b.item_count}`).join(",")}|Clips:${clipTotal()}|Seeded:${seeded()}|Update:${updateState().status}:${updateState().version ?? "none"}|S3Enabled:${s3Config().enabled}|S3Bucket:${s3Config().bucket}|SyncState:${syncStatus().state}`}
            </Text>
            <View class="flex-row flex-wrap gap-2">
              <Button
                testID="btn-seed-clips"
                size="sm"
                title="Seed Clips"
                onPress={() => void handleSeedClips()}
              />
              <Button
                testID="btn-open-settings-window"
                size="sm"
                title="Open Settings Window"
                onPress={() => openSettings()}
              />
              <Button
                testID="btn-close-settings-window"
                size="sm"
                title="Close Settings Window"
                onPress={() => closeSettings()}
              />
              <Button
                testID="btn-toggle-hotkey-occupied"
                size="sm"
                title="Toggle Occupied"
                onPress={() =>
                  setShortcutRegistrationStatus(
                    "hotkey",
                    !shortcutRegistrationStatus().hotkeyOk,
                  )
                }
              />
            </View>
          </View>
        </View>
      </If>
    </View>
  );
}

mount(() =>
  platform.desktop ? (
    <Window
      id="main"
      title="aPaste Settings Harness"
      defaultSize={{ width: 920, height: 860 }}
    >
      <SettingsHarness />
    </Window>
  ) : (
    <SettingsHarness />
  ),
);
