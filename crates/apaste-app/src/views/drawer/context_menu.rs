use super::{ContextMenuTarget, DrawerView};
use crate::theme::{ApasteColors, parse_hex_color};
use crate::views::shared::{color_dot, divider};
use apaste_core::model::ClipType;
use gpui_kit::*;
use rust_i18n::t;

impl DrawerView {
    pub(super) fn render_context_menus(
        &self,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu_state = self.context_menu.clone()?;

        let panel = match &menu_state.target {
            ContextMenuTarget::Clip(clip_id) => {
                self.render_clip_context_menu(clip_id, colors, cx)?
            }
            ContextMenuTarget::Board(board_id) => {
                self.render_board_context_menu(board_id, colors, cx)?
            }
        };

        Some(
            deferred(
                anchored()
                    .position(menu_state.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        panel
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down_out(cx.listener(
                                |this, event: &MouseDownEvent, window, cx| {
                                    this.context_menu = None;
                                    if event.button == MouseButton::Left {
                                        cx.stop_propagation();
                                    }
                                    this.ensure_drawer_focus(window, cx);
                                    cx.notify();
                                },
                            )),
                    ),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .beyond_window()
            .into_any_element(),
        )
    }

    fn render_clip_context_menu(
        &self,
        clip_id: &str,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let clip = self
            .store
            .read(cx)
            .clips()
            .iter()
            .find(|c| c.id == clip_id)?
            .clone();
        let is_revealed = self.store.read(cx).is_clip_revealed(&clip.id);
        let pinboards = self.store.read(cx).pinboards().to_vec();
        let active_board = self.store.read(cx).active_pinboard_id().to_owned();

        let mut menu = context_menu_panel(216.0, colors);

        let mut items: Vec<(&str, String)> = vec![("paste", t!("card.paste").into_owned())];
        if clip.item_type != ClipType::Image {
            items.push(("paste_plain", t!("card.pastePlain").into_owned()));
        }
        items.extend([
            ("copy", t!("card.copy").into_owned()),
            ("preview", t!("card.preview").into_owned()),
            ("rename", t!("card.rename").into_owned()),
            (
                "pin",
                if clip.is_pinned {
                    t!("card.unpin").into_owned()
                } else {
                    t!("card.pin").into_owned()
                },
            ),
            (
                "mask",
                if clip.is_masked {
                    t!("card.unmask").into_owned()
                } else {
                    t!("card.mask").into_owned()
                },
            ),
        ]);
        if clip.is_masked {
            items.push((
                "toggle_reveal",
                if is_revealed {
                    t!("card.hide").into_owned()
                } else {
                    t!("card.reveal").into_owned()
                },
            ));
        }
        items.push(("stack", t!("card.addToStack").into_owned()));

        for (action, label) in items {
            let cid = clip.id.clone();
            let init_title = clip.custom_title.clone().unwrap_or_default();
            let act = action.to_owned();
            menu = menu.child(
                context_menu_item(
                    SharedString::from(format!("ctx-clip-{action}")),
                    label,
                    false,
                    colors,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.context_menu = None;
                    match act.as_str() {
                        "paste" => {
                            this.paste_and_close(cid.clone(), None, window, cx);
                        }
                        "paste_plain" => {
                            this.paste_and_close(cid.clone(), Some(true), window, cx);
                        }
                        "copy" => {
                            this.store
                                .update(cx, |s, cx| s.copy_clip(cid.clone(), false, cx));
                            window.focus(&this.focus_handle, cx);
                        }
                        "preview" => {
                            this.store
                                .update(cx, |s, cx| s.open_preview(cid.clone(), cx));
                            window.focus(&this.focus_handle, cx);
                        }
                        "rename" => {
                            this.begin_inline_rename(cid.clone(), init_title.clone(), window, cx);
                        }
                        "pin" => {
                            this.store.update(cx, |s, cx| s.toggle_pin(cid.clone(), cx));
                            window.focus(&this.focus_handle, cx);
                        }
                        "mask" => {
                            this.store
                                .update(cx, |s, cx| s.toggle_mask(cid.clone(), cx));
                            window.focus(&this.focus_handle, cx);
                        }
                        "toggle_reveal" => {
                            this.store
                                .update(cx, |s, cx| s.toggle_reveal_masked(cid.clone(), cx));
                            window.focus(&this.focus_handle, cx);
                        }
                        "stack" => {
                            this.store
                                .update(cx, |s, cx| s.push_to_paste_stack(cid.clone(), cx));
                            window.focus(&this.focus_handle, cx);
                        }
                        _ => {}
                    }
                })),
            );
        }

        if active_board != "all" {
            let cid = clip.id.clone();
            let bid = active_board.clone();
            menu = menu.child(
                context_menu_item(
                    "ctx-clip-rm-board",
                    t!("card.removeFromPinboard").into_owned(),
                    false,
                    colors,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.context_menu = None;
                    this.store.update(cx, |s, cx| {
                        s.remove_from_pinboard(cid.clone(), bid.clone(), cx);
                    });
                    window.focus(&this.focus_handle, cx);
                })),
            );
        }

        if !pinboards.is_empty() {
            menu = menu.child(divider(colors).my(px(2.))).child(
                div()
                    .px(px(8.))
                    .py(px(2.))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.muted_foreground)
                    .child(t!("card.addToPinboard").into_owned()),
            );
            let mut pb_list = div()
                .id("ctx-clip-pinboards-scroll")
                .max_h(px(156.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.));
            for board in &pinboards {
                let member = clip.pinboard_ids.contains(&board.id);
                let cid = clip.id.clone();
                let bid = board.id.clone();
                let dot = parse_hex_color(&board.color).unwrap_or(colors.primary);
                pb_list = pb_list.child(
                    div()
                        .id(SharedString::from(format!("ctx-clip-pb-{}", board.id)))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .text_xs()
                        .cursor_pointer()
                        .text_color(colors.foreground)
                        .hover(|s| s.bg(colors.accent))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.context_menu = None;
                            this.store.update(cx, |s, cx| {
                                if member {
                                    s.remove_from_pinboard(cid.clone(), bid.clone(), cx);
                                } else {
                                    s.assign_to_pinboard(cid.clone(), bid.clone(), cx);
                                }
                            });
                            window.focus(&this.focus_handle, cx);
                        }))
                        .child(color_dot(dot, 8.0))
                        .child(div().truncate().child(format!(
                            "{}{}",
                            if member { "✓ " } else { "" },
                            board.name
                        ))),
                );
            }
            menu = menu.child(pb_list);
        }

        let del_id = clip.id.clone();
        Some(
            menu.child(divider(colors).my(px(2.))).child(
                context_menu_item(
                    "ctx-clip-delete",
                    t!("card.delete").into_owned(),
                    true,
                    colors,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.context_menu = None;
                    this.store
                        .update(cx, |s, cx| s.delete_clip(del_id.clone(), cx));
                    window.focus(&this.focus_handle, cx);
                })),
            ),
        )
    }

    fn render_board_context_menu(
        &self,
        board_id: &str,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let boards = self.store.read(cx).pinboards().to_vec();
        let pos = boards.iter().position(|b| b.id == board_id)?;
        let board = boards[pos].clone();
        let board_edit = board.clone();
        let board_del = board.clone();
        let bid_left = board.id.clone();
        let bid_right = board.id.clone();

        let mut menu = context_menu_panel(176.0, colors).child(
            context_menu_item(
                "ctx-pb-edit",
                t!("drawer.editPinboard").into_owned(),
                false,
                colors,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.context_menu = None;
                this.store.update(cx, |s, cx| {
                    s.open_edit_pinboard_dialog(&board_edit, cx);
                });
            })),
        );

        if boards.len() > 1 {
            if pos > 0 {
                menu = menu.child(
                    context_menu_item(
                        "ctx-pb-left",
                        t!("drawer.movePinboardLeft").into_owned(),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.context_menu = None;
                        this.store
                            .update(cx, |s, cx| s.move_pinboard_by(&bid_left, -1, cx));
                        window.focus(&this.focus_handle, cx);
                    })),
                );
            }
            if pos + 1 < boards.len() {
                menu = menu.child(
                    context_menu_item(
                        "ctx-pb-right",
                        t!("drawer.movePinboardRight").into_owned(),
                        false,
                        colors,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.context_menu = None;
                        this.store
                            .update(cx, |s, cx| s.move_pinboard_by(&bid_right, 1, cx));
                        window.focus(&this.focus_handle, cx);
                    })),
                );
            }
        }

        Some(
            menu.child(divider(colors).my(px(2.))).child(
                context_menu_item(
                    "ctx-pb-delete",
                    t!("drawer.deletePinboard").into_owned(),
                    true,
                    colors,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.context_menu = None;
                    this.store.update(cx, |s, cx| {
                        s.open_delete_pinboard_dialog(board_del.clone(), cx);
                    });
                })),
            ),
        )
    }
}

fn context_menu_panel(width_px: f32, colors: &ApasteColors) -> Div {
    div()
        .debug_selector(|| "context-menu".to_owned())
        .w(px(width_px))
        .rounded(px(8.))
        .border_1()
        .border_color(colors.border)
        .bg(colors.popover)
        .p(px(4.))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(2.))
}

fn context_menu_item(
    id: impl Into<ElementId>,
    label: String,
    danger: bool,
    colors: &ApasteColors,
) -> Stateful<Div> {
    let fg = if danger {
        colors.danger
    } else {
        colors.foreground
    };
    let hover_bg = if danger {
        colors.danger.opacity(0.15)
    } else {
        colors.accent
    };
    div()
        .id(id)
        .px(px(8.))
        .py(px(5.))
        .rounded(px(6.))
        .text_xs()
        .cursor_pointer()
        .text_color(fg)
        .hover(move |s| s.bg(hover_bg))
        .child(label)
}
