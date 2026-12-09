import path from "path";
import { mount, platform, signal, Text, View } from "nsh";
import { displays, Window } from "nsh/desktop";
import type { Pinboard } from "../store";
import {
  activePinboardId,
  clearPasteStack,
  clipItems,
  closeDrawer,
  ingestTestClip,
  initEngine,
  isDrawerOpen,
  isPasteStackEnabled,
  isPreviewOpen,
  isSettingsOpen,
  openDrawer,
  pasteStackCount,
  pinboards,
  previewClip,
  pushToPasteStack,
  refreshClips,
  selectedClip,
  selectedIndex,
  setSearchQuery,
  setSelectedType,
} from "../store";
import { Button } from "../ui";
import { DrawerWindow } from "../windows/DrawerWindow";
import {
  CardStrip,
  DeletePinboardDialog,
  DrawerHeader,
  PasteStackBar,
  PinboardDialog,
  QuickPreview,
} from "./index";

const SAMPLE_PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";

function makeTempDataDir(): string {
  const tmpRoot =
    process.env.TMPDIR ||
    process.env.TEMP ||
    process.env.TMP ||
    "/tmp";
  return path.join(tmpRoot, `apaste-drawer-test-${crypto.randomUUID()}`);
}

function DrawerHarness() {
  const ready = signal(false);
  const pinboardDialogOpen = signal(false);
  const editingPinboard = signal<Pinboard | null>(null);
  const deletingPinboard = signal<Pinboard | null>(null);
  const editingClipId = signal<string | null>(null);
  const mountDrawerWindow = signal(false);

  const hasOpenModal = () =>
    pinboardDialogOpen() || deletingPinboard() !== null;

  async function handleSeed() {
    const info = await initEngine(makeTempDataDir());
    if (!info) {
      return;
    }

    const now = Date.now();
    await ingestTestClip({
      imageBase64: SAMPLE_PNG_BASE64,
      sourceAppId: "com.apple.Preview",
      sourceAppName: "Preview",
      createdAt: now - 6000,
    });
    await ingestTestClip({
      filePaths: [
        "/tmp/alpha.txt",
        "/tmp/beta.png",
        "/tmp/gamma.pdf",
        "/tmp/delta.md",
      ],
      sourceAppId: "com.apple.finder",
      sourceAppName: "Finder",
      createdAt: now - 5000,
    });
    await ingestTestClip({
      text: "fn main() {\n    println!(\"hello\");\n}",
      sourceAppId: "com.microsoft.VSCode",
      sourceAppName: "VS Code",
      createdAt: now - 4000,
    });
    await ingestTestClip({
      text: "https://nsh.dev/docs/getting-started",
      sourceAppId: "com.apple.Safari",
      sourceAppName: "Safari",
      createdAt: now - 3000,
    });
    await ingestTestClip({
      text: "#2563eb",
      sourceAppId: "com.figma.Desktop",
      sourceAppName: "Figma",
      createdAt: now - 2000,
    });
    await ingestTestClip({
      text: "Clipboard architecture in Rust and NSH",
      sourceAppId: "com.apple.Notes",
      sourceAppName: "Notes",
      isPinned: true,
      createdAt: now - 1000,
    });

    await refreshClips();
    ready.set(true);
  }

  async function handleQueueTopTwo() {
    const list = clipItems();
    if (list.length >= 2) {
      await pushToPasteStack(list[0].id);
      await pushToPasteStack(list[1].id);
    }
  }

  const displayBoundsText = () => {
    const target = displays().find((d) => d.primary) ?? displays()[0];
    if (!target) {
      return "none";
    }
    const vb = target.visibleBounds;
    return `${Math.round(vb.origin.x)},${Math.round(vb.origin.y)},${Math.round(vb.size.width)}x${Math.round(vb.size.height)}`;
  };

  return (
    <View class="flex-1 gap-3 bg-background p-4">
      <View class="flex-row flex-wrap items-center justify-between gap-2 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <View class="flex-row flex-wrap items-center gap-2">
          <Button
            testID="btn-seed"
            variant="primary"
            size="sm"
            title="Seed Clips"
            onPress={() => void handleSeed()}
          />
          <Button
            testID="btn-queue-stack"
            variant="secondary"
            size="sm"
            title="Queue Top 2"
            onPress={() => void handleQueueTopTwo()}
          />
          <Button
            testID="btn-clear-stack-direct"
            variant="secondary"
            size="sm"
            title="Reset Stack"
            onPress={() => void clearPasteStack()}
          />
          <Button
            testID="btn-reset-filters"
            variant="secondary"
            size="sm"
            title="Reset Filters"
            onPress={() => {
              setSearchQuery("");
              setSelectedType("all");
            }}
          />
          <Button
            testID="btn-open-drawer-win"
            variant="secondary"
            size="sm"
            title="Open Drawer Window"
            onPress={() => {
              mountDrawerWindow.set(true);
              openDrawer("harness-target");
            }}
          />
          <Button
            testID="btn-close-drawer-win"
            variant="secondary"
            size="sm"
            title="Close Drawer Window"
            onPress={() => closeDrawer()}
          />
        </View>

        <Text testID="harness-status" class="text-xs text-muted-foreground">
          {`Ready: ${ready()} | Clips: ${clipItems().length} | Selected: ${selectedIndex()}:${selectedClip()?.item_type ?? "none"} | Pinboards: ${pinboards().length} | BoardOrder: ${pinboards().map((b) => b.name).join(",")} | ActiveBoard: ${activePinboardId()} | Stack: ${isPasteStackEnabled()}:${pasteStackCount()} | Preview: ${isPreviewOpen()}:${previewClip()?.item_type ?? "none"} | Settings: ${isSettingsOpen()} | DrawerWin: ${isDrawerOpen()} | Display: ${displayBoundsText()}`}
        </Text>
      </View>

      <View
        testID="drawer-panel-frame"
        class="h-[340px] gap-1.5 rounded-(--radius-panel) border border-border bg-surface px-3 py-1.5"
      >
        <DrawerHeader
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
          suppressEscape={hasOpenModal()}
          editingClipId={editingClipId()}
          onStartRenameClip={(clipId) => editingClipId.set(clipId)}
          onEndRenameClip={() => editingClipId.set(null)}
        />
      </View>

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

      <If when={mountDrawerWindow()}>
        <DrawerWindow />
      </If>
    </View>
  );
}

mount(() =>
  platform.desktop ? (
    <Window
      id="main"
      title="aPaste Drawer Harness"
      defaultSize={{ width: 1200, height: 760 }}
    >
      <DrawerHarness />
    </Window>
  ) : (
    <DrawerHarness />
  ),
);
