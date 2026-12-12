use super::WindowCoordinator;
use crate::store::SettingsTab;
use apaste_platform::hotkey::HotkeyId;
use apaste_platform::tray::{TrayAction, TrayController, TrayLabels};
use gpui_kit::App;
use rust_i18n::t;
use std::time::Duration;

const TRAY_ICON_PNG: &[u8] = include_bytes!("../../../../assets/icon.png");
const EVENT_POLL_INTERVAL: Duration = Duration::from_millis(40);
const REVISION_SYNC_EVERY_N_TICKS: u64 = 7;
const EXTERNAL_DISMISS_DEBOUNCE_MS: u64 = 250;

fn build_tray_labels() -> TrayLabels {
    TrayLabels {
        tooltip: t!("tray.tooltip").into_owned(),
        show_window: t!("tray.showWindow").into_owned(),
        pause_monitoring: t!("tray.pauseMonitoring").into_owned(),
        resume_monitoring: t!("tray.resumeMonitoring").into_owned(),
        paste_stack: t!("drawer.pasteStackToggle").into_owned(),
        sync_now: t!("tray.syncNow").into_owned(),
        settings: t!("common.settings").into_owned(),
        check_updates: t!("settings.checkUpdates").into_owned(),
        quit: t!("common.quit").into_owned(),
    }
}

impl WindowCoordinator {
    pub fn install_tray(&self, cx: &App) {
        let labels = build_tray_labels();
        let store = self.store.read(cx);
        let stack_on = store.paste_stack().enabled;
        let sync_on = store.s3_config().enabled;
        let paused = store.is_monitoring_paused();
        if let Ok(controller) =
            TrayController::new(TRAY_ICON_PNG, &labels, stack_on, sync_on, paused)
        {
            *self.tray.borrow_mut() = Some(controller);
        }
    }

    /// Start background UI-thread event pumps (hotkeys 40ms, tray 40ms, revision/outside-click 40ms).
    pub fn start_event_loops(&self, cx: &mut App) {
        let coord = self.clone();
        cx.spawn(async move |cx| {
            let mut ticks = 0u64;
            loop {
                cx.background_executor().timer(EVENT_POLL_INTERVAL).await;
                ticks = ticks.wrapping_add(1);

                cx.update(|cx| {
                    coord.poll_and_dispatch_hotkeys(cx);
                    coord.poll_outside_click_dismiss(cx);
                    coord.poll_and_dispatch_tray_actions(cx);

                    // Revision sync & tray state every ~280ms
                    if ticks.is_multiple_of(REVISION_SYNC_EVERY_N_TICKS) {
                        coord
                            .store
                            .update(cx, |s, cx| s.sync_if_revision_changed(cx));
                        coord.sync_tray_state(cx);
                    }
                });
            }
        })
        .detach();
    }

    fn poll_and_dispatch_hotkeys(&self, cx: &mut App) {
        let hotkeys = self.store.read(cx).poll_hotkeys();
        for hk in hotkeys {
            match hk {
                HotkeyId::Drawer => self.toggle_drawer(None, cx),
                HotkeyId::PasteStack => self.dispatch_paste_stack_hotkey(cx),
            }
        }
    }

    fn dispatch_paste_stack_hotkey(&self, cx: &mut App) {
        let should_pop = {
            let s = self.store.read(cx);
            s.paste_stack().enabled && !s.paste_stack().items.is_empty()
        };
        if should_pop && self.store.read(cx).is_drawer_open() {
            let target = self.store.read(cx).captured_target_hint();
            self.close_drawer(false, cx);
            self.store.update(cx, |s, cx| {
                s.paste_next_from_stack(target, cx);
            });
        } else {
            self.store.update(cx, |s, cx| s.handle_stack_hotkey(cx));
        }
    }

    fn poll_outside_click_dismiss(&self, cx: &mut App) {
        if self.store.read(cx).is_drawer_open()
            && self.store.read(cx).platform().take_outside_click_dismiss()
        {
            self.close_drawer(true, cx);
        }
    }

    fn poll_and_dispatch_tray_actions(&self, cx: &mut App) {
        let tray_actions = self
            .tray
            .borrow()
            .as_ref()
            .map(|t| t.poll_actions())
            .unwrap_or_default();
        for action in tray_actions {
            self.dispatch_tray_action(action, cx);
        }
    }

    fn dispatch_tray_action(&self, action: TrayAction, cx: &mut App) {
        match action {
            TrayAction::ToggleDrawer { tray_bounds } => {
                let dismissed_recently = self
                    .store
                    .read(cx)
                    .was_recently_dismissed_externally(EXTERNAL_DISMISS_DEBOUNCE_MS);
                if !self.store.read(cx).is_drawer_open() && dismissed_recently {
                    return;
                }
                self.toggle_drawer(tray_bounds, cx);
            }
            TrayAction::ToggleMonitoring => {
                self.store
                    .update(cx, |s, cx| s.toggle_monitoring_paused(cx));
                if let Some(ref tray) = *self.tray.borrow() {
                    tray.set_monitoring_paused(self.store.read(cx).is_monitoring_paused());
                }
            }
            TrayAction::TogglePasteStack => {
                self.store.update(cx, |s, cx| s.toggle_paste_stack(cx));
            }
            TrayAction::SyncNow => {
                self.store.update(cx, |s, cx| s.trigger_sync_now(cx));
            }
            TrayAction::OpenSettings => {
                self.open_settings(None, cx);
            }
            TrayAction::CheckUpdates => {
                self.open_settings(Some(SettingsTab::Updates), cx);
                self.store.update(cx, |s, cx| s.check_updates(cx));
            }
            TrayAction::Quit => {
                cx.quit();
            }
        }
    }

    fn sync_tray_state(&self, cx: &App) {
        if let Some(ref tray) = *self.tray.borrow() {
            let store = self.store.read(cx);
            tray.set_monitoring_paused(store.is_monitoring_paused());
            tray.set_paste_stack_checked(store.paste_stack().enabled);
            tray.set_sync_enabled(store.s3_config().enabled);
        }
    }
}
