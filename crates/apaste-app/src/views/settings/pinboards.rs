use super::SettingsView;
use super::form::{field_label, form_row, settings_page, surface_card};
use crate::theme::{ApasteColors, parse_hex_color};
use crate::ui::{BadgeKind, ButtonKind, action_button, badge_el, settings_section};
use crate::views::shared::{color_dot, pinboard_color_swatches};
use gpui_kit::component::input::Input;
use gpui_kit::*;
use rust_i18n::t;

impl SettingsView {
    pub(super) fn render_pinboards_tab(
        &self,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let boards = self.store.read(cx).pinboards().to_vec();

        let swatches = pinboard_color_swatches(
            "settings-pb-color",
            &self.new_pb_color,
            26.0,
            16.0,
            6.0,
            colors,
            |hex_owned| {
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.new_pb_color = hex_owned.clone();
                    cx.notify();
                }))
            },
        );

        let create_sec = settings_section(t!("drawer.newPinboardTitle").into_owned(), colors)
            .child(
                form_row(8.0)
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
                            .child(color_dot(dot, 10.0))
                            .child(field_label(board.name.clone(), colors))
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

            list_sec = list_sec.child(surface_card(8.0, colors).child(row));
        }

        settings_page().child(create_sec).child(list_sec)
    }
}
