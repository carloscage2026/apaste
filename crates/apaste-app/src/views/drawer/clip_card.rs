use super::masking::{masked_display_label, render_masked_card_body, render_revealed_banner};
use super::{
    ActiveContextMenu, CARD_GAP, CARD_HEIGHT, CARD_WIDTH, ClipDragPayload, ContextMenuTarget,
    DragBadgeView, DrawerView,
};
use crate::formatters::{
    clip_type_label, format_clip_metric, format_relative_time, quick_index_label,
};
use crate::theme::{ApasteColors, parse_hex_color};
use crate::ui::{BadgeKind, badge_el};
use apaste_core::classifier::path_basename;
use apaste_core::model::{ClipItem, ClipType, now_ms};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::time::{Duration, Instant};

const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(350);

impl DrawerView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_clip_card(
        &self,
        index: usize,
        clip: &ClipItem,
        selected: bool,
        is_editing: bool,
        visually_masked: bool,
        active_board: &str,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let header = self.render_card_header(clip, is_editing, colors, cx);
        let body = if visually_masked {
            render_masked_card_body(&clip.id, self.store.clone(), colors)
        } else {
            self.render_clip_body(clip, colors, cx)
        };
        let footer = self.render_card_footer(index, clip, active_board, colors);

        let clip_id_click = clip.id.clone();
        let clip_id_ctx = clip.id.clone();
        let clip_drag = ClipDragPayload {
            clip_id: clip.id.clone(),
            source_pinboard_id: active_board.to_owned(),
        };
        let drag_label = SharedString::from(if visually_masked {
            masked_display_label(clip)
        } else {
            clip.custom_title
                .clone()
                .unwrap_or_else(|| clip.title.clone())
        });

        div()
            .id(SharedString::from(format!("clip-card-{}", clip.id)))
            .debug_selector(|| format!("clip-card-{}", clip.id))
            .w(px(CARD_WIDTH))
            .h(px(CARD_HEIGHT))
            .mr(px(CARD_GAP))
            .flex_shrink_0()
            .overflow_hidden()
            .rounded(px(12.))
            .border_2()
            .bg(colors.card)
            .flex()
            .flex_col()
            .when(selected, |d| d.border_color(colors.primary).shadow_md())
            .when(!selected, |d| {
                d.border_color(colors.border)
                    .shadow_xs()
                    .hover(|s| s.border_color(colors.ring.opacity(0.6)))
            })
            .on_drag(clip_drag, move |_, cursor_offset, _, cx| {
                DragBadgeView::create(drag_label.clone(), cursor_offset, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.store.read(cx).is_editing_clip() {
                    return;
                }
                this.context_menu = None;
                let now = Instant::now();
                let is_double = this.last_click.as_ref().is_some_and(|(id, at)| {
                    id == &clip_id_click && now.duration_since(*at) < DOUBLE_CLICK_WINDOW
                });
                this.last_click = Some((clip_id_click.clone(), now));
                this.store.update(cx, |s, cx| s.select_index(index, cx));
                if is_double {
                    this.paste_and_close(clip_id_click.clone(), None, window, cx);
                } else {
                    window.focus(&this.focus_handle, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.context_menu = Some(ActiveContextMenu {
                        target: ContextMenuTarget::Clip(clip_id_ctx.clone()),
                        position: event.position,
                    });
                    this.store.update(cx, |s, cx| s.select_index(index, cx));
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            )
            .child(header)
            .child(body)
            .child(footer)
    }

    fn render_card_header(
        &self,
        clip: &ClipItem,
        is_editing: bool,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let header_bg = clip
            .source_accent
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(colors.primary);
        let header_fg = colors.primary_foreground;

        let mut header = div()
            .w_full()
            .bg(header_bg)
            .px(px(10.))
            .py(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.));

        if is_editing {
            let clip_id_save = clip.id.clone();
            let store_cancel = self.store.clone();
            return header.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.rename_input)),
                    )
                    .child(
                        card_icon_button(
                            SharedString::from(format!("rename-save-{}", clip.id)),
                            22.0,
                            header_fg,
                        )
                        .bg(header_fg.opacity(0.2))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            let val = this.rename_input.read(cx).value().to_string();
                            this.store.update(cx, |s, cx| {
                                s.commit_rename(clip_id_save.clone(), val, cx);
                            });
                            window.focus(&this.focus_handle, cx);
                        }))
                        .child("✓"),
                    )
                    .child(
                        card_icon_button(
                            SharedString::from(format!("rename-cancel-{}", clip.id)),
                            22.0,
                            header_fg,
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            store_cancel.update(cx, |s, cx| s.cancel_rename(cx));
                            window.focus(&this.focus_handle, cx);
                        }))
                        .child("×"),
                    ),
            );
        }

        let (display_title, subtitle) = clip_header_labels(clip);
        let rel_time = format_relative_time(
            if clip.captured_at > 0 {
                clip.captured_at
            } else {
                clip.created_at
            },
            now_ms(),
        );
        let clip_id_rename = clip.id.clone();
        let clip_rename_init = clip.custom_title.clone().unwrap_or_default();

        let mut row1_left = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(header_fg)
                    .child(display_title),
            )
            .child(
                card_icon_button(
                    SharedString::from(format!("rename-btn-{}", clip.id)),
                    18.0,
                    header_fg.opacity(0.85),
                )
                .hover(|s| s.bg(header_fg.opacity(0.2)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.begin_inline_rename(
                        clip_id_rename.clone(),
                        clip_rename_init.clone(),
                        window,
                        cx,
                    );
                }))
                .child("✎"),
            );

        if clip.is_pinned {
            row1_left = row1_left.child(div().text_xs().text_color(header_fg).child("★"));
        }
        if clip.is_masked {
            row1_left = row1_left.child(div().text_xs().text_color(header_fg).child("⊘"));
        }

        header = header.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(row1_left)
                .child(
                    div()
                        .text_xs()
                        .text_color(header_fg.opacity(0.85))
                        .flex_shrink_0()
                        .child(rel_time),
                ),
        );

        if let Some(sub) = subtitle {
            header = header.child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(header_fg.opacity(0.8))
                    .child(sub),
            );
        }

        header
    }

    fn render_card_footer(
        &self,
        index: usize,
        clip: &ClipItem,
        active_board: &str,
        colors: &ApasteColors,
    ) -> Div {
        let metric = format_clip_metric(clip);
        let store_mask = self.store.clone();
        let store_pin = self.store.clone();
        let store_prev = self.store.clone();
        let store_del = self.store.clone();
        let clip_id_mask = clip.id.clone();
        let clip_id_pin = clip.id.clone();
        let clip_id_prev = clip.id.clone();
        let clip_id_del = clip.id.clone();
        let board_for_rm = active_board.to_owned();

        let mut footer_actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .flex_shrink_0()
            .child(
                card_icon_button(
                    SharedString::from(format!("card-mask-{}", clip.id)),
                    22.0,
                    if clip.is_masked {
                        colors.primary
                    } else {
                        colors.muted_foreground
                    },
                )
                .debug_selector({
                    let id = clip.id.clone();
                    move || format!("card-mask-{id}")
                })
                .hover(|s| s.bg(colors.accent))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    store_mask.update(cx, |s, cx| s.toggle_mask(clip_id_mask.clone(), cx));
                })
                .child("⊘"),
            )
            .child(
                card_icon_button(
                    SharedString::from(format!("card-pin-{}", clip.id)),
                    22.0,
                    if clip.is_pinned {
                        colors.primary
                    } else {
                        colors.muted_foreground
                    },
                )
                .hover(|s| s.bg(colors.accent))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    store_pin.update(cx, |s, cx| s.toggle_pin(clip_id_pin.clone(), cx));
                })
                .child(if clip.is_pinned { "★" } else { "☆" }),
            )
            .child(
                card_icon_button(
                    SharedString::from(format!("card-preview-{}", clip.id)),
                    22.0,
                    colors.muted_foreground,
                )
                .hover(|s| s.bg(colors.accent).text_color(colors.foreground))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    store_prev.update(cx, |s, cx| s.open_preview(clip_id_prev.clone(), cx));
                })
                .child("◉"),
            )
            .child(
                card_icon_button(
                    SharedString::from(format!("card-del-{}", clip.id)),
                    22.0,
                    colors.muted_foreground,
                )
                .hover(|s| s.bg(colors.danger.opacity(0.15)).text_color(colors.danger))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    if board_for_rm == "all" {
                        store_del.update(cx, |s, cx| s.delete_clip(clip_id_del.clone(), cx));
                    } else {
                        store_del.update(cx, |s, cx| {
                            s.remove_from_pinboard(clip_id_del.clone(), board_for_rm.clone(), cx);
                        });
                    }
                })
                .child("✕"),
            );

        if let Some(keycap) = quick_index_label(index) {
            footer_actions = footer_actions.child(badge_el(keycap, BadgeKind::Keycap, colors));
        }

        div()
            .w_full()
            .border_t_1()
            .border_color(colors.border)
            .px(px(10.))
            .py(px(5.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(metric),
            )
            .child(footer_actions)
    }

    fn render_clip_body(&self, clip: &ClipItem, colors: &ApasteColors, cx: &Context<Self>) -> Div {
        let mut container = div()
            .flex_1()
            .w_full()
            .overflow_hidden()
            .px(px(10.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.));

        if clip.is_masked {
            container =
                container.child(render_revealed_banner(&clip.id, self.store.clone(), colors));
        }

        match clip.item_type {
            ClipType::Color => {
                let hex = clip.metadata.color_hex.as_deref().unwrap_or("#2563EB");
                let swatch = parse_hex_color(hex).unwrap_or(colors.primary);
                let raw = clip.plain_text.as_deref().unwrap_or(hex);
                let mut col = div().flex().flex_col().gap(px(2.)).min_w_0().child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.foreground)
                        .child(hex.to_owned()),
                );
                if !raw.trim().eq_ignore_ascii_case(hex) {
                    col = col.child(
                        div()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .truncate()
                            .child(raw.to_owned()),
                    );
                }
                container = container.justify_center().child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            div()
                                .size(px(56.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(colors.border)
                                .bg(swatch)
                                .flex_shrink_0(),
                        )
                        .child(col),
                );
            }
            ClipType::Image => {
                let rel = clip.thumb_path.as_deref().or(clip.blob_path.as_deref());
                let img_box = if let Some(path) = self.resolve_clip_image_path(rel, cx) {
                    div()
                        .flex_1()
                        .w_full()
                        .overflow_hidden()
                        .rounded(px(6.))
                        .bg(colors.muted)
                        .child(img(path).size_full().object_fit(ObjectFit::Cover))
                } else {
                    div()
                        .flex_1()
                        .w_full()
                        .rounded(px(6.))
                        .bg(colors.muted)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(colors.muted_foreground)
                        .child(t!("types.image").into_owned())
                };
                container = container.child(img_box);
                if let (Some(w), Some(h)) = (clip.metadata.width, clip.metadata.height) {
                    container =
                        container.child(badge_el(format!("{w} × {h}"), BadgeKind::Muted, colors));
                }
            }
            ClipType::Link => {
                if let Some(ref domain) = clip.metadata.domain {
                    container = container.child(
                        div()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.primary)
                            .child(format!("↗ {domain}")),
                    );
                }
                let text = clip.plain_text.as_deref().unwrap_or(&clip.title);
                container = container.child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .text_xs()
                        .text_color(colors.foreground)
                        .child(truncate_preview(text, 160)),
                );
            }
            ClipType::Code => {
                if let Some(ref lang) = clip.metadata.language {
                    container = container.child(div().flex().child(badge_el(
                        lang.clone(),
                        BadgeKind::Default,
                        colors,
                    )));
                }
                let text = clip.plain_text.as_deref().unwrap_or(&clip.title);
                container = container.child(
                    div()
                        .flex_1()
                        .w_full()
                        .overflow_hidden()
                        .rounded(px(6.))
                        .bg(colors.muted)
                        .p(px(8.))
                        .text_xs()
                        .text_color(colors.foreground)
                        .child(truncate_preview(text, 180)),
                );
            }
            ClipType::File => {
                let paths = clip.metadata.file_paths.as_deref().unwrap_or(&[]);
                for path in paths.iter().take(3) {
                    container = container.child(
                        div()
                            .w_full()
                            .rounded(px(6.))
                            .bg(colors.muted)
                            .px(px(8.))
                            .py(px(4.))
                            .truncate()
                            .text_xs()
                            .text_color(colors.foreground)
                            .child(path_basename(path).to_owned()),
                    );
                }
                if paths.len() > 3 {
                    container = container.child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.muted_foreground)
                            .child(format!("+{}", paths.len() - 3)),
                    );
                }
            }
            ClipType::Text | ClipType::RichText => {
                let text = clip.plain_text.as_deref().unwrap_or(&clip.title);
                container = container.child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .text_xs()
                        .text_color(colors.foreground)
                        .child(truncate_preview(text, 220)),
                );
            }
        }
        container
    }
}

fn card_icon_button(id: impl Into<ElementId>, size_px: f32, fg: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(size_px))
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_xs()
        .text_color(fg)
}

fn clip_header_labels(clip: &ClipItem) -> (String, Option<String>) {
    let type_label = clip_type_label(clip.item_type);
    let display_title = clip
        .custom_title
        .clone()
        .unwrap_or_else(|| type_label.clone());
    let subtitle = match (&clip.custom_title, &clip.source_app_name) {
        (Some(_), Some(app)) => Some(format!("{type_label} · {app}")),
        (Some(_), None) => Some(type_label),
        (None, Some(app)) => Some(app.clone()),
        (None, None) => None,
    };
    (display_title, subtitle)
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let mut s: String = text.chars().take(max_chars).collect();
        s.push('…');
        s
    }
}

#[cfg(test)]
mod tests {
    use super::{clip_header_labels, truncate_preview};
    use apaste_core::model::{ClipItem, ClipMetadata, ClipType};

    fn sample_clip(custom_title: Option<&str>, source_app_name: Option<&str>) -> ClipItem {
        ClipItem {
            id: "c1".to_owned(),
            content_hash: "h".to_owned(),
            item_type: ClipType::Code,
            title: "fn main()".to_owned(),
            custom_title: custom_title.map(str::to_owned),
            plain_text: Some("fn main() {}".to_owned()),
            rich_content: None,
            blob_path: None,
            thumb_path: None,
            metadata: ClipMetadata::default(),
            source_app_id: None,
            source_app_name: source_app_name.map(str::to_owned),
            source_app_icon: None,
            source_accent: None,
            is_pinned: false,
            is_masked: false,
            use_count: 1,
            created_at: 0,
            captured_at: 0,
            updated_at: 0,
            last_used_at: None,
            deleted_at: None,
            pinboard_ids: Vec::new(),
        }
    }

    #[test]
    fn truncate_preview_handles_boundaries_and_unicode() {
        assert_eq!(truncate_preview("hello", 5), "hello");
        assert_eq!(truncate_preview("hello!", 5), "hello…");
        assert_eq!(truncate_preview("你好世界和平", 4), "你好世界…");
    }

    #[test]
    fn clip_header_labels_combines_custom_title_and_source_app() {
        let plain = sample_clip(None, Some("VS Code"));
        let (title, sub) = clip_header_labels(&plain);
        assert_eq!(sub.as_deref(), Some("VS Code"));
        assert!(!title.is_empty());

        let renamed = sample_clip(Some("My Snippet"), Some("VS Code"));
        let (title2, sub2) = clip_header_labels(&renamed);
        assert_eq!(title2, "My Snippet");
        assert!(sub2.as_deref().is_some_and(|s| s.ends_with(" · VS Code")));

        let bare = sample_clip(None, None);
        let (_, sub3) = clip_header_labels(&bare);
        assert!(sub3.is_none());
    }
}
