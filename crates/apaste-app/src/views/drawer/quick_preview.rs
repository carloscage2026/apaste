use super::DrawerView;
use super::dialogs::{modal_backdrop, modal_panel};
use super::masking::{masked_display_label, render_masked_preview_body};
use crate::formatters::{clip_type_label, format_absolute_time, format_byte_size};
use crate::theme::{ApasteColors, parse_hex_color};
use crate::ui::{BadgeKind, ButtonKind, action_button, badge_el};
use apaste_core::model::{ClipItem, ClipType};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

impl DrawerView {
    pub(super) fn render_quick_preview(
        &self,
        clip: &ClipItem,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let visually_masked = self.store.read(cx).is_clip_visually_masked(clip);
        let title = if visually_masked {
            masked_display_label(clip)
        } else {
            clip.custom_title
                .clone()
                .unwrap_or_else(|| clip.title.clone())
        };
        let meta = render_preview_meta(clip, colors);
        let content_box = self.render_preview_content(clip, visually_masked, colors, cx);
        let footer = self.render_preview_footer(clip, visually_masked, colors, cx);

        modal_backdrop(
            "preview-backdrop",
            colors,
            cx.listener(|this, _, window, cx| {
                this.store.update(cx, |s, cx| s.close_preview(cx));
                window.focus(&this.focus_handle, cx);
            }),
        )
        .p(px(12.))
        .child(
            modal_panel("preview-dialog", 620.0, 14.0, 8.0, colors)
                .max_h(px(310.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.foreground)
                                .child(title),
                        )
                        .child(
                            action_button("preview-close-x", "×", ButtonKind::Ghost, false, colors)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.store.update(cx, |s, cx| s.close_preview(cx));
                                    window.focus(&this.focus_handle, cx);
                                })),
                        ),
                )
                .child(meta)
                .child(content_box)
                .child(footer),
        )
        .into_any_element()
    }

    fn render_preview_content(
        &self,
        clip: &ClipItem,
        visually_masked: bool,
        colors: &ApasteColors,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let inner = if visually_masked {
            render_masked_preview_body(&clip.id, self.store.clone(), colors)
        } else {
            match clip.item_type {
                ClipType::Color => {
                    let hex = clip.metadata.color_hex.as_deref().unwrap_or("#2563EB");
                    let swatch = parse_hex_color(hex).unwrap_or(colors.primary);
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(16.))
                        .child(div().size(px(80.)).rounded(px(8.)).bg(swatch))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(colors.foreground)
                                        .child(hex.to_owned()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.muted_foreground)
                                        .child(clip.plain_text.clone().unwrap_or_default()),
                                ),
                        )
                }
                ClipType::Image => {
                    let rel = clip.blob_path.as_deref().or(clip.thumb_path.as_deref());
                    if let Some(path) = self.resolve_clip_image_path(rel, cx) {
                        div()
                            .size_full()
                            .child(img(path).size_full().object_fit(ObjectFit::Contain))
                    } else {
                        div()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(t!("types.image").into_owned())
                    }
                }
                _ => div().text_xs().text_color(colors.foreground).child(
                    clip.plain_text
                        .clone()
                        .unwrap_or_else(|| clip.title.clone()),
                ),
            }
        };

        div()
            .id("preview-content-scroll")
            .w_full()
            .flex_1()
            .min_h(px(100.))
            .max_h(px(160.))
            .rounded(px(8.))
            .border_1()
            .border_color(colors.border)
            .bg(colors.surface)
            .p(px(10.))
            .child(inner)
            .overflow_y_scrollbar()
    }

    fn render_preview_footer(
        &self,
        clip: &ClipItem,
        visually_masked: bool,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let store_stack = self.store.clone();
        let store_copy_plain = self.store.clone();
        let store_reveal = self.store.clone();
        let cid_stack = clip.id.clone();
        let cid_rename = clip.id.clone();
        let cid_copy_plain = clip.id.clone();
        let cid_reveal = clip.id.clone();
        let cid_plain = clip.id.clone();
        let cid_paste = clip.id.clone();
        let is_image = clip.item_type == ClipType::Image;
        let is_masked = clip.is_masked;
        let rename_init = clip.custom_title.clone().unwrap_or_default();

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
                    .gap(px(6.))
                    .child(
                        action_button(
                            "preview-add-stack",
                            t!("card.addToStack").into_owned(),
                            ButtonKind::Secondary,
                            false,
                            colors,
                        )
                        .on_click(move |_, _, cx| {
                            store_stack.update(cx, |s, cx| {
                                s.push_to_paste_stack(cid_stack.clone(), cx);
                            });
                        }),
                    )
                    .child(
                        action_button(
                            "preview-rename",
                            t!("card.rename").into_owned(),
                            ButtonKind::Secondary,
                            false,
                            colors,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.store.update(cx, |s, cx| s.close_preview(cx));
                                this.begin_inline_rename(
                                    cid_rename.clone(),
                                    rename_init.clone(),
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
                    .when(is_masked, |d| {
                        d.child(
                            action_button(
                                "preview-toggle-reveal",
                                if visually_masked {
                                    t!("card.reveal").into_owned()
                                } else {
                                    t!("card.hide").into_owned()
                                },
                                ButtonKind::Secondary,
                                false,
                                colors,
                            )
                            .debug_selector(|| "preview-toggle-reveal".to_owned())
                            .on_click(move |_, _, cx| {
                                store_reveal.update(cx, |s, cx| {
                                    s.toggle_reveal_masked(cid_reveal.clone(), cx);
                                });
                            }),
                        )
                    })
                    .when(!is_image, |d| {
                        d.child(
                            action_button(
                                "preview-copy-plain",
                                t!("preview.copyPlain").into_owned(),
                                ButtonKind::Secondary,
                                false,
                                colors,
                            )
                            .on_click(move |_, _, cx| {
                                store_copy_plain.update(cx, |s, cx| {
                                    s.copy_clip(cid_copy_plain.clone(), true, cx);
                                });
                            }),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.))
                    .when(!is_image, |d| {
                        d.child(
                            action_button(
                                "preview-paste-plain",
                                t!("card.pastePlain").into_owned(),
                                ButtonKind::Secondary,
                                false,
                                colors,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.store.update(cx, |s, cx| s.close_preview(cx));
                                    this.paste_and_close(cid_plain.clone(), Some(true), window, cx);
                                },
                            )),
                        )
                    })
                    .child(
                        action_button(
                            "preview-paste-now",
                            t!("preview.pasteNow").into_owned(),
                            ButtonKind::Primary,
                            false,
                            colors,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.store.update(cx, |s, cx| s.close_preview(cx));
                                this.paste_and_close(cid_paste.clone(), None, window, cx);
                            },
                        )),
                    ),
            )
    }
}

fn render_preview_meta(clip: &ClipItem, colors: &ApasteColors) -> Div {
    let mut meta = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(colors.border)
        .bg(colors.surface_elevated)
        .px(px(12.))
        .py(px(6.))
        .child(badge_el(
            clip_type_label(clip.item_type),
            BadgeKind::Default,
            colors,
        ));
    if let Some(ref app) = clip.source_app_name {
        meta = meta.child(
            div()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(format!("{}: {app}", t!("preview.sourceApp"))),
        );
    }
    meta = meta.child(
        div()
            .text_xs()
            .text_color(colors.muted_foreground)
            .child(format!(
                "{}: {}",
                t!("preview.createdAt"),
                format_absolute_time(clip.created_at)
            )),
    );
    if let Some(bytes) = clip.metadata.byte_size {
        meta = meta.child(
            div()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(format!(
                    "{}: {}",
                    t!("preview.size"),
                    format_byte_size(bytes)
                )),
        );
    }
    meta
}
