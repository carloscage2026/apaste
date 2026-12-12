mod cloud_sync;
mod form;
mod general;
mod pinboards;
mod privacy;
mod updates;

use self::cloud_sync::S3ProviderPreset;
use self::form::error_text;
use self::general::RecorderTarget;
use crate::store::{AppStore, SettingsTab};
use crate::theme::{ApasteColors, PINBOARD_COLOR_PALETTE};
use crate::ui::{ButtonKind, action_button};
use crate::views::shared::segmented_tab;
use apaste_core::model::S3Config;
use gpui_kit::component::input::InputState;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;
use rust_i18n::t;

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
            tab_bar = tab_bar.child(
                segmented_tab(
                    SharedString::from(format!("settings-tab-{tab:?}")),
                    active_tab == tab,
                    28.0,
                    12.0,
                    &colors,
                )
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
                    .child(error_text(err, &colors))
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
