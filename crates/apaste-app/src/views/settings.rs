use crate::formatters::format_absolute_time;
use crate::store::{AppStore, SettingsTab, UpdateStatus};
use crate::theme::{ApasteColors, PINBOARD_COLOR_PALETTE, parse_hex_color};
use crate::ui::{
    BadgeKind, ButtonKind, action_button, badge_el, pill_chip, settings_section, toggle_switch_row,
};
use apaste_core::model::{AppSettings, DisplayMode, S3Config, ThemePreference, UpdateChannel};
use apaste_core::sync::S3SecretUpdate;
use apaste_platform::hotkey::{
    HotkeySpec, format_shortcut_display, is_function_key, is_reserved_shortcut,
};
use apaste_platform::keycodes::{CapturedKeyEvent, is_modifier_code, w3c_code_to_key_name};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecorderTarget {
    Drawer,
    Stack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum S3ProviderPreset {
    Aws,
    R2,
    Minio,
    Oss,
    Cos,
    Custom,
}

impl S3ProviderPreset {
    fn infer(cfg: &S3Config) -> Self {
        let ep = cfg.endpoint.trim().to_ascii_lowercase();
        let region = cfg.region.trim().to_ascii_lowercase();
        if ep.contains("amazonaws.com") {
            Self::Aws
        } else if ep.contains("r2.cloudflarestorage.com") || region == "auto" {
            Self::R2
        } else if ep.contains("127.0.0.1:9000") || ep.contains("localhost:9000") {
            Self::Minio
        } else if ep.contains("aliyuncs.com") {
            Self::Oss
        } else if ep.contains("myqcloud.com") {
            Self::Cos
        } else {
            Self::Custom
        }
    }
}

/// 5-tab Settings window view (`660×540`).
pub struct SettingsView {
    store: Entity<AppStore>,
    focus_handle: FocusHandle,

    // Shortcut recorder state
    active_recorder: Option<RecorderTarget>,
    recorder_error: Option<String>,
    native_capture_active: bool,
    capture_gen: u64,

    // Privacy inputs
    retention_input: Entity<InputState>,
    max_items_input: Entity<InputState>,
    ignored_id_input: Entity<InputState>,
    ignored_name_input: Entity<InputState>,

    // Pinboards inputs
    new_pb_name_input: Entity<InputState>,
    new_pb_color: String,
    renaming_pb_id: Option<String>,
    rename_pb_input: Entity<InputState>,

    // S3 Sync form state
    s3_draft: S3Config,
    s3_preset: S3ProviderPreset,
    s3_endpoint_input: Entity<InputState>,
    s3_region_input: Entity<InputState>,
    s3_bucket_input: Entity<InputState>,
    s3_prefix_input: Entity<InputState>,
    s3_access_key_input: Entity<InputState>,
    s3_secret_input: Entity<InputState>,
    s3_max_blob_input: Entity<InputState>,
    s3_passphrase_input: Entity<InputState>,

    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(store: Entity<AppStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let settings = store.read(cx).settings().clone();
        let s3 = store.read(cx).s3_config().clone();
        let s3_preset = S3ProviderPreset::infer(&s3);

        let retention_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(settings.retention_days.to_string())
        });
        let max_items_input =
            cx.new(|cx| InputState::new(window, cx).default_value(settings.max_items.to_string()));
        let ignored_id_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("settings.addAppId").into_owned())
        });
        let ignored_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("settings.addAppName").into_owned())
        });

        let new_pb_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("drawer.newPinboardPlaceholder").into_owned())
        });
        let rename_pb_input = cx.new(|cx| InputState::new(window, cx));

        let s3_endpoint_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.sync.endpointPlaceholder").into_owned())
                .default_value(s3.endpoint.clone())
        });
        let s3_region_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("us-east-1")
                .default_value(s3.region.clone())
        });
        let s3_bucket_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.sync.bucket").into_owned())
                .default_value(s3.bucket.clone())
        });
        let s3_prefix_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("apaste/")
                .default_value(s3.prefix.clone())
        });
        let s3_access_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.sync.accessKeyId").into_owned())
                .default_value(s3.access_key_id.clone())
        });
        let secret_ph = if s3.has_secret_key {
            t!("settings.sync.secretSavedPlaceholder").into_owned()
        } else {
            t!("settings.sync.secretAccessKey").into_owned()
        };
        let s3_secret_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(secret_ph)
        });
        let s3_max_blob_input =
            cx.new(|cx| InputState::new(window, cx).default_value(s3.max_blob_mb.to_string()));
        let pass_ph = if s3.has_passphrase {
            t!("settings.sync.passphraseSavedPlaceholder").into_owned()
        } else {
            t!("settings.sync.encryptionPassphrase").into_owned()
        };
        let s3_passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(pass_ph)
        });

        let sub = cx.observe(&store, |_, _, cx| cx.notify());
        let act_sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && this.active_recorder.is_some() {
                this.stop_recording(cx);
            }
        });

        Self {
            store,
            focus_handle,
            active_recorder: None,
            recorder_error: None,
            native_capture_active: false,
            capture_gen: 0,
            retention_input,
            max_items_input,
            ignored_id_input,
            ignored_name_input,
            new_pb_name_input,
            new_pb_color: PINBOARD_COLOR_PALETTE[0].to_owned(),
            renaming_pb_id: None,
            rename_pb_input,
            s3_draft: s3,
            s3_preset,
            s3_endpoint_input,
            s3_region_input,
            s3_bucket_input,
            s3_prefix_input,
            s3_access_key_input,
            s3_secret_input,
            s3_max_blob_input,
            s3_passphrase_input,
            _subscriptions: vec![sub, act_sub],
        }
    }

    fn start_recording(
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

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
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

    fn handle_key_down(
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

        if matches!(
            key,
            "control" | "alt" | "shift" | "platform" | "super" | "meta" | "cmd"
        ) {
            return;
        }

        if !has_mod && !is_function_key(key) {
            self.recorder_error = Some(t!("settings.shortcut.needsModifier").into_owned());
            cx.notify();
            return;
        }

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
        let raw = parts.join("+");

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

    fn collect_s3_draft(&self, cx: &App) -> S3Config {
        let mut cfg = self.s3_draft.clone();
        cfg.endpoint = self.s3_endpoint_input.read(cx).value().trim().to_owned();
        let reg = self.s3_region_input.read(cx).value().trim().to_owned();
        cfg.region = if reg.is_empty() {
            "us-east-1".to_owned()
        } else {
            reg
        };
        cfg.bucket = self.s3_bucket_input.read(cx).value().trim().to_owned();
        let pref = self.s3_prefix_input.read(cx).value().trim().to_owned();
        cfg.prefix = if pref.is_empty() {
            "apaste/".to_owned()
        } else {
            pref
        };
        cfg.access_key_id = self.s3_access_key_input.read(cx).value().trim().to_owned();
        cfg.max_blob_mb = self
            .s3_max_blob_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .unwrap_or(10);
        cfg
    }

    fn apply_s3_preset(
        &mut self,
        preset: S3ProviderPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.s3_preset = preset;
        match preset {
            S3ProviderPreset::Aws => {
                self.s3_draft.force_path_style = false;
                self.s3_endpoint_input.update(cx, |i, cx| {
                    i.set_value("https://s3.amazonaws.com", window, cx)
                });
                self.s3_region_input
                    .update(cx, |i, cx| i.set_value("us-east-1", window, cx));
            }
            S3ProviderPreset::R2 => {
                self.s3_draft.force_path_style = true;
                self.s3_region_input
                    .update(cx, |i, cx| i.set_value("auto", window, cx));
            }
            S3ProviderPreset::Minio => {
                self.s3_draft.force_path_style = true;
                self.s3_endpoint_input
                    .update(cx, |i, cx| i.set_value("http://127.0.0.1:9000", window, cx));
                self.s3_region_input
                    .update(cx, |i, cx| i.set_value("us-east-1", window, cx));
            }
            S3ProviderPreset::Oss => {
                self.s3_draft.force_path_style = false;
                self.s3_region_input
                    .update(cx, |i, cx| i.set_value("cn-hangzhou", window, cx));
            }
            S3ProviderPreset::Cos => {
                self.s3_draft.force_path_style = false;
                self.s3_region_input
                    .update(cx, |i, cx| i.set_value("ap-guangzhou", window, cx));
            }
            S3ProviderPreset::Custom => {}
        }
        cx.notify();
    }

    fn render_general_tab(&mut self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let settings = self.store.read(cx).settings().clone();
        let defaults = AppSettings::default();
        let perm = self.store.read(cx).permission_status();
        let hk_status = self.store.read(cx).hotkey_status();

        // Shortcuts section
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

        // Behavior section
        let s_direct = settings.clone();
        let s_plain = settings.clone();
        let s_login = settings.clone();
        let store_b1 = self.store.clone();
        let store_b2 = self.store.clone();
        let store_b3 = self.store.clone();
        let store_perm = self.store.clone();

        let mut perm_card = div()
            .w_full()
            .rounded(px(6.))
            .border_1()
            .border_color(colors.border)
            .bg(colors.surface)
            .px(px(12.))
            .py(px(8.))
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
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.foreground)
                            .child(t!("settings.accessibilityStatus").into_owned()),
                    )
                    .child(badge_el(
                        if perm.accessibility_granted {
                            t!("settings.accessibilityGranted").into_owned()
                        } else {
                            t!("settings.accessibilityMissing").into_owned()
                        },
                        if perm.accessibility_granted {
                            BadgeKind::Primary
                        } else {
                            BadgeKind::Danger
                        },
                        colors,
                    )),
            );
        if !perm.accessibility_granted {
            perm_card = perm_card.child(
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

        let behavior_sec = settings_section(t!("settings.directPaste").into_owned(), colors)
            .child(
                toggle_switch_row(
                    "sw-direct-paste",
                    t!("settings.directPaste").into_owned(),
                    Some(SharedString::from(
                        t!("settings.directPasteDesc").into_owned(),
                    )),
                    settings.direct_paste,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    let mut next = s_direct.clone();
                    next.direct_paste = !next.direct_paste;
                    store_b1.update(cx, |s, cx| s.save_settings(next, cx));
                }),
            )
            .child(perm_card)
            .child(div().h(px(1.)).bg(colors.border))
            .child(
                toggle_switch_row(
                    "sw-plain-default",
                    t!("settings.plainTextDefault").into_owned(),
                    None,
                    settings.plain_text_default,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    let mut next = s_plain.clone();
                    next.plain_text_default = !next.plain_text_default;
                    store_b2.update(cx, |s, cx| s.save_settings(next, cx));
                }),
            )
            .child(div().h(px(1.)).bg(colors.border))
            .child(
                toggle_switch_row(
                    "sw-launch-login",
                    t!("settings.launchAtLogin").into_owned(),
                    None,
                    settings.launch_at_login,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    let mut next = s_login.clone();
                    next.launch_at_login = !next.launch_at_login;
                    store_b3.update(cx, |s, cx| s.save_settings(next, cx));
                }),
            );

        // Theme section
        let theme_opts = [
            (
                ThemePreference::System,
                t!("settings.themeSystem").into_owned(),
            ),
            (
                ThemePreference::Light,
                t!("settings.themeLight").into_owned(),
            ),
            (ThemePreference::Dark, t!("settings.themeDark").into_owned()),
        ];
        let mut theme_row = div().flex().flex_row().items_center().gap(px(8.));
        for (pref, label) in theme_opts {
            let selected = settings.theme_pref() == pref;
            let s_clone = settings.clone();
            let store_t = self.store.clone();
            theme_row = theme_row.child(
                pill_chip(
                    SharedString::from(format!("theme-{}", pref.as_str())),
                    label,
                    selected,
                    None,
                    None,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    let mut next = s_clone.clone();
                    next.theme = pref.as_str().to_owned();
                    store_t.update(cx, |s, cx| s.save_settings(next, cx));
                }),
            );
        }
        let appearance_sec =
            settings_section(t!("settings.theme").into_owned(), colors).child(theme_row);

        // Display mode section
        let display_opts = [
            (
                DisplayMode::ActiveWindow,
                t!("settings.displayModeActiveWindow").into_owned(),
            ),
            (
                DisplayMode::Cursor,
                t!("settings.displayModeCursor").into_owned(),
            ),
            (
                DisplayMode::Primary,
                t!("settings.displayModePrimary").into_owned(),
            ),
        ];
        let mut disp_row = div().flex().flex_row().items_center().gap(px(8.));
        for (mode, label) in display_opts {
            let selected = settings.display_mode_pref() == mode;
            let s_clone = settings.clone();
            let store_d = self.store.clone();
            disp_row = disp_row.child(
                pill_chip(
                    SharedString::from(format!("disp-{}", mode.as_str())),
                    label,
                    selected,
                    None,
                    None,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    let mut next = s_clone.clone();
                    next.display_mode = mode.as_str().to_owned();
                    store_d.update(cx, |s, cx| s.save_settings(next, cx));
                }),
            );
        }
        let display_sec = settings_section(t!("settings.displayMode").into_owned(), colors)
            .child(disp_row)
            .child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(t!("settings.displayModeDesc").into_owned()),
            );

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(shortcuts_sec)
            .child(behavior_sec)
            .child(appearance_sec)
            .child(display_sec)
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
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.foreground)
                    .child(label),
            )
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
            col = col.child(div().text_xs().text_color(colors.danger).child(err.clone()));
        } else if occupied {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(colors.danger)
                    .child(t!("settings.shortcut.occupied").into_owned()),
            );
        }
        col
    }

    fn render_privacy_tab(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let ignored = self.store.read(cx).ignored_apps().to_vec();
        let status = self.store.read(cx).status_message().map(str::to_owned);
        let store_clear = self.store.clone();

        let retention_sec = settings_section(t!("settings.tabs.privacy").into_owned(), colors)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.foreground)
                                    .child(t!("settings.retentionDays").into_owned()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(6.))
                                    .child(div().flex_1().child(Input::new(&self.retention_input)))
                                    .child(
                                        action_button(
                                            "save-retention",
                                            "✓",
                                            ButtonKind::Secondary,
                                            false,
                                            colors,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                if let Ok(days) = this
                                                    .retention_input
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .parse::<u32>()
                                                {
                                                    let mut next =
                                                        this.store.read(cx).settings().clone();
                                                    next.retention_days = days;
                                                    this.store.update(cx, |s, cx| {
                                                        s.save_settings(next, cx)
                                                    });
                                                }
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.foreground)
                                    .child(t!("settings.maxItems").into_owned()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap(px(6.))
                                    .child(div().flex_1().child(Input::new(&self.max_items_input)))
                                    .child(
                                        action_button(
                                            "save-max-items",
                                            "✓",
                                            ButtonKind::Secondary,
                                            false,
                                            colors,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                if let Ok(max_items) = this
                                                    .max_items_input
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .parse::<u32>()
                                                {
                                                    let mut next =
                                                        this.store.read(cx).settings().clone();
                                                    next.max_items = max_items;
                                                    this.store.update(cx, |s, cx| {
                                                        s.save_settings(next, cx)
                                                    });
                                                }
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            )
            .child(div().h(px(1.)).bg(colors.border))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(t!("settings.clearHistoryConfirm").into_owned()),
                    )
                    .child(
                        action_button(
                            "btn-clear-history",
                            t!("settings.clearHistory").into_owned(),
                            ButtonKind::Danger,
                            false,
                            colors,
                        )
                        .on_click(move |_, _, cx| {
                            store_clear.update(cx, |s, cx| s.clear_history(true, cx));
                        }),
                    ),
            )
            .when_some(status, |d, msg| {
                d.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colors.primary)
                        .child(msg),
                )
            });

        let mut ignored_sec = settings_section(
            format!("{} ({})", t!("settings.ignoredApps"), ignored.len()),
            colors,
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .gap(px(8.))
                .child(div().flex_1().child(Input::new(&self.ignored_id_input)))
                .child(div().flex_1().child(Input::new(&self.ignored_name_input)))
                .child(
                    action_button(
                        "btn-add-ignored",
                        t!("settings.addApp").into_owned(),
                        ButtonKind::Primary,
                        false,
                        colors,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        let id = this.ignored_id_input.read(cx).value().trim().to_owned();
                        if id.is_empty() {
                            return;
                        }
                        let name = this.ignored_name_input.read(cx).value().trim().to_owned();
                        this.store
                            .update(cx, |s, cx| s.add_ignored_app(id, name, cx));
                        this.ignored_id_input
                            .update(cx, |i, cx| i.set_value("", window, cx));
                        this.ignored_name_input
                            .update(cx, |i, cx| i.set_value("", window, cx));
                    })),
                ),
        );

        for app in ignored {
            let aid = app.app_id.clone();
            let store_rm = self.store.clone();
            ignored_sec = ignored_sec.child(
                div()
                    .w_full()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.surface)
                    .px(px(12.))
                    .py(px(6.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.foreground)
                                    .child(app.app_name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.muted_foreground)
                                    .child(app.app_id),
                            ),
                    )
                    .child(
                        action_button(
                            SharedString::from(format!("rm-app-{aid}")),
                            t!("common.delete").into_owned(),
                            ButtonKind::Ghost,
                            false,
                            colors,
                        )
                        .on_click(move |_, _, cx| {
                            store_rm.update(cx, |s, cx| s.remove_ignored_app(aid.clone(), cx));
                        }),
                    ),
            );
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(retention_sec)
            .child(ignored_sec)
    }

    fn render_pinboards_tab(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let boards = self.store.read(cx).pinboards().to_vec();

        let mut swatches = div().flex().flex_row().items_center().gap(px(6.));
        for hex in PINBOARD_COLOR_PALETTE {
            let selected = self.new_pb_color.eq_ignore_ascii_case(hex);
            let dot = parse_hex_color(hex).unwrap_or(colors.primary);
            let hex_owned = hex.to_owned();
            swatches = swatches.child(
                div()
                    .id(SharedString::from(format!("settings-pb-color-{hex}")))
                    .size(px(26.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(selected, |d| d.border_2().border_color(colors.primary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.new_pb_color = hex_owned.clone();
                        cx.notify();
                    }))
                    .child(div().size(px(16.)).rounded_full().bg(dot)),
            );
        }

        let create_sec = settings_section(t!("drawer.newPinboardTitle").into_owned(), colors)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(div().flex_1().child(Input::new(&self.new_pb_name_input)))
                    .child(
                        action_button(
                            "settings-create-pb",
                            t!("drawer.addPinboard").into_owned(),
                            ButtonKind::Primary,
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            let name = this.new_pb_name_input.read(cx).value().trim().to_owned();
                            if name.is_empty() {
                                return;
                            }
                            let color = Some(this.new_pb_color.clone());
                            this.store
                                .update(cx, |s, cx| s.create_pinboard(name, color, cx));
                            this.new_pb_name_input
                                .update(cx, |i, cx| i.set_value("", window, cx));
                        })),
                    ),
            )
            .child(swatches);

        let mut list_sec = settings_section(
            format!("{} ({})", t!("settings.tabs.pinboards"), boards.len()),
            colors,
        );

        for board in boards {
            let dot = parse_hex_color(&board.color).unwrap_or(colors.primary);
            let is_renaming = self.renaming_pb_id.as_deref() == Some(board.id.as_str());
            let bid_start = board.id.clone();
            let bname_init = board.name.clone();
            let bid_save = board.id.clone();
            let bid_del = board.id.clone();
            let store_del = self.store.clone();

            let row = if is_renaming {
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().child(Input::new(&self.rename_pb_input)))
                    .child(
                        action_button(
                            SharedString::from(format!("pb-ren-save-{}", board.id)),
                            t!("drawer.savePinboard").into_owned(),
                            ButtonKind::Primary,
                            false,
                            colors,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let name = this.rename_pb_input.read(cx).value().trim().to_owned();
                            if !name.is_empty() {
                                this.store.update(cx, |s, cx| {
                                    s.update_pinboard(bid_save.clone(), Some(name), None, cx);
                                });
                            }
                            this.renaming_pb_id = None;
                            cx.notify();
                        })),
                    )
                    .child(
                        action_button(
                            SharedString::from(format!("pb-ren-cancel-{}", board.id)),
                            t!("preview.close").into_owned(),
                            ButtonKind::Secondary,
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.renaming_pb_id = None;
                            cx.notify();
                        })),
                    )
            } else {
                div()
                    .w_full()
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
                            .child(div().size(px(10.)).rounded_full().bg(dot))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.foreground)
                                    .child(board.name.clone()),
                            )
                            .child(badge_el(
                                board.item_count.to_string(),
                                BadgeKind::Muted,
                                colors,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.))
                            .child(
                                action_button(
                                    SharedString::from(format!("pb-ren-{}", board.id)),
                                    t!("card.rename").into_owned(),
                                    ButtonKind::Secondary,
                                    false,
                                    colors,
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.renaming_pb_id = Some(bid_start.clone());
                                        this.rename_pb_input.update(cx, |i, cx| {
                                            i.set_value(bname_init.clone(), window, cx);
                                            i.focus(window, cx);
                                        });
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                action_button(
                                    SharedString::from(format!("pb-del-{}", board.id)),
                                    t!("common.delete").into_owned(),
                                    ButtonKind::Danger,
                                    false,
                                    colors,
                                )
                                .on_click(move |_, _, cx| {
                                    store_del
                                        .update(cx, |s, cx| s.delete_pinboard(bid_del.clone(), cx));
                                }),
                            ),
                    )
            };

            list_sec = list_sec.child(
                div()
                    .w_full()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.surface)
                    .px(px(12.))
                    .py(px(8.))
                    .child(row),
            );
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(create_sec)
            .child(list_sec)
    }

    fn render_sync_tab(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let saved_enabled = self.store.read(cx).s3_config().enabled;
        let sync_status = self.store.read(cx).sync_status().clone();
        let testing = self.store.read(cx).is_sync_testing();
        let syncing = self.store.read(cx).is_sync_running();
        let test_result = self.store.read(cx).sync_test_result().cloned();

        let enable_sec = settings_section(t!("settings.sync.title").into_owned(), colors).child(
            toggle_switch_row(
                "sw-s3-enable",
                t!("settings.sync.enable").into_owned(),
                Some(SharedString::from(
                    t!("settings.sync.enableDesc").into_owned(),
                )),
                self.s3_draft.enabled,
                colors,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.s3_draft.enabled = !this.s3_draft.enabled;
                cx.notify();
            })),
        );

        let presets = [
            (
                S3ProviderPreset::Aws,
                t!("settings.sync.presetAws").into_owned(),
            ),
            (
                S3ProviderPreset::R2,
                t!("settings.sync.presetR2").into_owned(),
            ),
            (
                S3ProviderPreset::Minio,
                t!("settings.sync.presetMinio").into_owned(),
            ),
            (
                S3ProviderPreset::Oss,
                t!("settings.sync.presetOss").into_owned(),
            ),
            (
                S3ProviderPreset::Cos,
                t!("settings.sync.presetCos").into_owned(),
            ),
            (
                S3ProviderPreset::Custom,
                t!("settings.sync.presetCustom").into_owned(),
            ),
        ];
        let mut preset_row = div().flex().flex_row().flex_wrap().gap(px(6.));
        for (p, label) in presets {
            preset_row = preset_row.child(
                pill_chip(
                    SharedString::from(format!("s3-preset-{p:?}")),
                    label,
                    self.s3_preset == p,
                    None,
                    None,
                    colors,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.apply_s3_preset(p, window, cx);
                })),
            );
        }

        let creds_sec = settings_section(t!("settings.sync.providerPreset").into_owned(), colors)
            .child(preset_row)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(div().flex_1().child(Input::new(&self.s3_endpoint_input)))
                    .child(div().w(px(140.)).child(Input::new(&self.s3_region_input))),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(div().flex_1().child(Input::new(&self.s3_bucket_input)))
                    .child(div().w(px(150.)).child(Input::new(&self.s3_prefix_input))),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(div().flex_1().child(Input::new(&self.s3_access_key_input)))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.s3_secret_input).mask_toggle()),
                    ),
            )
            .child(
                toggle_switch_row(
                    "sw-s3-path-style",
                    t!("settings.sync.forcePathStyle").into_owned(),
                    None,
                    self.s3_draft.force_path_style,
                    colors,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.s3_draft.force_path_style = !this.s3_draft.force_path_style;
                    cx.notify();
                })),
            );

        let intervals = [
            (0u32, t!("settings.sync.intervalOff").into_owned()),
            (5, t!("settings.sync.interval5m").into_owned()),
            (15, t!("settings.sync.interval15m").into_owned()),
            (30, t!("settings.sync.interval30m").into_owned()),
        ];
        let mut interval_row = div().flex().flex_row().flex_wrap().gap(px(6.));
        for (mins, label) in intervals {
            interval_row = interval_row.child(
                pill_chip(
                    SharedString::from(format!("s3-int-{mins}")),
                    label,
                    self.s3_draft.auto_sync_interval_mins == mins,
                    None,
                    None,
                    colors,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.s3_draft.auto_sync_interval_mins = mins;
                    cx.notify();
                })),
            );
        }

        let behavior_sec =
            settings_section(t!("settings.sync.autoSync").into_owned(), colors)
                .child(interval_row)
                .child(div().h(px(1.)).bg(colors.border))
                .child(
                    toggle_switch_row(
                        "sw-s3-on-capture",
                        t!("settings.sync.syncOnCapture").into_owned(),
                        None,
                        self.s3_draft.sync_on_capture,
                        colors,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.s3_draft.sync_on_capture = !this.s3_draft.sync_on_capture;
                        cx.notify();
                    })),
                )
                .child(div().h(px(1.)).bg(colors.border))
                .child(
                    toggle_switch_row(
                        "sw-s3-images",
                        t!("settings.sync.syncImages").into_owned(),
                        None,
                        self.s3_draft.sync_images,
                        colors,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.s3_draft.sync_images = !this.s3_draft.sync_images;
                        cx.notify();
                    })),
                )
                .child(div().w(px(180.)).child(
                    Input::new(&self.s3_max_blob_input).disabled(!self.s3_draft.sync_images),
                ));

        let mut enc_sec =
            settings_section(t!("settings.sync.encryptionEnable").into_owned(), colors).child(
                toggle_switch_row(
                    "sw-s3-enc",
                    t!("settings.sync.encryptionEnable").into_owned(),
                    Some(SharedString::from(
                        t!("settings.sync.encryptionDesc").into_owned(),
                    )),
                    self.s3_draft.encryption_enabled,
                    colors,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.s3_draft.encryption_enabled = !this.s3_draft.encryption_enabled;
                    cx.notify();
                })),
            );
        if self.s3_draft.encryption_enabled {
            enc_sec = enc_sec.child(Input::new(&self.s3_passphrase_input).mask_toggle());
        }

        let status_badge = match sync_status.state.as_str() {
            "syncing" => badge_el(
                t!("settings.sync.syncing").into_owned(),
                BadgeKind::Primary,
                colors,
            ),
            "success" => badge_el(
                t!("settings.sync.statusSuccess").into_owned(),
                BadgeKind::Primary,
                colors,
            ),
            "error" => badge_el(
                t!("settings.sync.statusError").into_owned(),
                BadgeKind::Danger,
                colors,
            ),
            _ => badge_el(
                t!("settings.sync.statusIdle").into_owned(),
                BadgeKind::Muted,
                colors,
            ),
        };

        let last_synced_str = sync_status
            .last_synced_at
            .map(format_absolute_time)
            .unwrap_or_else(|| t!("settings.sync.neverSynced").into_owned());
        let summary = t!(
            "settings.sync.syncSummary",
            uploaded = sync_status.uploaded_count,
            downloaded = sync_status.downloaded_count,
            deleted = sync_status.deleted_count
        )
        .into_owned();

        let store_sync = self.store.clone();
        let mut actions_sec = settings_section(t!("settings.sync.syncNow").into_owned(), colors)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(
                        action_button(
                            "btn-s3-save",
                            t!("settings.sync.saveConfig").into_owned(),
                            ButtonKind::Primary,
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            let cfg = this.collect_s3_draft(cx);
                            let sec = this.s3_secret_input.read(cx).value().to_string();
                            let pass = this.s3_passphrase_input.read(cx).value().to_string();
                            let secrets = S3SecretUpdate {
                                secret_access_key: (!sec.is_empty()).then_some(sec),
                                encryption_passphrase: (!pass.is_empty()).then_some(pass),
                            };
                            this.store
                                .update(cx, |s, cx| s.save_s3_config(cfg, secrets, cx));
                            this.s3_secret_input
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            this.s3_passphrase_input
                                .update(cx, |i, cx| i.set_value("", window, cx));
                        })),
                    )
                    .child(
                        action_button(
                            "btn-s3-test",
                            if testing {
                                t!("settings.sync.testingConnection").into_owned()
                            } else {
                                t!("settings.sync.testConnection").into_owned()
                            },
                            ButtonKind::Secondary,
                            testing || syncing,
                            colors,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let cfg = this.collect_s3_draft(cx);
                            let sec = this.s3_secret_input.read(cx).value().to_string();
                            this.store.update(cx, |s, cx| {
                                s.test_s3_connection(cfg, (!sec.is_empty()).then_some(sec), cx);
                            });
                        })),
                    )
                    .child(
                        action_button(
                            "btn-s3-now",
                            if syncing {
                                t!("settings.sync.syncing").into_owned()
                            } else {
                                t!("settings.sync.syncNow").into_owned()
                            },
                            ButtonKind::Secondary,
                            testing || syncing || !saved_enabled,
                            colors,
                        )
                        .on_click(move |_, _, cx| {
                            store_sync.update(cx, |s, cx| s.trigger_sync_now(cx));
                        }),
                    ),
            );

        if let Some(res) = test_result {
            actions_sec = actions_sec.child(
                div()
                    .w_full()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if res.ok { colors.border } else { colors.danger })
                    .bg(colors.surface)
                    .px(px(10.))
                    .py(px(6.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(badge_el(
                        if res.ok {
                            t!("settings.sync.testSuccess").into_owned()
                        } else {
                            t!("settings.sync.testFailed").into_owned()
                        },
                        if res.ok {
                            BadgeKind::Primary
                        } else {
                            BadgeKind::Danger
                        },
                        colors,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if res.ok {
                                colors.foreground
                            } else {
                                colors.danger
                            })
                            .child(format!("{} ({} ms)", res.message, res.latency_ms)),
                    ),
            );
        }

        actions_sec = actions_sec
            .child(div().h(px(1.)).bg(colors.border))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(status_badge)
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(format!(
                                "{}: {last_synced_str}",
                                t!("settings.sync.lastSynced")
                            )),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(summary),
            )
            .when_some(sync_status.last_error, |d, err| {
                d.child(div().text_xs().text_color(colors.danger).child(err))
            });

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(enable_sec)
            .child(creds_sec)
            .child(behavior_sec)
            .child(enc_sec)
            .child(actions_sec)
    }

    fn render_updates_tab(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let settings = self.store.read(cx).settings().clone();
        let upd = self.store.read(cx).updater().clone();
        let current_ver =
            apaste_core::updater::effective_current_version(env!("CARGO_PKG_VERSION"));

        let channels = [
            (
                UpdateChannel::Stable,
                t!("settings.channelStable").into_owned(),
            ),
            (UpdateChannel::Beta, t!("settings.channelBeta").into_owned()),
        ];
        let mut ch_row = div().flex().flex_row().gap(px(8.));
        for (ch, label) in channels {
            let s_clone = settings.clone();
            let store_c = self.store.clone();
            ch_row = ch_row.child(
                pill_chip(
                    SharedString::from(format!("upd-ch-{}", ch.as_str())),
                    label,
                    settings.update_channel_pref() == ch,
                    None,
                    None,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    let mut next = s_clone.clone();
                    next.update_channel = ch.as_str().to_owned();
                    store_c.update(cx, |s, cx| s.save_settings(next, cx));
                }),
            );
        }
        let ch_sec =
            settings_section(t!("settings.updateChannel").into_owned(), colors).child(ch_row);

        let s_auto = settings.clone();
        let store_auto = self.store.clone();
        let auto_sec = settings_section(t!("settings.autoUpdate").into_owned(), colors).child(
            toggle_switch_row(
                "sw-auto-update",
                t!("settings.autoUpdate").into_owned(),
                Some(SharedString::from(
                    t!("settings.autoUpdateDesc").into_owned(),
                )),
                settings.auto_update,
                colors,
            )
            .on_click(move |_, _, cx| {
                let mut next = s_auto.clone();
                next.auto_update = !next.auto_update;
                store_auto.update(cx, |s, cx| s.save_settings(next, cx));
            }),
        );

        let store_check = self.store.clone();
        let store_dl = self.store.clone();
        let store_install = self.store.clone();
        let store_on_quit = self.store.clone();
        let busy = matches!(
            upd.status,
            UpdateStatus::Checking | UpdateStatus::Downloading
        );

        let mut header_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.foreground)
                    .child("aPaste"),
            )
            .child(badge_el(
                format!("v{current_ver}"),
                BadgeKind::Muted,
                colors,
            ));
        if let Some(ref ver) = upd.available_version {
            header_row = header_row.child(badge_el(format!("v{ver}"), BadgeKind::Primary, colors));
        }

        let status_line: Option<Div> = match upd.status {
            UpdateStatus::Checking => Some(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(t!("settings.checkingUpdates").into_owned()),
            ),
            UpdateStatus::UpToDate => Some(
                div()
                    .text_xs()
                    .text_color(colors.success)
                    .child(t!("settings.upToDate").into_owned()),
            ),
            UpdateStatus::Available => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.foreground)
                            .child(t!("settings.updateAvailable").into_owned()),
                    )
                    .when_some(upd.notes.clone(), |d, n| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .child(shorten_notes(&n)),
                        )
                    }),
            ),
            UpdateStatus::Downloading => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_xs().text_color(colors.foreground).child(format!(
                        "{} {}%",
                        t!("settings.downloading"),
                        (upd.progress * 100.0).round() as u32
                    )))
                    .child(
                        div()
                            .w_full()
                            .h(px(8.))
                            .rounded_full()
                            .bg(colors.muted)
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(upd.progress.clamp(0.0, 1.0)))
                                    .bg(colors.primary),
                            ),
                    ),
            ),
            UpdateStatus::Ready => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.success)
                            .child(
                                t!(
                                    "settings.updateReady",
                                    version = upd.available_version.clone().unwrap_or_default()
                                )
                                .into_owned(),
                            ),
                    )
                    .when(upd.install_on_quit || settings.auto_update, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .child(t!("settings.installOnQuitScheduled").into_owned()),
                        )
                    }),
            ),
            UpdateStatus::Error => Some(
                div()
                    .text_xs()
                    .text_color(colors.danger)
                    .child(upd.error.clone().unwrap_or_default()),
            ),
            UpdateStatus::Idle => None,
        };

        let mut btn_row = div().flex().flex_row().gap(px(8.)).child(
            action_button(
                "btn-check-updates",
                t!("settings.checkUpdates").into_owned(),
                if matches!(upd.status, UpdateStatus::Available | UpdateStatus::Ready) {
                    ButtonKind::Secondary
                } else {
                    ButtonKind::Primary
                },
                busy,
                colors,
            )
            .on_click(move |_, _, cx| {
                store_check.update(cx, |s, cx| s.check_updates(cx));
            }),
        );

        if upd.status == UpdateStatus::Available {
            let release_url = upd.release_page_url.clone();
            let can_install = upd.can_install;
            btn_row = btn_row.child(
                action_button(
                    "btn-download-update",
                    t!("settings.downloadUpdate").into_owned(),
                    ButtonKind::Primary,
                    false,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    if can_install {
                        store_dl.update(cx, |s, cx| s.download_update(cx));
                    } else if let Some(ref url) = release_url {
                        cx.open_url(url);
                    }
                }),
            );
        } else if upd.status == UpdateStatus::Ready {
            btn_row = btn_row
                .child(
                    action_button(
                        "btn-install-restart",
                        t!("settings.installAndRestart").into_owned(),
                        ButtonKind::Primary,
                        false,
                        colors,
                    )
                    .on_click(move |_, _, cx| {
                        store_install.update(cx, |s, cx| s.install_update_and_restart(cx));
                    }),
                )
                .child(
                    action_button(
                        "btn-install-quit",
                        t!("settings.installOnQuit").into_owned(),
                        ButtonKind::Secondary,
                        upd.install_on_quit,
                        colors,
                    )
                    .on_click(move |_, _, cx| {
                        store_on_quit.update(cx, |s, cx| s.schedule_install_on_quit(cx));
                    }),
                );
        }

        let mut status_sec =
            settings_section(t!("settings.tabs.updates").into_owned(), colors).child(header_row);
        if let Some(line) = status_line {
            status_sec = status_sec.child(line);
        }
        status_sec = status_sec.child(btn_row);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(ch_sec)
            .child(auto_sec)
            .child(status_sec)
    }
}

/// Release notes are the changelog section for the version, which can run long. The Updates tab
/// shows the start of it, cut at a line boundary.
fn shorten_notes(notes: &str) -> String {
    const MAX_CHARS: usize = 600;
    if notes.chars().count() <= MAX_CHARS {
        return notes.to_owned();
    }
    let head: String = notes.chars().take(MAX_CHARS).collect();
    let cut = head.rfind('\n').unwrap_or(head.len());
    format!("{}…", head[..cut].trim_end())
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = ApasteColors::current(cx);
        let active_tab = self.store.read(cx).active_settings_tab();
        let error = self.store.read(cx).error_message().map(str::to_owned);

        let tabs = [
            (
                SettingsTab::General,
                t!("settings.tabs.general").into_owned(),
            ),
            (
                SettingsTab::Privacy,
                t!("settings.tabs.privacy").into_owned(),
            ),
            (
                SettingsTab::Pinboards,
                t!("settings.tabs.pinboards").into_owned(),
            ),
            (SettingsTab::Sync, t!("settings.tabs.sync").into_owned()),
            (
                SettingsTab::Updates,
                t!("settings.tabs.updates").into_owned(),
            ),
        ];

        let mut tab_bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .p(px(4.))
            .rounded(px(8.))
            .bg(colors.muted);

        for (tab, label) in tabs {
            let selected = active_tab == tab;
            tab_bar = tab_bar.child(
                div()
                    .id(SharedString::from(format!("settings-tab-{tab:?}")))
                    .h(px(28.))
                    .px(px(12.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .when(selected, |d| {
                        d.bg(colors.surface)
                            .text_color(colors.foreground)
                            .shadow_xs()
                    })
                    .when(!selected, |d| {
                        d.text_color(colors.muted_foreground)
                            .hover(|s| s.text_color(colors.foreground))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.stop_recording(cx);
                        this.store.update(cx, |s, cx| s.set_settings_tab(tab, cx));
                    }))
                    .child(label),
            );
        }

        let body_content = match active_tab {
            SettingsTab::General => self.render_general_tab(&colors, cx),
            SettingsTab::Privacy => self.render_privacy_tab(&colors, cx),
            SettingsTab::Pinboards => self.render_pinboards_tab(&colors, cx),
            SettingsTab::Sync => self.render_sync_tab(&colors, cx),
            SettingsTab::Updates => self.render_updates_tab(&colors, cx),
        };

        let store_dismiss_err = self.store.clone();
        let mut root = div()
            .id("settings-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .bg(colors.surface)
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .border_b_1()
                    .border_color(colors.border)
                    .bg(colors.surface_elevated)
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(10.))
                    .child(tab_bar),
            );

        if let Some(err) = error {
            root = root.child(
                div()
                    .w_full()
                    .border_b_1()
                    .border_color(colors.danger)
                    .bg(colors.danger.opacity(0.1))
                    .px(px(20.))
                    .py(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(colors.danger).child(err))
                    .child(
                        action_button(
                            "settings-err-dismiss",
                            t!("preview.close").into_owned(),
                            ButtonKind::Ghost,
                            false,
                            &colors,
                        )
                        .on_click(move |_, _, cx| {
                            store_dismiss_err.update(cx, |s, cx| s.clear_error(cx));
                        }),
                    ),
            );
        }

        root.child(
            div()
                .id("settings-scroll-body")
                .flex_1()
                .w_full()
                .p(px(20.))
                .child(body_content)
                .overflow_y_scrollbar(),
        )
    }
}
