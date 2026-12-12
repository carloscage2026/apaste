use super::SettingsView;
use super::form::{
    error_text, field_label, muted_note, option_chip_row, settings_page, settings_toggle_row,
    surface_card,
};
use crate::theme::ApasteColors;
use crate::ui::{BadgeKind, ButtonKind, action_button, badge_el, settings_section};
use crate::views::shared::divider;
use apaste_core::model::{AppSettings, DisplayMode, ThemePreference};
use apaste_platform::hotkey::{
    HotkeySpec, format_shortcut_display, is_function_key, is_reserved_shortcut,
};
use apaste_platform::keycodes::{CapturedKeyEvent, is_modifier_code, w3c_code_to_key_name};
use gpui_kit::*;
use rust_i18n::t;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RecorderTarget {
    Drawer,
    Stack,
}

impl SettingsView {
    pub(super) fn start_recording(
        &mut self,
        target: RecorderTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.store.read(cx).platform().stop_shortcut_capture();
        self.active_recorder = Some(target);
        self.recorder_error = None;
        self.capture_gen = self.capture_gen.wrapping_add(1);
        let generation = self.capture_gen;
        self.store
            .update(cx, |s, cx| s.set_recording_shortcut(true, cx));

        let platform = self.store.read(cx).platform().clone();
        let started = platform.start_shortcut_capture().unwrap_or(false);
        self.native_capture_active = started;

        if started {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                    let events = platform.drain_captured_keys();
                    let keep_going = this
                        .update(cx, |view, cx| {
                            if view.active_recorder.is_none() || view.capture_gen != generation {
                                return false;
                            }
                            for ev in events {
                                view.handle_captured_key(ev, cx);
                                if view.active_recorder.is_none() {
                                    return false;
                                }
                            }
                            true
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        break;
                    }
                }
            })
            .detach();
        }

        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.active_recorder = None;
        self.native_capture_active = false;
        self.capture_gen = self.capture_gen.wrapping_add(1);
        self.store.read(cx).platform().stop_shortcut_capture();
        self.store
            .update(cx, |s, cx| s.set_recording_shortcut(false, cx));
        cx.notify();
    }

    fn handle_captured_key(&mut self, event: CapturedKeyEvent, cx: &mut Context<Self>) {
        if !event.is_down || is_modifier_code(&event.code) {
            return;
        }
        let Some(key) = w3c_code_to_key_name(&event.code) else {
            self.recorder_error = Some(t!("settings.shortcut.unsupported").into_owned());
            cx.notify();
            return;
        };
        self.apply_recorded_key(
            &key,
            event.modifiers.control,
            event.modifiers.alt,
            event.modifiers.shift,
            event.modifiers.platform,
            cx,
        );
    }

    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_recorder.is_none() || self.native_capture_active {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        self.apply_recorded_key(key, mods.control, mods.alt, mods.shift, mods.platform, cx);
    }

    fn apply_recorded_key(
        &mut self,
        key: &str,
        control: bool,
        alt: bool,
        shift: bool,
        platform: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.active_recorder else {
            return;
        };

        let has_mod = control || alt || shift || platform;

        if key == "escape" && !has_mod {
            self.recorder_error = None;
            self.stop_recording(cx);
            return;
        }
        if matches!(key, "backspace" | "delete") && !has_mod {
            let mut updated = self.store.read(cx).settings().clone();
            match target {
                RecorderTarget::Drawer => updated.hotkey.clear(),
                RecorderTarget::Stack => updated.stack_hotkey.clear(),
            }
            self.store.update(cx, |s, cx| s.save_settings(updated, cx));
            self.recorder_error = None;
            self.stop_recording(cx);
            return;
        }

        if is_modifier_key_name(key) {
            return;
        }

        if !has_mod && !is_function_key(key) {
            self.recorder_error = Some(t!("settings.shortcut.needsModifier").into_owned());
            cx.notify();
            return;
        }

        let raw = build_recorded_hotkey(key, control, alt, shift, platform);
        let Ok(spec) = HotkeySpec::parse(&raw) else {
            self.recorder_error = Some(t!("settings.shortcut.unsupported").into_owned());
            cx.notify();
            return;
        };

        if is_reserved_shortcut(&spec.canonical) {
            self.recorder_error = Some(t!("settings.shortcut.reserved").into_owned());
            cx.notify();
            return;
        }

        let current_settings = self.store.read(cx).settings().clone();
        let other = match target {
            RecorderTarget::Drawer => &current_settings.stack_hotkey,
            RecorderTarget::Stack => &current_settings.hotkey,
        };
        if !other.trim().is_empty()
            && HotkeySpec::parse(other)
                .ok()
                .is_some_and(|o| o.canonical == spec.canonical)
        {
            self.recorder_error = Some(t!("settings.shortcut.conflict").into_owned());
            cx.notify();
            return;
        }

        let mut updated = current_settings;
        match target {
            RecorderTarget::Drawer => updated.hotkey = raw,
            RecorderTarget::Stack => updated.stack_hotkey = raw,
        }
        self.recorder_error = None;
        self.store.update(cx, |s, cx| s.save_settings(updated, cx));
        self.stop_recording(cx);
    }

    pub(super) fn render_general_tab(
        &mut self,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let settings = self.store.read(cx).settings().clone();
        let defaults = AppSettings::default();
        let perm = self.store.read(cx).permission_status();
        let hk_status = self.store.read(cx).hotkey_status();

        let shortcuts_sec = settings_section(t!("settings.tabs.general").into_owned(), colors)
            .child(self.render_shortcut_row(
                RecorderTarget::Drawer,
                t!("settings.hotkey").into_owned(),
                &settings.hotkey,
                &defaults.hotkey,
                !hk_status.drawer_ok,
                colors,
                cx,
            ))
            .child(self.render_shortcut_row(
                RecorderTarget::Stack,
                t!("settings.stackHotkey").into_owned(),
                &settings.stack_hotkey,
                &defaults.stack_hotkey,
                !hk_status.stack_ok,
                colors,
                cx,
            ));

        let behavior_sec = settings_section(t!("settings.directPaste").into_owned(), colors)
            .child(settings_toggle_row(
                "sw-direct-paste",
                t!("settings.directPaste").into_owned(),
                Some(SharedString::from(
                    t!("settings.directPasteDesc").into_owned(),
                )),
                settings.direct_paste,
                self.store.clone(),
                |next| next.direct_paste = !next.direct_paste,
                colors,
            ))
            .child(self.render_accessibility_card(perm.accessibility_granted, colors))
            .child(divider(colors))
            .child(settings_toggle_row(
                "sw-plain-default",
                t!("settings.plainTextDefault").into_owned(),
                None,
                settings.plain_text_default,
                self.store.clone(),
                |next| next.plain_text_default = !next.plain_text_default,
                colors,
            ))
            .child(divider(colors))
            .child(settings_toggle_row(
                "sw-launch-login",
                t!("settings.launchAtLogin").into_owned(),
                None,
                settings.launch_at_login,
                self.store.clone(),
                |next| next.launch_at_login = !next.launch_at_login,
                colors,
            ));

        let theme_row = option_chip_row(
            [
                (
                    ThemePreference::System,
                    format!("theme-{}", ThemePreference::System.as_str()),
                    t!("settings.themeSystem").into_owned(),
                ),
                (
                    ThemePreference::Light,
                    format!("theme-{}", ThemePreference::Light.as_str()),
                    t!("settings.themeLight").into_owned(),
                ),
                (
                    ThemePreference::Dark,
                    format!("theme-{}", ThemePreference::Dark.as_str()),
                    t!("settings.themeDark").into_owned(),
                ),
            ],
            settings.theme_pref(),
            false,
            8.0,
            colors,
            |pref| {
                let store = self.store.clone();
                Box::new(move |_, _, cx| {
                    store.update(cx, |s, cx| {
                        let mut next = s.settings().clone();
                        next.theme = pref.as_str().to_owned();
                        s.save_settings(next, cx);
                    });
                })
            },
        );
        let appearance_sec =
            settings_section(t!("settings.theme").into_owned(), colors).child(theme_row);

        let disp_row = option_chip_row(
            [
                (
                    DisplayMode::ActiveWindow,
                    format!("disp-{}", DisplayMode::ActiveWindow.as_str()),
                    t!("settings.displayModeActiveWindow").into_owned(),
                ),
                (
                    DisplayMode::Cursor,
                    format!("disp-{}", DisplayMode::Cursor.as_str()),
                    t!("settings.displayModeCursor").into_owned(),
                ),
                (
                    DisplayMode::Primary,
                    format!("disp-{}", DisplayMode::Primary.as_str()),
                    t!("settings.displayModePrimary").into_owned(),
                ),
            ],
            settings.display_mode_pref(),
            false,
            8.0,
            colors,
            |mode| {
                let store = self.store.clone();
                Box::new(move |_, _, cx| {
                    store.update(cx, |s, cx| {
                        let mut next = s.settings().clone();
                        next.display_mode = mode.as_str().to_owned();
                        s.save_settings(next, cx);
                    });
                })
            },
        );
        let display_sec = settings_section(t!("settings.displayMode").into_owned(), colors)
            .child(disp_row)
            .child(muted_note(
                t!("settings.displayModeDesc").into_owned(),
                colors,
            ));

        settings_page()
            .child(shortcuts_sec)
            .child(behavior_sec)
            .child(appearance_sec)
            .child(display_sec)
    }

    fn render_accessibility_card(&self, granted: bool, colors: &ApasteColors) -> Div {
        let store_perm = self.store.clone();
        let mut card = surface_card(8.0, colors)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(field_label(
                        t!("settings.accessibilityStatus").into_owned(),
                        colors,
                    ))
                    .child(badge_el(
                        if granted {
                            t!("settings.accessibilityGranted").into_owned()
                        } else {
                            t!("settings.accessibilityMissing").into_owned()
                        },
                        if granted {
                            BadgeKind::Primary
                        } else {
                            BadgeKind::Danger
                        },
                        colors,
                    )),
            );
        if !granted {
            card = card.child(
                action_button(
                    "btn-req-accessibility",
                    t!("settings.accessibilityRequest").into_owned(),
                    ButtonKind::Secondary,
                    false,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    store_perm.update(cx, |s, cx| s.request_accessibility_permission(cx));
                }),
            );
        }
        card
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shortcut_row(
        &self,
        target: RecorderTarget,
        label: String,
        value: &str,
        default_val: &str,
        occupied: bool,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_recording = self.active_recorder == Some(target);
        let id_prefix = match target {
            RecorderTarget::Drawer => "drawer",
            RecorderTarget::Stack => "stack",
        };
        let display = if is_recording {
            t!("settings.shortcut.recordHint").into_owned()
        } else if value.trim().is_empty() {
            t!("settings.shortcut.empty").into_owned()
        } else {
            format_shortcut_display(value)
        };

        let store_clear = self.store.clone();
        let store_reset = self.store.clone();
        let def_owned = default_val.to_owned();

        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(field_label(label, colors))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(SharedString::from(format!("rec-{id_prefix}")))
                            .flex_1()
                            .h(px(32.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if is_recording {
                                colors.primary
                            } else {
                                colors.input
                            })
                            .bg(colors.surface)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_xs()
                            .text_color(if is_recording {
                                colors.primary
                            } else if value.trim().is_empty() {
                                colors.muted_foreground
                            } else {
                                colors.foreground
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.active_recorder == Some(target) {
                                    this.stop_recording(cx);
                                } else {
                                    this.start_recording(target, window, cx);
                                }
                            }))
                            .child(display),
                    )
                    .child(
                        action_button(
                            SharedString::from(format!("rec-clear-{id_prefix}")),
                            t!("settings.shortcut.clear").into_owned(),
                            ButtonKind::Ghost,
                            value.trim().is_empty(),
                            colors,
                        )
                        .on_click(move |_, _, cx| {
                            store_clear.update(cx, |s, cx| {
                                let mut next = s.settings().clone();
                                match target {
                                    RecorderTarget::Drawer => next.hotkey.clear(),
                                    RecorderTarget::Stack => next.stack_hotkey.clear(),
                                }
                                s.save_settings(next, cx);
                            });
                        }),
                    )
                    .child(
                        action_button(
                            SharedString::from(format!("rec-reset-{id_prefix}")),
                            t!("settings.shortcut.reset").into_owned(),
                            ButtonKind::Secondary,
                            value.eq_ignore_ascii_case(default_val),
                            colors,
                        )
                        .on_click(move |_, _, cx| {
                            store_reset.update(cx, |s, cx| {
                                let mut next = s.settings().clone();
                                match target {
                                    RecorderTarget::Drawer => next.hotkey = def_owned.clone(),
                                    RecorderTarget::Stack => next.stack_hotkey = def_owned.clone(),
                                }
                                s.save_settings(next, cx);
                            });
                        }),
                    ),
            );

        if is_recording && let Some(ref err) = self.recorder_error {
            col = col.child(error_text(err.clone(), colors));
        } else if occupied {
            col = col.child(error_text(
                t!("settings.shortcut.occupied").into_owned(),
                colors,
            ));
        }
        col
    }
}

fn is_modifier_key_name(key: &str) -> bool {
    matches!(
        key,
        "control" | "alt" | "shift" | "platform" | "super" | "meta" | "cmd"
    )
}

fn build_recorded_hotkey(
    key: &str,
    control: bool,
    alt: bool,
    shift: bool,
    platform: bool,
) -> String {
    let mut parts = Vec::new();
    if control {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if platform {
        parts.push(if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Win"
        });
    }
    let key_upper = key.to_ascii_uppercase();
    parts.push(&key_upper);
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::{build_recorded_hotkey, is_modifier_key_name};

    #[test]
    fn builds_hotkey_string_in_canonical_modifier_order() {
        assert_eq!(
            build_recorded_hotkey("v", true, false, true, false),
            "Ctrl+Shift+V"
        );
        assert_eq!(
            build_recorded_hotkey("f8", false, true, false, false),
            "Alt+F8"
        );
        let expected_plat = if cfg!(target_os = "macos") {
            "Cmd+V"
        } else {
            "Win+V"
        };
        assert_eq!(
            build_recorded_hotkey("v", false, false, false, true),
            expected_plat
        );
    }

    #[test]
    fn detects_modifier_only_key_names() {
        assert!(is_modifier_key_name("control"));
        assert!(is_modifier_key_name("shift"));
        assert!(is_modifier_key_name("meta"));
        assert!(!is_modifier_key_name("v"));
    }
}
