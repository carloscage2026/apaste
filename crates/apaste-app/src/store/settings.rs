use super::AppStore;
use crate::theme::apply_theme_preference;
use apaste_core::model::AppSettings;
use apaste_platform::hotkey::HotkeyId;
use gpui_kit::Context;

impl AppStore {
    pub fn save_settings(&mut self, updated: AppSettings, cx: &mut Context<Self>) {
        let prev_launch = self.settings.launch_at_login;
        let prev_auto_update = self.settings.auto_update;
        let normalized = updated.normalized();
        self.settings = normalized.clone();
        apply_theme_preference(normalized.theme_pref(), None, cx);

        if !prev_auto_update && normalized.auto_update {
            // Switching it on should not wait hours for the next scheduled check.
            self.check_updates_in_background(cx);
        }
        self.sync_hotkeys_now();

        let launch_changed = prev_launch != normalized.launch_at_login;
        let launch_enabled = normalized.launch_at_login;
        self.spawn_engine_task(
            cx,
            move |engine| {
                let autostart_err = if launch_changed {
                    apaste_platform::autostart::set_launch_at_login(launch_enabled)
                        .err()
                        .map(|e| e.to_string())
                } else {
                    None
                };
                let saved = engine.save_settings(&normalized)?;
                Ok((saved, autostart_err))
            },
            |store, (saved, autostart_err), cx| {
                store.settings = saved;
                if let Some(err) = autostart_err {
                    store.set_error(err, cx);
                }
                store.refresh_all(cx);
            },
        );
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
        self.spawn_engine_task(
            cx,
            move |engine| {
                engine.add_ignored_app(&app_id, &app_name)?;
                engine.list_ignored_apps()
            },
            |store, list, cx| {
                store.ignored_apps = list;
                cx.notify();
            },
        );
    }

    pub fn remove_ignored_app(&mut self, app_id: String, cx: &mut Context<Self>) {
        self.spawn_engine_task(
            cx,
            move |engine| {
                engine.remove_ignored_app(&app_id)?;
                engine.list_ignored_apps()
            },
            |store, list, cx| {
                store.ignored_apps = list;
                cx.notify();
            },
        );
    }
}
