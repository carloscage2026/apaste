mod card_strip;
mod clip_card;
mod context_menu;
mod dialogs;
mod header;
mod keyboard;
mod masking;
mod paste_stack_bar;
mod quick_preview;

use crate::store::{AppStore, PinboardDialogMode, SettingsTab};
use crate::theme::{ApasteColors, PINBOARD_COLOR_PALETTE};
use gpui_kit::component::VirtualListScrollHandle;
use gpui_kit::component::input::{InputEvent, InputState};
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

const DRAG_BADGE_CURSOR_GAP: f32 = 12.0;
const DRAG_BADGE_MAX_WIDTH: f32 = 224.0;

#[derive(Clone)]
struct ClipDragPayload {
    clip_id: String,
    source_pinboard_id: String,
}

#[derive(Clone)]
struct PinboardDragPayload {
    board_id: String,
}

struct DragBadgeView {
    label: SharedString,
    /// Where the drag started inside the dragged element.
    cursor_offset: Point<Pixels>,
}

impl DragBadgeView {
    fn create(label: SharedString, cursor_offset: Point<Pixels>, cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self {
            label,
            cursor_offset,
        })
    }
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

        subs.push(cx.subscribe_in(
            &pinboard_name_input,
            window,
            move |this, _input, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.submit_pinboard_dialog(window, cx);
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

    fn resolve_clip_image_path(&self, rel: Option<&str>, cx: &App) -> Option<PathBuf> {
        rel.and_then(|r| {
            self.store
                .read(cx)
                .engine()
                .media()
                .resolve_rel_path(r)
                .ok()
                .filter(|p| p.is_file())
        })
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
        let card_strip = self.render_card_strip(stack_bar.is_some(), &colors, cx);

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
