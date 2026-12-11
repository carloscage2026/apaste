use crate::theme::apply_theme_preference;
use apaste_core::CoreEngine;
use apaste_core::model::{
    AppSettings, ClipItem, IgnoredApp, PasteStackState, Pinboard, QueryParams, S3Config,
    SyncStatus, SyncTestResult,
};
use apaste_core::sync::S3SecretUpdate;
use apaste_core::updater::install::{apply_staged, can_replace_exe, stage_update};
use apaste_core::updater::{
    UpdateCheckResult, check_for_update, current_platform_key, download_update_asset,
    effective_current_version, self_update_supported, update_archive_name,
};
use apaste_platform::hotkey::HotkeyId;
use apaste_platform::{
    HotkeyController, HotkeyRegistrationStatus, PermissionStatus, PlatformService,
    build_paste_payload,
};
use gpui_kit::*;
use rust_i18n::t;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Active tab inside SettingsWindow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Privacy,
    Pinboards,
    Sync,
    Updates,
}

/// Update download/install lifecycle state.
#[derive(Debug, Clone, Default)]
pub struct UpdaterState {
    pub status: UpdateStatus,
    pub available_version: Option<String>,
    pub notes: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
    pub release_page_url: Option<String>,
    pub can_install: bool,
    pub progress: f32,
    /// The new executable, already extracted and waiting to be swapped in.
    pub staged_exe: Option<PathBuf>,
    /// The user chose to install the staged update when the app quits.
    pub install_on_quit: bool,
    pub error: Option<String>,
    check_in_flight: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Ready,
    Error,
}

/// State of an active Pinboard create/edit dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinboardDialogMode {
    Create,
    Edit {
        id: String,
        name: String,
        color: String,
    },
}

/// Reactive GPUI store owning all UI state and async bridges to `CoreEngine` + `PlatformService`.
pub struct AppStore {
    engine: Arc<CoreEngine>,
    platform: Arc<PlatformService>,
    hotkeys: HotkeyController,

    // Clipboard & Pinboard state
    clips: Vec<ClipItem>,
    total_clips: usize,
    loaded_limit: usize,
    pinboards: Vec<Pinboard>,
    active_pinboard_id: String,
    selected_type: String,
    search_query: String,
    selected_index: usize,
    scroll_to_latest_seq: u64,
    monitoring_paused: bool,

    // Inline rename & modals
    editing_clip_id: Option<String>,
    preview_clip_id: Option<String>,
    pinboard_dialog: Option<PinboardDialogMode>,
    deleting_pinboard: Option<Pinboard>,

    // Paste Stack
    paste_stack: PasteStackState,

    // Settings, Privacy, Permissions, Hotkeys
    settings: AppSettings,
    ignored_apps: Vec<IgnoredApp>,
    permission_status: PermissionStatus,
    hotkey_status: HotkeyRegistrationStatus,
    recording_shortcut: bool,
    active_settings_tab: SettingsTab,

    // Cloud Sync
    s3_config: S3Config,
    sync_status: SyncStatus,
    sync_testing: bool,
    sync_running: bool,
    sync_test_result: Option<SyncTestResult>,

    // Updater
    updater: UpdaterState,
    /// This executable's path, read at startup before an update renames anything.
    exe_path: Option<PathBuf>,

    // Transient feedback & focus
    status_message: Option<String>,
    status_seq: u64,
    error_message: Option<String>,
    captured_target_hint: Option<String>,
    last_revision: u64,
    last_capture_count: u64,
    capture_sync_seq: u64,
    last_external_dismiss: Option<Instant>,
    drawer_open: bool,
}

impl AppStore {
    pub fn new(engine: Arc<CoreEngine>, platform: Arc<PlatformService>) -> Self {
        let settings = engine.get_settings().unwrap_or_default();
        let pinboards = engine.list_pinboards().unwrap_or_default();
        let query_res = engine
            .query_items(&QueryParams::default())
            .unwrap_or_default();
        let paste_stack = engine.paste_stack_state().unwrap_or_default();
        let ignored_apps = engine.list_ignored_apps().unwrap_or_default();
        let s3_config = engine.get_s3_config().unwrap_or_default();
        let sync_status = engine.get_sync_status().unwrap_or_default();
        let permission_status = platform.permission_status();
        let last_revision = engine.revision();
        let last_capture_count = engine.capture_count();
        let monitoring_paused = engine.is_monitoring_paused();

        Self {
            engine,
            platform,
            hotkeys: HotkeyController::new(),
            total_clips: query_res.total as usize,
            loaded_limit: 100,
            clips: query_res.items,
            pinboards,
            active_pinboard_id: "all".to_owned(),
            selected_type: "all".to_owned(),
            search_query: String::new(),
            selected_index: 0,
            scroll_to_latest_seq: 0,
            monitoring_paused,
            editing_clip_id: None,
            preview_clip_id: None,
            pinboard_dialog: None,
            deleting_pinboard: None,
            paste_stack,
            settings,
            ignored_apps,
            permission_status,
            hotkey_status: HotkeyRegistrationStatus {
                drawer_ok: true,
                stack_ok: true,
            },
            recording_shortcut: false,
            active_settings_tab: SettingsTab::General,
            s3_config,
            sync_status,
            sync_testing: false,
            sync_running: false,
            sync_test_result: None,
            updater: UpdaterState::default(),
            exe_path: std::env::current_exe().ok(),
            status_message: None,
            status_seq: 0,
            error_message: None,
            captured_target_hint: None,
            last_revision,
            last_capture_count,
            capture_sync_seq: 0,
            last_external_dismiss: None,
            drawer_open: false,
        }
    }

    // --- Read-only Accessors ---

    pub fn engine(&self) -> &Arc<CoreEngine> {
        &self.engine
    }

    pub fn platform(&self) -> &Arc<PlatformService> {
        &self.platform
    }

    pub fn clips(&self) -> &[ClipItem] {
        &self.clips
    }

    #[cfg(all(test, feature = "test-support"))]
    pub fn total_clips(&self) -> usize {
        self.total_clips
    }

    pub fn has_more_clips(&self) -> bool {
        self.clips.len() < self.total_clips && self.loaded_limit < 1000
    }

    pub fn is_monitoring_paused(&self) -> bool {
        self.monitoring_paused
    }

    pub fn captured_target_hint(&self) -> Option<String> {
        self.captured_target_hint.clone()
    }

    pub fn pinboards(&self) -> &[Pinboard] {
        &self.pinboards
    }

    pub fn active_pinboard_id(&self) -> &str {
        &self.active_pinboard_id
    }

    pub fn selected_type(&self) -> &str {
        &self.selected_type
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn selected_index(&self) -> usize {
        self.selected_index
    }

    pub fn selected_clip(&self) -> Option<&ClipItem> {
        self.clips.get(self.selected_index)
    }

    pub fn scroll_to_latest_seq(&self) -> u64 {
        self.scroll_to_latest_seq
    }

    pub fn editing_clip_id(&self) -> Option<&str> {
        self.editing_clip_id.as_deref()
    }

    pub fn is_editing_clip(&self) -> bool {
        self.editing_clip_id.is_some()
    }

    pub fn preview_clip(&self) -> Option<&ClipItem> {
        let id = self.preview_clip_id.as_deref()?;
        self.clips.iter().find(|c| c.id == id)
    }

    pub fn is_preview_open(&self) -> bool {
        self.preview_clip_id.is_some()
    }

    pub fn pinboard_dialog(&self) -> Option<&PinboardDialogMode> {
        self.pinboard_dialog.as_ref()
    }

    pub fn deleting_pinboard(&self) -> Option<&Pinboard> {
        self.deleting_pinboard.as_ref()
    }

    pub fn has_open_modal(&self) -> bool {
        self.pinboard_dialog.is_some() || self.deleting_pinboard.is_some()
    }

    pub fn paste_stack(&self) -> &PasteStackState {
        &self.paste_stack
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub fn ignored_apps(&self) -> &[IgnoredApp] {
        &self.ignored_apps
    }

    pub fn permission_status(&self) -> PermissionStatus {
        self.permission_status
    }

    pub fn hotkey_status(&self) -> HotkeyRegistrationStatus {
        self.hotkey_status
    }

    pub fn active_settings_tab(&self) -> SettingsTab {
        self.active_settings_tab
    }

    pub fn s3_config(&self) -> &S3Config {
        &self.s3_config
    }

    pub fn sync_status(&self) -> &SyncStatus {
        &self.sync_status
    }

    pub fn is_sync_testing(&self) -> bool {
        self.sync_testing
    }

    pub fn is_sync_running(&self) -> bool {
        self.sync_running
    }

    pub fn sync_test_result(&self) -> Option<&SyncTestResult> {
        self.sync_test_result.as_ref()
    }

    pub fn updater(&self) -> &UpdaterState {
        &self.updater
    }

    pub fn status_message(&self) -> Option<&str> {
        self.status_message.as_deref()
    }

    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    pub fn is_drawer_open(&self) -> bool {
        self.drawer_open
    }

    pub fn was_recently_dismissed_externally(&self, window_ms: u64) -> bool {
        self.last_external_dismiss
            .is_some_and(|t| t.elapsed() < Duration::from_millis(window_ms))
    }

    // --- Window & Lifecycle Actions ---

    pub fn mark_drawer_opened(&mut self, target_hint: Option<String>, cx: &mut Context<Self>) {
        self.drawer_open = true;
        self.captured_target_hint = target_hint;
        self.selected_index = 0;
        self.scroll_to_latest_seq = self.scroll_to_latest_seq.wrapping_add(1);
        self.refresh_all(cx);
        cx.notify();
    }

    pub fn mark_drawer_closed(&mut self, external: bool, cx: &mut Context<Self>) {
        self.drawer_open = false;
        self.pinboard_dialog = None;
        self.deleting_pinboard = None;
        self.preview_clip_id = None;
        self.editing_clip_id = None;
        self.captured_target_hint = None;
        if external {
            self.last_external_dismiss = Some(Instant::now());
        }
        cx.notify();
    }

    pub fn mark_settings_opened(&mut self, tab: Option<SettingsTab>, cx: &mut Context<Self>) {
        if let Some(t) = tab {
            self.active_settings_tab = t;
        }
        self.permission_status = self.platform.permission_status();
        cx.notify();
    }

    pub fn mark_settings_closed(&mut self, cx: &mut Context<Self>) {
        if self.recording_shortcut {
            self.set_recording_shortcut(false, cx);
        }
        cx.notify();
    }

    pub fn set_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.active_settings_tab = tab;
        if self.recording_shortcut {
            self.set_recording_shortcut(false, cx);
        }
        cx.notify();
    }

    // --- Toast & Error Feedback ---

    pub fn set_status(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.status_message = Some(message.into());
        self.error_message = None;
        self.status_seq = self.status_seq.wrapping_add(1);
        let seq = self.status_seq;
        cx.notify();

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3500))
                .await;
            let _ = this.update(cx, |store, cx| {
                if store.status_seq == seq {
                    store.status_message = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn clear_status(&mut self, cx: &mut Context<Self>) {
        self.status_message = None;
        cx.notify();
    }

    pub fn set_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.error_message = Some(message.into());
        cx.notify();
    }

    pub fn clear_error(&mut self, cx: &mut Context<Self>) {
        self.error_message = None;
        cx.notify();
    }

    // --- Sync Revision & Data Refresh ---

    pub fn toggle_monitoring_paused(&mut self, cx: &mut Context<Self>) {
        let next = !self.monitoring_paused;
        self.monitoring_paused = next;
        self.engine.set_monitoring_paused(next);
        let msg = if next {
            t!("tray.pauseMonitoring").into_owned()
        } else {
            t!("tray.resumeMonitoring").into_owned()
        };
        self.set_status(msg, cx);
    }

    pub fn sync_if_revision_changed(&mut self, cx: &mut Context<Self>) {
        let rev = self.engine.revision();
        let cap = self.engine.capture_count();
        let captured_new = cap != self.last_capture_count;
        if captured_new {
            self.last_capture_count = cap;
            if self.s3_config.enabled && self.s3_config.sync_on_capture {
                self.schedule_sync_on_capture(cx);
            }
        }
        if rev != self.last_revision {
            self.last_revision = rev;
            self.refresh_all(cx);
        }
    }

    fn schedule_sync_on_capture(&mut self, cx: &mut Context<Self>) {
        self.capture_sync_seq = self.capture_sync_seq.wrapping_add(1);
        let seq = self.capture_sync_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |store, cx| {
                if store.capture_sync_seq == seq
                    && store.s3_config.enabled
                    && store.s3_config.sync_on_capture
                {
                    store.trigger_sync_now(cx);
                }
            });
        })
        .detach();
    }

    pub fn load_more_clips(&mut self, cx: &mut Context<Self>) {
        if !self.has_more_clips() {
            return;
        }
        self.loaded_limit = (self.loaded_limit + 100).min(1000);
        self.refresh_all(cx);
    }

    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        let params = self.current_query_params();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let query = engine.query_items(&params)?;
                    let boards = engine.list_pinboards()?;
                    let stack = engine.paste_stack_state()?;
                    let rev = engine.revision();
                    Ok::<_, apaste_core::error::CoreError>((query, boards, stack, rev))
                })
                .await;

            let _ = this.update(cx, |store, cx| match res {
                Ok((query, boards, stack, rev)) => {
                    store.total_clips = query.total as usize;
                    store.clips = query.items;
                    store.pinboards = boards;
                    store.paste_stack = stack;
                    store.last_revision = rev;
                    if store.clips.is_empty() {
                        store.selected_index = 0;
                    } else if store.selected_index >= store.clips.len() {
                        store.selected_index = store.clips.len() - 1;
                    }
                    cx.notify();
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    fn current_query_params(&self) -> QueryParams {
        QueryParams {
            search: (!self.search_query.trim().is_empty()).then(|| self.search_query.clone()),
            item_type: (self.selected_type != "all").then(|| self.selected_type.clone()),
            pinboard_id: (self.active_pinboard_id != "all")
                .then(|| self.active_pinboard_id.clone()),
            limit: Some(self.loaded_limit.clamp(100, 1000) as u32),
            offset: Some(0),
        }
    }

    // --- Filtering & Selection ---

    pub fn set_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.search_query == query {
            return;
        }
        self.search_query = query;
        self.loaded_limit = 100;
        self.selected_index = 0;
        self.scroll_to_latest_seq = self.scroll_to_latest_seq.wrapping_add(1);
        self.refresh_all(cx);
        cx.notify();
    }

    pub fn set_selected_type(&mut self, item_type: String, cx: &mut Context<Self>) {
        if self.selected_type == item_type {
            return;
        }
        self.selected_type = item_type;
        self.loaded_limit = 100;
        self.selected_index = 0;
        self.scroll_to_latest_seq = self.scroll_to_latest_seq.wrapping_add(1);
        self.refresh_all(cx);
        cx.notify();
    }

    pub fn set_active_pinboard(&mut self, pinboard_id: String, cx: &mut Context<Self>) {
        if self.active_pinboard_id == pinboard_id {
            return;
        }
        self.active_pinboard_id = pinboard_id;
        self.loaded_limit = 100;
        self.selected_index = 0;
        self.scroll_to_latest_seq = self.scroll_to_latest_seq.wrapping_add(1);
        self.refresh_all(cx);
        cx.notify();
    }

    pub fn cycle_pinboard(&mut self, delta: isize, cx: &mut Context<Self>) {
        let mut ids = Vec::with_capacity(self.pinboards.len() + 1);
        ids.push("all".to_owned());
        for b in &self.pinboards {
            ids.push(b.id.clone());
        }
        if ids.len() <= 1 {
            return;
        }
        let cur = ids
            .iter()
            .position(|id| id == &self.active_pinboard_id)
            .unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(ids.len() as isize) as usize;
        self.set_active_pinboard(ids[next].clone(), cx);
    }

    pub fn select_index(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.clips.is_empty() {
            self.selected_index = 0;
        } else {
            self.selected_index = idx.min(self.clips.len() - 1);
        }
        if self.selected_index + 15 >= self.clips.len() && self.has_more_clips() {
            self.load_more_clips(cx);
        }
        cx.notify();
    }

    pub fn select_first(&mut self, cx: &mut Context<Self>) {
        if !self.clips.is_empty() && self.selected_index != 0 {
            self.selected_index = 0;
            cx.notify();
        }
    }

    pub fn select_last(&mut self, cx: &mut Context<Self>) {
        if !self.clips.is_empty() {
            let last = self.clips.len() - 1;
            if self.selected_index != last {
                self.selected_index = last;
                cx.notify();
            }
            if self.has_more_clips() {
                self.load_more_clips(cx);
            }
        }
    }

    pub fn select_prev(&mut self, cx: &mut Context<Self>) {
        if self.selected_index > 0 {
            self.selected_index -= 1;
            cx.notify();
        }
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        if self.selected_index + 1 < self.clips.len() {
            self.selected_index += 1;
            if self.selected_index + 15 >= self.clips.len() && self.has_more_clips() {
                self.load_more_clips(cx);
            }
            cx.notify();
        }
    }

    // --- Inline Rename, Preview & Modals ---

    pub fn start_rename(&mut self, clip_id: String, cx: &mut Context<Self>) {
        self.editing_clip_id = Some(clip_id);
        cx.notify();
    }

    pub fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.editing_clip_id = None;
        cx.notify();
    }

    pub fn commit_rename(&mut self, clip_id: String, new_title: String, cx: &mut Context<Self>) {
        self.editing_clip_id = None;
        let cleared = new_title.trim().is_empty();
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.rename_item(&clip_id, &new_title) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(_) => {
                    let msg = if cleared {
                        t!("status.nameCleared").into_owned()
                    } else {
                        t!("status.renamed").into_owned()
                    };
                    store.set_status(msg, cx);
                    store.refresh_all(cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn open_preview(&mut self, clip_id: String, cx: &mut Context<Self>) {
        self.preview_clip_id = Some(clip_id);
        cx.notify();
    }

    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview_clip_id.is_some() {
            self.preview_clip_id = None;
        } else if let Some(clip) = self.selected_clip() {
            self.preview_clip_id = Some(clip.id.clone());
        }
        cx.notify();
    }

    pub fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_clip_id = None;
        cx.notify();
    }

    pub fn open_create_pinboard_dialog(&mut self, cx: &mut Context<Self>) {
        self.pinboard_dialog = Some(PinboardDialogMode::Create);
        cx.notify();
    }

    pub fn open_edit_pinboard_dialog(&mut self, board: &Pinboard, cx: &mut Context<Self>) {
        self.pinboard_dialog = Some(PinboardDialogMode::Edit {
            id: board.id.clone(),
            name: board.name.clone(),
            color: board.color.clone(),
        });
        cx.notify();
    }

    pub fn close_pinboard_dialog(&mut self, cx: &mut Context<Self>) {
        self.pinboard_dialog = None;
        cx.notify();
    }

    pub fn open_delete_pinboard_dialog(&mut self, board: Pinboard, cx: &mut Context<Self>) {
        self.deleting_pinboard = Some(board);
        cx.notify();
    }

    pub fn close_delete_pinboard_dialog(&mut self, cx: &mut Context<Self>) {
        self.deleting_pinboard = None;
        cx.notify();
    }

    // --- Clip Mutations & Paste ---

    pub fn copy_clip(&mut self, clip_id: String, plain_text_only: bool, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        let platform = Arc::clone(&self.platform);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let clip = engine
                        .get_active_item(&clip_id)?
                        .ok_or_else(|| apaste_core::error::CoreError::NotFound(clip_id.clone()))?;
                    let payload = build_paste_payload(&clip, engine.media(), plain_text_only)
                        .ok_or_else(|| {
                            apaste_core::error::CoreError::InvalidArgument(
                                "clip has no copyable payload".to_owned(),
                            )
                        })?;
                    platform.write_clipboard(&payload).map_err(|e| {
                        apaste_core::error::CoreError::InvalidArgument(e.to_string())
                    })?;
                    engine.mark_used(&clip.id)?;
                    Ok::<_, apaste_core::error::CoreError>(())
                })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(()) => store.set_status(t!("status.copied").into_owned(), cx),
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn paste_clip_with_target(
        &mut self,
        clip_id: String,
        plain_text_override: Option<bool>,
        target_hint: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let engine = Arc::clone(&self.engine);
        let platform = Arc::clone(&self.platform);
        let plain = plain_text_override.unwrap_or(self.settings.plain_text_default);
        let direct_paste = self.settings.direct_paste;

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let clip = engine
                        .get_active_item(&clip_id)?
                        .ok_or_else(|| apaste_core::error::CoreError::NotFound(clip_id.clone()))?;
                    let payload =
                        build_paste_payload(&clip, engine.media(), plain).ok_or_else(|| {
                            apaste_core::error::CoreError::InvalidArgument(
                                "clip has no pasteable payload".to_owned(),
                            )
                        })?;
                    platform.write_clipboard(&payload).map_err(|e| {
                        apaste_core::error::CoreError::InvalidArgument(e.to_string())
                    })?;
                    engine.mark_used(&clip.id)?;
                    let outcome = if direct_paste {
                        platform.trigger_paste(target_hint.as_deref())
                    } else {
                        apaste_platform::PasteOutcome::copied_only("Copied to clipboard")
                    };
                    Ok::<_, apaste_core::error::CoreError>(outcome)
                })
                .await;

            let _ = this.update(cx, |store, cx| match res {
                Ok(outcome) => {
                    let msg = if outcome.needs_accessibility {
                        t!("status.accessibilityFallback").into_owned()
                    } else if outcome.status == "pasted" {
                        t!("status.pasted").into_owned()
                    } else {
                        t!("status.copiedOnly").into_owned()
                    };
                    store.set_status(msg, cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn toggle_pin(&mut self, clip_id: String, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.toggle_pin(&clip_id) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(_) => store.refresh_all(cx),
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn delete_clip(&mut self, clip_id: String, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        if self.preview_clip_id.as_deref() == Some(clip_id.as_str()) {
            self.preview_clip_id = None;
        }
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.delete_item(&clip_id) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(_) => store.refresh_all(cx),
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn clear_history(&mut self, keep_pinned: bool, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.clear_history(keep_pinned) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(count) => {
                    store.scroll_to_latest_seq = store.scroll_to_latest_seq.wrapping_add(1);
                    store.set_status(t!("status.historyCleared", count = count).into_owned(), cx);
                    store.refresh_all(cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    // --- Pinboard Mutations ---

    pub fn create_pinboard(&mut self, name: String, color: Option<String>, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.create_pinboard(&name, color.as_deref()) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(_) => {
                    store.pinboard_dialog = None;
                    store.refresh_all(cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn update_pinboard(
        &mut self,
        id: String,
        name: Option<String>,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    engine.update_pinboard(&id, name.as_deref(), color.as_deref(), None)
                })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(_) => {
                    store.pinboard_dialog = None;
                    store.refresh_all(cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn delete_pinboard(&mut self, id: String, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        if self.active_pinboard_id == id {
            self.active_pinboard_id = "all".to_owned();
        }
        self.deleting_pinboard = None;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.delete_pinboard(&id) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(_) => store.refresh_all(cx),
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn reorder_pinboards(&mut self, ordered_ids: Vec<String>, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.reorder_pinboards(&ordered_ids) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(boards) => {
                    store.pinboards = boards;
                    cx.notify();
                }
                Err(err) => {
                    store.set_error(err.to_string(), cx);
                    store.refresh_all(cx);
                }
            });
        })
        .detach();
    }

    pub fn move_pinboard_by(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        let mut ids: Vec<String> = self.pinboards.iter().map(|b| b.id.clone()).collect();
        let Some(pos) = ids.iter().position(|x| x == id) else {
            return;
        };
        let target = pos as isize + delta;
        if target < 0 || target as usize >= ids.len() {
            return;
        }
        ids.swap(pos, target as usize);
        self.reorder_pinboards(ids, cx);
    }

    pub fn assign_to_pinboard(
        &mut self,
        clip_id: String,
        board_id: String,
        cx: &mut Context<Self>,
    ) {
        let board_name = self
            .pinboards
            .iter()
            .find(|b| b.id == board_id)
            .map(|b| b.name.clone())
            .unwrap_or_default();
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.assign_pinboard(&clip_id, &board_id) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(()) => {
                    store.set_status(
                        t!("status.addedToPinboard", name = board_name).into_owned(),
                        cx,
                    );
                    store.refresh_all(cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn remove_from_pinboard(
        &mut self,
        clip_id: String,
        board_id: String,
        cx: &mut Context<Self>,
    ) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.remove_from_pinboard(&clip_id, &board_id) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(()) => {
                    store.set_status(t!("status.removedFromPinboard").into_owned(), cx);
                    store.refresh_all(cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn move_clip_to_pinboard(
        &mut self,
        clip_id: String,
        from_board: String,
        to_board: String,
        cx: &mut Context<Self>,
    ) {
        let board_name = self
            .pinboards
            .iter()
            .find(|b| b.id == to_board)
            .map(|b| b.name.clone())
            .unwrap_or_default();
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    engine.assign_pinboard(&clip_id, &to_board)?;
                    engine.remove_from_pinboard(&clip_id, &from_board)
                })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(()) => {
                    store.set_status(
                        t!("status.movedToPinboard", name = board_name).into_owned(),
                        cx,
                    );
                    store.refresh_all(cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    // --- Paste Stack Actions ---

    pub fn toggle_paste_stack(&mut self, cx: &mut Context<Self>) {
        let next = !self.paste_stack.enabled;
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.set_paste_stack_enabled(next) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(state) => {
                    store.paste_stack = state;
                    cx.notify();
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn push_to_paste_stack(&mut self, clip_id: String, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.push_paste_stack(&clip_id) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(state) => {
                    store.paste_stack = state;
                    cx.notify();
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn remove_from_paste_stack_at(&mut self, index: usize, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.remove_paste_stack_at(index) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(state) => {
                    store.paste_stack = state;
                    cx.notify();
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn clear_paste_stack(&mut self, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.clear_paste_stack() })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(state) => {
                    store.paste_stack = state;
                    cx.notify();
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn paste_next_from_stack(
        &mut self,
        target_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let engine = Arc::clone(&self.engine);
        let platform = Arc::clone(&self.platform);
        let plain = self.settings.plain_text_default;
        let direct_paste = self.settings.direct_paste;
        let target_hint = target_override.or_else(|| self.captured_target_hint.clone());

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let Some(clip) = engine.pop_next_paste_stack_item()? else {
                        return Ok::<_, apaste_core::error::CoreError>((
                            None,
                            engine.paste_stack_state()?,
                        ));
                    };
                    let payload =
                        build_paste_payload(&clip, engine.media(), plain).ok_or_else(|| {
                            apaste_core::error::CoreError::InvalidArgument(
                                "clip has no pasteable payload".to_owned(),
                            )
                        })?;
                    platform.write_clipboard(&payload).map_err(|e| {
                        apaste_core::error::CoreError::InvalidArgument(e.to_string())
                    })?;
                    engine.mark_used(&clip.id)?;
                    let outcome = if direct_paste {
                        platform.trigger_paste(target_hint.as_deref())
                    } else {
                        apaste_platform::PasteOutcome::copied_only("Copied to clipboard")
                    };
                    Ok((Some(outcome), engine.paste_stack_state()?))
                })
                .await;

            let _ = this.update(cx, |store, cx| match res {
                Ok((Some(outcome), stack)) => {
                    store.paste_stack = stack;
                    let msg = if outcome.needs_accessibility {
                        t!("status.accessibilityFallback").into_owned()
                    } else {
                        t!("status.stackPasted").into_owned()
                    };
                    store.set_status(msg, cx);
                }
                Ok((None, stack)) => {
                    store.paste_stack = stack;
                    store.set_status(t!("status.stackEmpty").into_owned(), cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn handle_stack_hotkey(&mut self, cx: &mut Context<Self>) {
        if self.paste_stack.enabled && !self.paste_stack.items.is_empty() {
            let target = if self.drawer_open {
                None
            } else {
                self.platform.capture_foreground_target()
            };
            self.paste_next_from_stack(target, cx);
        } else {
            self.toggle_paste_stack(cx);
        }
    }

    // --- Settings, Privacy, Hotkeys ---

    pub fn save_settings(&mut self, updated: AppSettings, cx: &mut Context<Self>) {
        let prev_launch = self.settings.launch_at_login;
        let prev_auto_update = self.settings.auto_update;
        let normalized = updated.normalized();
        self.settings = normalized.clone();
        apply_theme_preference(normalized.theme_pref(), None, cx);

        if prev_launch != normalized.launch_at_login
            && let Err(err) =
                apaste_platform::autostart::set_launch_at_login(normalized.launch_at_login)
        {
            self.set_error(err.to_string(), cx);
        }
        if !prev_auto_update && normalized.auto_update {
            // Switching it on should not wait hours for the next scheduled check.
            self.check_updates_in_background(cx);
        }
        self.sync_hotkeys_now();

        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.save_settings(&normalized) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(saved) => {
                    store.settings = saved;
                    store.refresh_all(cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
        cx.notify();
    }

    pub fn set_recording_shortcut(&mut self, recording: bool, cx: &mut Context<Self>) {
        if !recording {
            self.platform.stop_shortcut_capture();
        }
        if self.recording_shortcut == recording {
            return;
        }
        self.recording_shortcut = recording;
        self.sync_hotkeys_now();
        cx.notify();
    }

    pub fn sync_hotkeys_now(&mut self) {
        self.hotkey_status = self.hotkeys.sync_hotkeys(
            &self.platform,
            &self.settings.hotkey,
            &self.settings.stack_hotkey,
            self.recording_shortcut,
        );
    }

    pub fn poll_hotkeys(&self) -> Vec<HotkeyId> {
        self.hotkeys.poll_events(&self.platform)
    }

    pub fn request_accessibility_permission(&mut self, cx: &mut Context<Self>) {
        let _ = self.platform.request_accessibility_permission();
        self.permission_status = self.platform.permission_status();
        cx.notify();
    }

    pub fn add_ignored_app(&mut self, app_id: String, app_name: String, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    engine.add_ignored_app(&app_id, &app_name)?;
                    engine.list_ignored_apps()
                })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(list) => {
                    store.ignored_apps = list;
                    cx.notify();
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn remove_ignored_app(&mut self, app_id: String, cx: &mut Context<Self>) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    engine.remove_ignored_app(&app_id)?;
                    engine.list_ignored_apps()
                })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(list) => {
                    store.ignored_apps = list;
                    cx.notify();
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    // --- Cloud Sync Actions ---

    pub fn save_s3_config(
        &mut self,
        config: S3Config,
        secrets: S3SecretUpdate,
        cx: &mut Context<Self>,
    ) {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.save_s3_config(&config, &secrets) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(saved) => {
                    store.s3_config = saved;
                    store.set_status(t!("settings.sync.saveConfig").into_owned(), cx);
                }
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn test_s3_connection(
        &mut self,
        config: S3Config,
        override_secret: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.sync_testing {
            return;
        }
        self.sync_testing = true;
        self.sync_test_result = None;
        cx.notify();

        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(
                    async move { engine.test_s3_connection(&config, override_secret.as_deref()) },
                )
                .await;
            let _ = this.update(cx, |store, cx| {
                store.sync_testing = false;
                store.sync_test_result = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn trigger_sync_now(&mut self, cx: &mut Context<Self>) {
        if self.sync_running || !self.s3_config.enabled {
            return;
        }
        self.sync_running = true;
        self.sync_status.state = "syncing".to_owned();
        cx.notify();

        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.sync_now() })
                .await;
            let _ = this.update(cx, |store, cx| {
                store.sync_running = false;
                match res {
                    Ok(status) => {
                        store.sync_status = status;
                        store.refresh_all(cx);
                    }
                    Err(err) => {
                        store.sync_status.state = "error".to_owned();
                        store.sync_status.last_error = Some(err.to_string());
                        store.set_error(err.to_string(), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // --- Updater Actions ---

    /// Check now, on the user's request. Errors are shown in the Updates tab.
    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.run_update_check(false, cx);
    }

    /// Check from the periodic timer, or when auto-update is switched on. Does nothing unless
    /// auto-update is enabled and this build can replace itself. A failed check is only logged,
    /// since nobody asked for it and there is nobody to show the error to.
    pub fn check_updates_in_background(&mut self, cx: &mut Context<Self>) {
        if self.settings.auto_update && self_update_supported() {
            self.run_update_check(true, cx);
        }
    }

    fn run_update_check(&mut self, background: bool, cx: &mut Context<Self>) {
        // An update that is already downloaded is not replaced by another check.
        if self.updater.check_in_flight
            || matches!(
                self.updater.status,
                UpdateStatus::Checking | UpdateStatus::Downloading | UpdateStatus::Ready
            )
        {
            return;
        }
        self.updater.check_in_flight = true;
        if !background {
            self.updater.status = UpdateStatus::Checking;
            self.updater.error = None;
            cx.notify();
        }

        let current_ver = effective_current_version(env!("CARGO_PKG_VERSION"));
        let channel = self.settings.update_channel_pref();
        let exe_path = self.exe_path.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let result = check_for_update(&current_ver, channel)?;
                    // Installing needs a writable install folder, so find out before offering
                    // a download rather than after it.
                    let replaceable = exe_path.as_deref().is_some_and(can_replace_exe);
                    Ok::<_, apaste_core::error::CoreError>((result, replaceable))
                })
                .await;
            let _ = this.update(cx, |store, cx| {
                store.updater.check_in_flight = false;
                match res {
                    Ok((
                        UpdateCheckResult {
                            available_version: Some(ver),
                            notes,
                            download_url,
                            sha256,
                            size,
                            release_page_url,
                            can_install,
                            ..
                        },
                        replaceable,
                    )) => {
                        store.updater.status = UpdateStatus::Available;
                        store.updater.available_version = Some(ver);
                        store.updater.notes = notes;
                        store.updater.download_url = download_url;
                        store.updater.sha256 = sha256;
                        store.updater.size = size;
                        store.updater.release_page_url = Some(release_page_url);
                        store.updater.can_install = can_install && replaceable;
                        cx.notify();
                        if store.settings.auto_update && store.updater.can_install {
                            store.start_download(cx);
                        }
                    }
                    Ok(_) => {
                        store.updater.status = UpdateStatus::UpToDate;
                        store.updater.available_version = None;
                        cx.notify();
                    }
                    Err(err) if background => {
                        tracing::warn!("background update check failed: {err}");
                    }
                    Err(err) => {
                        store.updater.status = UpdateStatus::Error;
                        store.updater.error = Some(err.to_string());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Download the update the last check found, on the user's request.
    pub fn download_update(&mut self, cx: &mut Context<Self>) {
        self.start_download(cx);
    }

    /// Download the update, then extract the new executable next to this one so that installing
    /// it is only a rename.
    fn start_download(&mut self, cx: &mut Context<Self>) {
        if self.updater.status == UpdateStatus::Downloading {
            return;
        }
        let (Some(url), Some(sha256), Some(version), Some(exe_path)) = (
            self.updater.download_url.clone(),
            self.updater.sha256.clone(),
            self.updater.available_version.clone(),
            self.exe_path.clone(),
        ) else {
            return;
        };
        let size = self.updater.size;
        let archive = self
            .engine
            .data_dir()
            .join("updates")
            .join(update_archive_name(&version, current_platform_key()));
        self.updater.status = UpdateStatus::Downloading;
        self.updater.progress = 0.0;
        self.updater.error = None;
        cx.notify();

        // The download runs on a worker thread, which reports through this counter in
        // thousandths. A second task copies it into the UI state a few times a second.
        let progress = Arc::new(AtomicU32::new(0));
        let reported = Arc::clone(&progress);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let downloading = this
                    .update(cx, |store, cx| {
                        if store.updater.status != UpdateStatus::Downloading {
                            return false;
                        }
                        store.updater.progress = reported.load(Ordering::Relaxed) as f32 / 1000.0;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !downloading {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    download_update_asset(&url, &sha256, size, &archive, |p| {
                        progress.store((p * 1000.0) as u32, Ordering::Relaxed);
                    })?;
                    stage_update(&archive, &exe_path)
                })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(staged) => {
                    store.updater.status = UpdateStatus::Ready;
                    store.updater.progress = 1.0;
                    store.updater.staged_exe = Some(staged);
                    let version = store.updater.available_version.clone().unwrap_or_default();
                    store.set_status(t!("status.updateReady", version = version).into_owned(), cx);
                    cx.notify();
                    // Lets an end-to-end test take the "Install & Restart" path without a
                    // mouse. Compiled out of release builds.
                    #[cfg(debug_assertions)]
                    if std::env::var_os("APASTE_E2E_RESTART_AFTER_STAGE").is_some() {
                        store.install_update_and_restart(cx);
                    }
                }
                Err(err) => {
                    tracing::warn!("downloading the update failed: {err}");
                    store.updater.status = UpdateStatus::Error;
                    store.updater.error = Some(err.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Swap the downloaded executable in now and restart into it.
    pub fn install_update_and_restart(&mut self, cx: &mut Context<Self>) {
        let (Some(staged), Some(exe)) = (self.updater.staged_exe.clone(), self.exe_path.clone())
        else {
            return;
        };
        match apply_staged(&staged, &exe) {
            Ok(()) => {
                self.updater.staged_exe = None;
                self.updater.install_on_quit = false;
                self.updater.status = UpdateStatus::Idle;
                self.updater.available_version = None;
                // `restart` waits for this process to exit before starting the new executable,
                // which it must: a second instance would hit the single-instance lock and exit.
                cx.set_restart_path(exe);
                cx.restart();
            }
            Err(err) => {
                tracing::error!("installing the update failed: {err}");
                self.updater.status = UpdateStatus::Error;
                self.updater.error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    /// Install the downloaded update when the app quits, instead of right now.
    pub fn schedule_install_on_quit(&mut self, cx: &mut Context<Self>) {
        if self.updater.staged_exe.is_none() {
            return;
        }
        self.updater.install_on_quit = true;
        self.set_status(t!("status.installOnQuit").into_owned(), cx);
        cx.notify();
    }

    /// Called as the app quits: swap in the downloaded update if the user asked for that or
    /// automatic updates are on. It is two renames, so it fits in the time quitting allows.
    pub fn apply_pending_update_on_quit(&mut self) {
        if !(self.updater.install_on_quit || self.settings.auto_update) {
            return;
        }
        let (Some(staged), Some(exe)) = (self.updater.staged_exe.take(), self.exe_path.clone())
        else {
            return;
        };
        match apply_staged(&staged, &exe) {
            Ok(()) => tracing::info!("installed the downloaded update on quit"),
            Err(err) => tracing::warn!("could not install the update on quit: {err}"),
        }
    }
}
