use crate::formatters::{
    clip_type_label, format_absolute_time, format_byte_size, format_clip_metric,
    format_relative_time, quick_index_label,
};
use crate::store::{AppStore, PinboardDialogMode, SettingsTab};
use crate::theme::{ApasteColors, PINBOARD_COLOR_PALETTE, parse_hex_color};
use crate::ui::{BadgeKind, ButtonKind, action_button, badge_el, empty_state_el, pill_chip};
use apaste_core::classifier::path_basename;
use apaste_core::model::{ClipItem, ClipType, Pinboard, now_ms};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{
    ScrollableElement as _, ScrollableMask, Scrollbar, ScrollbarHandle as _, ScrollbarMode,
};
use gpui_kit::component::{VirtualListScrollHandle, h_virtual_list};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

const CARD_WIDTH: f32 = 240.0;
const CARD_HEIGHT: f32 = 212.0;
const CARD_GAP: f32 = 12.0;
/// Grace period after opening the drawer during which transient OS window-activation bounces
/// (e.g., Windows Foreground Lock handoff or hotkey release) do not auto-dismiss the drawer.
/// Explicit `Esc` presses and `WH_MOUSE_LL` outside clicks still close immediately.
const ACTIVATION_GRACE: Duration = Duration::from_millis(220);

#[derive(Clone)]
struct ClipDragPayload {
    clip_id: String,
    source_pinboard_id: String,
}

#[derive(Clone)]
struct PinboardDragPayload {
    board_id: String,
}

const DRAG_BADGE_CURSOR_GAP: f32 = 12.0;
const DRAG_BADGE_MAX_WIDTH: f32 = 224.0;

struct DragBadgeView {
    label: SharedString,
    /// Where the drag started inside the dragged element.
    cursor_offset: Point<Pixels>,
}

impl Render for DragBadgeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = ApasteColors::current(cx);
        // GPUI draws the drag view at `cursor - cursor_offset`; padding by the offset puts the
        // badge just right-below the cursor instead of where the grabbed element's corner was.
        div()
            .pl(self.cursor_offset.x.max(px(0.)) + px(DRAG_BADGE_CURSOR_GAP))
            .pt(self.cursor_offset.y.max(px(0.)) + px(DRAG_BADGE_CURSOR_GAP))
            .child(
                div()
                    .debug_selector(|| "drag-badge".to_owned())
                    .max_w(px(DRAG_BADGE_MAX_WIDTH))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(colors.primary)
                    .bg(colors.popover)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.foreground)
                    .shadow_md()
                    // Drag views are laid out at min-content width, which would otherwise
                    // break the label at every word (every character for CJK).
                    .child(div().truncate().child(self.label.clone())),
            )
    }
}

pub type OpenSettingsHandler = Rc<dyn Fn(Option<SettingsTab>, &mut Window, &mut App)>;
pub type CloseDrawerHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Callback invoked when the drawer requests opening Settings or closing itself.
#[derive(Clone)]
pub struct DrawerCallbacks {
    pub on_open_settings: OpenSettingsHandler,
    pub on_close_drawer: CloseDrawerHandler,
}

#[derive(Clone)]
enum ContextMenuTarget {
    Clip(String),
    Board(String),
}

#[derive(Clone)]
struct ActiveContextMenu {
    target: ContextMenuTarget,
    position: Point<Pixels>,
}

/// Main bottom-docked clipboard drawer view (`full width × 340pt`).
pub struct DrawerView {
    store: Entity<AppStore>,
    callbacks: DrawerCallbacks,
    focus_handle: FocusHandle,
    search_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    pinboard_name_input: Entity<InputState>,
    pinboard_color_draft: String,
    pinboard_dialog_synced: Option<PinboardDialogMode>,
    scroll_handle: VirtualListScrollHandle,
    last_scroll_seq: u64,
    last_click: Option<(String, Instant)>,
    context_menu: Option<ActiveContextMenu>,
    opened_at: Instant,
    had_been_active: bool,
    _subscriptions: Vec<Subscription>,
}

impl DrawerView {
    pub fn new(
        store: Entity<AppStore>,
        callbacks: DrawerCallbacks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("drawer.searchPlaceholder").into_owned())
        });
        let rename_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("card.renamePlaceholder").into_owned())
        });
        let pinboard_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("drawer.newPinboardPlaceholder").into_owned())
        });

        let mut subs = Vec::new();
        subs.push(cx.observe(&store, |_, _, cx| cx.notify()));

        // Close drawer when OS window activation moves away (Alt+Tab, Win key, elevated windows,
        // macOS/Linux outside clicks), and ensure GPUI focus stays inside the drawer when active.
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.had_been_active = true;
                this.ensure_drawer_focus(window, cx);
            } else if this.had_been_active
                && this.opened_at.elapsed() >= ACTIVATION_GRACE
                && this.store.read(cx).is_drawer_open()
            {
                this.commit_active_rename_if_any(cx);
                (this.callbacks.on_close_drawer)(true, window, cx);
            }
        }));

        let store_for_search = store.clone();
        subs.push(cx.subscribe_in(
            &search_input,
            window,
            move |this, input, event, window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    store_for_search.update(cx, |s, cx| s.set_search_query(query, cx));
                }
                InputEvent::PressEnter { shift, .. } => {
                    let clip_id = store_for_search
                        .read(cx)
                        .selected_clip()
                        .map(|c| c.id.clone());
                    if let Some(id) = clip_id {
                        let plain = if *shift { Some(true) } else { None };
                        this.paste_and_close(id, plain, window, cx);
                    }
                }
                InputEvent::Focus => {
                    this.commit_active_rename_if_any(cx);
                }
                _ => {}
            },
        ));

        let store_for_rename = store.clone();
        subs.push(cx.subscribe_in(
            &rename_input,
            window,
            move |this, input, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event
                    && let Some(clip_id) = store_for_rename
                        .read(cx)
                        .editing_clip_id()
                        .map(str::to_owned)
                {
                    let text = input.read(cx).value().to_string();
                    store_for_rename.update(cx, |s, cx| s.commit_rename(clip_id, text, cx));
                    window.focus(&this.focus_handle, cx);
                }
            },
        ));

        let store_for_pb = store.clone();
        subs.push(cx.subscribe_in(
            &pinboard_name_input,
            window,
            move |this, _input, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.submit_pinboard_dialog(window, cx);
                    let _ = &store_for_pb;
                }
            },
        ));

        window.focus(&focus_handle, cx);
        let had_been_active = window.is_window_active();

        Self {
            store,
            callbacks,
            focus_handle,
            search_input,
            rename_input,
            pinboard_name_input,
            pinboard_color_draft: PINBOARD_COLOR_PALETTE[0].to_owned(),
            pinboard_dialog_synced: None,
            scroll_handle: VirtualListScrollHandle::new(),
            last_scroll_seq: 0,
            last_click: None,
            context_menu: None,
            opened_at: Instant::now(),
            had_been_active,
            _subscriptions: subs,
        }
    }

    #[cfg(all(test, feature = "test-support"))]
    pub fn scroll_offset(&self) -> Point<Pixels> {
        self.scroll_handle.offset()
    }

    fn ensure_drawer_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if store.is_editing_clip() || store.pinboard_dialog().is_some() {
            return;
        }
        if self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            return;
        }
        if !self.focus_handle.contains_focused(window, cx) {
            window.focus(&self.focus_handle, cx);
        }
    }

    /// Close & synchronously hide the drawer FIRST, then write clipboard and Direct Paste into
    /// the previously captured external target window.
    fn paste_and_close(
        &mut self,
        clip_id: String,
        plain_override: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let target_hint = self.store.read(cx).captured_target_hint();
        (self.callbacks.on_close_drawer)(false, window, cx);
        self.store.update(cx, |s, cx| {
            s.paste_clip_with_target(clip_id, plain_override, target_hint, cx);
        });
    }

    fn paste_stack_next_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let target_hint = self.store.read(cx).captured_target_hint();
        (self.callbacks.on_close_drawer)(false, window, cx);
        self.store.update(cx, |s, cx| {
            s.paste_next_from_stack(target_hint, cx);
        });
    }

    fn commit_active_rename_if_any(&self, cx: &mut Context<Self>) {
        if let Some(clip_id) = self.store.read(cx).editing_clip_id().map(str::to_owned) {
            let text = self.rename_input.read(cx).value().to_string();
            self.store
                .update(cx, |s, cx| s.commit_rename(clip_id, text, cx));
        }
    }

    fn begin_inline_rename(
        &mut self,
        clip_id: String,
        current_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.rename_input.update(cx, |input, cx| {
            input.set_value(current_title, window, cx);
            input.focus(window, cx);
        });
        self.store.update(cx, |s, cx| s.start_rename(clip_id, cx));
    }

    fn submit_pinboard_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.pinboard_name_input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let color = Some(self.pinboard_color_draft.clone());
        let mode = self.store.read(cx).pinboard_dialog().cloned();
        match mode {
            Some(PinboardDialogMode::Create) => {
                self.store
                    .update(cx, |s, cx| s.create_pinboard(name, color, cx));
                window.focus(&self.focus_handle, cx);
            }
            Some(PinboardDialogMode::Edit { id, .. }) => {
                self.store
                    .update(cx, |s, cx| s.update_pinboard(id, Some(name), color, cx));
                window.focus(&self.focus_handle, cx);
            }
            None => {}
        }
    }

    fn sync_dialog_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.store.read(cx).pinboard_dialog().cloned();
        if mode != self.pinboard_dialog_synced {
            let was_open = self.pinboard_dialog_synced.is_some();
            self.pinboard_dialog_synced = mode.clone();
            match mode {
                Some(PinboardDialogMode::Create) => {
                    self.pinboard_color_draft = PINBOARD_COLOR_PALETTE[0].to_owned();
                    self.pinboard_name_input.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                        input.focus(window, cx);
                    });
                }
                Some(PinboardDialogMode::Edit { name, color, .. }) => {
                    self.pinboard_color_draft = color;
                    self.pinboard_name_input.update(cx, |input, cx| {
                        input.set_value(name, window, cx);
                        input.focus(window, cx);
                    });
                }
                None if was_open => {
                    window.focus(&self.focus_handle, cx);
                }
                None => {}
            }
        }
    }

    /// Capture-phase handler for drawer-wide commands (`Escape`, `Cmd/Ctrl+F`, `Cmd/Ctrl+1..9`,
    /// `Cmd/Ctrl+[`/`]`, `Cmd/Ctrl+,`, `Cmd/Ctrl+Shift+S`) so they always work regardless of
    /// which child input or modal currently holds focus.
    fn handle_capture_key_down(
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

    fn handle_key_down(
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

    fn render_header(&mut self, colors: &ApasteColors, cx: &mut Context<Self>) -> Div {
        let store_ref = self.store.read(cx);
        let active_board = store_ref.active_pinboard_id().to_owned();
        let selected_type = store_ref.selected_type().to_owned();
        let pinboards: Vec<Pinboard> = store_ref.pinboards().to_vec();
        let stack_enabled = store_ref.paste_stack().enabled;
        let stack_count = store_ref.paste_stack().items.len();

        // Row 1: Pinboard tabs + Paste Stack + Settings
        let mut tabs_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .p(px(3.))
            .rounded(px(8.))
            .bg(colors.muted)
            .flex_1()
            .min_w_0()
            .overflow_x_hidden();

        // "Clipboard History" ("all") tab
        let is_all = active_board == "all";
        let store_all = self.store.clone();
        tabs_row = tabs_row.child(
            div()
                .id("tab-all")
                .h(px(26.))
                .px(px(10.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(is_all, |d| {
                    d.bg(colors.surface)
                        .text_color(colors.foreground)
                        .shadow_xs()
                })
                .when(!is_all, |d| {
                    d.text_color(colors.muted_foreground)
                        .hover(|s| s.text_color(colors.foreground))
                })
                .on_click(move |_, _, cx| {
                    store_all.update(cx, |s, cx| s.set_active_pinboard("all".to_owned(), cx));
                })
                .child(t!("drawer.historyTab").into_owned()),
        );

        // User Pinboard tabs (draggable to reorder & drop target for clips)
        for board in &pinboards {
            let is_active = active_board == board.id;
            let board_id = board.id.clone();
            let board_id_click = board.id.clone();
            let board_id_drop = board.id.clone();
            let board_id_reorder = board.id.clone();
            let board_id_can_drop = board.id.clone();
            let board_id_ctx = board.id.clone();
            let board_del = board.clone();
            let board_name = board.name.clone();
            let dot = parse_hex_color(&board.color).unwrap_or(colors.primary);
            let store_click = self.store.clone();
            let store_del = self.store.clone();
            let store_drop_clip = self.store.clone();
            let store_drop_board = self.store.clone();
            let primary_color = colors.primary;

            let mut tab = div()
                .id(SharedString::from(format!("tab-board-{}", board.id)))
                .debug_selector(|| format!("tab-board-{}", board.id))
                .h(px(26.))
                .px(px(10.))
                .rounded(px(6.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(is_active, |d| {
                    d.bg(colors.surface)
                        .text_color(colors.foreground)
                        .shadow_xs()
                })
                .when(!is_active, |d| {
                    d.text_color(colors.muted_foreground)
                        .hover(|s| s.text_color(colors.foreground))
                })
                // Neither highlight nor accept a drop back onto where the drag started.
                .can_drop(move |dragged, _, _| {
                    if let Some(clip) = dragged.downcast_ref::<ClipDragPayload>() {
                        clip.source_pinboard_id != board_id_can_drop
                    } else {
                        dragged
                            .downcast_ref::<PinboardDragPayload>()
                            .is_some_and(|dragged| dragged.board_id != board_id_can_drop)
                    }
                })
                .drag_over::<ClipDragPayload>(move |s, _, _, _| {
                    s.border_2()
                        .border_color(primary_color)
                        .bg(primary_color.opacity(0.15))
                })
                .on_drop::<ClipDragPayload>(move |payload, _window, cx| {
                    if payload.source_pinboard_id == "all" {
                        store_drop_clip.update(cx, |s, cx| {
                            s.assign_to_pinboard(
                                payload.clip_id.clone(),
                                board_id_drop.clone(),
                                cx,
                            );
                        });
                    } else {
                        store_drop_clip.update(cx, |s, cx| {
                            s.move_clip_to_pinboard(
                                payload.clip_id.clone(),
                                payload.source_pinboard_id.clone(),
                                board_id_drop.clone(),
                                cx,
                            );
                        });
                    }
                })
                .on_drag(
                    PinboardDragPayload {
                        board_id: board_id.clone(),
                    },
                    move |_, cursor_offset, _, cx| {
                        let label = SharedString::from(board_name.clone());
                        cx.new(|_| DragBadgeView {
                            label,
                            cursor_offset,
                        })
                    },
                )
                .on_drop::<PinboardDragPayload>(move |dragged, _window, cx| {
                    store_drop_board.update(cx, |s, cx| {
                        let mut ids: Vec<String> =
                            s.pinboards().iter().map(|b| b.id.clone()).collect();
                        if let (Some(from), Some(to)) = (
                            ids.iter().position(|x| x == &dragged.board_id),
                            ids.iter().position(|x| x == &board_id_reorder),
                        ) {
                            let item = ids.remove(from);
                            ids.insert(to, item);
                            s.reorder_pinboards(ids, cx);
                        }
                    });
                })
                .on_click(move |_, _, cx| {
                    store_click.update(cx, |s, cx| {
                        s.set_active_pinboard(board_id_click.clone(), cx);
                    });
                })
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.context_menu = Some(ActiveContextMenu {
                            target: ContextMenuTarget::Board(board_id_ctx.clone()),
                            position: event.position,
                        });
                        cx.notify();
                    }),
                )
                .child(div().size(px(8.)).rounded_full().bg(dot).flex_shrink_0())
                .child(board.name.clone())
                .child(
                    div()
                        .text_xs()
                        .text_color(colors.muted_foreground)
                        .child(board.item_count.to_string()),
                );

            if is_active {
                tab = tab.child(
                    div()
                        .id(SharedString::from(format!("del-tab-{}", board.id)))
                        .size(px(16.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(colors.danger.opacity(0.15)).text_color(colors.danger))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            store_del.update(cx, |s, cx| {
                                s.open_delete_pinboard_dialog(board_del.clone(), cx);
                            });
                        })
                        .child("×"),
                );
            }

            tabs_row = tabs_row.child(tab);
        }

        // Trailing "+ New Pinboard" button
        let store_add_pb = self.store.clone();
        tabs_row = tabs_row.child(
            action_button(
                "btn-new-pinboard",
                format!("+ {}", t!("drawer.addPinboard")),
                ButtonKind::Secondary,
                false,
                colors,
            )
            .h(px(26.))
            .on_click(move |_, _, cx| {
                store_add_pb.update(cx, |s, cx| s.open_create_pinboard_dialog(cx));
            }),
        );

        // Right controls: Paste Stack toggle + Settings
        let store_stack = self.store.clone();
        let mut stack_btn = action_button(
            "btn-paste-stack",
            t!("drawer.pasteStackToggle").into_owned(),
            if stack_enabled {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            },
            false,
            colors,
        )
        .on_click(move |_, _, cx| {
            store_stack.update(cx, |s, cx| s.toggle_paste_stack(cx));
        });
        if stack_count > 0 {
            stack_btn = stack_btn.child(badge_el(
                stack_count.to_string(),
                if stack_enabled {
                    BadgeKind::Default
                } else {
                    BadgeKind::Primary
                },
                colors,
            ));
        }

        let open_settings_cb = self.callbacks.on_open_settings.clone();
        let settings_btn = action_button(
            "btn-open-settings",
            t!("drawer.openSettings").into_owned(),
            ButtonKind::Secondary,
            false,
            colors,
        )
        .on_click(move |_, window, cx| {
            (open_settings_cb)(None, window, cx);
        });

        let row1 = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(tabs_row)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .flex_shrink_0()
                    .child(stack_btn)
                    .child(settings_btn),
            );

        // Row 2: Search input (256px) + 8 Type filter chips
        let filter_types: [(&str, String); 8] = [
            ("all", t!("types.all").into_owned()),
            ("text", t!("types.text").into_owned()),
            ("rich_text", t!("types.rich_text").into_owned()),
            ("link", t!("types.link").into_owned()),
            ("image", t!("types.image").into_owned()),
            ("file", t!("types.file").into_owned()),
            ("color", t!("types.color").into_owned()),
            ("code", t!("types.code").into_owned()),
        ];

        let mut chips = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .flex_1()
            .min_w_0()
            .overflow_x_hidden();

        for (value, label) in filter_types {
            let is_sel = selected_type == value;
            let val_owned = value.to_owned();
            let store_filter = self.store.clone();
            chips = chips.child(
                pill_chip(
                    SharedString::from(format!("chip-type-{value}")),
                    label,
                    is_sel,
                    None,
                    None,
                    colors,
                )
                .on_click(move |_, _, cx| {
                    store_filter.update(cx, |s, cx| s.set_selected_type(val_owned.clone(), cx));
                }),
            );
        }

        let row2 = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .w(px(256.))
                    .flex_shrink_0()
                    .child(Input::new(&self.search_input).cleanable(true)),
            )
            .child(chips);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(row1)
            .child(row2)
    }

    fn render_paste_stack_bar(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Option<Div> {
        let stack = self.store.read(cx).paste_stack().clone();
        if !stack.enabled && stack.items.is_empty() {
            return None;
        }

        let count = stack.items.len();
        let store_clear = self.store.clone();

        let mut center = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .flex_1()
            .min_w_0()
            .overflow_x_hidden();

        if stack.items.is_empty() {
            center = center.child(
                div()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(t!("stack.empty").into_owned()),
            );
        } else {
            for (idx, item) in stack.items.iter().enumerate() {
                let store_rm = self.store.clone();
                center = center.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .rounded_full()
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.secondary)
                        .pl(px(6.))
                        .pr(px(4.))
                        .py(px(2.))
                        .child(badge_el((idx + 1).to_string(), BadgeKind::Keycap, colors))
                        .child(
                            div()
                                .max_w(px(140.))
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(colors.secondary_foreground)
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("stack-rm-{idx}-{}", item.id)))
                                .size(px(16.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .hover(|s| s.bg(colors.accent).text_color(colors.foreground))
                                .on_click(move |_, _, cx| {
                                    store_rm.update(cx, |s, cx| {
                                        s.remove_from_paste_stack_at(idx, cx);
                                    });
                                })
                                .child("×"),
                        ),
                );
            }
        }

        Some(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(colors.border)
                .bg(colors.surface_elevated)
                .px(px(10.))
                .py(px(4.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.foreground)
                                .child(t!("stack.title").into_owned()),
                        )
                        .child(badge_el(
                            if stack.enabled {
                                t!("stack.active").into_owned()
                            } else {
                                t!("stack.inactive").into_owned()
                            },
                            if stack.enabled {
                                BadgeKind::Primary
                            } else {
                                BadgeKind::Muted
                            },
                            colors,
                        )),
                )
                .child(center)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .flex_shrink_0()
                        .child(
                            action_button(
                                "btn-stack-paste-next",
                                t!("stack.pasteNext").into_owned(),
                                ButtonKind::Primary,
                                count == 0,
                                colors,
                            )
                            .h(px(24.))
                            .when(count > 0, |d| {
                                d.on_click(cx.listener(|this, _, window, cx| {
                                    this.paste_stack_next_and_close(window, cx);
                                }))
                            }),
                        )
                        .child(
                            action_button(
                                "btn-stack-clear",
                                t!("stack.clear").into_owned(),
                                ButtonKind::Secondary,
                                count == 0,
                                colors,
                            )
                            .h(px(24.))
                            .when(count > 0, |d| {
                                d.on_click(move |_, _, cx| {
                                    store_clear.update(cx, |s, cx| s.clear_paste_stack(cx));
                                })
                            }),
                        ),
                ),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_clip_card(
        &self,
        index: usize,
        clip: &ClipItem,
        selected: bool,
        is_editing: bool,
        active_board: &str,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let now = now_ms();
        let header_bg = clip
            .source_accent
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(colors.primary);
        let header_fg = colors.primary_foreground;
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
        let rel_time = format_relative_time(
            if clip.captured_at > 0 {
                clip.captured_at
            } else {
                clip.created_at
            },
            now,
        );

        let clip_id_click = clip.id.clone();
        let clip_id_ctx = clip.id.clone();
        let clip_id_pin = clip.id.clone();
        let clip_id_prev = clip.id.clone();
        let clip_id_del = clip.id.clone();
        let clip_id_rename = clip.id.clone();
        let clip_rename_init = clip.custom_title.clone().unwrap_or_default();
        let clip_drag = ClipDragPayload {
            clip_id: clip.id.clone(),
            source_pinboard_id: active_board.to_owned(),
        };
        let drag_label = SharedString::from(
            clip.custom_title
                .clone()
                .unwrap_or_else(|| clip.title.clone()),
        );

        // Header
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
            header = header.child(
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
                        div()
                            .id(SharedString::from(format!("rename-save-{}", clip.id)))
                            .size(px(22.))
                            .rounded(px(4.))
                            .bg(header_fg.opacity(0.2))
                            .text_color(header_fg)
                            .text_xs()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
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
                        div()
                            .id(SharedString::from(format!("rename-cancel-{}", clip.id)))
                            .size(px(22.))
                            .rounded(px(4.))
                            .text_color(header_fg)
                            .text_xs()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                store_cancel.update(cx, |s, cx| s.cancel_rename(cx));
                                window.focus(&this.focus_handle, cx);
                            }))
                            .child("×"),
                    ),
            );
        } else {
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
                    div()
                        .id(SharedString::from(format!("rename-btn-{}", clip.id)))
                        .size(px(18.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(header_fg.opacity(0.85))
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
        }

        // Body per clip type
        let body = self.render_clip_body(clip, colors, cx);

        // Footer
        let metric = format_clip_metric(clip);
        let store_pin = self.store.clone();
        let store_prev = self.store.clone();
        let store_del = self.store.clone();
        let board_for_rm = active_board.to_owned();

        let mut footer_actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .flex_shrink_0()
            .child(
                div()
                    .id(SharedString::from(format!("card-pin-{}", clip.id)))
                    .size(px(22.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(if clip.is_pinned {
                        colors.primary
                    } else {
                        colors.muted_foreground
                    })
                    .hover(|s| s.bg(colors.accent))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        store_pin.update(cx, |s, cx| s.toggle_pin(clip_id_pin.clone(), cx));
                    })
                    .child(if clip.is_pinned { "★" } else { "☆" }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("card-preview-{}", clip.id)))
                    .size(px(22.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .hover(|s| s.bg(colors.accent).text_color(colors.foreground))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        store_prev.update(cx, |s, cx| s.open_preview(clip_id_prev.clone(), cx));
                    })
                    .child("◉"),
            )
            .child(
                div()
                    .id(SharedString::from(format!("card-del-{}", clip.id)))
                    .size(px(22.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .hover(|s| s.bg(colors.danger.opacity(0.15)).text_color(colors.danger))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        if board_for_rm == "all" {
                            store_del.update(cx, |s, cx| s.delete_clip(clip_id_del.clone(), cx));
                        } else {
                            store_del.update(cx, |s, cx| {
                                s.remove_from_pinboard(
                                    clip_id_del.clone(),
                                    board_for_rm.clone(),
                                    cx,
                                );
                            });
                        }
                    })
                    .child("✕"),
            );

        if let Some(keycap) = quick_index_label(index) {
            footer_actions = footer_actions.child(badge_el(keycap, BadgeKind::Keycap, colors));
        }

        let footer = div()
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
            .child(footer_actions);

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
                let label = drag_label.clone();
                cx.new(|_| DragBadgeView {
                    label,
                    cursor_offset,
                })
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.store.read(cx).is_editing_clip() {
                    return;
                }
                this.context_menu = None;
                let now = Instant::now();
                let is_double = this.last_click.as_ref().is_some_and(|(id, at)| {
                    id == &clip_id_click && now.duration_since(*at) < Duration::from_millis(350)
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
                let abs_path: Option<PathBuf> = rel.and_then(|r| {
                    self.store
                        .read(cx)
                        .engine()
                        .media()
                        .resolve_rel_path(r)
                        .ok()
                        .filter(|p| p.is_file())
                });
                let img_box = if let Some(path) = abs_path {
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

    fn render_context_menus(
        &self,
        colors: &ApasteColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu_state = self.context_menu.clone()?;

        let panel: Div = match &menu_state.target {
            ContextMenuTarget::Clip(clip_id) => {
                let clip = self
                    .store
                    .read(cx)
                    .clips()
                    .iter()
                    .find(|c| &c.id == clip_id)?
                    .clone();
                let pinboards = self.store.read(cx).pinboards().to_vec();
                let active_board = self.store.read(cx).active_pinboard_id().to_owned();

                let mut menu = div()
                    .debug_selector(|| "context-menu".to_owned())
                    .w(px(216.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.popover)
                    .p(px(4.))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(2.));

                let mut items: Vec<(&str, String)> = vec![("paste", t!("card.paste").into_owned())];
                if clip.item_type != ClipType::Image {
                    items.push(("paste_plain", t!("card.pastePlain").into_owned()));
                }
                items.extend([
                    ("copy", t!("card.copy").into_owned()),
                    ("preview", t!("card.preview").into_owned()),
                    ("rename", t!("card.rename").into_owned()),
                    (
                        "pin",
                        if clip.is_pinned {
                            t!("card.unpin").into_owned()
                        } else {
                            t!("card.pin").into_owned()
                        },
                    ),
                    ("stack", t!("card.addToStack").into_owned()),
                ]);

                for (action, label) in items {
                    let cid = clip.id.clone();
                    let init_title = clip.custom_title.clone().unwrap_or_default();
                    let act = action.to_owned();
                    menu = menu.child(
                        div()
                            .id(SharedString::from(format!("ctx-clip-{action}")))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(colors.foreground)
                            .hover(|s| s.bg(colors.accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.context_menu = None;
                                match act.as_str() {
                                    "paste" => {
                                        this.paste_and_close(cid.clone(), None, window, cx);
                                    }
                                    "paste_plain" => {
                                        this.paste_and_close(cid.clone(), Some(true), window, cx);
                                    }
                                    "copy" => {
                                        this.store.update(cx, |s, cx| {
                                            s.copy_clip(cid.clone(), false, cx)
                                        });
                                        window.focus(&this.focus_handle, cx);
                                    }
                                    "preview" => {
                                        this.store
                                            .update(cx, |s, cx| s.open_preview(cid.clone(), cx));
                                        window.focus(&this.focus_handle, cx);
                                    }
                                    "rename" => {
                                        this.begin_inline_rename(
                                            cid.clone(),
                                            init_title.clone(),
                                            window,
                                            cx,
                                        );
                                    }
                                    "pin" => {
                                        this.store
                                            .update(cx, |s, cx| s.toggle_pin(cid.clone(), cx));
                                        window.focus(&this.focus_handle, cx);
                                    }
                                    "stack" => {
                                        this.store.update(cx, |s, cx| {
                                            s.push_to_paste_stack(cid.clone(), cx)
                                        });
                                        window.focus(&this.focus_handle, cx);
                                    }
                                    _ => {}
                                }
                            }))
                            .child(label),
                    );
                }

                if active_board != "all" {
                    let cid = clip.id.clone();
                    let bid = active_board.clone();
                    menu = menu.child(
                        div()
                            .id("ctx-clip-rm-board")
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(colors.foreground)
                            .hover(|s| s.bg(colors.accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.context_menu = None;
                                this.store.update(cx, |s, cx| {
                                    s.remove_from_pinboard(cid.clone(), bid.clone(), cx);
                                });
                                window.focus(&this.focus_handle, cx);
                            }))
                            .child(t!("card.removeFromPinboard").into_owned()),
                    );
                }

                if !pinboards.is_empty() {
                    menu = menu
                        .child(div().h(px(1.)).bg(colors.border).my(px(2.)))
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(2.))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(colors.muted_foreground)
                                .child(t!("card.addToPinboard").into_owned()),
                        );
                    let mut pb_list = div()
                        .id("ctx-clip-pinboards-scroll")
                        .max_h(px(156.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(2.));
                    for board in &pinboards {
                        let member = clip.pinboard_ids.contains(&board.id);
                        let cid = clip.id.clone();
                        let bid = board.id.clone();
                        let dot = parse_hex_color(&board.color).unwrap_or(colors.primary);
                        pb_list = pb_list.child(
                            div()
                                .id(SharedString::from(format!("ctx-clip-pb-{}", board.id)))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .text_xs()
                                .cursor_pointer()
                                .text_color(colors.foreground)
                                .hover(|s| s.bg(colors.accent))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.context_menu = None;
                                    this.store.update(cx, |s, cx| {
                                        if member {
                                            s.remove_from_pinboard(cid.clone(), bid.clone(), cx);
                                        } else {
                                            s.assign_to_pinboard(cid.clone(), bid.clone(), cx);
                                        }
                                    });
                                    window.focus(&this.focus_handle, cx);
                                }))
                                .child(div().size(px(8.)).rounded_full().bg(dot).flex_shrink_0())
                                .child(div().truncate().child(format!(
                                    "{}{}",
                                    if member { "✓ " } else { "" },
                                    board.name
                                ))),
                        );
                    }
                    menu = menu.child(pb_list);
                }

                let del_id = clip.id.clone();
                menu.child(div().h(px(1.)).bg(colors.border).my(px(2.)))
                    .child(
                        div()
                            .id("ctx-clip-delete")
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(colors.danger)
                            .hover(|s| s.bg(colors.danger.opacity(0.15)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.context_menu = None;
                                this.store
                                    .update(cx, |s, cx| s.delete_clip(del_id.clone(), cx));
                                window.focus(&this.focus_handle, cx);
                            }))
                            .child(t!("card.delete").into_owned()),
                    )
            }
            ContextMenuTarget::Board(board_id) => {
                let boards = self.store.read(cx).pinboards().to_vec();
                let pos = boards.iter().position(|b| &b.id == board_id)?;
                let board = boards[pos].clone();
                let board_edit = board.clone();
                let board_del = board.clone();
                let bid_left = board.id.clone();
                let bid_right = board.id.clone();

                let mut menu = div()
                    .debug_selector(|| "context-menu".to_owned())
                    .w(px(176.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.popover)
                    .p(px(4.))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .id("ctx-pb-edit")
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(colors.foreground)
                            .hover(|s| s.bg(colors.accent))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.context_menu = None;
                                this.store.update(cx, |s, cx| {
                                    s.open_edit_pinboard_dialog(&board_edit, cx);
                                });
                            }))
                            .child(t!("drawer.editPinboard").into_owned()),
                    );

                if boards.len() > 1 {
                    if pos > 0 {
                        menu = menu.child(
                            div()
                                .id("ctx-pb-left")
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(6.))
                                .text_xs()
                                .cursor_pointer()
                                .text_color(colors.foreground)
                                .hover(|s| s.bg(colors.accent))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.context_menu = None;
                                    this.store
                                        .update(cx, |s, cx| s.move_pinboard_by(&bid_left, -1, cx));
                                    window.focus(&this.focus_handle, cx);
                                }))
                                .child(t!("drawer.movePinboardLeft").into_owned()),
                        );
                    }
                    if pos + 1 < boards.len() {
                        menu = menu.child(
                            div()
                                .id("ctx-pb-right")
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(6.))
                                .text_xs()
                                .cursor_pointer()
                                .text_color(colors.foreground)
                                .hover(|s| s.bg(colors.accent))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.context_menu = None;
                                    this.store
                                        .update(cx, |s, cx| s.move_pinboard_by(&bid_right, 1, cx));
                                    window.focus(&this.focus_handle, cx);
                                }))
                                .child(t!("drawer.movePinboardRight").into_owned()),
                        );
                    }
                }

                menu.child(div().h(px(1.)).bg(colors.border).my(px(2.)))
                    .child(
                        div()
                            .id("ctx-pb-delete")
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(colors.danger)
                            .hover(|s| s.bg(colors.danger.opacity(0.15)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.context_menu = None;
                                this.store.update(cx, |s, cx| {
                                    s.open_delete_pinboard_dialog(board_del.clone(), cx);
                                });
                            }))
                            .child(t!("drawer.deletePinboard").into_owned()),
                    )
            }
        };

        Some(
            deferred(
                anchored()
                    .position(menu_state.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        panel
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down_out(cx.listener(
                                |this, event: &MouseDownEvent, window, cx| {
                                    this.context_menu = None;
                                    if event.button == MouseButton::Left {
                                        cx.stop_propagation();
                                    }
                                    this.ensure_drawer_focus(window, cx);
                                    cx.notify();
                                },
                            )),
                    ),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .beyond_window()
            .into_any_element(),
        )
    }

    fn render_modals(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Option<AnyElement> {
        // 1. QuickPreview modal
        if let Some(clip) = self.store.read(cx).preview_clip().cloned() {
            let title = clip
                .custom_title
                .clone()
                .unwrap_or_else(|| clip.title.clone());
            let store_stack = self.store.clone();
            let store_copy_plain = self.store.clone();
            let cid_stack = clip.id.clone();
            let cid_rename = clip.id.clone();
            let cid_copy_plain = clip.id.clone();
            let cid_plain = clip.id.clone();
            let cid_paste = clip.id.clone();
            let is_image = clip.item_type == ClipType::Image;
            let rename_init = clip.custom_title.clone().unwrap_or_default();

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
                meta = meta.child(div().text_xs().text_color(colors.muted_foreground).child(
                    format!("{}: {}", t!("preview.size"), format_byte_size(bytes)),
                ));
            }

            let content_box = div()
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
                .child(match clip.item_type {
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
                        let abs = rel.and_then(|r| {
                            self.store
                                .read(cx)
                                .engine()
                                .media()
                                .resolve_rel_path(r)
                                .ok()
                                .filter(|p| p.is_file())
                        });
                        if let Some(path) = abs {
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
                })
                .overflow_y_scrollbar();

            return Some(
                div()
                    .id("preview-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(colors.foreground.opacity(0.25))
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(12.))
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.store.update(cx, |s, cx| s.close_preview(cx));
                            window.focus(&this.focus_handle, cx);
                        }),
                    )
                    .child(
                        div()
                            .id("preview-dialog")
                            .w(px(620.))
                            .max_h(px(310.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.popover)
                            .p(px(14.))
                            .shadow_xl()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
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
                                        action_button(
                                            "preview-close-x",
                                            "×",
                                            ButtonKind::Ghost,
                                            false,
                                            colors,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.store.update(cx, |s, cx| s.close_preview(cx));
                                                window.focus(&this.focus_handle, cx);
                                            }),
                                        ),
                                    ),
                            )
                            .child(meta)
                            .child(content_box)
                            .child(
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
                                                        s.push_to_paste_stack(
                                                            cid_stack.clone(),
                                                            cx,
                                                        );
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
                                                        this.store.update(cx, |s, cx| {
                                                            s.close_preview(cx);
                                                        });
                                                        this.begin_inline_rename(
                                                            cid_rename.clone(),
                                                            rename_init.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                            )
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
                                                            s.copy_clip(
                                                                cid_copy_plain.clone(),
                                                                true,
                                                                cx,
                                                            );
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
                                                            this.store.update(cx, |s, cx| {
                                                                s.close_preview(cx);
                                                            });
                                                            this.paste_and_close(
                                                                cid_plain.clone(),
                                                                Some(true),
                                                                window,
                                                                cx,
                                                            );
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
                                                        this.store.update(cx, |s, cx| {
                                                            s.close_preview(cx);
                                                        });
                                                        this.paste_and_close(
                                                            cid_paste.clone(),
                                                            None,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                            ),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        // 2. PinboardDialog (Create / Edit)
        if let Some(mode) = self.store.read(cx).pinboard_dialog().cloned() {
            let is_edit = matches!(mode, PinboardDialogMode::Edit { .. });
            let title = if is_edit {
                t!("drawer.editPinboardTitle").into_owned()
            } else {
                t!("drawer.newPinboardTitle").into_owned()
            };
            let cta = if is_edit {
                t!("drawer.savePinboard").into_owned()
            } else {
                t!("drawer.addPinboard").into_owned()
            };
            let store_cancel = self.store.clone();
            let mut swatches = div().flex().flex_row().items_center().gap(px(8.));
            for hex in PINBOARD_COLOR_PALETTE {
                let selected = self.pinboard_color_draft.eq_ignore_ascii_case(hex);
                let dot = parse_hex_color(hex).unwrap_or(colors.primary);
                let hex_owned = hex.to_owned();
                swatches = swatches.child(
                    div()
                        .id(SharedString::from(format!("pb-swatch-{hex}")))
                        .size(px(28.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(selected, |d| d.border_2().border_color(colors.primary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pinboard_color_draft = hex_owned.clone();
                            cx.notify();
                        }))
                        .child(div().size(px(20.)).rounded_full().bg(dot)),
                );
            }

            return Some(
                div()
                    .id("pb-dialog-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(colors.foreground.opacity(0.25))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.store.update(cx, |s, cx| s.close_pinboard_dialog(cx));
                            window.focus(&this.focus_handle, cx);
                        }),
                    )
                    .child(
                        div()
                            .id("pb-dialog-panel")
                            .w(px(380.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.popover)
                            .p(px(16.))
                            .shadow_xl()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.foreground)
                                    .child(title),
                            )
                            .child(Input::new(&self.pinboard_name_input))
                            .child(swatches)
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(
                                        action_button(
                                            "pb-dialog-cancel",
                                            t!("preview.close").into_owned(),
                                            ButtonKind::Secondary,
                                            false,
                                            colors,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                store_cancel.update(cx, |s, cx| {
                                                    s.close_pinboard_dialog(cx);
                                                });
                                                window.focus(&this.focus_handle, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        action_button(
                                            "pb-dialog-save",
                                            cta,
                                            ButtonKind::Primary,
                                            false,
                                            colors,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.submit_pinboard_dialog(window, cx);
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        // 3. DeletePinboardDialog
        if let Some(board) = self.store.read(cx).deleting_pinboard().cloned() {
            let store_cancel = self.store.clone();
            let store_confirm = self.store.clone();
            let bid = board.id.clone();
            return Some(
                div()
                    .id("del-pb-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(colors.foreground.opacity(0.25))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.store
                                .update(cx, |s, cx| s.close_delete_pinboard_dialog(cx));
                            window.focus(&this.focus_handle, cx);
                        }),
                    )
                    .child(
                        div()
                            .id("del-pb-panel")
                            .w(px(380.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.popover)
                            .p(px(16.))
                            .shadow_xl()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.foreground)
                                    .child(t!("drawer.deletePinboardTitle").into_owned()),
                            )
                            .child(div().text_xs().text_color(colors.muted_foreground).child(
                                t!("drawer.deletePinboardConfirm", name = board.name).into_owned(),
                            ))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(
                                        action_button(
                                            "del-pb-cancel",
                                            t!("preview.close").into_owned(),
                                            ButtonKind::Secondary,
                                            false,
                                            colors,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                store_cancel.update(cx, |s, cx| {
                                                    s.close_delete_pinboard_dialog(cx);
                                                });
                                                window.focus(&this.focus_handle, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        action_button(
                                            "del-pb-confirm",
                                            t!("drawer.deletePinboard").into_owned(),
                                            ButtonKind::Danger,
                                            false,
                                            colors,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                store_confirm.update(cx, |s, cx| {
                                                    s.delete_pinboard(bid.clone(), cx);
                                                });
                                                window.focus(&this.focus_handle, cx);
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        None
    }

    fn render_toast(&self, colors: &ApasteColors, cx: &mut Context<Self>) -> Option<Div> {
        let status = self.store.read(cx).status_message().map(str::to_owned);
        let error = self.store.read(cx).error_message().map(str::to_owned);
        let (msg, is_error) = match (status, error) {
            (Some(s), _) => (s, false),
            (None, Some(e)) => (e, true),
            (None, None) => return None,
        };
        let store_dismiss = self.store.clone();
        let mut toast = div()
            .absolute()
            .right(px(12.))
            .bottom(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(colors.border)
            .bg(colors.popover)
            .px(px(12.))
            .py(px(6.))
            .shadow_md()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_error {
                        colors.danger
                    } else {
                        colors.foreground
                    })
                    .child(msg),
            );

        if !is_error {
            toast = toast.child(
                div()
                    .id("toast-dismiss")
                    .size(px(18.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .hover(|s| s.bg(colors.accent))
                    .on_click(move |_, _, cx| {
                        store_dismiss.update(cx, |s, cx| s.clear_status(cx));
                    })
                    .child("×"),
            );
        }
        Some(toast)
    }
}

impl Focusable for DrawerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DrawerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_dialog_inputs(window, cx);
        self.ensure_drawer_focus(window, cx);

        let scroll_seq = self.store.read(cx).scroll_to_latest_seq();
        if scroll_seq != self.last_scroll_seq {
            self.last_scroll_seq = scroll_seq;
            self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
        }

        let colors = ApasteColors::current(cx);
        let header = self.render_header(&colors, cx);
        let stack_bar = self.render_paste_stack_bar(&colors, cx);
        let clip_count = self.store.read(cx).clips().len();
        let has_filters = !self.store.read(cx).search_query().trim().is_empty()
            || self.store.read(cx).selected_type() != "all"
            || self.store.read(cx).active_pinboard_id() != "all";

        let card_strip = if clip_count == 0 {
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
            div()
                .flex_1()
                .w_full()
                .child(empty_state_el(title, desc, &colors))
                .into_any_element()
        } else {
            let sizes: Rc<Vec<Size<Pixels>>> =
                Rc::new(vec![
                    size(px(CARD_WIDTH + CARD_GAP), px(CARD_HEIGHT));
                    clip_count
                ]);
            let bottom_pad = if stack_bar.is_some() { px(2.) } else { px(14.) };
            let wheel_handle = self.scroll_handle.clone();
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
                                    view.render_clip_card(
                                        idx,
                                        clip,
                                        idx == selected_idx,
                                        is_ed,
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
                .child(
                    ScrollableMask::vertical_wheel(&self.scroll_handle).id("card-strip-wheel"),
                )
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
                                .styles(|styles| {
                                    styles
                                        .track(|t| t.bg(colors.muted.opacity(0.45)))
                                        .thumb(|t| {
                                            t.bg(colors.muted_foreground.opacity(0.45))
                                                .width(px(6.))
                                                .inset(px(3.))
                                                .radius(px(999.))
                                        })
                                        .thumb_hover(|t| {
                                            t.bg(colors.muted_foreground.opacity(0.75))
                                                .width(px(8.))
                                                .inset(px(2.))
                                                .radius(px(999.))
                                        })
                                        .thumb_active(|t| {
                                            t.bg(colors.primary)
                                                .width(px(8.))
                                                .inset(px(2.))
                                                .radius(px(999.))
                                        })
                                }),
                        ),
                )
                .into_any_element()
        };

        let mut root = div()
            .id("drawer-root")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::handle_capture_key_down))
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .relative()
            .bg(colors.surface.opacity(0.92))
            .border_t_1()
            .border_color(colors.border)
            .px(px(12.))
            .py(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(header);

        if let Some(bar) = stack_bar {
            root = root.child(bar);
        }

        root = root.child(card_strip);

        if let Some(menu) = self.render_context_menus(&colors, cx) {
            root = root.child(menu);
        }
        if let Some(modal) = self.render_modals(&colors, cx) {
            root = root.child(modal);
        }
        if let Some(toast) = self.render_toast(&colors, cx) {
            root = root.child(toast);
        }

        root
    }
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
