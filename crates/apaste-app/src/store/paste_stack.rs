use super::AppStore;
use super::clips::execute_clip_paste;
use apaste_core::CoreEngine;
use apaste_core::error::CoreError;
use apaste_core::model::PasteStackState;
use gpui_kit::Context;
use rust_i18n::t;
use std::sync::Arc;

impl AppStore {
    fn mutate_paste_stack<Work>(&self, cx: &mut Context<Self>, work: Work)
    where
        Work: FnOnce(Arc<CoreEngine>) -> Result<PasteStackState, CoreError> + Send + 'static,
    {
        self.spawn_engine_task(cx, work, |store, state, cx| {
            store.paste_stack = state;
            cx.notify();
        });
    }

    pub fn toggle_paste_stack(&mut self, cx: &mut Context<Self>) {
        let next = !self.paste_stack.enabled;
        self.mutate_paste_stack(cx, move |engine| engine.set_paste_stack_enabled(next));
    }

    pub fn push_to_paste_stack(&mut self, clip_id: String, cx: &mut Context<Self>) {
        self.mutate_paste_stack(cx, move |engine| engine.push_paste_stack(&clip_id));
    }

    pub fn remove_from_paste_stack_at(&mut self, index: usize, cx: &mut Context<Self>) {
        self.mutate_paste_stack(cx, move |engine| engine.remove_paste_stack_at(index));
    }

    pub fn clear_paste_stack(&mut self, cx: &mut Context<Self>) {
        self.mutate_paste_stack(cx, |engine| engine.clear_paste_stack());
    }

    pub fn paste_next_from_stack(
        &mut self,
        target_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let platform = Arc::clone(&self.platform);
        let plain = self.settings.plain_text_default;
        let direct_paste = self.settings.direct_paste;
        let target_hint = target_override.or_else(|| self.captured_target_hint.clone());

        self.spawn_engine_task(
            cx,
            move |engine| {
                let Some(clip) = engine.pop_next_paste_stack_item()? else {
                    return Ok((None, engine.paste_stack_state()?));
                };
                let outcome = execute_clip_paste(
                    &engine,
                    &platform,
                    &clip,
                    plain,
                    direct_paste,
                    target_hint.as_deref(),
                )?;
                Ok((Some(outcome), engine.paste_stack_state()?))
            },
            |store, (outcome, stack), cx| {
                store.paste_stack = stack;
                let msg = match outcome {
                    Some(outcome) if outcome.needs_accessibility => {
                        t!("status.accessibilityFallback").into_owned()
                    }
                    Some(_) => t!("status.stackPasted").into_owned(),
                    None => t!("status.stackEmpty").into_owned(),
                };
                store.set_status(msg, cx);
            },
        );
    }

    pub fn handle_stack_hotkey(&mut self, cx: &mut Context<Self>) {
        if self.paste_stack.enabled && !self.paste_stack.items.is_empty() {
            let target = if self.drawer_open {
                None
            } else {
                self.platform.capture_foreground_target()
            };
            self.paste_next_from_stack(target, cx);
        } else {
            self.toggle_paste_stack(cx);
        }
    }
}
