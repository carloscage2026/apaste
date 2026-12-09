import { cleanup, computed, effect, Image, signal, Text, View } from "nsh";
import type { Bounds, InputRef } from "nsh";
import {
  displays,
  focusedWindow,
  Window,
} from "nsh/desktop";
import type { Display, WindowRef } from "nsh/desktop";
import { t } from "nsh/i18n";
import { APasteEngine } from "apaste-native";
import {
  CardStrip,
  DeletePinboardDialog,
  DrawerHeader,
  PasteStackBar,
  PinboardDialog,
  QuickPreview,
} from "../components";
import type { Pinboard } from "../store";
import {
  activeDisplayId,
  closeDrawer,
  errorMessage,
  isDrawerOpen,
  isPreviewOpen,
  setStatusMessage,
  statusMessage,
} from "../store";
import { Button } from "../ui";
import {
  computeDrawerBoundsForDisplay,
  DRAWER_HEIGHT,
  resolveDrawerDisplay,
} from "./displayPlacement";

export { DRAWER_HEIGHT };

const OUTSIDE_CLICK_POLL_MS = 40;
const ACTIVATE_FOLLOWUP_MS = 30;

const DISMISS_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.25' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M18 6 6 18'/%3E%3Cpath d='m6 6 12 12'/%3E%3C/svg%3E";

/**
 * Computes full-width bottom-docked screen bounds using the active or primary
 * display's `visibleBounds` so the drawer never overlaps the taskbar or Dock.
 */
export function computeDrawerBounds(
  allDisplays: readonly Display[],
  preferredDisplayId?: string | null,
): Bounds {
  const target = resolveDrawerDisplay(
    allDisplays,
    preferredDisplayId,
    focusedWindow()?.state()?.display ?? null,
  );
  return computeDrawerBoundsForDisplay(target);
}

/**
 * Paste-style bottom floating clipboard history drawer window (`340` pt tall,
 * spanning the active/target display's visible width).
 */
export function DrawerWindow() {
  const windowRef = signal<WindowRef | undefined>(undefined);
  let searchInputRef: InputRef | undefined;
  const pinboardDialogOpen = signal(false);
  const editingPinboard = signal<Pinboard | null>(null);
  const deletingPinboard = signal<Pinboard | null>(null);
  const editingClipId = signal<string | null>(null);
  let hadFocus = false;

  const hasOpenModal = () =>
    pinboardDialogOpen() ||
    deletingPinboard() !== null ||
    editingClipId() !== null;

  const targetPlacement = computed(() => {
    const all = displays();
    const target = resolveDrawerDisplay(
      all,
      activeDisplayId(),
      focusedWindow()?.state()?.display ?? null,
    );
    return {
      displayId: target?.id,
      bounds: computeDrawerBoundsForDisplay(target),
    };
  });

  effect(() => {
    const win = windowRef();
    if (!isDrawerOpen()) {
      hadFocus = false;
      pinboardDialogOpen.set(false);
      editingPinboard.set(null);
      deletingPinboard.set(null);
      editingClipId.set(null);
      return;
    }
    const { bounds } = targetPlacement();
    win?.setBounds({
      origin: bounds.origin,
      size: bounds.size,
      animated: false,
    });
  });

  effect(() => {
    if (!isDrawerOpen()) {
      hadFocus = false;
      return;
    }

    let active = true;
    let monitorStarted = false;
    let pollTimer: ReturnType<typeof setInterval> | undefined;
    const titleHint = t("app.name");

    const focusDrawer = () => {
      if (!active) {
        return;
      }
      windowRef()?.focus();
      if (typeof APasteEngine.activateDrawerWindow === "function") {
        void APasteEngine.activateDrawerWindow(titleHint).catch(() => false);
      }
    };

    focusDrawer();
    const focusTimer = setTimeout(focusDrawer, ACTIVATE_FOLLOWUP_MS);

    if (
      typeof APasteEngine.startOutsideClickMonitor === "function" &&
      typeof APasteEngine.drainOutsideClickDismiss === "function"
    ) {
      void APasteEngine.startOutsideClickMonitor()
        .then((started) => {
          if (!active) {
            if (started && typeof APasteEngine.stopOutsideClickMonitor === "function") {
              void APasteEngine.stopOutsideClickMonitor().catch(() => false);
            }
            return;
          }
          if (!started) {
            return;
          }
          monitorStarted = true;
          let polling = false;
          pollTimer = setInterval(() => {
            if (!active || polling || !isDrawerOpen()) {
              return;
            }
            polling = true;
            void Promise.resolve(APasteEngine.drainOutsideClickDismiss())
              .then((dismissed) => {
                if (active && dismissed && isDrawerOpen()) {
                  closeDrawer("external");
                }
              })
              .catch(() => {
                // Ignore transient polling errors.
              })
              .finally(() => {
                polling = false;
              });
          }, OUTSIDE_CLICK_POLL_MS);
        })
        .catch(() => false);
    }

    cleanup(() => {
      active = false;
      clearTimeout(focusTimer);
      if (pollTimer !== undefined) {
        clearInterval(pollTimer);
      }
      if (
        monitorStarted &&
        typeof APasteEngine.stopOutsideClickMonitor === "function"
      ) {
        void APasteEngine.stopOutsideClickMonitor().catch(() => false);
      }
    });
  });

  effect(() => {
    const msg = statusMessage();
    if (!msg) {
      return;
    }
    const timer = setTimeout(() => {
      if (statusMessage() === msg) {
        setStatusMessage(null);
      }
    }, 3500);
    cleanup(() => clearTimeout(timer));
  });

  const activeToastMessage = () => statusMessage() ?? errorMessage();

  return (
    <Window
      ref={(node) => {
        windowRef.set(node);
      }}
      id="drawer"
      kind="popup"
      title={t("app.name")}
      open={isDrawerOpen()}
      onOpenChange={({ open, reason }) => {
        if (!open) {
          closeDrawer(reason === "blur" ? "external" : "internal");
        }
      }}
      onFocusChange={({ focused }) => {
        if (focused) {
          hadFocus = true;
        } else if (hadFocus && isDrawerOpen()) {
          closeDrawer("external");
        }
      }}
      level="aboveDock"
      workspaces="all"
      frame="none"
      backdrop="hud"
      transparent
      activate
      focusable
      closeOnBlur
      closeOnEscape={!isPreviewOpen() && !hasOpenModal()}
      taskbar={false}
      display={targetPlacement().displayId}
      defaultSize={targetPlacement().bounds.size}
      defaultPosition={targetPlacement().bounds.origin}
    >
      <View
        testID="drawer-window-root"
        class="relative flex-1 gap-1.5 border-t border-border bg-surface/90 px-3 py-1.5"
      >
        <DrawerHeader
          searchInputRef={(node) => {
            searchInputRef = node;
          }}
          onOpenCreatePinboard={() => {
            editingPinboard.set(null);
            pinboardDialogOpen.set(true);
          }}
          onEditPinboard={(board) => {
            editingPinboard.set(board);
            pinboardDialogOpen.set(true);
          }}
          onDeletePinboard={(board) => {
            deletingPinboard.set(board);
          }}
        />

        <PasteStackBar />

        <CardStrip
          suppressEscape={pinboardDialogOpen() || deletingPinboard() !== null}
          editingClipId={editingClipId()}
          onFocusSearch={() => searchInputRef?.focus()}
          onStartRenameClip={(clipId) => editingClipId.set(clipId)}
          onEndRenameClip={() => editingClipId.set(null)}
        />

        <If when={activeToastMessage()}>
          {(msg) => (
            <View
              testID="drawer-status-toast"
              class="absolute right-3 bottom-2 z-20 flex-row items-center gap-2 rounded-(--radius) border border-border bg-popover px-3 py-1.5 shadow-md"
            >
              <Text
                class="text-xs font-medium select-none"
                classList={{
                  "text-danger": !statusMessage() && Boolean(errorMessage()),
                  "text-popover-foreground": Boolean(statusMessage()),
                }}
              >
                {msg()}
              </Text>
              <If when={Boolean(statusMessage())}>
                <Button
                  testID="drawer-status-dismiss"
                  variant="ghost"
                  size="icon"
                  accessibilityLabel={t("preview.close")}
                  onPress={() => setStatusMessage(null)}
                  class="size-5 rounded-full p-0"
                >
                  <Image
                    src={DISMISS_ICON_SVG}
                    class="size-3 tint-muted-foreground"
                  />
                </Button>
              </If>
            </View>
          )}
        </If>

        <QuickPreview
          onStartRenameClip={(clipId) => editingClipId.set(clipId)}
        />

        <PinboardDialog
          open={pinboardDialogOpen()}
          board={editingPinboard()}
          onClose={() => {
            pinboardDialogOpen.set(false);
            editingPinboard.set(null);
          }}
        />

        <DeletePinboardDialog
          board={deletingPinboard()}
          onClose={() => deletingPinboard.set(null)}
        />
      </View>
    </Window>
  );
}
