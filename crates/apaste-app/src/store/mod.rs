mod clips;
mod paste_stack;
mod pinboards;
mod settings;
mod sync;
mod updater;

#[cfg(test)]
mod tests;

pub use updater::{UpdateStatus, UpdaterState};

use apaste_core::CoreEngine;
use apaste_core::error::CoreError;
use apaste_core::model::{
    AppSettings, ClipItem, IgnoredApp, PasteStackState, Pinboard, QueryParams, S3Config,
    SyncStatus, SyncTestResult,
};
use apaste_platform::{
    HotkeyController, HotkeyRegistrationStatus, PermissionStatus, PlatformService,
};
use gpui_kit::*;
use rust_i18n::t;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) const DEFAULT_CLIP_LIMIT: usize = 100;
pub(super) const MAX_CLIP_LIMIT: usize = 1000;
const STATUS_TOAST_DURATION: Duration = Duration::from_millis(3500);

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
    pub(super) engine: Arc<CoreEngine>,
    pub(super) platform: Arc<PlatformService>,
    pub(super) hotkeys: HotkeyController,

    // Clipboard & Pinboard state
    pub(super) clips: Vec<ClipItem>,
    pub(super) total_clips: usize,
    pub(super) loaded_limit: usize,
    pub(super) pinboards: Vec<Pinboard>,
    pub(super) active_pinboard_id: String,
    pub(super) selected_type: String,
    pub(super) search_query: String,
    pub(super) selected_index: usize,
    pub(super) scroll_to_latest_seq: u64,
    pub(super) monitoring_paused: bool,

    // Inline rename & modals
    pub(super) editing_clip_id: Option<String>,
    pub(super) preview_clip_id: Option<String>,
    pub(super) revealed_clip_ids: HashSet<String>,
    pub(super) pinboard_dialog: Option<PinboardDialogMode>,
    pub(super) deleting_pinboard: Option<Pinboard>,

    // Paste Stack
    pub(super) paste_stack: PasteStackState,

    // Settings, Privacy, Permissions, Hotkeys
    pub(super) settings: AppSettings,
    pub(super) ignored_apps: Vec<IgnoredApp>,
    pub(super) permission_status: PermissionStatus,
    pub(super) hotkey_status: HotkeyRegistrationStatus,
    pub(super) recording_shortcut: bool,
    pub(super) active_settings_tab: SettingsTab,

    // Cloud Sync
    pub(super) s3_config: S3Config,
    pub(super) sync_status: SyncStatus,
    pub(super) sync_testing: bool,
    pub(super) sync_running: bool,
    pub(super) sync_test_result: Option<SyncTestResult>,

    // Updater
    pub(super) updater: UpdaterState,
    /// This executable's path, read at startup before an update renames anything.
    pub(super) exe_path: Option<PathBuf>,

    // Transient feedback & focus
    pub(super) status_message: Option<String>,
    pub(super) status_seq: u64,
    pub(super) error_message: Option<String>,
    pub(super) captured_target_hint: Option<String>,
    pub(super) last_revision: u64,
    pub(super) last_capture_count: u64,
    pub(super) capture_sync_seq: u64,
    pub(super) last_external_dismiss: Option<Instant>,
    pub(super) drawer_open: bool,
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
            loaded_limit: DEFAULT_CLIP_LIMIT,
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
            revealed_clip_ids: HashSet::new(),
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

    // --- Internal Async Orchestration ---

    /// Run a fallible `CoreEngine` closure on GPUI's background executor and apply the result on
    /// the UI thread, routing errors to `set_error`.
    pub(super) fn spawn_engine_task<T, Work, OnOk>(
        &self,
        cx: &mut Context<Self>,
        work: Work,
        on_ok: OnOk,
    ) where
        T: Send + 'static,
        Work: FnOnce(Arc<CoreEngine>) -> Result<T, CoreError> + Send + 'static,
        OnOk: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { work(engine) })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(val) => on_ok(store, val, cx),
                Err(err) => store.set_error(err.to_string(), cx),
            });
        })
        .detach();
    }

    /// Reset pagination/selection and trigger a refresh after changing a query filter.
    pub(super) fn reset_filter_and_refresh(&mut self, cx: &mut Context<Self>) {
        self.loaded_limit = DEFAULT_CLIP_LIMIT;
        self.selected_index = 0;
        self.scroll_to_latest_seq = self.scroll_to_latest_seq.wrapping_add(1);
        self.refresh_all(cx);
        cx.notify();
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

    #[cfg(test)]
    pub fn total_clips(&self) -> usize {
        self.total_clips
    }

    pub fn has_more_clips(&self) -> bool {
        self.clips.len() < self.total_clips && self.loaded_limit < MAX_CLIP_LIMIT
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

    pub fn is_clip_revealed(&self, clip_id: &str) -> bool {
        self.revealed_clip_ids.contains(clip_id)
    }

    pub fn is_clip_visually_masked(&self, clip: &ClipItem) -> bool {
        clip.is_masked && !self.revealed_clip_ids.contains(&clip.id)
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
        self.revealed_clip_ids.clear();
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
        self.revealed_clip_ids.clear();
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
            cx.background_executor().timer(STATUS_TOAST_DURATION).await;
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

    // --- Monitoring & Data Refresh ---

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
        if cap != self.last_capture_count {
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

    pub fn load_more_clips(&mut self, cx: &mut Context<Self>) {
        if !self.has_more_clips() {
            return;
        }
        self.loaded_limit = (self.loaded_limit + DEFAULT_CLIP_LIMIT).min(MAX_CLIP_LIMIT);
        self.refresh_all(cx);
    }

    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        let params = self.current_query_params();
        self.spawn_engine_task(
            cx,
            move |engine| {
                let query = engine.query_items(&params)?;
                let boards = engine.list_pinboards()?;
                let stack = engine.paste_stack_state()?;
                let rev = engine.revision();
                Ok((query, boards, stack, rev))
            },
            |store, (query, boards, stack, rev), cx| {
                store.total_clips = query.total as usize;
                store.clips = query.items;
                store.pinboards = boards;
                store.paste_stack = stack;
                store.last_revision = rev;
                store.clamp_selected_index();
                cx.notify();
            },
        );
    }

    pub(super) fn clamp_selected_index(&mut self) {
        if self.clips.is_empty() {
            self.selected_index = 0;
        } else if self.selected_index >= self.clips.len() {
            self.selected_index = self.clips.len() - 1;
        }
    }

    pub(super) fn current_query_params(&self) -> QueryParams {
        QueryParams {
            search: (!self.search_query.trim().is_empty()).then(|| self.search_query.clone()),
            item_type: (self.selected_type != "all").then(|| self.selected_type.clone()),
            pinboard_id: (self.active_pinboard_id != "all")
                .then(|| self.active_pinboard_id.clone()),
            limit: Some(self.loaded_limit.clamp(DEFAULT_CLIP_LIMIT, MAX_CLIP_LIMIT) as u32),
            offset: Some(0),
        }
    }
}
