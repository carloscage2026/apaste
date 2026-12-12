use super::SettingsView;
use super::form::{
    field_label, form_row, muted_note, numeric_setting_field, settings_page, surface_card,
};
use crate::theme::ApasteColors;
use crate::ui::{ButtonKind, action_button, settings_section};
use crate::views::shared::divider;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

impl SettingsView {
    pub(super) fn render_privacy_tab(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let ignored = self.store.read(cx).ignored_apps().to_vec();
        let status = self.store.read(cx).status_message().map(str::to_owned);
        let store_clear = self.store.clone();

        let retention_sec = settings_section(t!("settings.tabs.privacy").into_owned(), colors)
            .child(
                form_row(12.0)
                    .child(numeric_setting_field(
                        "save-retention",
                        t!("settings.retentionDays").into_owned(),
                        &self.retention_input,
                        colors,
                        cx.listener(|this, _, _, cx| {
                            if let Ok(days) =
                                this.retention_input.read(cx).value().trim().parse::<u32>()
                            {
                                this.store.update(cx, |s, cx| {
                                    let mut next = s.settings().clone();
                                    next.retention_days = days;
                                    s.save_settings(next, cx);
                                });
                            }
                        }),
                    ))
                    .child(numeric_setting_field(
                        "save-max-items",
                        t!("settings.maxItems").into_owned(),
                        &self.max_items_input,
                        colors,
                        cx.listener(|this, _, _, cx| {
                            if let Ok(max_items) =
                                this.max_items_input.read(cx).value().trim().parse::<u32>()
                            {
                                this.store.update(cx, |s, cx| {
                                    let mut next = s.settings().clone();
                                    next.max_items = max_items;
                                    s.save_settings(next, cx);
                                });
                            }
                        }),
                    )),
            )
            .child(divider(colors))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        muted_note(t!("settings.clearHistoryConfirm").into_owned(), colors)
                            .flex_1(),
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
            form_row(8.0)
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
                surface_card(6.0, colors)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(field_label(app.app_name, colors))
                            .child(muted_note(app.app_id, colors)),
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

        settings_page().child(retention_sec).child(ignored_sec)
    }
}
