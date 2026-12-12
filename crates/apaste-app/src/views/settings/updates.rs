use super::SettingsView;
use super::form::{
    error_text, field_label, muted_note, option_chip_row, settings_page, settings_toggle_row,
};
use crate::store::{UpdateStatus, UpdaterState};
use crate::theme::ApasteColors;
use crate::ui::{BadgeKind, ButtonKind, action_button, badge_el, settings_section};
use apaste_core::model::UpdateChannel;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

impl SettingsView {
    pub(super) fn render_updates_tab(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let settings = self.store.read(cx).settings().clone();
        let upd = self.store.read(cx).updater().clone();
        let current_ver =
            apaste_core::updater::effective_current_version(env!("CARGO_PKG_VERSION"));

        let ch_row = option_chip_row(
            [
                (
                    UpdateChannel::Stable,
                    format!("upd-ch-{}", UpdateChannel::Stable.as_str()),
                    t!("settings.channelStable").into_owned(),
                ),
                (
                    UpdateChannel::Beta,
                    format!("upd-ch-{}", UpdateChannel::Beta.as_str()),
                    t!("settings.channelBeta").into_owned(),
                ),
            ],
            settings.update_channel_pref(),
            false,
            8.0,
            colors,
            |ch| {
                let store = self.store.clone();
                Box::new(move |_, _, cx| {
                    store.update(cx, |s, cx| {
                        let mut next = s.settings().clone();
                        next.update_channel = ch.as_str().to_owned();
                        s.save_settings(next, cx);
                    });
                })
            },
        );
        let ch_sec =
            settings_section(t!("settings.updateChannel").into_owned(), colors).child(ch_row);

        let auto_sec = settings_section(t!("settings.autoUpdate").into_owned(), colors).child(
            settings_toggle_row(
                "sw-auto-update",
                t!("settings.autoUpdate").into_owned(),
                Some(SharedString::from(
                    t!("settings.autoUpdateDesc").into_owned(),
                )),
                settings.auto_update,
                self.store.clone(),
                |next| next.auto_update = !next.auto_update,
                colors,
            ),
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

        let status_line = render_update_status_line(&upd, settings.auto_update, colors);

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

        settings_page()
            .child(ch_sec)
            .child(auto_sec)
            .child(status_sec)
    }
}

fn render_update_status_line(
    upd: &UpdaterState,
    auto_update: bool,
    colors: &ApasteColors,
) -> Option<Div> {
    match upd.status {
        UpdateStatus::Checking => Some(muted_note(
            t!("settings.checkingUpdates").into_owned(),
            colors,
        )),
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
                .child(field_label(
                    t!("settings.updateAvailable").into_owned(),
                    colors,
                ))
                .when_some(upd.notes.clone(), |d, n| {
                    d.child(muted_note(shorten_notes(&n), colors))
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
                .when(upd.install_on_quit || auto_update, |d| {
                    d.child(muted_note(
                        t!("settings.installOnQuitScheduled").into_owned(),
                        colors,
                    ))
                }),
        ),
        UpdateStatus::Error => Some(error_text(upd.error.clone().unwrap_or_default(), colors)),
        UpdateStatus::Idle => None,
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

#[cfg(test)]
mod tests {
    use super::shorten_notes;

    #[test]
    fn shorten_notes_preserves_short_text_and_trims_long_text_on_newline() {
        assert_eq!(shorten_notes("Fixed bug A"), "Fixed bug A");

        let line1 = "a".repeat(300);
        let line2 = "b".repeat(250);
        let line3 = "c".repeat(200);
        let full = format!("{line1}\n{line2}\n{line3}");
        let shortened = shorten_notes(&full);
        assert_eq!(shortened, format!("{line1}\n{line2}…"));

        let single_line = "汉".repeat(700);
        let shortened_single = shorten_notes(&single_line);
        assert!(shortened_single.ends_with('…'));
        assert_eq!(shortened_single.chars().count(), 601);
    }
}
