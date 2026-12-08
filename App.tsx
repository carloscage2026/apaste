import { cleanup, computed, effect, mount, setColorScheme } from "nsh";
import type { Bounds } from "nsh";
import {
  Application,
  displays,
  focusedWindow,
  GlobalShortcut,
  isAvailable,
  Tray,
  Window,
} from "nsh/desktop";
import { t } from "nsh/i18n";
import { APasteEngine } from "apaste-native";
import trayIcon from "./assets/tray-icon.svg";
import { checkAppUpdate } from "./src/services/updater";
import {
  appSettings,
  closeDrawer,
  initEngine,
  isDrawerOpen,
  isPasteStackEnabled,
  isRecordingShortcut,
  openDrawer,
  openSettings,
  pasteNextFromStack,
  pasteStackCount,
  registerNativeHotkey,
  s3Config,
  setShortcutRegistrationStatus,
  stopNativeHotkeys,
  syncIfRevisionChanged,
  togglePasteStack,
  triggerSyncNow,
  unregisterNativeHotkey,
  wasRecentlyDismissedExternally,
} from "./src/store";
import type { NativeHotkeyId } from "./src/store";
import { DrawerWindow } from "./src/windows/DrawerWindow";
import { SettingsWindow } from "./src/windows/SettingsWindow";
import {
  parseActiveDisplayContext,
  resolveTargetDisplay,
} from "./src/windows/displayPlacement";

const REVISION_POLL_MS = 300;

/**
 * Root application shell managing engine startup, background clipboard watcher,
 * revision polling, theme synchronization, Tray, GlobalShortcut, and desktop windows.
 */
export function App() {
  let disposed = false;
  cleanup(() => {
    disposed = true;
  });

  async function bootstrap(): Promise<void> {
    const info = await initEngine();
    if (disposed || !info) {
      return;
    }
    if (isAvailable) {
      try {
        await APasteEngine.startWatcher();
      } catch {
        // Gracefully skip background watcher in headless or restricted environments.
      }
    }
  }

  void bootstrap();

  let syncingRevision = false;
  const pollTimer = setInterval(() => {
    if (disposed || syncingRevision) {
      return;
    }
    syncingRevision = true;
    void syncIfRevisionChanged().finally(() => {
      syncingRevision = false;
    });
  }, REVISION_POLL_MS);
  cleanup(() => clearInterval(pollTimer));

  effect(() => {
    setColorScheme(appSettings().theme);
  });

  effect(() => {
    const cfg = s3Config();
    if (!cfg.enabled || cfg.auto_sync_interval_mins <= 0) {
      return;
    }
    const intervalMs = cfg.auto_sync_interval_mins * 60_000;
    const timer = setInterval(() => {
      if (!disposed) {
        void triggerSyncNow();
      }
    }, intervalMs);
    cleanup(() => clearInterval(timer));
  });

  async function resolveDisplayIdForOpen(
    trayBounds?: Bounds | null,
  ): Promise<string | null> {
    const allDisplays = displays();
    if (allDisplays.length === 0) {
      return null;
    }

    const mode = appSettings().display_mode;
    if (mode === "primary") {
      return resolveTargetDisplay(allDisplays, { mode })?.id ?? null;
    }

    if (trayBounds) {
      const fromTray = resolveTargetDisplay(allDisplays, {
        mode,
        trayBounds,
      });
      if (fromTray) {
        return fromTray.id;
      }
    }

    let context = null;
    if (typeof APasteEngine.getActiveDisplayContext === "function") {
      try {
        const raw = await APasteEngine.getActiveDisplayContext();
        context = parseActiveDisplayContext(raw);
      } catch {
        context = null;
      }
    }

    return (
      resolveTargetDisplay(allDisplays, {
        mode,
        context,
        focusedDisplay: focusedWindow()?.state()?.display ?? null,
      })?.id ?? null
    );
  }

  async function captureTargetAndOpenDrawer(
    trayBounds?: Bounds | null,
  ): Promise<void> {
    const [targetHint, displayId] = await Promise.all([
      APasteEngine.captureForegroundTarget().catch(() => null),
      resolveDisplayIdForOpen(trayBounds).catch(() => null),
    ]);
    if (!disposed) {
      openDrawer(targetHint, displayId);
    }
  }

  async function handleToggleDrawer(trayBounds?: Bounds | null): Promise<void> {
    if (isDrawerOpen()) {
      closeDrawer();
      return;
    }
    await captureTargetAndOpenDrawer(trayBounds);
  }

  async function handleOpenSettingsFromTray(): Promise<void> {
    const displayId = await resolveDisplayIdForOpen().catch(() => null);
    if (!disposed) {
      openSettings(displayId);
    }
  }

  async function handleStackHotkey(): Promise<void> {
    if (isPasteStackEnabled() && pasteStackCount() > 0) {
      let targetHint: string | undefined;
      if (!isDrawerOpen()) {
        try {
          targetHint =
            (await APasteEngine.captureForegroundTarget()) ?? undefined;
        } catch {
          targetHint = undefined;
        }
      }
      await pasteNextFromStack(undefined, targetHint);
      return;
    }
    await togglePasteStack();
  }

  if (isAvailable) {
    Application.setQuitMode("explicit");

    effect(() => {
      Tray.set({
        icon: trayIcon,
        tooltip: t("app.name"),
        onClick: (event) => {
          if (!isDrawerOpen() && wasRecentlyDismissedExternally(250)) {
            return;
          }
          void handleToggleDrawer(event?.bounds ?? null);
        },
        menu: [
          {
            label: t("tray.showWindow"),
            onSelect: () => {
              void handleToggleDrawer();
            },
          },
          {
            label: t("drawer.pasteStackToggle"),
            checked: isPasteStackEnabled(),
            onSelect: () => {
              void togglePasteStack();
            },
          },
          s3Config().enabled && {
            label: t("tray.syncNow"),
            onSelect: () => {
              void triggerSyncNow();
            },
          },
          {
            label: t("common.settings"),
            onSelect: () => {
              void handleOpenSettingsFromTray();
            },
          },
          {
            label: t("settings.checkUpdates"),
            onSelect: () => {
              void handleOpenSettingsFromTray();
              void checkAppUpdate();
            },
          },
          { type: "separator" },
          {
            label: t("common.quit"),
            onSelect: () => {
              Application.quit();
            },
          },
        ],
      });
    });

    cleanup(() => {
      Tray.set(null);
    });

    const registerReactiveShortcut = (
      getShortcut: () => string,
      field: NativeHotkeyId,
      onTrigger: () => void,
    ) => {
      effect(() => {
        const shortcut = getShortcut().trim();
        if (!shortcut) {
          if (!isRecordingShortcut()) {
            setShortcutRegistrationStatus(field, true);
          }
          return;
        }

        let active = true;
        let registered = false;
        let nativeRegistered = false;

        void (async () => {
          let ok = false;
          try {
            ok = await GlobalShortcut.register(shortcut, onTrigger);
          } catch {
            ok = false;
          }
          if (!active) {
            if (ok) {
              GlobalShortcut.unregister(shortcut);
            }
            return;
          }
          if (ok) {
            registered = true;
            setShortcutRegistrationStatus(field, true);
            return;
          }

          // The OS refused the combination. Windows keeps Win+V for its Clipboard History, so
          // serve Windows-key combinations with the native keyboard hook when the engine can.
          const native = await registerNativeHotkey(field, shortcut, onTrigger);
          if (!active) {
            if (native) {
              void unregisterNativeHotkey(field, shortcut);
            }
            return;
          }
          nativeRegistered = native;
          setShortcutRegistrationStatus(field, native);
        })();

        cleanup(() => {
          active = false;
          if (registered) {
            GlobalShortcut.unregister(shortcut);
          }
          if (nativeRegistered) {
            void unregisterNativeHotkey(field, shortcut);
          }
        });
      });
    };

    const drawerShortcut = computed(() =>
      isRecordingShortcut() ? "" : appSettings().hotkey.trim(),
    );
    const stackShortcut = computed(() => {
      if (isRecordingShortcut()) {
        return "";
      }
      const stackKey = appSettings().stack_hotkey.trim();
      const drawerKey = drawerShortcut().toLowerCase();
      return stackKey.toLowerCase() === drawerKey ? "" : stackKey;
    });

    registerReactiveShortcut(drawerShortcut, "hotkey", () => {
      void handleToggleDrawer();
    });

    registerReactiveShortcut(stackShortcut, "stack_hotkey", () => {
      void handleStackHotkey();
    });

    const unsubReopen = Application.on("reopen", () => {
      if (!isDrawerOpen()) {
        void captureTargetAndOpenDrawer();
      } else {
        Window.get("drawer")?.focus();
      }
    });

    const unsubQuitRequest = Application.on("quitRequest", () => {
      Application.quit();
    });

    const unsubQuit = Application.on("quit", () =>
      Promise.all([
        APasteEngine.stopShortcutCapture().catch(() => undefined),
        typeof APasteEngine.stopOutsideClickMonitor === "function"
          ? APasteEngine.stopOutsideClickMonitor().catch(() => undefined)
          : Promise.resolve(undefined),
        stopNativeHotkeys(),
        APasteEngine.stopWatcher().catch(() => undefined),
      ]).then(() => undefined),
    );

    cleanup(() => {
      unsubReopen();
      unsubQuitRequest();
      unsubQuit();
    });
  }

  return (
    <>
      <DrawerWindow />
      <SettingsWindow />
    </>
  );
}

mount(() => <App />);
