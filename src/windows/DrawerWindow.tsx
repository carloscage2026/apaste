import { cleanup, effect, Image, signal, Text, untracked, View } from "nsh";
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
  closeDrawer,
  errorMessage,
  isDrawerOpen,
  isPreviewOpen,
  setStatusMessage,
  statusMessage,
} from "../store";
import { Button } from "../ui";

/** Fixed height in points for the Paste-style bottom floating drawer. */
export const DRAWER_HEIGHT = 340;

const DISMISS_ICON_SVG =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='2.25' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M18 6 6 18'/%3E%3Cpath d='m6 6 12 12'/%3E%3C/svg%3E";

/**
 * Computes full-width bottom-docked screen bounds using the active or primary
 * display's `visibleBounds` so the drawer never overlaps the taskbar or Dock.
 */
export function computeDrawerBounds(allDisplays: readonly Display[]): Bounds {
  const activeDisplay = focusedWindow()?.state()?.display ?? null;
  const target =
    activeDisplay ?? allDisplays.find((d) => d.primary) ?? allDisplays[0];

  if (!target) {
    return {
      origin: { x: 0, y: 560 },
      size: { width: 1200, height: DRAWER_HEIGHT },
    };
  }

  const vb = target.visibleBounds;
  const width = Math.max(320, Math.round(vb.size.width));
  const height = Math.min(
    DRAWER_HEIGHT,
    Math.max(240, Math.round(vb.size.height)),
  );
  const x = Math.round(vb.origin.x);
  const y = Math.round(vb.origin.y + Math.max(0, vb.size.height - height));

  return {
    origin: { x, y },
    size: { width, height },
  };
}

/**
 * Paste-style bottom floating clipboard history drawer window (`340` pt tall,
 * spanning the active/primary display's visible width).
 */
export function DrawerWindow() {
  const windowRef = signal<WindowRef | undefined>(undefined);
  let searchInputRef: InputRef | undefined;
  const pinboardDialogOpen = signal(false);

  const initialBounds = untracked(() => computeDrawerBounds(displays()));

  effect(() => {
    const win = windowRef();
    if (!isDrawerOpen()) {
      pinboardDialogOpen.set(false);
      return;
    }
    const bounds = computeDrawerBounds(displays());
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
      defaultSize={initialBounds.size}
      defaultPosition={initialBounds.origin}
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
