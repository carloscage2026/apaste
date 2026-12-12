use crate::theme::{ApasteColors, PINBOARD_COLOR_PALETTE, parse_hex_color};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// 1px horizontal divider styled with the semantic border token.
pub(super) fn divider(colors: &ApasteColors) -> Div {
    div().h(px(1.)).bg(colors.border)
}

/// Circular business-data color indicator dot (e.g., pinboard badge).
pub(super) fn color_dot(color: Hsla, size_px: f32) -> Div {
    div()
        .size(px(size_px))
        .rounded_full()
        .bg(color)
        .flex_shrink_0()
}

/// Segmented tab button styled consistently across Drawer pinboard tabs and Settings tabs.
pub(super) fn segmented_tab(
    id: impl Into<ElementId>,
    selected: bool,
    height_px: f32,
    px_pad: f32,
    colors: &ApasteColors,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(height_px))
        .px(px(px_pad))
        .rounded(px(6.))
        .flex()
        .flex_row()
        .items_center()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .when(selected, |d| {
            d.bg(colors.surface)
                .text_color(colors.foreground)
                .shadow_xs()
        })
        .when(!selected, |d| {
            d.text_color(colors.muted_foreground)
                .hover(|s| s.text_color(colors.foreground))
        })
}

/// 8-color Pinboard swatch selector shared by the Drawer PinboardDialog and Settings Pinboards tab.
pub(super) fn pinboard_color_swatches<F>(
    id_prefix: &'static str,
    selected_hex: &str,
    outer_px: f32,
    inner_px: f32,
    gap_px: f32,
    colors: &ApasteColors,
    mut make_handler: F,
) -> Div
where
    F: FnMut(String) -> Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
{
    let mut row = div().flex().flex_row().items_center().gap(px(gap_px));
    for hex in PINBOARD_COLOR_PALETTE {
        let selected = selected_hex.eq_ignore_ascii_case(hex);
        let dot = parse_hex_color(hex).unwrap_or(colors.primary);
        let on_click = make_handler(hex.to_owned());
        row = row.child(
            div()
                .id(SharedString::from(format!("{id_prefix}-{hex}")))
                .size(px(outer_px))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(selected, |d| d.border_2().border_color(colors.primary))
                .on_click(move |event, window, cx| on_click(event, window, cx))
                .child(div().size(px(inner_px)).rounded_full().bg(dot)),
        );
    }
    row
}
