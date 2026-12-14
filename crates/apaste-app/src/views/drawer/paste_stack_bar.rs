use super::DrawerView;
use super::masking::masked_display_label;
use crate::theme::ApasteColors;
use crate::ui::{BadgeKind, ButtonKind, action_button, badge_el};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

impl DrawerView {
    pub(super) fn render_paste_stack_bar(
        &self,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let stack = self.store.read(cx).paste_stack().clone();
        if !stack.enabled && stack.items.is_empty() {
            return None;
        }

        let count = stack.items.len();
        let store_clear = self.store.clone();

        let mut center = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .flex_1()
            .min_w_0()
            .overflow_x_hidden();

        if stack.items.is_empty() {
            center = center.child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(t!("stack.empty").into_owned()),
            );
        } else {
            for (idx, item) in stack.items.iter().enumerate() {
                let store_rm = self.store.clone();
                let item_label = if self.store.read(cx).is_clip_visually_masked(item) {
                    masked_display_label(item)
                } else {
                    item.title.clone()
                };
                center = center.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .rounded_full()
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.secondary)
                        .pl(px(6.))
                        .pr(px(4.))
                        .py(px(2.))
                        .child(badge_el((idx + 1).to_string(), BadgeKind::Keycap, colors))
                        .child(
                            div()
                                .max_w(px(140.))
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(colors.secondary_foreground)
                                .child(item_label),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("stack-rm-{idx}-{}", item.id)))
                                .size(px(16.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .hover(|s| s.bg(colors.accent).text_color(colors.foreground))
                                .on_click(move |_, _, cx| {
                                    store_rm.update(cx, |s, cx| {
                                        s.remove_from_paste_stack_at(idx, cx);
                                    });
                                })
                                .child("×"),
                        ),
                );
            }
        }

        Some(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(colors.border)
                .bg(colors.surface_elevated)
                .px(px(10.))
                .py(px(4.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.foreground)
                                .child(t!("stack.title").into_owned()),
                        )
                        .child(badge_el(
                            if stack.enabled {
                                t!("stack.active").into_owned()
                            } else {
                                t!("stack.inactive").into_owned()
                            },
                            if stack.enabled {
                                BadgeKind::Primary
                            } else {
                                BadgeKind::Muted
                            },
                            colors,
                        )),
                )
                .child(center)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .flex_shrink_0()
                        .child(
                            action_button(
                                "btn-stack-paste-next",
                                t!("stack.pasteNext").into_owned(),
                                ButtonKind::Primary,
                                count == 0,
                                colors,
                            )
                            .h(px(24.))
                            .when(count > 0, |d| {
                                d.on_click(cx.listener(|this, _, window, cx| {
                                    this.paste_stack_next_and_close(window, cx);
                                }))
                            }),
                        )
                        .child(
                            action_button(
                                "btn-stack-clear",
                                t!("stack.clear").into_owned(),
                                ButtonKind::Secondary,
                                count == 0,
                                colors,
                            )
                            .h(px(24.))
                            .when(count > 0, |d| {
                                d.on_click(move |_, _, cx| {
                                    store_clear.update(cx, |s, cx| s.clear_paste_stack(cx));
                                })
                            }),
                        ),
                ),
        )
    }
}
