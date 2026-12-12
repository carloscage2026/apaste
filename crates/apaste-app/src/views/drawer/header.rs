use super::{
    ActiveContextMenu, ClipDragPayload, ContextMenuTarget, DragBadgeView, DrawerView,
    PinboardDragPayload,
};
use crate::theme::{ApasteColors, parse_hex_color};
use crate::ui::{BadgeKind, ButtonKind, action_button, badge_el, pill_chip};
use crate::views::shared::{color_dot, segmented_tab};
use apaste_core::model::Pinboard;
use gpui_kit::component::input::Input;
use gpui_kit::*;
use rust_i18n::t;

impl DrawerView {
    pub(super) fn render_header(&mut self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let store_ref = self.store.read(cx);
        let active_board = store_ref.active_pinboard_id().to_owned();
        let selected_type = store_ref.selected_type().to_owned();
        let pinboards: Vec<Pinboard> = store_ref.pinboards().to_vec();
        let stack_enabled = store_ref.paste_stack().enabled;
        let stack_count = store_ref.paste_stack().items.len();

        let tabs_row = self.render_pinboard_tabs(&active_board, &pinboards, colors, cx);
        let controls = self.render_header_controls(stack_enabled, stack_count, colors);
        let row1 = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(tabs_row)
            .child(controls);

        let row2 = self.render_filter_bar(&selected_type, colors);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(row1)
            .child(row2)
    }

    fn render_pinboard_tabs(
        &self,
        active_board: &str,
        pinboards: &[Pinboard],
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut tabs_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .p(px(3.))
            .rounded(px(8.))
            .bg(colors.muted)
            .flex_1()
            .min_w_0()
            .overflow_x_hidden();

        // "Clipboard History" ("all") tab
        let store_all = self.store.clone();
        tabs_row = tabs_row.child(
            segmented_tab("tab-all", active_board == "all", 26.0, 10.0, colors)
                .on_click(move |_, _, cx| {
                    store_all.update(cx, |s, cx| s.set_active_pinboard("all".to_owned(), cx));
                })
                .child(t!("drawer.historyTab").into_owned()),
        );

        // User Pinboard tabs (draggable to reorder & drop target for clips)
        for board in pinboards {
            let is_active = active_board == board.id;
            tabs_row = tabs_row.child(self.render_pinboard_tab(board, is_active, colors, cx));
        }

        // Trailing "+ New Pinboard" button
        let store_add_pb = self.store.clone();
        tabs_row.child(
            action_button(
                "btn-new-pinboard",
                format!("+ {}", t!("drawer.addPinboard")),
                ButtonKind::Secondary,
                false,
                colors,
            )
            .h(px(26.))
            .on_click(move |_, _, cx| {
                store_add_pb.update(cx, |s, cx| s.open_create_pinboard_dialog(cx));
            }),
        )
    }

    fn render_pinboard_tab(
        &self,
        board: &Pinboard,
        is_active: bool,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let board_id = board.id.clone();
        let board_id_click = board.id.clone();
        let board_id_drop = board.id.clone();
        let board_id_reorder = board.id.clone();
        let board_id_can_drop = board.id.clone();
        let board_id_ctx = board.id.clone();
        let board_del = board.clone();
        let board_name = board.name.clone();
        let dot = parse_hex_color(&board.color).unwrap_or(colors.primary);
        let store_click = self.store.clone();
        let store_del = self.store.clone();
        let store_drop_clip = self.store.clone();
        let store_drop_board = self.store.clone();
        let primary_color = colors.primary;

        let mut tab = segmented_tab(
            SharedString::from(format!("tab-board-{}", board.id)),
            is_active,
            26.0,
            10.0,
            colors,
        )
        .debug_selector(|| format!("tab-board-{}", board.id))
        .gap(px(6.))
        // Neither highlight nor accept a drop back onto where the drag started.
        .can_drop(move |dragged, _, _| {
            if let Some(clip) = dragged.downcast_ref::<ClipDragPayload>() {
                clip.source_pinboard_id != board_id_can_drop
            } else {
                dragged
                    .downcast_ref::<PinboardDragPayload>()
                    .is_some_and(|dragged| dragged.board_id != board_id_can_drop)
            }
        })
        .drag_over::<ClipDragPayload>(move |s, _, _, _| {
            s.border_2()
                .border_color(primary_color)
                .bg(primary_color.opacity(0.15))
        })
        .on_drop::<ClipDragPayload>(move |payload, _window, cx| {
            if payload.source_pinboard_id == "all" {
                store_drop_clip.update(cx, |s, cx| {
                    s.assign_to_pinboard(payload.clip_id.clone(), board_id_drop.clone(), cx);
                });
            } else {
                store_drop_clip.update(cx, |s, cx| {
                    s.move_clip_to_pinboard(
                        payload.clip_id.clone(),
                        payload.source_pinboard_id.clone(),
                        board_id_drop.clone(),
                        cx,
                    );
                });
            }
        })
        .on_drag(
            PinboardDragPayload { board_id },
            move |_, cursor_offset, _, cx| {
                DragBadgeView::create(SharedString::from(board_name.clone()), cursor_offset, cx)
            },
        )
        .on_drop::<PinboardDragPayload>(move |dragged, _window, cx| {
            store_drop_board.update(cx, |s, cx| {
                let mut ids: Vec<String> = s.pinboards().iter().map(|b| b.id.clone()).collect();
                if let (Some(from), Some(to)) = (
                    ids.iter().position(|x| x == &dragged.board_id),
                    ids.iter().position(|x| x == &board_id_reorder),
                ) {
                    let item = ids.remove(from);
                    ids.insert(to, item);
                    s.reorder_pinboards(ids, cx);
                }
            });
        })
        .on_click(move |_, _, cx| {
            store_click.update(cx, |s, cx| {
                s.set_active_pinboard(board_id_click.clone(), cx);
            });
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.context_menu = Some(ActiveContextMenu {
                    target: ContextMenuTarget::Board(board_id_ctx.clone()),
                    position: event.position,
                });
                cx.notify();
            }),
        )
        .child(color_dot(dot, 8.0))
        .child(board.name.clone())
        .child(
            div()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(board.item_count.to_string()),
        );

        if is_active {
            tab = tab.child(
                div()
                    .id(SharedString::from(format!("del-tab-{}", board.id)))
                    .size(px(16.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(colors.danger.opacity(0.15)).text_color(colors.danger))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        store_del.update(cx, |s, cx| {
                            s.open_delete_pinboard_dialog(board_del.clone(), cx);
                        });
                    })
                    .child("×"),
            );
        }

        tab
    }

    fn render_header_controls(
        &self,
        stack_enabled: bool,
        stack_count: usize,
        colors: &ApasteColors,
    ) -> Div {
        let store_stack = self.store.clone();
        let mut stack_btn = action_button(
            "btn-paste-stack",
            t!("drawer.pasteStackToggle").into_owned(),
            if stack_enabled {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            },
            false,
            colors,
        )
        .on_click(move |_, _, cx| {
            store_stack.update(cx, |s, cx| s.toggle_paste_stack(cx));
        });
        if stack_count > 0 {
            stack_btn = stack_btn.child(badge_el(
                stack_count.to_string(),
                if stack_enabled {
                    BadgeKind::Default
                } else {
                    BadgeKind::Primary
                },
                colors,
            ));
        }

        let open_settings_cb = self.callbacks.on_open_settings.clone();
        let settings_btn = action_button(
            "btn-open-settings",
            t!("drawer.openSettings").into_owned(),
            ButtonKind::Secondary,
            false,
            colors,
        )
        .on_click(move |_, window, cx| {
            (open_settings_cb)(None, window, cx);
        });

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .flex_shrink_0()
            .child(stack_btn)
            .child(settings_btn)
    }

    fn render_filter_bar(&self, selected_type: &str, colors: &ApasteColors) -> Div {
        let filter_types: [(&str, String); 8] = [
            ("all", t!("types.all").into_owned()),
            ("text", t!("types.text").into_owned()),
            ("rich_text", t!("types.rich_text").into_owned()),
            ("link", t!("types.link").into_owned()),
            ("image", t!("types.image").into_owned()),
            ("file", t!("types.file").into_owned()),
            ("color", t!("types.color").into_owned()),
            ("code", t!("types.code").into_owned()),
        ];

        let mut chips = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .flex_1()
            .min_w_0()
            .overflow_x_hidden();

        for (value, label) in filter_types {
            let is_sel = selected_type == value;
            let val_owned = value.to_owned();
            let store_filter = self.store.clone();
            chips = chips.child(
                pill_chip(
                    SharedString::from(format!("chip-type-{value}")),
                    label,
                    is_sel,
                    None,
                    None,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    store_filter.update(cx, |s, cx| s.set_selected_type(val_owned.clone(), cx));
                }),
            );
        }

        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .w(px(256.))
                    .flex_shrink_0()
                    .child(Input::new(&self.search_input).cleanable(true)),
            )
            .child(chips)
    }
}
