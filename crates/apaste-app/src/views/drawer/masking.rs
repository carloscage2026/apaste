use crate::store::AppStore;
use crate::theme::ApasteColors;
use crate::ui::{ButtonKind, action_button};
use apaste_core::model::ClipItem;
use gpui_kit::*;
use rust_i18n::t;

pub(super) const MASKED_PLACEHOLDER_LABEL: &str = "••••••••";

/// Safe display label for a visually masked clip (custom title if set, otherwise opaque mask).
pub(super) fn masked_display_label(clip: &ClipItem) -> String {
    clip.custom_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| MASKED_PLACEHOLDER_LABEL.to_owned())
}

/// Unified redaction veil rendered inside a clip card body when `visually_masked` is true.
pub(super) fn render_masked_card_body(
    clip_id: &str,
    store: Entity<AppStore>,
    colors: &ApasteColors,
) -> Div {
    let cid_reveal = clip_id.to_owned();
    let selector = format!("clip-masked-body-{clip_id}");
    let reveal_id = format!("card-reveal-{clip_id}");
    let reveal_selector = reveal_id.clone();

    div()
        .debug_selector(move || selector.clone())
        .flex_1()
        .w_full()
        .overflow_hidden()
        .px(px(10.))
        .py(px(8.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .child(div().w(px(132.)).h(px(7.)).rounded_full().bg(colors.muted))
                .child(div().w(px(104.)).h(px(7.)).rounded_full().bg(colors.muted))
                .child(div().w(px(76.)).h(px(7.)).rounded_full().bg(colors.muted)),
        )
        .child(
            div()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(t!("card.maskedPlaceholder").into_owned()),
        )
        .child(
            action_button(
                SharedString::from(reveal_id),
                t!("card.reveal").into_owned(),
                ButtonKind::Secondary,
                false,
                colors,
            )
            .debug_selector(move || reveal_selector.clone())
            .h(px(22.))
            .px(px(8.))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                store.update(cx, |s, cx| s.toggle_reveal_masked(cid_reveal.clone(), cx));
            }),
        )
}

/// Compact top bar shown on a masked clip card while temporarily revealed, allowing quick re-hide.
pub(super) fn render_revealed_banner(
    clip_id: &str,
    store: Entity<AppStore>,
    colors: &ApasteColors,
) -> Div {
    let cid_hide = clip_id.to_owned();
    let hide_id = format!("card-hide-{clip_id}");
    let hide_selector = hide_id.clone();

    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(4.))
        .rounded(px(6.))
        .bg(colors.muted)
        .px(px(6.))
        .py(px(2.))
        .flex_shrink_0()
        .child(
            div()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(t!("card.maskedBadge").into_owned()),
        )
        .child(
            div()
                .id(SharedString::from(hide_id))
                .debug_selector(move || hide_selector.clone())
                .px(px(5.))
                .py(px(1.))
                .rounded(px(4.))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.primary)
                .hover(|s| s.bg(colors.accent))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    store.update(cx, |s, cx| s.toggle_reveal_masked(cid_hide.clone(), cx));
                })
                .child(t!("card.hide").into_owned()),
        )
}

/// Centered redaction veil rendered inside Quick Preview when `visually_masked` is true.
pub(super) fn render_masked_preview_body(
    clip_id: &str,
    store: Entity<AppStore>,
    colors: &ApasteColors,
) -> Div {
    let cid_reveal = clip_id.to_owned();
    let selector = format!("preview-masked-body-{clip_id}");
    let reveal_id = format!("preview-reveal-inline-{clip_id}");
    let reveal_selector = reveal_id.clone();

    div()
        .debug_selector(move || selector.clone())
        .w_full()
        .min_h(px(110.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .px(px(16.))
        .child(
            div()
                .text_xs()
                .text_color(colors.muted_foreground)
                .child(t!("preview.maskedDescription").into_owned()),
        )
        .child(
            action_button(
                SharedString::from(reveal_id),
                t!("card.reveal").into_owned(),
                ButtonKind::Secondary,
                false,
                colors,
            )
            .debug_selector(move || reveal_selector.clone())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                store.update(cx, |s, cx| s.toggle_reveal_masked(cid_reveal.clone(), cx));
            }),
        )
}

#[cfg(test)]
mod tests {
    use super::{MASKED_PLACEHOLDER_LABEL, masked_display_label};
    use apaste_core::model::{ClipItem, ClipMetadata, ClipType};

    fn sample_masked_clip(custom_title: Option<&str>) -> ClipItem {
        ClipItem {
            id: "m1".to_owned(),
            content_hash: "h".to_owned(),
            item_type: ClipType::Text,
            title: "sk-super-secret-api-key".to_owned(),
            custom_title: custom_title.map(str::to_owned),
            plain_text: Some("sk-super-secret-api-key".to_owned()),
            rich_content: None,
            blob_path: None,
            thumb_path: None,
            metadata: ClipMetadata::default(),
            source_app_id: None,
            source_app_name: None,
            source_app_icon: None,
            source_accent: None,
            is_pinned: false,
            is_masked: true,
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
    fn masked_display_label_never_leaks_default_title() {
        let bare = sample_masked_clip(None);
        assert_eq!(masked_display_label(&bare), MASKED_PLACEHOLDER_LABEL);

        let blank = sample_masked_clip(Some("   "));
        assert_eq!(masked_display_label(&blank), MASKED_PLACEHOLDER_LABEL);

        let named = sample_masked_clip(Some("Prod API Key"));
        assert_eq!(masked_display_label(&named), "Prod API Key");
    }
}
