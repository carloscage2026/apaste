use crate::store::{AppStore, SettingsTab};
use crate::theme::apply_theme_preference;
use crate::views::drawer::{DrawerCallbacks, DrawerView};
use crate::views::settings::SettingsView;
use apaste_platform::display::{
    DisplayInfo, GEOMETRY_TOLERANCE_PX, NativeDisplayHint, ScreenRect, compute_drawer_bounds,
    fallback_drawer_bounds, resolve_target_display_index,
};
use apaste_platform::hotkey::HotkeyId;
use apaste_platform::tray::{TrayAction, TrayController, TrayLabels};
use gpui_kit::*;
use rust_i18n::t;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TRAY_ICON_PNG: &[u8] = include_bytes!("../../../assets/icon.png");

#[cfg(target_os = "windows")]
fn extract_native_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(target_os = "windows"))]
fn extract_native_hwnd(_window: &Window) -> Option<isize> {
    None
}

/// Match GPUI logical display bounds against OS-native monitor hints so mixed-DPI monitors
/// receive accurate `name`, `primary`, and `scale_factor` metadata.
fn enrich_display_infos(
    gpui_displays: &[Rc<dyn PlatformDisplay>],
    native_hints: &[NativeDisplayHint],
) -> Vec<DisplayInfo> {
    gpui_displays
        .iter()
        .enumerate()
        .map(|(idx, d)| {
            let b = d.bounds();
            let vb = d.visible_bounds();
            let bounds = ScreenRect {
                x: f32::from(b.origin.x),
                y: f32::from(b.origin.y),
                width: f32::from(b.size.width),
                height: f32::from(b.size.height),
            };
            let visible_bounds = ScreenRect {
                x: f32::from(vb.origin.x),
                y: f32::from(vb.origin.y),
                width: f32::from(vb.size.width),
                height: f32::from(vb.size.height),
            };
            let matched = native_hints.iter().find(|h| {
                h.bounds
                    .is_some_and(|hb| hb.approx_eq(&bounds, GEOMETRY_TOLERANCE_PX))
            });
            DisplayInfo {
                index: idx,
                name: matched.and_then(|h| h.name.clone()),
                primary: matched.and_then(|h| h.primary).unwrap_or(idx == 0),
                bounds,
                visible_bounds,
                scale_factor: matched.and_then(|h| h.scale_factor).unwrap_or(1.0),
            }
        })
        .collect()
}

/// Coordinates Drawer & Settings GPUI windows, system tray, and global hotkey/outside-click pumps.
#[derive(Clone)]
pub struct WindowCoordinator {
    store: Entity<AppStore>,
    drawer_handle: Rc<RefCell<Option<AnyWindowHandle>>>,
    drawer_hwnd: Rc<RefCell<Option<isize>>>,
    drawer_gen: Rc<Cell<u64>>,
    settings_handle: Rc<RefCell<Option<AnyWindowHandle>>>,
    tray: Rc<RefCell<Option<TrayController>>>,
}

impl WindowCoordinator {
    pub fn new(store: Entity<AppStore>) -> Self {
        Self {
            store,
            drawer_handle: Rc::new(RefCell::new(None)),
            drawer_hwnd: Rc::new(RefCell::new(None)),
            drawer_gen: Rc::new(Cell::new(0)),
            settings_handle: Rc::new(RefCell::new(None)),
            tray: Rc::new(RefCell::new(None)),
        }
    }

    pub fn install_tray(&self, cx: &App) {
        let labels = TrayLabels {
            tooltip: t!("tray.tooltip").into_owned(),
            show_window: t!("tray.showWindow").into_owned(),
            pause_monitoring: t!("tray.pauseMonitoring").into_owned(),
            resume_monitoring: t!("tray.resumeMonitoring").into_owned(),
            paste_stack: t!("drawer.pasteStackToggle").into_owned(),
            sync_now: t!("tray.syncNow").into_owned(),
            settings: t!("common.settings").into_owned(),
            check_updates: t!("settings.checkUpdates").into_owned(),
            quit: t!("common.quit").into_owned(),
        };
        let stack_on = self.store.read(cx).paste_stack().enabled;
        let sync_on = self.store.read(cx).s3_config().enabled;
        let paused = self.store.read(cx).is_monitoring_paused();
        if let Ok(controller) =
            TrayController::new(TRAY_ICON_PNG, &labels, stack_on, sync_on, paused)
        {
            *self.tray.borrow_mut() = Some(controller);
        }
    }

    /// Start background UI-thread event pumps (hotkeys 40ms, tray 40ms, revision/outside-click 40ms).
    pub fn start_event_loops(&self, cx: &mut App) {
        let coord = self.clone();
        cx.spawn(async move |cx| {
            let mut ticks = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                ticks = ticks.wrapping_add(1);

                cx.update(|cx| {
                    // 1. Poll global hotkeys
                    let hotkeys = coord.store.read(cx).poll_hotkeys();
                    for hk in hotkeys {
                        match hk {
                            HotkeyId::Drawer => coord.toggle_drawer(None, cx),
                            HotkeyId::PasteStack => {
                                let should_pop = {
                                    let s = coord.store.read(cx);
                                    s.paste_stack().enabled && !s.paste_stack().items.is_empty()
                                };
                                if should_pop && coord.store.read(cx).is_drawer_open() {
                                    let target = coord.store.read(cx).captured_target_hint();
                                    coord.close_drawer(false, cx);
                                    coord.store.update(cx, |s, cx| {
                                        s.paste_next_from_stack(target, cx);
                                    });
                                } else {
                                    coord.store.update(cx, |s, cx| s.handle_stack_hotkey(cx));
                                }
                            }
                        }
                    }

                    // 2. Poll Windows outside-click dismiss when drawer is open
                    if coord.store.read(cx).is_drawer_open()
                        && coord.store.read(cx).platform().take_outside_click_dismiss()
                    {
                        coord.close_drawer(true, cx);
                    }

                    // 3. Poll tray actions
                    let tray_actions = coord
                        .tray
                        .borrow()
                        .as_ref()
                        .map(|t| t.poll_actions())
                        .unwrap_or_default();
                    for action in tray_actions {
                        match action {
                            TrayAction::ToggleDrawer { tray_bounds } => {
                                let dismissed_recently =
                                    coord.store.read(cx).was_recently_dismissed_externally(250);
                                if !coord.store.read(cx).is_drawer_open() && dismissed_recently {
                                    continue;
                                }
                                coord.toggle_drawer(tray_bounds, cx);
                            }
                            TrayAction::ToggleMonitoring => {
                                coord
                                    .store
                                    .update(cx, |s, cx| s.toggle_monitoring_paused(cx));
                                if let Some(ref tray) = *coord.tray.borrow() {
                                    tray.set_monitoring_paused(
                                        coord.store.read(cx).is_monitoring_paused(),
                                    );
                                }
                            }
                            TrayAction::TogglePasteStack => {
                                coord.store.update(cx, |s, cx| s.toggle_paste_stack(cx));
                            }
                            TrayAction::SyncNow => {
                                coord.store.update(cx, |s, cx| s.trigger_sync_now(cx));
                            }
                            TrayAction::OpenSettings => {
                                coord.open_settings(None, cx);
                            }
                            TrayAction::CheckUpdates => {
                                coord.open_settings(Some(SettingsTab::Updates), cx);
                                coord.store.update(cx, |s, cx| s.check_updates(cx));
                            }
                            TrayAction::Quit => {
                                cx.quit();
                            }
                        }
                    }

                    // 4. Revision sync & tray state every ~280ms
                    if ticks.is_multiple_of(7) {
                        coord
                            .store
                            .update(cx, |s, cx| s.sync_if_revision_changed(cx));
                        if let Some(ref tray) = *coord.tray.borrow() {
                            tray.set_monitoring_paused(coord.store.read(cx).is_monitoring_paused());
                            tray.set_paste_stack_checked(
                                coord.store.read(cx).paste_stack().enabled,
                            );
                            tray.set_sync_enabled(coord.store.read(cx).s3_config().enabled);
                        }
                    }
                });
            }
        })
        .detach();
    }

    pub fn toggle_drawer(&self, tray_bounds: Option<ScreenRect>, cx: &mut App) {
        if self.drawer_handle.borrow().is_some() || self.store.read(cx).is_drawer_open() {
            self.close_drawer(false, cx);
        } else {
            self.open_drawer(tray_bounds, cx);
        }
    }

    pub fn open_drawer(&self, tray_bounds: Option<ScreenRect>, cx: &mut App) {
        if self.drawer_handle.borrow().is_some() || self.store.read(cx).is_drawer_open() {
            return;
        }
        let open_gen = self.drawer_gen.get().wrapping_add(1);
        self.drawer_gen.set(open_gen);

        let platform = self.store.read(cx).platform().clone();
        let target_hint = platform.capture_foreground_target();
        let display_ctx = platform.active_display_context();
        let native_displays = platform.list_native_displays();
        let display_mode = self.store.read(cx).settings().display_mode_pref();

        let gpui_displays = cx.displays();
        let display_infos = enrich_display_infos(&gpui_displays, &native_displays);

        let target_idx =
            resolve_target_display_index(&display_infos, display_mode, tray_bounds, &display_ctx);
        let (display_id, drawer_rect) = match target_idx {
            Some(idx) => {
                let d_id = gpui_displays.get(idx).map(|d| d.id());
                let rect = compute_drawer_bounds(display_infos[idx].visible_bounds);
                (d_id, rect)
            }
            None => (None, fallback_drawer_bounds()),
        };

        let bounds = Bounds::new(
            point(px(drawer_rect.x), px(drawer_rect.y)),
            size(px(drawer_rect.width), px(drawer_rect.height)),
        );

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: true,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            display_id,
            window_background: WindowBackgroundAppearance::Blurred,
            ..Default::default()
        };

        self.store
            .update(cx, |s, cx| s.mark_drawer_opened(target_hint, cx));

        let coord_open = self.clone();
        let coord_hwnd = self.clone();
        let coord_settings = self.clone();
        let coord_close = self.clone();
        let store_for_view = self.store.clone();
        let platform_for_build = platform.clone();
        let theme_pref = self.store.read(cx).settings().theme_pref();

        let task = gpui_kit::open_window(options, cx, move |window, cx| {
            apply_theme_preference(theme_pref, Some(window), cx);
            if coord_hwnd.drawer_gen.get() == open_gen {
                let hwnd = extract_native_hwnd(window);
                *coord_hwnd.drawer_hwnd.borrow_mut() = hwnd;
                if hwnd.is_some() {
                    platform_for_build.start_outside_click_monitor(hwnd);
                }
            }

            let callbacks = DrawerCallbacks {
                on_open_settings: Rc::new(move |tab, window, cx| {
                    coord_settings.close_drawer_internal(false, Some(window), Some(open_gen), cx);
                    coord_settings.open_settings(tab, cx);
                }),
                on_close_drawer: Rc::new(move |external, window, cx| {
                    coord_close.close_drawer_internal(external, Some(window), Some(open_gen), cx);
                }),
            };
            cx.new(|cx| DrawerView::new(store_for_view, callbacks, window, cx))
        });

        cx.spawn(async move |cx| {
            if let Ok((handle, _)) = task.await {
                let hwnd = cx.update(|cx| {
                    // Drawer may have already been closed or superseded while opening asynchronously.
                    if coord_open.drawer_gen.get() != open_gen
                        || !coord_open.store.read(cx).is_drawer_open()
                    {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                        return None;
                    }
                    *coord_open.drawer_handle.borrow_mut() = Some(handle);
                    let hwnd = *coord_open.drawer_hwnd.borrow();
                    #[cfg(target_os = "windows")]
                    if hwnd.is_some() {
                        coord_open
                            .store
                            .read(cx)
                            .platform()
                            .activate_drawer_window(hwnd, "aPaste");
                    }
                    #[cfg(not(target_os = "windows"))]
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                    hwnd
                });

                // 30ms follow-up activation check on Windows in case hotkey release raced activation.
                #[cfg(target_os = "windows")]
                if hwnd.is_some() {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    cx.update(|cx| {
                        if coord_open.drawer_gen.get() == open_gen
                            && coord_open.store.read(cx).is_drawer_open()
                            && *coord_open.drawer_hwnd.borrow() == hwnd
                        {
                            coord_open
                                .store
                                .read(cx)
                                .platform()
                                .activate_drawer_window(hwnd, "aPaste");
                        }
                    });
                }
                #[cfg(not(target_os = "windows"))]
                let _ = hwnd;
            }
        })
        .detach();
    }

    pub fn close_drawer(&self, external: bool, cx: &mut App) {
        self.close_drawer_internal(external, None, None, cx);
    }

    fn close_drawer_internal(
        &self,
        external: bool,
        current_window: Option<&mut Window>,
        expected_gen: Option<u64>,
        cx: &mut App,
    ) {
        if let Some(expected) = expected_gen
            && self.drawer_gen.get() != expected
        {
            return;
        }
        self.drawer_gen.set(self.drawer_gen.get().wrapping_add(1));

        let hwnd = self.drawer_hwnd.borrow_mut().take();
        if let Some(raw) = hwnd {
            // Synchronously hide the Win32 window before GPUI schedules teardown so Direct Paste
            // can restore focus cleanly without racing `ShowWindowAsync` / `DestroyWindow`.
            self.store.read(cx).platform().hide_window_immediately(raw);
        }
        let handle = self.drawer_handle.borrow_mut().take();
        if let Some(window) = current_window {
            // When closing from inside a DrawerView callback, `window` is already checked out of
            // `cx.windows`; calling `handle.update` would silently fail re-entrantly and leak a
            // hidden zombie window. Remove the borrowed window directly instead.
            window.remove_window();
        } else if let Some(handle) = handle {
            let _ = handle.update(cx, |_, window, _| {
                window.remove_window();
            });
        }
        self.store.read(cx).platform().stop_outside_click_monitor();
        self.store
            .update(cx, |s, cx| s.mark_drawer_closed(external, cx));
    }

    pub fn open_settings(&self, tab: Option<SettingsTab>, cx: &mut App) {
        self.store
            .update(cx, |s, cx| s.mark_settings_opened(tab, cx));
        if let Some(handle) = *self.settings_handle.borrow() {
            let _ = handle.update(cx, |_, window, _| {
                window.activate_window();
            });
            return;
        }

        let bounds = Bounds::centered(None, size(px(660.), px(540.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from(t!("settings.title").into_owned())),
                ..Default::default()
            }),
            focus: true,
            show: true,
            kind: WindowKind::Normal,
            is_resizable: false,
            ..Default::default()
        };

        let store_for_view = self.store.clone();
        let platform_for_settings = self.store.read(cx).platform().clone();
        let coord = self.clone();
        let theme_pref = self.store.read(cx).settings().theme_pref();

        let task = gpui_kit::open_window(options, cx, move |window, cx| {
            apply_theme_preference(theme_pref, Some(window), cx);
            if let Some(hwnd) = extract_native_hwnd(window) {
                platform_for_settings.apply_window_icon(hwnd);
            }
            let coord_close = coord.clone();
            window.on_window_should_close(cx, move |_, cx| {
                *coord_close.settings_handle.borrow_mut() = None;
                coord_close
                    .store
                    .update(cx, |s, cx| s.mark_settings_closed(cx));
                true
            });
            cx.new(|cx| SettingsView::new(store_for_view, window, cx))
        });

        let coord_store = self.clone();
        cx.spawn(async move |cx| {
            if let Ok((handle, _)) = task.await {
                cx.update(|_| {
                    *coord_store.settings_handle.borrow_mut() = Some(handle);
                });
            }
        })
        .detach();
    }
}
