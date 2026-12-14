use super::AppStore;
use apaste_core::CoreEngine;
use apaste_core::error::CoreError;
use apaste_core::model::ClipItem;
use apaste_platform::{PasteOutcome, PlatformService, build_paste_payload};
use gpui_kit::Context;
use rust_i18n::t;
use std::sync::Arc;

const PREFETCH_THRESHOLD: usize = 15;

/// Write a clip's payload to the OS clipboard and mark it used in `CoreEngine`.
pub(super) fn write_clip_to_clipboard(
    engine: &CoreEngine,
    platform: &PlatformService,
    clip: &ClipItem,
    plain_text_only: bool,
    empty_error: &str,
) -> Result<(), CoreError> {
    let payload = build_paste_payload(clip, engine.media(), plain_text_only)
        .ok_or_else(|| CoreError::InvalidArgument(empty_error.to_owned()))?;
    platform
        .write_clipboard(&payload)
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
    engine.mark_used(&clip.id)?;
    Ok(())
}

/// Write a clip to the OS clipboard and optionally trigger Direct Paste into `target_hint`.
pub(super) fn execute_clip_paste(
    engine: &CoreEngine,
    platform: &PlatformService,
    clip: &ClipItem,
    plain_text_only: bool,
    direct_paste: bool,
    target_hint: Option<&str>,
) -> Result<PasteOutcome, CoreError> {
    write_clip_to_clipboard(
        engine,
        platform,
        clip,
        plain_text_only,
        "clip has no pasteable payload",
    )?;
    if direct_paste {
        Ok(platform.trigger_paste(target_hint))
    } else {
        Ok(PasteOutcome::copied_only("Copied to clipboard"))
    }
}

impl AppStore {
    // --- Filtering & Selection ---

    pub fn set_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.search_query == query {
            return;
        }
        self.search_query = query;
        self.reset_filter_and_refresh(cx);
    }

    pub fn set_selected_type(&mut self, item_type: String, cx: &mut Context<Self>) {
        if self.selected_type == item_type {
            return;
        }
        self.selected_type = item_type;
        self.reset_filter_and_refresh(cx);
    }

    pub fn select_index(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.clips.is_empty() {
            self.selected_index = 0;
        } else {
            self.selected_index = idx.min(self.clips.len() - 1);
        }
        self.maybe_prefetch_more(cx);
        cx.notify();
    }

    pub fn select_first(&mut self, cx: &mut Context<Self>) {
        if !self.clips.is_empty() && self.selected_index != 0 {
            self.selected_index = 0;
            cx.notify();
        }
    }

    pub fn select_last(&mut self, cx: &mut Context<Self>) {
        if !self.clips.is_empty() {
            let last = self.clips.len() - 1;
            if self.selected_index != last {
                self.selected_index = last;
                cx.notify();
            }
            if self.has_more_clips() {
                self.load_more_clips(cx);
            }
        }
    }

    pub fn select_prev(&mut self, cx: &mut Context<Self>) {
        if self.selected_index > 0 {
            self.selected_index -= 1;
            cx.notify();
        }
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        if self.selected_index + 1 < self.clips.len() {
            self.selected_index += 1;
            self.maybe_prefetch_more(cx);
            cx.notify();
        }
    }

    fn maybe_prefetch_more(&mut self, cx: &mut Context<Self>) {
        if self.selected_index + PREFETCH_THRESHOLD >= self.clips.len() && self.has_more_clips() {
            self.load_more_clips(cx);
        }
    }

    // --- Inline Rename & Quick Preview ---

    pub fn start_rename(&mut self, clip_id: String, cx: &mut Context<Self>) {
        self.editing_clip_id = Some(clip_id);
        cx.notify();
    }

    pub fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.editing_clip_id = None;
        cx.notify();
    }

    pub fn commit_rename(&mut self, clip_id: String, new_title: String, cx: &mut Context<Self>) {
        self.editing_clip_id = None;
        let cleared = new_title.trim().is_empty();
        self.spawn_engine_task(
            cx,
            move |engine| engine.rename_item(&clip_id, &new_title),
            move |store, _, cx| {
                let msg = if cleared {
                    t!("status.nameCleared").into_owned()
                } else {
                    t!("status.renamed").into_owned()
                };
                store.set_status(msg, cx);
                store.refresh_all(cx);
            },
        );
    }

    pub fn open_preview(&mut self, clip_id: String, cx: &mut Context<Self>) {
        self.preview_clip_id = Some(clip_id);
        cx.notify();
    }

    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview_clip_id.is_some() {
            self.preview_clip_id = None;
        } else if let Some(clip) = self.selected_clip() {
            self.preview_clip_id = Some(clip.id.clone());
        }
        cx.notify();
    }

    pub fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_clip_id = None;
        cx.notify();
    }

    // --- Clip Mutations & Paste ---

    pub fn copy_clip(&mut self, clip_id: String, plain_text_only: bool, cx: &mut Context<Self>) {
        let platform = Arc::clone(&self.platform);
        self.spawn_engine_task(
            cx,
            move |engine| {
                let clip = engine
                    .get_active_item(&clip_id)?
                    .ok_or_else(|| CoreError::NotFound(clip_id.clone()))?;
                write_clip_to_clipboard(
                    &engine,
                    &platform,
                    &clip,
                    plain_text_only,
                    "clip has no copyable payload",
                )
            },
            |store, (), cx| store.set_status(t!("status.copied").into_owned(), cx),
        );
    }

    pub fn paste_clip_with_target(
        &mut self,
        clip_id: String,
        plain_text_override: Option<bool>,
        target_hint: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let platform = Arc::clone(&self.platform);
        let plain = plain_text_override.unwrap_or(self.settings.plain_text_default);
        let direct_paste = self.settings.direct_paste;

        self.spawn_engine_task(
            cx,
            move |engine| {
                let clip = engine
                    .get_active_item(&clip_id)?
                    .ok_or_else(|| CoreError::NotFound(clip_id.clone()))?;
                execute_clip_paste(
                    &engine,
                    &platform,
                    &clip,
                    plain,
                    direct_paste,
                    target_hint.as_deref(),
                )
            },
            |store, outcome, cx| {
                let msg = if outcome.needs_accessibility {
                    t!("status.accessibilityFallback").into_owned()
                } else if outcome.status == "pasted" {
                    t!("status.pasted").into_owned()
                } else {
                    t!("status.copiedOnly").into_owned()
                };
                store.set_status(msg, cx);
            },
        );
    }

    pub fn toggle_pin(&mut self, clip_id: String, cx: &mut Context<Self>) {
        self.spawn_engine_task(
            cx,
            move |engine| engine.toggle_pin(&clip_id),
            |store, _, cx| store.refresh_all(cx),
        );
    }

    pub fn toggle_mask(&mut self, clip_id: String, cx: &mut Context<Self>) {
        self.revealed_clip_ids.remove(&clip_id);
        self.spawn_engine_task(
            cx,
            move |engine| engine.toggle_mask(&clip_id),
            |store, updated, cx| {
                let msg = if updated.is_masked {
                    t!("status.masked").into_owned()
                } else {
                    t!("status.unmasked").into_owned()
                };
                store.set_status(msg, cx);
                store.refresh_all(cx);
            },
        );
    }

    pub fn toggle_reveal_masked(&mut self, clip_id: String, cx: &mut Context<Self>) {
        if !self.revealed_clip_ids.remove(&clip_id) {
            self.revealed_clip_ids.insert(clip_id);
        }
        cx.notify();
    }

    pub fn delete_clip(&mut self, clip_id: String, cx: &mut Context<Self>) {
        if self.preview_clip_id.as_deref() == Some(clip_id.as_str()) {
            self.preview_clip_id = None;
        }
        self.revealed_clip_ids.remove(&clip_id);
        self.spawn_engine_task(
            cx,
            move |engine| engine.delete_item(&clip_id),
            |store, _, cx| store.refresh_all(cx),
        );
    }

    pub fn clear_history(&mut self, keep_pinned: bool, cx: &mut Context<Self>) {
        self.spawn_engine_task(
            cx,
            move |engine| engine.clear_history(keep_pinned),
            |store, count, cx| {
                store.scroll_to_latest_seq = store.scroll_to_latest_seq.wrapping_add(1);
                store.set_status(t!("status.historyCleared", count = count).into_owned(), cx);
                store.refresh_all(cx);
            },
        );
    }
}
