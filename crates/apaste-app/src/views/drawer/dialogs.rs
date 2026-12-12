use super::DrawerView;
use crate::store::PinboardDialogMode;
use crate::theme::ApasteColors;
use crate::ui::{ButtonKind, action_button};
use crate::views::shared::pinboard_color_swatches;
use apaste_core::model::Pinboard;
use gpui_kit::component::input::Input;
use gpui_kit::*;
use rust_i18n::t;

impl DrawerView {
    pub(super) fn render_modals(
        &self,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(clip) = self.store.read(cx).preview_clip().cloned() {
            return Some(self.render_quick_preview(&clip, colors, cx));
        }
        if let Some(mode) = self.store.read(cx).pinboard_dialog().cloned() {
            return Some(self.render_pinboard_dialog(&mode, colors, cx));
        }
        if let Some(board) = self.store.read(cx).deleting_pinboard().cloned() {
            return Some(self.render_delete_pinboard_dialog(&board, colors, cx));
        }
        None
    }

    fn render_pinboard_dialog(
        &self,
        mode: &PinboardDialogMode,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_edit = matches!(mode, PinboardDialogMode::Edit { .. });
        let title = if is_edit {
            t!("drawer.editPinboardTitle").into_owned()
        } else {
            t!("drawer.newPinboardTitle").into_owned()
        };
        let cta = if is_edit {
            t!("drawer.savePinboard").into_owned()
        } else {
            t!("drawer.addPinboard").into_owned()
        };
        let store_cancel = self.store.clone();
        let swatches = pinboard_color_swatches(
            "pb-swatch",
            &self.pinboard_color_draft,
            28.0,
            20.0,
            8.0,
            colors,
            |hex_owned| {
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.pinboard_color_draft = hex_owned.clone();
                    cx.notify();
                }))
            },
        );

        modal_backdrop(
            "pb-dialog-backdrop",
            colors,
            cx.listener(|this, _, window, cx| {
                this.store.update(cx, |s, cx| s.close_pinboard_dialog(cx));
                window.focus(&this.focus_handle, cx);
            }),
        )
        .child(
            modal_panel("pb-dialog-panel", 380.0, 16.0, 12.0, colors)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.foreground)
                        .child(title),
                )
                .child(Input::new(&self.pinboard_name_input))
                .child(swatches)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            action_button(
                                "pb-dialog-cancel",
                                t!("preview.close").into_owned(),
                                ButtonKind::Secondary,
                                false,
                                colors,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    store_cancel.update(cx, |s, cx| s.close_pinboard_dialog(cx));
                                    window.focus(&this.focus_handle, cx);
                                },
                            )),
                        )
                        .child(
                            action_button(
                                "pb-dialog-save",
                                cta,
                                ButtonKind::Primary,
                                false,
                                colors,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.submit_pinboard_dialog(window, cx);
                                },
                            )),
                        ),
                ),
        )
        .into_any_element()
    }

    fn render_delete_pinboard_dialog(
        &self,
        board: &Pinboard,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store_cancel = self.store.clone();
        let store_confirm = self.store.clone();
        let bid = board.id.clone();

        modal_backdrop(
            "del-pb-backdrop",
            colors,
            cx.listener(|this, _, window, cx| {
                this.store
                    .update(cx, |s, cx| s.close_delete_pinboard_dialog(cx));
                window.focus(&this.focus_handle, cx);
            }),
        )
        .child(
            modal_panel("del-pb-panel", 380.0, 16.0, 12.0, colors)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.foreground)
                        .child(t!("drawer.deletePinboardTitle").into_owned()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(colors.muted_foreground)
                        .child(t!("drawer.deletePinboardConfirm", name = board.name).into_owned()),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            action_button(
                                "del-pb-cancel",
                                t!("preview.close").into_owned(),
                                ButtonKind::Secondary,
                                false,
                                colors,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    store_cancel.update(cx, |s, cx| {
                                        s.close_delete_pinboard_dialog(cx);
                                    });
                                    window.focus(&this.focus_handle, cx);
                                },
                            )),
                        )
                        .child(
                            action_button(
                                "del-pb-confirm",
                                t!("drawer.deletePinboard").into_owned(),
                                ButtonKind::Danger,
                                false,
                                colors,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    store_confirm.update(cx, |s, cx| {
                                        s.delete_pinboard(bid.clone(), cx);
                                    });
                                    window.focus(&this.focus_handle, cx);
                                },
                            )),
                        ),
                ),
        )
        .into_any_element()
    }
}

pub(super) fn modal_backdrop(
    id: impl Into<ElementId>,
    colors: &ApasteColors,
    on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .bg(colors.foreground.opacity(0.25))
        .flex()
        .items_center()
        .justify_center()
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Left, on_dismiss)
}

pub(super) fn modal_panel(
    id: impl Into<ElementId>,
    width_px: f32,
    pad_px: f32,
    gap_px: f32,
    colors: &ApasteColors,
) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(width_px))
        .rounded(px(12.))
        .border_1()
        .border_color(colors.border)
        .bg(colors.popover)
        .p(px(pad_px))
        .shadow_xl()
        .flex()
        .flex_col()
        .gap(px(gap_px))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
}
