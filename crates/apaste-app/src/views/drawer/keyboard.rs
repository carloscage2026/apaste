use super::DrawerView;
use gpui_kit::*;

impl DrawerView {
    /// Capture-phase handler for drawer-wide commands (`Escape`, `Cmd/Ctrl+F`, `Cmd/Ctrl+1..9`,
    /// `Cmd/Ctrl+[`/`]`, `Cmd/Ctrl+,`, `Cmd/Ctrl+Shift+S`) so they always work regardless of
    /// which child input or modal currently holds focus.
    pub(super) fn handle_capture_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let cmd_or_ctrl = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };

        // Escape priority chain (always runs in capture phase so Input components cannot swallow it)
        if key == "escape" && !mods.control && !mods.alt && !mods.platform {
            cx.stop_propagation();
            if self.context_menu.is_some() {
                self.context_menu = None;
                self.ensure_drawer_focus(window, cx);
                cx.notify();
                return;
            }
            if self.store.read(cx).is_editing_clip() {
                self.store.update(cx, |s, cx| s.cancel_rename(cx));
                window.focus(&self.focus_handle, cx);
                return;
            }
            if self.store.read(cx).is_preview_open() {
                self.store.update(cx, |s, cx| s.close_preview(cx));
                window.focus(&self.focus_handle, cx);
                return;
            }
            if self.store.read(cx).has_open_modal() {
                self.store.update(cx, |s, cx| {
                    s.close_pinboard_dialog(cx);
                    s.close_delete_pinboard_dialog(cx);
                });
                window.focus(&self.focus_handle, cx);
                return;
            }
            (self.callbacks.on_close_drawer)(false, window, cx);
            return;
        }

        // Cmd/Ctrl+F focuses search input
        if cmd_or_ctrl && !mods.shift && !mods.alt && key.eq_ignore_ascii_case("f") {
            cx.stop_propagation();
            self.commit_active_rename_if_any(cx);
            self.search_input
                .update(cx, |input, cx| input.focus(window, cx));
            return;
        }

        // Cmd/Ctrl+, opens Settings
        if cmd_or_ctrl && !mods.shift && !mods.alt && key == "," {
            cx.stop_propagation();
            (self.callbacks.on_open_settings)(None, window, cx);
            return;
        }

        let blocking_input =
            self.store.read(cx).is_editing_clip() || self.store.read(cx).has_open_modal();

        // Cmd/Ctrl+[ and Cmd/Ctrl+] cycle pinboard tabs
        if cmd_or_ctrl && !mods.shift && !mods.alt && !blocking_input {
            if key == "[" {
                cx.stop_propagation();
                self.store.update(cx, |s, cx| s.cycle_pinboard(-1, cx));
                return;
            }
            if key == "]" {
                cx.stop_propagation();
                self.store.update(cx, |s, cx| s.cycle_pinboard(1, cx));
                return;
            }
        }

        // Cmd/Ctrl+Shift+S toggles Paste Stack mode
        if cmd_or_ctrl
            && mods.shift
            && !mods.alt
            && !blocking_input
            && key.eq_ignore_ascii_case("s")
        {
            cx.stop_propagation();
            self.store.update(cx, |s, cx| s.toggle_paste_stack(cx));
            return;
        }

        // Cmd/Ctrl+Shift+M toggles masking on the selected clip
        if cmd_or_ctrl
            && mods.shift
            && !mods.alt
            && !blocking_input
            && key.eq_ignore_ascii_case("m")
        {
            cx.stop_propagation();
            if let Some(clip_id) = self.store.read(cx).selected_clip().map(|c| c.id.clone()) {
                self.store.update(cx, |s, cx| s.toggle_mask(clip_id, cx));
            }
            return;
        }

        // Cmd/Ctrl+1..9 quick paste
        if cmd_or_ctrl
            && !mods.shift
            && !mods.alt
            && !blocking_input
            && key.len() == 1
            && let Ok(digit) = key.parse::<usize>()
            && (1..=9).contains(&digit)
        {
            cx.stop_propagation();
            let idx = digit - 1;
            let clip_id = self.store.read(cx).clips().get(idx).map(|c| c.id.clone());
            if let Some(id) = clip_id {
                self.store.update(cx, |s, cx| s.select_index(idx, cx));
                self.paste_and_close(id, None, window, cx);
            }
        }
    }

    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;

        // Skip card navigation & type-to-search when typing in an input or modal is open
        if self.store.read(cx).is_editing_clip()
            || self.store.read(cx).has_open_modal()
            || self
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            return;
        }

        match key {
            "left" => {
                self.store.update(cx, |s, cx| s.select_prev(cx));
                let idx = self.store.read(cx).selected_index();
                self.scroll_handle
                    .scroll_to_item(idx, ScrollStrategy::Center);
            }
            "right" => {
                self.store.update(cx, |s, cx| s.select_next(cx));
                let idx = self.store.read(cx).selected_index();
                self.scroll_handle
                    .scroll_to_item(idx, ScrollStrategy::Center);
            }
            "home" => {
                self.store.update(cx, |s, cx| s.select_first(cx));
                self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
            }
            "end" => {
                self.store.update(cx, |s, cx| s.select_last(cx));
                let idx = self.store.read(cx).selected_index();
                self.scroll_handle
                    .scroll_to_item(idx, ScrollStrategy::Bottom);
            }
            "enter" => {
                if let Some(id) = self.store.read(cx).selected_clip().map(|c| c.id.clone()) {
                    let plain = if mods.shift { Some(true) } else { None };
                    self.paste_and_close(id, plain, window, cx);
                }
            }
            "space" => {
                self.store.update(cx, |s, cx| s.toggle_preview(cx));
            }
            "f2" if !self.store.read(cx).is_preview_open() => {
                if let Some(clip) = self.store.read(cx).selected_clip().cloned() {
                    let init_title = clip.custom_title.unwrap_or_default();
                    self.begin_inline_rename(clip.id, init_title, window, cx);
                }
            }
            "backspace" | "delete" if !self.store.read(cx).is_preview_open() => {
                if let Some(id) = self.store.read(cx).selected_clip().map(|c| c.id.clone()) {
                    self.store.update(cx, |s, cx| s.delete_clip(id, cx));
                }
            }
            _ => {
                // Type-to-search: typing printable non-space characters immediately focuses the
                // search input and starts filtering without requiring Ctrl+F first.
                if !self.store.read(cx).is_preview_open()
                    && !mods.control
                    && !mods.alt
                    && !mods.platform
                    && let Some(ref ch) = event.keystroke.key_char
                    && !ch.is_empty()
                    && !ch.chars().all(char::is_whitespace)
                    && !ch.chars().any(char::is_control)
                {
                    let mut next = self.search_input.read(cx).value().to_string();
                    next.push_str(ch);
                    self.search_input.update(cx, |input, cx| {
                        input.set_value(next.clone(), window, cx);
                        input.focus(window, cx);
                    });
                    self.store.update(cx, |s, cx| s.set_search_query(next, cx));
                }
            }
        }
    }
}
