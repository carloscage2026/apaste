use crate::store::AppStore;
use crate::theme::ApasteColors;
use crate::ui::{ButtonKind, action_button, pill_chip, toggle_switch_row};
use apaste_core::model::AppSettings;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Vertical stack container shared by all 5 settings pages.
pub(super) fn settings_page() -> Div {
    div().w_full().flex().flex_col().gap(px(12.))
}

/// Horizontal form row container.
pub(super) fn form_row(gap_px: f32) -> Div {
    div().w_full().flex().flex_row().gap(px(gap_px))
}

/// Surface-level sub-card inside a settings section (list item, status banner, permission card).
pub(super) fn surface_card(py_px: f32, colors: &ApasteColors) -> Div {
    div()
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_color(colors.border)
        .bg(colors.surface)
        .px(px(12.))
        .py(px(py_px))
}

/// Medium-weight xs label for form fields and status rows.
pub(super) fn field_label(label: impl Into<SharedString>, colors: &ApasteColors) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(colors.foreground)
        .child(label.into())
}

/// Muted xs helper / description text.
pub(super) fn muted_note(text: impl Into<SharedString>, colors: &ApasteColors) -> Div {
    div()
        .text_xs()
        .text_color(colors.muted_foreground)
        .child(text.into())
}

/// Danger-colored xs error message.
pub(super) fn error_text(text: impl Into<SharedString>, colors: &ApasteColors) -> Div {
    div().text_xs().text_color(colors.danger).child(text.into())
}

/// Toggle switch row that mutates and saves `AppSettings` on click.
pub(super) fn settings_toggle_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    checked: bool,
    store: Entity<AppStore>,
    mutate: impl Fn(&mut AppSettings) + 'static,
    colors: &ApasteColors,
) -> Stateful<Div> {
    toggle_switch_row(id, label, description, checked, colors).on_click(move |_, _, cx| {
        store.update(cx, |s, cx| {
            let mut next = s.settings().clone();
            mutate(&mut next);
            s.save_settings(next, cx);
        });
    })
}

/// Horizontal pill-chip selector row for mutually exclusive options.
pub(super) fn option_chip_row<T, F>(
    options: impl IntoIterator<Item = (T, String, String)>,
    selected: T,
    wrap: bool,
    gap_px: f32,
    colors: &ApasteColors,
    mut make_handler: F,
) -> Div
where
    T: Copy + PartialEq,
    F: FnMut(T) -> Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
{
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .when(wrap, |d| d.flex_wrap())
        .gap(px(gap_px));

    for (value, id, label) in options {
        let on_click = make_handler(value);
        row = row.child(
            pill_chip(
                SharedString::from(id),
                label,
                selected == value,
                None,
                None,
                colors,
            )
            .on_click(move |event, window, cx| on_click(event, window, cx)),
        );
    }

    row
}

/// Labeled numeric input with an inline save (`✓`) button used for `u32` settings fields.
pub(super) fn numeric_setting_field(
    button_id: &'static str,
    label: String,
    input: &Entity<InputState>,
    colors: &ApasteColors,
    on_save: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(field_label(label, colors))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .child(div().flex_1().child(Input::new(input)))
                .child(
                    action_button(button_id, "✓", ButtonKind::Secondary, false, colors)
                        .on_click(on_save),
                ),
        )
}
