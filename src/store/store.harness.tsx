import path from "path";
import { mount, platform, Scroll, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { APasteEngine } from "apaste-native";
import { Button, Input } from "../ui";
import {
  activePinboardId,
  addIgnoredApp,
  appSettings,
  assignToPinboard,
  cancelRenameClip,
  clearError,
  clearHistory,
  clearPasteStack,
  clearS3TestResult,
  clipItems,
  clipTotal,
  closeDrawer,
  closePreview,
  commitRenameClip,
  copyClip,
  createPinboard,
  deleteClip,
  deletePinboard,
  editingClipId,
  engineRevision,
  errorMessage,
  getMediaDataUrl,
  ignoredApps,
  ingestTestClip,
  initEngine,
  isDrawerOpen,
  isEditingClip,
  isPasteStackEnabled,
  isPreviewOpen,
  isRecordingShortcut,
  isSavingRename,
  isSyncingS3,
  isTestingS3,
  loadMediaDataUrl,
  openDrawer,
  openPreview,
  pasteByQuickIndex,
  pasteClip,
  pasteNextFromStack,
  pasteSelected,
  pasteStackCount,
  pasteStackItems,
  permissionStatus,
  pinboards,
  previewClip,
  pushToPasteStack,
  refreshClips,
  removeFromPinboard,
  removeFromPasteStack,
  removeIgnoredApp,
  renameClip,
  renameDraft,
  s3Config,
  s3TestResult,
  saveS3Config,
  scrollToLatestSeq,
  searchQuery,
  selectIndex,
  selectNext,
  selectPrev,
  selectedClip,
  selectedIndex,
  selectedType,
  setActivePinboard,
  setRecordingShortcut,
  setRenameDraft,
  setSearchQuery,
  setSelectedType,
  setShortcutRegistrationStatus,
  setUpdateState,
  shortcutRegistrationStatus,
  startRenameClip,
  statusMessage,
  syncIfRevisionChanged,
  syncStatus,
  testS3Connection,
  togglePasteStack,
  togglePinClip,
  togglePreview,
  triggerSyncNow,
  updatePinboard,
  updateSettings,
  updateState,
} from "./index";

const SAMPLE_PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";

function makeTempDataDir(): string {
  const tmpRoot =
    process.env.TMPDIR ||
    process.env.TEMP ||
    process.env.TMP ||
    "/tmp";
  return path.join(tmpRoot, `apaste-store-test-${crypto.randomUUID()}`);
}

function isReadOnlyAccessor(fn: unknown): boolean {
  if (typeof fn !== "function") return false;
  const candidate = fn as { set?: unknown; update?: unknown };
  return candidate.set === undefined && candidate.update === undefined;
}

function StoreHarness() {
  const ready = signal(false);
  const dataDir = signal("");
  const lastBoardId = signal("");
  const lastSyncChanged = signal(false);
  const lastPasteStatus = signal("");
  const lastStackPasteItem = signal("");
  const lastThumbPath = signal("");

  const accessorsReadOnly = () =>
    [
      clipItems,
      clipTotal,
      searchQuery,
      selectedType,
      activePinboardId,
      selectedIndex,
      selectedClip,
      pinboards,
      previewClip,
      isPreviewOpen,
      editingClipId,
      isEditingClip,
      renameDraft,
      isSavingRename,
      scrollToLatestSeq,
      isDrawerOpen,
      statusMessage,
      errorMessage,
      isPasteStackEnabled,
      pasteStackItems,
      pasteStackCount,
      appSettings,
      ignoredApps,
      permissionStatus,
      updateState,
      isRecordingShortcut,
      shortcutRegistrationStatus,
      s3Config,
      syncStatus,
      s3TestResult,
      isTestingS3,
      isSyncingS3,
    ].every(isReadOnlyAccessor);

  async function handleInit() {
    const dir = makeTempDataDir();
    const info = await initEngine(dir);
    dataDir.set(info?.data_dir ?? "");
    ready.set(info !== null);
  }

  async function handleIngestSamples() {
    const now = Date.now();
    await ingestTestClip({
      text: "Clipboard architecture in Rust and NSH",
      sourceAppId: "com.microsoft.VSCode",
      sourceAppName: "VS Code",
      createdAt: now - 4000,
    });
    await ingestTestClip({
      text: "跨平台剪贴板管理器支持全文检索",
      sourceAppId: "com.apple.Notes",
      sourceAppName: "Notes",
      createdAt: now - 3000,
    });
    await ingestTestClip({
      text: "https://nsh.dev/docs/getting-started",
      sourceAppId: "com.apple.Safari",
      sourceAppName: "Safari",
      createdAt: now - 2000,
    });
    await ingestTestClip({
      text: "#2563eb",
      sourceAppId: "com.figma.Desktop",
      sourceAppName: "Figma",
      createdAt: now - 1000,
    });
    // Concealed clip must be skipped by privacy filter.
    await ingestTestClip({
      text: "top-secret-password",
      isConcealed: true,
      createdAt: now,
    });
    await refreshClips();
  }

  async function handleIngestImageAndLoadMedia() {
    const clip = await ingestTestClip({
      imageBase64: SAMPLE_PNG_BASE64,
      sourceAppId: "com.apple.Preview",
      sourceAppName: "Preview",
      createdAt: Date.now() + 500,
    });
    if (clip?.thumb_path) {
      lastThumbPath.set(clip.thumb_path);
      await loadMediaDataUrl(clip.thumb_path);
    }
  }

  async function handleCreateAndAssignBoard() {
    const board = await createPinboard("Design", "#3B82F6");
    if (!board) return;
    lastBoardId.set(board.id);
    const colorClip = clipItems().find((c) => c.item_type === "color");
    if (colorClip) {
      await assignToPinboard(colorClip.id, board.id);
    }
  }

  async function handleRenameBoard() {
    const boardId = lastBoardId();
    if (boardId) {
      await updatePinboard(boardId, { name: "Brand Tokens", color: "#0EA5E9" });
    }
  }

  async function handleDeleteBoard() {
    const boardId = lastBoardId();
    if (boardId) {
      await deletePinboard(boardId);
    }
  }

  async function handleUnassignFirstFromBoard() {
    const boardId = lastBoardId();
    const first = clipItems()[0];
    if (boardId && first) {
      await removeFromPinboard(first.id, boardId);
    }
  }

  async function handleStackWorkflow() {
    await togglePasteStack();
    const list = clipItems();
    if (list.length >= 2) {
      await pushToPasteStack(list[0].id);
      await pushToPasteStack(list[1].id);
    }
  }

  async function handleRemoveFirstFromStack() {
    const first = pasteStackItems()[0];
    if (first) {
      await removeFromPasteStack(first.id);
    }
  }

  async function handleUpdateSettingsAndPrivacy() {
    await updateSettings({
      theme: "dark",
      retention_days: 14,
      max_items: 250,
      plain_text_default: true,
    });
    await addIgnoredApp("com.example.secrets", "Secrets Vault");
    // Must be skipped by the newly added ignored app rule.
    await ingestTestClip({
      text: "vault-secret-value",
      sourceAppId: "com.example.secrets",
      sourceAppName: "Secrets Vault",
      createdAt: Date.now() + 100,
    });
  }

  async function handleExternalIngestAndSync() {
    await APasteEngine.ingestClip(
      JSON.stringify({
        text: "External background clip",
        sourceAppId: "com.apple.Terminal",
        sourceAppName: "Terminal",
        createdAt: Date.now() + 1000,
      }),
    );
    const changed = await syncIfRevisionChanged();
    lastSyncChanged.set(changed);
  }

  async function handleRenameAndPinFirst() {
    const first = clipItems()[0];
    if (!first) return;
    await renameClip(first.id, "Renamed Brand Blue");
    await togglePinClip(first.id);
  }

  async function handleDeleteFirst() {
    const first = clipItems()[0];
    if (!first) return;
    await deleteClip(first.id);
  }

  async function handlePasteFirstViaStore() {
    const first = clipItems()[0];
    if (!first) return;
    openDrawer("target-window-1");
    const res = await pasteClip(first.id, { plainTextOnly: true });
    lastPasteStatus.set(res.status);
  }

  async function handlePasteSelectedViaStore() {
    openDrawer("target-window-sel");
    const res = await pasteSelected();
    lastPasteStatus.set(res?.status ?? "none");
  }

  async function handlePasteQuickIndexZero() {
    const res = await pasteByQuickIndex(0);
    lastPasteStatus.set(res?.status ?? "none");
  }

  async function handleCopyFirstViaStore() {
    const first = clipItems()[0];
    if (!first) return;
    await copyClip(first.id, true);
  }

  async function handlePasteStackNext() {
    openDrawer("target-window-2");
    const res = await pasteNextFromStack(false);
    lastStackPasteItem.set(res?.pasted_item?.id ?? "none");
    lastPasteStatus.set(res?.paste_result.status ?? "none");
  }

  async function handleSaveS3Config() {
    await saveS3Config({
      enabled: true,
      endpoint: "https://s3.example.com/",
      region: "us-east-1",
      bucket: "apaste-store-bucket",
      prefix: "clips/",
      access_key_id: "AKIA_TEST",
      force_path_style: false,
      auto_sync_interval_mins: 15,
      sync_on_capture: true,
      sync_images: true,
      max_blob_mb: 12,
      encryption_enabled: true,
      secret_access_key: "secret-key-val",
      encryption_passphrase: "passphrase-val",
    });
  }

  return (
    <Scroll class="flex-1 bg-surface" contentClass="gap-3 p-4">
      <View class="gap-1 rounded-(--radius) border border-border bg-surface-elevated p-3">
        <Text testID="status-ready">
          {`Ready: ${ready()} | ReadOnly: ${accessorsReadOnly()}`}
        </Text>
        <Text testID="status-datadir">{`DataDir: ${dataDir()}`}</Text>
        <Text testID="status-counts">
          {`Clips: ${clipItems().length}/${clipTotal()} | Rev: ${engineRevision()} | SelectedIdx: ${selectedIndex()} | SelectedTitle: ${selectedClip()?.title ?? "none"}`}
        </Text>
        <Text testID="status-filters">
          {`Query: "${searchQuery()}" | Type: ${selectedType()} | Board: ${activePinboardId()} | Drawer: ${isDrawerOpen()} | Preview: ${isPreviewOpen()}:${previewClip()?.title ?? "none"} | Edit: ${isEditingClip()}:${editingClipId() ?? "none"}:${renameDraft()} | ScrollSeq: ${scrollToLatestSeq()}`}
        </Text>
        <Text testID="status-pinboards">
          {`Pinboards: ${pinboards().map((b) => `${b.name}:${b.item_count}`).join(",")}`}
        </Text>
        <Text testID="status-stack">
          {`StackEnabled: ${isPasteStackEnabled()} | StackCount: ${pasteStackCount()} | StackTitles: ${pasteStackItems().map((i) => i.title).join("|")}`}
        </Text>
        <Text testID="status-settings">
          {`Theme: ${appSettings().theme} | Days: ${appSettings().retention_days} | Max: ${appSettings().max_items} | Plain: ${appSettings().plain_text_default} | IgnoredHasVault: ${ignoredApps().some((a) => a.app_id === "com.example.secrets")} | IgnoredCount: ${ignoredApps().length}`}
        </Text>
        <Text testID="status-feedback">
          {`SyncChanged: ${lastSyncChanged()} | PasteStatus: ${lastPasteStatus()} | StackPasted: ${lastStackPasteItem()} | StatusMsg: ${statusMessage() ?? "none"} | ErrorMsg: ${errorMessage() ?? "none"} | UpdateStatus: ${updateState().status}`}
        </Text>
        <Text testID="status-first-clip">
          {`FirstClip: ${clipItems()[0] ? `${clipItems()[0].title}|pinned=${clipItems()[0].is_pinned}|boards=${clipItems()[0].pinboard_ids.length}` : "none"}`}
        </Text>
        <Text testID="status-media">
          {`MediaReady: ${Boolean(lastThumbPath() && getMediaDataUrl(lastThumbPath())?.startsWith("data:image/"))}`}
        </Text>
        <Text testID="status-shortcut-flags">
          {`Recording: ${isRecordingShortcut()} | HotkeyOk: ${shortcutRegistrationStatus().hotkeyOk} | StackOk: ${shortcutRegistrationStatus().stackHotkeyOk}`}
        </Text>
        <Text testID="status-s3">
          {`S3Enabled: ${s3Config().enabled} | S3Endpoint: ${s3Config().endpoint} | S3Bucket: ${s3Config().bucket} | S3Secret: ${s3Config().has_secret_key} | S3Pass: ${s3Config().has_passphrase} | SyncState: ${syncStatus().state} | SyncCounts: ${syncStatus().uploaded_count}/${syncStatus().downloaded_count}/${syncStatus().deleted_count} | SyncErr: ${syncStatus().last_error ?? "none"} | TestOk: ${s3TestResult() ? `${s3TestResult()!.ok}:${s3TestResult()!.message}` : "none"}`}
        </Text>
      </View>

      <Input
        testID="search-input"
        placeholder="Search..."
        value={searchQuery()}
        onChangeText={(text) => setSearchQuery(text)}
      />

      <View class="flex-row flex-wrap gap-2">
        <Button testID="btn-init" title="Init Engine" onPress={() => void handleInit()} />
        <Button testID="btn-ingest" title="Ingest Samples" onPress={() => void handleIngestSamples()} />
        <Button testID="btn-ingest-img" title="Ingest Image" onPress={() => void handleIngestImageAndLoadMedia()} />
        <Button testID="btn-select-next" title="Next" onPress={() => selectNext()} />
        <Button testID="btn-select-prev" title="Prev" onPress={() => selectPrev()} />
        <Button testID="btn-select-oob" title="OOB" onPress={() => selectIndex(999)} />
        <Button testID="btn-type-link" title="Type Link" onPress={() => setSelectedType("link")} />
        <Button testID="btn-type-color" title="Type Color" onPress={() => setSelectedType("color")} />
        <Button testID="btn-type-all" title="Type All" onPress={() => setSelectedType("all")} />
        <Button testID="btn-board-create" title="Create Board" onPress={() => void handleCreateAndAssignBoard()} />
        <Button testID="btn-board-rename" title="Rename Board" onPress={() => void handleRenameBoard()} />
        <Button testID="btn-board-delete" title="Delete Board" onPress={() => void handleDeleteBoard()} />
        <Button testID="btn-board-filter" title="Filter Board" onPress={() => setActivePinboard(lastBoardId())} />
        <Button testID="btn-board-all" title="History Tab" onPress={() => setActivePinboard("all")} />
        <Button testID="btn-board-unassign" title="Unassign" onPress={() => void handleUnassignFirstFromBoard()} />
        <Button testID="btn-stack-run" title="Stack Run" onPress={() => void handleStackWorkflow()} />
        <Button testID="btn-stack-remove" title="Stack Remove" onPress={() => void handleRemoveFirstFromStack()} />
        <Button testID="btn-stack-clear" title="Stack Clear" onPress={() => void clearPasteStack()} />
        <Button testID="btn-stack-toggle" title="Stack Toggle" onPress={() => void togglePasteStack()} />
        <Button testID="btn-settings-update" title="Save Settings" onPress={() => void handleUpdateSettingsAndPrivacy()} />
        <Button testID="btn-ignored-remove" title="Remove Vault" onPress={() => void removeIgnoredApp("com.example.secrets")} />
        <Button testID="btn-sync-ext" title="Sync External" onPress={() => void handleExternalIngestAndSync()} />
        <Button testID="btn-rename-pin" title="Rename & Pin" onPress={() => void handleRenameAndPinFirst()} />
        <Button testID="btn-delete-first" title="Delete First" onPress={() => void handleDeleteFirst()} />
        <Button testID="btn-clear-keep-pinned" title="Clear Unpinned" onPress={() => void clearHistory(true)} />
        <Button testID="btn-preview-toggle" title="Preview" onPress={() => togglePreview()} />
        <Button testID="btn-preview-open" title="Open Preview" onPress={() => openPreview()} />
        <Button testID="btn-preview-close" title="Close Preview" onPress={() => closePreview()} />
        <Button testID="btn-drawer-open" title="Open Drawer" onPress={() => openDrawer("win-1")} />
        <Button testID="btn-drawer-close" title="Close Drawer" onPress={() => closeDrawer()} />
        <Button testID="btn-paste-first" title="Paste First" onPress={() => void handlePasteFirstViaStore()} />
        <Button testID="btn-paste-selected" title="Paste Selected" onPress={() => void handlePasteSelectedViaStore()} />
        <Button testID="btn-paste-quick0" title="Quick Paste 0" onPress={() => void handlePasteQuickIndexZero()} />
        <Button testID="btn-copy-first" title="Copy First" onPress={() => void handleCopyFirstViaStore()} />
        <Button testID="btn-paste-stack-next" title="Paste Stack Next" onPress={() => void handlePasteStackNext()} />
        <Button testID="btn-refresh-clips" title="Refresh Clips" onPress={() => void refreshClips()} />
        <Button testID="btn-clear-error" title="Clear Error" onPress={() => clearError()} />
        <Button
          testID="btn-update-state"
          title="Set Update"
          onPress={() => setUpdateState({ status: "available", version: "0.2.0" })}
        />
        <Button
          testID="btn-toggle-recording"
          title="Toggle Recording"
          onPress={() => setRecordingShortcut(!isRecordingShortcut())}
        />
        <Button
          testID="btn-set-reg-fail"
          title="Reg Fail"
          onPress={() => {
            setShortcutRegistrationStatus("hotkey", false);
            setShortcutRegistrationStatus("stack_hotkey", false);
          }}
        />
        <Button
          testID="btn-set-reg-ok"
          title="Reg Ok"
          onPress={() => {
            setShortcutRegistrationStatus("hotkey", true);
            setShortcutRegistrationStatus("stack_hotkey", true);
          }}
        />
        <Button
          testID="btn-s3-save"
          title="Save S3"
          onPress={() => void handleSaveS3Config()}
        />
        <Button
          testID="btn-s3-test"
          title="Test S3"
          onPress={() => void testS3Connection()}
        />
        <Button
          testID="btn-s3-clear-test"
          title="Clear S3 Test"
          onPress={() => clearS3TestResult()}
        />
        <Button
          testID="btn-s3-sync"
          title="Sync S3"
          onPress={() => void triggerSyncNow()}
        />
        <Button
          testID="btn-start-rename-1"
          title="Start Rename 1"
          onPress={() => {
            const second = clipItems()[1];
            if (second) startRenameClip(second.id);
          }}
        />
        <Button
          testID="btn-set-rename-draft"
          title="Set Draft"
          onPress={() => setRenameDraft("Store Session Alias")}
        />
        <Button
          testID="btn-clear-rename-draft"
          title="Clear Draft"
          onPress={() => setRenameDraft("")}
        />
        <Button
          testID="btn-commit-rename"
          title="Commit Rename"
          onPress={() => void commitRenameClip()}
        />
        <Button
          testID="btn-cancel-rename-wrong"
          title="Cancel Wrong"
          onPress={() => cancelRenameClip("non-matching-id")}
        />
        <Button
          testID="btn-cancel-rename"
          title="Cancel Rename"
          onPress={() => cancelRenameClip()}
        />
      </View>
    </Scroll>
  );
}

mount(() =>
  platform.desktop ? (
    <Window
      id="main"
      title="aPaste Store Harness"
      defaultSize={{ width: 1200, height: 1000 }}
    >
      <StoreHarness />
    </Window>
  ) : (
    <StoreHarness />
  ),
);
