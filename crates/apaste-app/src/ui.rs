use crate::theme::ApasteColors;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Pill-shaped semantic filter/option chip (`min-h: 28px`, `rounded-full`).
pub fn pill_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    dot_color: Option<Hsla>,
    count: Option<u64>,
    colors: &ApasteColors,
) -> Stateful<Div> {
    let bg = if selected {
        colors.primary
    } else {
        colors.secondary
    };
    let border = if selected {
        colors.primary
    } else {
        colors.border
    };
    let fg = if selected {
        colors.primary_foreground
    } else {
        colors.secondary_foreground
    };
    let count_fg = if selected {
        colors.primary_foreground.opacity(0.8)
    } else {
        colors.muted_foreground
    };

    let mut el = div()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .hover(move |s| {
            if selected {
                s.opacity(0.92)
            } else {
                s.bg(colors.accent).text_color(colors.accent_foreground)
            }
        });

    if let Some(dot) = dot_color {
        el = el.child(div().size(px(8.)).rounded_full().bg(dot).flex_shrink_0());
    }
    el = el.child(label.into());
    if let Some(n) = count {
        el = el.child(div().text_xs().text_color(count_fg).child(n.to_string()));
    }
    el
}

/// Compact pill badge (`default`, `primary`, `muted`, `danger`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeKind {
    Default,
    Primary,
    Muted,
    Danger,
    Keycap,
}

pub fn badge_el(label: impl Into<SharedString>, kind: BadgeKind, colors: &ApasteColors) -> Div {
    match kind {
        BadgeKind::Keycap => div()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(6.))
            .border_1()
            .border_color(colors.border)
            .bg(colors.surface_elevated)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.muted_foreground)
            .child(label.into()),
        BadgeKind::Default => div()
            .px(px(8.))
            .py(px(2.))
            .rounded_full()
            .border_1()
            .border_color(colors.border)
            .bg(colors.secondary)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.secondary_foreground)
            .child(label.into()),
        BadgeKind::Primary => div()
            .px(px(8.))
            .py(px(2.))
            .rounded_full()
            .bg(colors.primary)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.primary_foreground)
            .child(label.into()),
        BadgeKind::Muted => div()
            .px(px(8.))
            .py(px(2.))
            .rounded_full()
            .bg(colors.muted)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.muted_foreground)
            .child(label.into()),
        BadgeKind::Danger => div()
            .px(px(8.))
            .py(px(2.))
            .rounded_full()
            .bg(colors.danger)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.danger_foreground)
            .child(label.into()),
    }
}

/// Semantic button matching aPaste's 4 variants (`primary`, `secondary`, `ghost`, `danger`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

pub fn action_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    disabled: bool,
    colors: &ApasteColors,
) -> Stateful<Div> {
    let (bg, fg, border, hover_bg) = match kind {
        ButtonKind::Primary => (
            colors.primary,
            colors.primary_foreground,
            colors.primary,
            colors.primary.opacity(0.9),
        ),
        ButtonKind::Secondary => (
            colors.secondary,
            colors.secondary_foreground,
            colors.border,
            colors.accent,
        ),
        ButtonKind::Ghost => (
            gpui_kit::transparent_black(),
            colors.foreground,
            gpui_kit::transparent_black(),
            colors.accent,
        ),
        ButtonKind::Danger => (
            colors.danger,
            colors.danger_foreground,
            colors.danger,
            colors.danger.opacity(0.9),
        ),
    };

    div()
        .id(id)
        .h(px(28.))
        .px(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .when(!disabled, |d| {
            d.cursor_pointer().hover(move |s| s.bg(hover_bg))
        })
        .when(disabled, |d| d.opacity(0.5))
        .child(label.into())
}

/// Centered empty state matching aPaste's `EmptyState`.
pub fn empty_state_el(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    colors: &ApasteColors,
) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(24.))
        .py(px(16.))
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.foreground)
                .child(title.into()),
        )
        .child(
            div()
                .max_w(px(320.))
                .text_center()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(description.into()),
        )
}

/// Elevated settings section card (`rounded: 8px`, `border`, `bg-surface-elevated`, `p-4`).
pub fn settings_section(title: impl Into<SharedString>, colors: &ApasteColors) -> Div {
    div()
        .w_full()
        .rounded(px(8.))
        .border_1()
        .border_color(colors.border)
        .bg(colors.surface_elevated)
        .p(px(16.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.foreground)
                .child(title.into()),
        )
}

/// Semantic toggle switch row (`40×20` track, `16×16` thumb).
pub fn toggle_switch_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    checked: bool,
    colors: &ApasteColors,
) -> Stateful<Div> {
    let track_bg = if checked {
        colors.primary
    } else {
        colors.muted
    };
    let thumb_bg = if checked {
        colors.primary_foreground
    } else {
        colors.surface
    };

    let mut label_col = div().flex().flex_col().flex_1().gap(px(2.)).child(
        div()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.foreground)
            .child(label.into()),
    );
    if let Some(desc) = description {
        label_col = label_col.child(
            div()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(desc),
        );
    }

    div()
        .id(id)
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .cursor_pointer()
        .child(label_col)
        .child(
            div()
                .w(px(40.))
                .h(px(20.))
                .p(px(2.))
                .rounded_full()
                .bg(track_bg)
                .flex()
                .flex_row()
                .items_center()
                .when(checked, |d| d.justify_end())
                .when(!checked, |d| d.justify_start())
                .child(div().size(px(16.)).rounded_full().bg(thumb_bg)),
        )
}
