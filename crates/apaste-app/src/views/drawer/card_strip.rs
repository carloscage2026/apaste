use super::{CARD_GAP, CARD_HEIGHT, CARD_WIDTH, DrawerView};
use crate::theme::ApasteColors;
use crate::ui::empty_state_el;
use gpui_kit::component::h_virtual_list;
use gpui_kit::component::scroll::{ScrollableMask, Scrollbar, ScrollbarHandle as _, ScrollbarMode};
use gpui_kit::*;
use rust_i18n::t;
use std::rc::Rc;

impl DrawerView {
    pub(super) fn render_card_strip(
        &self,
        has_stack_bar: bool,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store_ref = self.store.read(cx);
        let clip_count = store_ref.clips().len();
        let has_filters = !store_ref.search_query().trim().is_empty()
            || store_ref.selected_type() != "all"
            || store_ref.active_pinboard_id() != "all";

        if clip_count == 0 {
            let (title, desc) = if has_filters {
                (
                    t!("drawer.noResultsTitle").into_owned(),
                    t!("drawer.noResultsDescription").into_owned(),
                )
            } else {
                (
                    t!("drawer.emptyTitle").into_owned(),
                    t!("drawer.emptyDescription").into_owned(),
                )
            };
            return div()
                .flex_1()
                .w_full()
                .child(empty_state_el(title, desc, colors))
                .into_any_element();
        }

        let sizes: Rc<Vec<Size<Pixels>>> =
            Rc::new(vec![
                size(px(CARD_WIDTH + CARD_GAP), px(CARD_HEIGHT));
                clip_count
            ]);
        let bottom_pad = if has_stack_bar { px(2.) } else { px(14.) };
        let wheel_handle = self.scroll_handle.clone();
        let track_color = colors.muted.opacity(0.45);
        let thumb_color = colors.muted_foreground.opacity(0.45);
        let thumb_hover_color = colors.muted_foreground.opacity(0.75);
        let thumb_active_color = colors.primary;

        div()
            .id("card-strip-container")
            .debug_selector(|| "card-strip-container".to_owned())
            .relative()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .pt(px(2.))
            .pb(bottom_pad)
            .on_scroll(cx.listener(move |_, event: &ScrollEvent, _window, cx| {
                // Translate vertical-dominant precision touchpad swipes to horizontal scrolling;
                // standard mouse wheels (`ScrollDelta::Lines`) are handled in capture phase by
                // `ScrollableMask::vertical_wheel`, and horizontal deltas go directly to
                // `h_virtual_list`.
                if let ScrollDelta::Pixels(px_delta) = event.delta
                    && !px_delta.y.is_zero()
                    && px_delta.y.abs() > px_delta.x.abs()
                {
                    let axis_max = (wheel_handle.content_size().width
                        - wheel_handle.bounds().size.width)
                        .max(px(0.));
                    if axis_max > px(0.) {
                        let mut offset = wheel_handle.offset();
                        let current = offset.x.clamp(-axis_max, px(0.));
                        let next = (current + px_delta.y).clamp(-axis_max, px(0.));
                        if next != current {
                            offset.x = next;
                            wheel_handle.set_offset(offset);
                            cx.notify();
                            cx.stop_propagation();
                        }
                    }
                }
            }))
            .child(
                h_virtual_list(
                    cx.entity(),
                    "card-strip",
                    sizes,
                    move |view, range, window, cx| {
                        let colors = ApasteColors::current(cx);
                        let (selected_idx, editing_id, active_board, clips, should_load_more) = {
                            let store_ref = view.store.read(cx);
                            let total_loaded = store_ref.clips().len();
                            let load_more =
                                range.end + 15 >= total_loaded && store_ref.has_more_clips();
                            (
                                store_ref.selected_index(),
                                store_ref.editing_clip_id().map(str::to_owned),
                                store_ref.active_pinboard_id().to_owned(),
                                store_ref.clips()[range.clone()].to_vec(),
                                load_more,
                            )
                        };
                        if should_load_more {
                            let store_more = view.store.clone();
                            window.defer(cx, move |_, cx| {
                                store_more.update(cx, |s, cx| s.load_more_clips(cx));
                            });
                        }
                        clips
                            .iter()
                            .enumerate()
                            .map(|(offset, clip)| {
                                let idx = range.start + offset;
                                let is_ed = editing_id.as_deref() == Some(clip.id.as_str());
                                let visually_masked =
                                    view.store.read(cx).is_clip_visually_masked(clip);
                                view.render_clip_card(
                                    idx,
                                    clip,
                                    idx == selected_idx,
                                    is_ed,
                                    visually_masked,
                                    &active_board,
                                    &colors,
                                    cx,
                                )
                            })
                            .collect()
                    },
                )
                .track_scroll(&self.scroll_handle)
                .size_full(),
            )
            .child(ScrollableMask::vertical_wheel(&self.scroll_handle).id("card-strip-wheel"))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .debug_selector(|| "card-strip-scrollbar".to_owned())
                    .child(
                        Scrollbar::horizontal(&self.scroll_handle)
                            .id("card-strip-scrollbar")
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout()
                            .styles(move |styles| {
                                styles
                                    .track(|t| t.bg(track_color))
                                    .thumb(|t| {
                                        t.bg(thumb_color)
                                            .width(px(6.))
                                            .inset(px(3.))
                                            .radius(px(999.))
                                    })
                                    .thumb_hover(|t| {
                                        t.bg(thumb_hover_color)
                                            .width(px(8.))
                                            .inset(px(2.))
                                            .radius(px(999.))
                                    })
                                    .thumb_active(|t| {
                                        t.bg(thumb_active_color)
                                            .width(px(8.))
                                            .inset(px(2.))
                                            .radius(px(999.))
                                    })
                            }),
                    ),
            )
            .into_any_element()
    }
}
