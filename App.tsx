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
  openDrawer,
  openSettings,
  pasteNextFromStack,
  pasteStackCount,
  syncIfRevisionChanged,
  togglePasteStack,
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
      onTrigger: () => void,
    ) => {
      effect(() => {
        const shortcut = getShortcut().trim();
        if (!shortcut) {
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
          })
          .catch(() => {
            // Ignore invalid or unavailable global shortcuts.
          });

        cleanup(() => {
          active = false;
          if (registered) {
            GlobalShortcut.unregister(shortcut);
          }
        });
      });
    };

    const drawerShortcut = computed(() => appSettings().hotkey.trim());
    const stackShortcut = computed(() => {
      const stackKey = appSettings().stack_hotkey.trim();
      const drawerKey = drawerShortcut().toLowerCase();
      return stackKey.toLowerCase() === drawerKey ? "" : stackKey;
    });

    registerReactiveShortcut(drawerShortcut, () => {
      void handleToggleDrawer();
    });

    registerReactiveShortcut(stackShortcut, () => {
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
      APasteEngine.stopWatcher()
        .then(() => undefined)
        .catch(() => undefined),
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
