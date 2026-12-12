use super::SettingsView;
use super::form::{error_text, form_row, muted_note, option_chip_row, settings_page, surface_card};
use crate::formatters::format_absolute_time;
use crate::theme::ApasteColors;
use crate::ui::{
    BadgeKind, ButtonKind, action_button, badge_el, settings_section, toggle_switch_row,
};
use crate::views::shared::divider;
use apaste_core::model::S3Config;
use apaste_core::sync::S3SecretUpdate;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum S3ProviderPreset {
    Aws,
    R2,
    Minio,
    Oss,
    Cos,
    Custom,
}

impl S3ProviderPreset {
    pub(super) fn infer(cfg: &S3Config) -> Self {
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

impl SettingsView {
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

    pub(super) fn render_sync_tab(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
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

        let creds_sec = self.render_s3_credentials_section(colors, cx);
        let behavior_sec = self.render_s3_behavior_section(colors, cx);
        let enc_sec = self.render_s3_encryption_section(colors, cx);
        let actions_sec = self.render_s3_actions_section(colors, cx);

        settings_page()
            .child(enable_sec)
            .child(creds_sec)
            .child(behavior_sec)
            .child(enc_sec)
            .child(actions_sec)
    }

    fn render_s3_credentials_section(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let preset_row = option_chip_row(
            [
                (
                    S3ProviderPreset::Aws,
                    format!("s3-preset-{:?}", S3ProviderPreset::Aws),
                    t!("settings.sync.presetAws").into_owned(),
                ),
                (
                    S3ProviderPreset::R2,
                    format!("s3-preset-{:?}", S3ProviderPreset::R2),
                    t!("settings.sync.presetR2").into_owned(),
                ),
                (
                    S3ProviderPreset::Minio,
                    format!("s3-preset-{:?}", S3ProviderPreset::Minio),
                    t!("settings.sync.presetMinio").into_owned(),
                ),
                (
                    S3ProviderPreset::Oss,
                    format!("s3-preset-{:?}", S3ProviderPreset::Oss),
                    t!("settings.sync.presetOss").into_owned(),
                ),
                (
                    S3ProviderPreset::Cos,
                    format!("s3-preset-{:?}", S3ProviderPreset::Cos),
                    t!("settings.sync.presetCos").into_owned(),
                ),
                (
                    S3ProviderPreset::Custom,
                    format!("s3-preset-{:?}", S3ProviderPreset::Custom),
                    t!("settings.sync.presetCustom").into_owned(),
                ),
            ],
            self.s3_preset,
            true,
            6.0,
            colors,
            |preset| {
                Box::new(cx.listener(move |this, _, window, cx| {
                    this.apply_s3_preset(preset, window, cx);
                }))
            },
        );

        settings_section(t!("settings.sync.providerPreset").into_owned(), colors)
            .child(preset_row)
            .child(
                form_row(8.0)
                    .child(div().flex_1().child(Input::new(&self.s3_endpoint_input)))
                    .child(div().w(px(140.)).child(Input::new(&self.s3_region_input))),
            )
            .child(
                form_row(8.0)
                    .child(div().flex_1().child(Input::new(&self.s3_bucket_input)))
                    .child(div().w(px(150.)).child(Input::new(&self.s3_prefix_input))),
            )
            .child(
                form_row(8.0)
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
            )
    }

    fn render_s3_behavior_section(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let interval_row = option_chip_row(
            [
                (
                    0u32,
                    "s3-int-0".to_owned(),
                    t!("settings.sync.intervalOff").into_owned(),
                ),
                (
                    5,
                    "s3-int-5".to_owned(),
                    t!("settings.sync.interval5m").into_owned(),
                ),
                (
                    15,
                    "s3-int-15".to_owned(),
                    t!("settings.sync.interval15m").into_owned(),
                ),
                (
                    30,
                    "s3-int-30".to_owned(),
                    t!("settings.sync.interval30m").into_owned(),
                ),
            ],
            self.s3_draft.auto_sync_interval_mins,
            true,
            6.0,
            colors,
            |mins| {
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.s3_draft.auto_sync_interval_mins = mins;
                    cx.notify();
                }))
            },
        );

        settings_section(t!("settings.sync.autoSync").into_owned(), colors)
            .child(interval_row)
            .child(divider(colors))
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
            .child(divider(colors))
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
            .child(
                div().w(px(180.)).child(
                    Input::new(&self.s3_max_blob_input).disabled(!self.s3_draft.sync_images),
                ),
            )
    }

    fn render_s3_encryption_section(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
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
        enc_sec
    }

    fn render_s3_actions_section(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let store_ref = self.store.read(cx);
        let saved_enabled = store_ref.s3_config().enabled;
        let sync_status = store_ref.sync_status().clone();
        let testing = store_ref.is_sync_testing();
        let syncing = store_ref.is_sync_running();
        let test_result = store_ref.sync_test_result().cloned();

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
                surface_card(6.0, colors)
                    .px(px(10.))
                    .border_color(if res.ok { colors.border } else { colors.danger })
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

        actions_sec
            .child(divider(colors))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(status_badge)
                    .child(muted_note(
                        format!("{}: {last_synced_str}", t!("settings.sync.lastSynced")),
                        colors,
                    )),
            )
            .child(muted_note(summary, colors))
            .when_some(sync_status.last_error, |d, err| {
                d.child(error_text(err, colors))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::S3ProviderPreset;
    use apaste_core::model::S3Config;

    #[test]
    fn infers_s3_provider_preset_from_endpoint_and_region() {
        let mut cfg = S3Config {
            endpoint: "https://s3.amazonaws.com".to_owned(),
            ..Default::default()
        };
        assert_eq!(S3ProviderPreset::infer(&cfg), S3ProviderPreset::Aws);

        cfg.endpoint = "https://acct.r2.cloudflarestorage.com".to_owned();
        assert_eq!(S3ProviderPreset::infer(&cfg), S3ProviderPreset::R2);

        cfg.endpoint = "https://custom.example.com".to_owned();
        cfg.region = "auto".to_owned();
        assert_eq!(S3ProviderPreset::infer(&cfg), S3ProviderPreset::R2);

        cfg.region = "us-east-1".to_owned();
        cfg.endpoint = "http://localhost:9000".to_owned();
        assert_eq!(S3ProviderPreset::infer(&cfg), S3ProviderPreset::Minio);

        cfg.endpoint = "https://oss-cn-hangzhou.aliyuncs.com".to_owned();
        assert_eq!(S3ProviderPreset::infer(&cfg), S3ProviderPreset::Oss);

        cfg.endpoint = "https://cos.ap-guangzhou.myqcloud.com".to_owned();
        assert_eq!(S3ProviderPreset::infer(&cfg), S3ProviderPreset::Cos);

        cfg.endpoint = "https://s3.custom.local".to_owned();
        assert_eq!(S3ProviderPreset::infer(&cfg), S3ProviderPreset::Custom);
    }
}
