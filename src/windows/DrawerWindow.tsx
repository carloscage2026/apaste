import { cleanup, computed, effect, Image, signal, Text, View } from "nsh";
import type { Bounds, InputRef } from "nsh";
import {
  displays,
  focusedWindow,
  Window,
} from "nsh/desktop";
import type { Display, WindowRef } from "nsh/desktop";
import { t } from "nsh/i18n";
import {
  CardStrip,
  DrawerHeader,
  PasteStackBar,
  PinboardDialog,
  QuickPreview,
} from "../components";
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
      pinboardDialogOpen.set(false);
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
      onOpenChange={({ open }) => {
        if (!open) {
          closeDrawer();
        }
      }}
      level="aboveDock"
      workspaces="all"
      frame="none"
      backdrop="hud"
      transparent
      closeOnBlur
      closeOnEscape={!isPreviewOpen() && !pinboardDialogOpen()}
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
          onOpenCreatePinboard={() => pinboardDialogOpen.set(true)}
        />

        <PasteStackBar />

        <CardStrip
          suppressEscape={pinboardDialogOpen()}
          onFocusSearch={() => searchInputRef?.focus()}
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

        <QuickPreview />

        <PinboardDialog
          open={pinboardDialogOpen()}
          onClose={() => pinboardDialogOpen.set(false)}
        />
      </View>
    </Window>
  );
}
