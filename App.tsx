import { cleanup, computed, effect, mount, setColorScheme } from "nsh";
import {
  Application,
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
  s3Config,
  setShortcutRegistrationStatus,
  syncIfRevisionChanged,
  togglePasteStack,
  triggerSyncNow,
} from "./src/store";
import { DrawerWindow } from "./src/windows/DrawerWindow";
import { SettingsWindow } from "./src/windows/SettingsWindow";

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

  async function captureTargetAndOpenDrawer(): Promise<void> {
    let targetHint: string | null = null;
    try {
      targetHint = await APasteEngine.captureForegroundTarget();
    } catch {
      targetHint = null;
    }
    if (!disposed) {
      openDrawer(targetHint);
    }
  }

  async function handleToggleDrawer(): Promise<void> {
    if (isDrawerOpen()) {
      closeDrawer();
      return;
    }
    await captureTargetAndOpenDrawer();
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
        onClick: () => {
          void handleToggleDrawer();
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
              openSettings();
            },
          },
          {
            label: t("settings.checkUpdates"),
            onSelect: () => {
              openSettings();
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
      field: "hotkey" | "stack_hotkey",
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

        void GlobalShortcut.register(shortcut, onTrigger)
          .then((ok) => {
            if (!active) {
              if (ok) {
                GlobalShortcut.unregister(shortcut);
              }
              return;
            }
            registered = ok;
            setShortcutRegistrationStatus(field, ok);
          })
          .catch(() => {
            if (active) {
              setShortcutRegistrationStatus(field, false);
            }
          });

        cleanup(() => {
          active = false;
          if (registered) {
            GlobalShortcut.unregister(shortcut);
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
