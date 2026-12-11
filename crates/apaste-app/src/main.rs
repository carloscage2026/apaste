#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod formatters;
mod store;
mod theme;
mod ui;
mod views;
mod windows;

rust_i18n::i18n!("locales", fallback = "en");

use crate::store::AppStore;
use crate::theme::apply_theme_preference;
use crate::windows::WindowCoordinator;
use apaste_core::CoreEngine;
use apaste_core::updater;
use apaste_platform::PlatformService;
use apaste_platform::single_instance::InstanceGuard;
use gpui_kit::*;
use std::sync::Arc;
use std::time::Duration;

fn detect_and_set_locale() {
    let locale = sys_locale::get_locale().unwrap_or_else(|| "en".to_owned());
    if locale.to_ascii_lowercase().starts_with("zh") {
        rust_i18n::set_locale("zh-CN");
    } else {
        rust_i18n::set_locale("en");
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    detect_and_set_locale();

    let _instance_guard = match InstanceGuard::try_acquire() {
        Some(guard) => guard,
        None => {
            tracing::info!("another aPaste instance is already running; exiting");
            return;
        }
    };

    let engine = match CoreEngine::open(None) {
        Ok(e) => e,
        Err(err) => {
            tracing::error!("failed to initialize aPaste CoreEngine: {err}");
            return;
        }
    };
    let platform = Arc::new(PlatformService::new());

    tracing::info!("aPaste v{} starting", env!("CARGO_PKG_VERSION"));
    // Clear what a previous update left behind: the replaced executable beside this one and
    // downloads of versions that are no longer newer than this one. This runs after the
    // single-instance lock is held, so a second launch cannot delete a running update.
    if let Ok(exe) = std::env::current_exe() {
        updater::install::cleanup_leftovers(&exe);
    }
    updater::install::prune_update_downloads(
        &engine.data_dir().join("updates"),
        &updater::effective_current_version(env!("CARGO_PKG_VERSION")),
    );

    // Start OS clipboard watcher feeding directly into CoreEngine off the UI thread.
    let engine_for_watcher = Arc::clone(&engine);
    let media_for_watcher = engine.media().clone();
    if let Err(err) = platform.start_clipboard_watcher(
        Some(media_for_watcher),
        Arc::new(move |snapshot| {
            if let Err(e) = engine_for_watcher.ingest_snapshot(snapshot) {
                tracing::warn!("clipboard ingest error: {e}");
            }
        }),
    ) {
        tracing::warn!("clipboard watcher failed to start: {err}");
    }

    // The drawer is often the only window; closing it must not quit the tray-resident app.
    // Quit only through the tray menu (`cx.quit()`).
    gpui_kit::application()
        .with_quit_mode(QuitMode::Explicit)
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);

            let store = cx.new(|_| AppStore::new(Arc::clone(&engine), Arc::clone(&platform)));
            let theme_pref = store.read(cx).settings().theme_pref();
            apply_theme_preference(theme_pref, None, cx);
            store.update(cx, |s, _| s.sync_hotkeys_now());

            let coordinator = WindowCoordinator::new(store.clone());
            coordinator.install_tray(cx);
            coordinator.start_event_loops(cx);

            // Auto-sync background timer when S3 sync is enabled with interval > 0.
            let store_sync = store.clone();
            cx.spawn(async move |cx| {
                loop {
                    let interval_mins = cx.update(|cx| {
                        let cfg = store_sync.read(cx).s3_config();
                        if cfg.enabled {
                            cfg.auto_sync_interval_mins
                        } else {
                            0
                        }
                    });
                    let wait_secs = if interval_mins > 0 {
                        u64::from(interval_mins) * 60
                    } else {
                        60
                    };
                    cx.background_executor()
                        .timer(Duration::from_secs(wait_secs))
                        .await;
                    if interval_mins > 0 {
                        cx.update(|cx| {
                            store_sync.update(cx, |s, cx| s.trigger_sync_now(cx));
                        });
                    }
                }
            })
            .detach();

            // Keep the app up to date: look shortly after launch, then every few hours. Builds
            // that cannot replace themselves, such as ones run from `target/`, never ask.
            if updater::self_update_supported() {
                let store_updates = store.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_secs(30))
                        .await;
                    loop {
                        cx.update(|cx| {
                            store_updates.update(cx, |s, cx| s.check_updates_in_background(cx));
                        });
                        cx.background_executor()
                            .timer(Duration::from_secs(6 * 60 * 60))
                            .await;
                    }
                })
                .detach();
            }

            // Install a downloaded update as the app quits, whether from the tray menu or at
            // sign-out. Quitting allows only a moment, and this is just two file renames.
            let store_quit = store.clone();
            cx.on_app_quit(move |cx| {
                store_quit.update(cx, |s, _| s.apply_pending_update_on_quit());
                async {}
            })
            .detach();

            // Open drawer once on initial launch so the user gets immediate visual feedback.
            coordinator.open_drawer(None, cx);
        });
}

#[cfg(all(test, feature = "test-support"))]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use crate::store::{AppStore, SettingsTab};
    use crate::views::drawer::{DrawerCallbacks, DrawerView};
    use crate::views::settings::SettingsView;
    use crate::windows::WindowCoordinator;
    use apaste_core::CoreEngine;
    use apaste_core::model::ClipboardSnapshot;
    use apaste_platform::PlatformService;
    use gpui_kit::{
        AppContext as _, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext,
        VisualTestContext, point, px,
    };
    use std::rc::Rc;
    use std::sync::Arc;
    use tempfile::TempDir;

    #[gpui_kit::test]
    fn dragging_a_clip_onto_a_pinboard_tab_assigns_it(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();
        let clip = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some(
                    "这是一段很长的中文剪贴板标题，用来确认拖拽预览保持单行而不是一字一行地竖着排列"
                        .to_owned(),
                ),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        let board = engine.create_pinboard("Work", Some("#2563EB")).unwrap();

        let platform = Arc::new(PlatformService::new());
        let store = cx.new(|_| AppStore::new(Arc::clone(&engine), platform));
        let (_view, cx) = cx.add_window_view(move |window, cx| {
            let callbacks = DrawerCallbacks {
                on_open_settings: Rc::new(|_, _, _| {}),
                on_close_drawer: Rc::new(|_, _, _| {}),
            };
            DrawerView::new(store, callbacks, window, cx)
        });
        cx.run_until_parked();

        let card_selector: &'static str =
            Box::leak(format!("clip-card-{}", clip.id).into_boxed_str());
        let tab_selector: &'static str =
            Box::leak(format!("tab-board-{}", board.id).into_boxed_str());
        let card = cx
            .debug_bounds(card_selector)
            .expect("clip card is rendered");
        let tab = cx
            .debug_bounds(tab_selector)
            .expect("pinboard tab is rendered");

        let grab = card.center();
        cx.simulate_mouse_down(grab, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(
            grab + point(px(10.), px(0.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        let target = tab.center();
        cx.simulate_mouse_move(target, MouseButton::Left, Modifiers::none());

        // The preview follows the cursor on a single line instead of sitting at the grab offset.
        let badge = cx
            .debug_bounds("drag-badge")
            .expect("drag preview is rendered");
        let dx = f32::from(badge.origin.x) - f32::from(target.x);
        let dy = f32::from(badge.origin.y) - f32::from(target.y);
        assert!(
            (dx - 12.).abs() < 1. && (dy - 12.).abs() < 1.,
            "badge at {badge:?}"
        );
        // A long title is truncated at the max width rather than collapsing or overflowing.
        assert!(
            (f32::from(badge.size.width) - 224.).abs() < 1.,
            "badge at {badge:?}"
        );
        assert!(f32::from(badge.size.height) < 40., "badge at {badge:?}");

        cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        let boards = engine.list_pinboards().unwrap();
        assert_eq!(boards.len(), 1);
        assert_eq!(boards[0].item_count, 1);
    }

    #[gpui_kit::test]
    fn renders_drawer_and_settings_headlessly(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();
        engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("https://gpui-kit.com".to_owned()),
                ..Default::default()
            })
            .unwrap();
        engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("#2563EB".to_owned()),
                ..Default::default()
            })
            .unwrap();
        engine.create_pinboard("Work", Some("#2563EB")).unwrap();

        let platform = Arc::new(PlatformService::new());
        let store = cx.new(|_| AppStore::new(engine, platform));

        let drawer_store = store.clone();
        let (_drawer_win, _drawer_view) = cx.add_window_view(move |window, cx| {
            let callbacks = DrawerCallbacks {
                on_open_settings: Rc::new(|_, _, _| {}),
                on_close_drawer: Rc::new(|_, _, _| {}),
            };
            DrawerView::new(drawer_store, callbacks, window, cx)
        });
        cx.run_until_parked();

        cx.read(|cx| {
            assert_eq!(store.read(cx).clips().len(), 2);
            assert_eq!(store.read(cx).pinboards().len(), 1);
        });

        let settings_store = store.clone();
        let (_settings_win, _settings_view) =
            cx.add_window_view(move |window, cx| SettingsView::new(settings_store, window, cx));
        cx.run_until_parked();

        cx.update(|cx| {
            store.update(cx, |s, cx| s.set_settings_tab(SettingsTab::Sync, cx));
        });
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(store.read(cx).active_settings_tab(), SettingsTab::Sync);
        });
    }

    #[gpui_kit::test]
    fn context_menu_anchors_near_click_and_closes_on_outside_click(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();
        let clip1 = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("first clip card".to_owned()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let clip2 = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("second clip card".to_owned()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        let board = engine.create_pinboard("Work", Some("#2563EB")).unwrap();

        let platform = Arc::new(PlatformService::new());
        let store = cx.new(|_| AppStore::new(Arc::clone(&engine), platform));
        let (_view, cx) = cx.add_window_view(move |window, cx| {
            let callbacks = DrawerCallbacks {
                on_open_settings: Rc::new(|_, _, _| {}),
                on_close_drawer: Rc::new(|_, _, _| {}),
            };
            DrawerView::new(store, callbacks, window, cx)
        });
        cx.run_until_parked();

        let sel1: &'static str = Box::leak(format!("clip-card-{}", clip1.id).into_boxed_str());
        let sel2: &'static str = Box::leak(format!("clip-card-{}", clip2.id).into_boxed_str());
        let tab_sel: &'static str = Box::leak(format!("tab-board-{}", board.id).into_boxed_str());

        let bounds1 = cx.debug_bounds(sel1).expect("card 1 rendered");
        let bounds2 = cx.debug_bounds(sel2).expect("card 2 rendered");
        let tab_bounds = cx.debug_bounds(tab_sel).expect("board tab rendered");

        // Right-click card 2 (leftmost / newest) and verify context menu anchors near card 2.
        cx.simulate_mouse_down(bounds2.center(), MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        let menu2 = cx
            .debug_bounds("context-menu")
            .expect("clip 2 context menu rendered");

        // Right-click card 1 (to the right of card 2) and verify context menu moves with the click.
        cx.simulate_mouse_down(bounds1.center(), MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        let menu1 = cx
            .debug_bounds("context-menu")
            .expect("clip 1 context menu rendered");
        assert!(
            (f32::from(menu1.origin.x) - f32::from(menu2.origin.x)).abs() > 40.,
            "context menu should track click position: menu1={menu1:?}, menu2={menu2:?}"
        );

        // Left-click well outside the menu dismisses it.
        cx.simulate_mouse_down(point(px(4.), px(4.)), MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("context-menu").is_none(),
            "outside left-click should close context menu"
        );

        // Right-click pinboard tab opens board context menu near the tab.
        cx.simulate_mouse_down(tab_bounds.center(), MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        let tab_menu = cx
            .debug_bounds("context-menu")
            .expect("board context menu rendered");
        assert!(
            (f32::from(tab_menu.origin.x) - f32::from(tab_bounds.center().x)).abs() < 200.,
            "board menu should open near tab: menu={tab_menu:?}, tab={tab_bounds:?}"
        );
    }

    #[gpui_kit::test]
    fn escape_priority_chain_and_drawer_shortcuts(cx: &mut TestAppContext) {
        use std::sync::atomic::{AtomicUsize, Ordering};

        cx.update(gpui_kit::init);
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();
        let clip_a = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("alpha entry".to_owned()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let _clip_b = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("beta entry".to_owned()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let clip_c = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("gamma entry".to_owned()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        let board = engine.create_pinboard("Snippets", Some("#059669")).unwrap();

        let close_count = Arc::new(AtomicUsize::new(0));
        let close_counter = Arc::clone(&close_count);

        let platform = Arc::new(PlatformService::new());
        let store = cx.new(|_| AppStore::new(Arc::clone(&engine), platform));
        let store_view = store.clone();
        let (_view, cx) = cx.add_window_view(move |window, cx| {
            let callbacks = DrawerCallbacks {
                on_open_settings: Rc::new(|_, _, _| {}),
                on_close_drawer: Rc::new(move |_, _, _| {
                    close_counter.fetch_add(1, Ordering::SeqCst);
                }),
            };
            DrawerView::new(store_view, callbacks, window, cx)
        });
        cx.run_until_parked();

        // End / Home jump to last / first clip.
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        cx.read(|cx| assert_eq!(store.read(cx).selected_index(), 2));
        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        cx.read(|cx| assert_eq!(store.read(cx).selected_index(), 0));

        // Cmd/Ctrl+] and Cmd/Ctrl+[ cycle pinboard tabs.
        let cycle_next = if cfg!(target_os = "macos") {
            "cmd-]"
        } else {
            "ctrl-]"
        };
        let cycle_prev = if cfg!(target_os = "macos") {
            "cmd-["
        } else {
            "ctrl-["
        };
        cx.simulate_keystrokes(cycle_next);
        cx.run_until_parked();
        cx.read(|cx| assert_eq!(store.read(cx).active_pinboard_id(), board.id.as_str()));
        cx.simulate_keystrokes(cycle_prev);
        cx.run_until_parked();
        cx.read(|cx| assert_eq!(store.read(cx).active_pinboard_id(), "all"));

        // 1. Escape closes open context menu first (does not close drawer).
        let sel_c: &'static str = Box::leak(format!("clip-card-{}", clip_c.id).into_boxed_str());
        let bounds_c = cx.debug_bounds(sel_c).expect("newest clip card rendered");
        cx.simulate_mouse_down(bounds_c.center(), MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("context-menu").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("context-menu").is_none());
        assert_eq!(close_count.load(Ordering::SeqCst), 0);

        // 2. Escape closes QuickPreview (does not close drawer).
        cx.simulate_keystrokes("space");
        cx.run_until_parked();
        cx.read(|cx| assert!(store.read(cx).is_preview_open()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.read(|cx| assert!(!store.read(cx).is_preview_open()));
        assert_eq!(close_count.load(Ordering::SeqCst), 0);

        // 3. Escape cancels inline rename (even while rename Input holds focus) and keeps drawer alive.
        cx.simulate_keystrokes("f2");
        cx.run_until_parked();
        cx.read(|cx| assert!(store.read(cx).is_editing_clip()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.read(|cx| assert!(!store.read(cx).is_editing_clip()));
        assert_eq!(close_count.load(Ordering::SeqCst), 0);

        // 4. With no overlay open, Escape closes the drawer.
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(close_count.load(Ordering::SeqCst), 1);

        let _ = clip_a;
    }

    #[gpui_kit::test]
    fn type_to_search_and_pagination_beyond_100(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();
        for i in 0..115 {
            engine
                .ingest_snapshot(ClipboardSnapshot {
                    plain_text: Some(format!("history clip item {i:03}")),
                    ..Default::default()
                })
                .unwrap();
        }
        engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("zebra_unique_token".to_owned()),
                ..Default::default()
            })
            .unwrap();

        let platform = Arc::new(PlatformService::new());
        let store = cx.new(|_| AppStore::new(Arc::clone(&engine), platform));
        let store_view = store.clone();
        let (_view, cx) = cx.add_window_view(move |window, cx| {
            let callbacks = DrawerCallbacks {
                on_open_settings: Rc::new(|_, _, _| {}),
                on_close_drawer: Rc::new(|_, _, _| {}),
            };
            DrawerView::new(store_view, callbacks, window, cx)
        });
        cx.run_until_parked();

        // Initial page loads 100 of 116 clips, then load_more_clips fetches the remaining 16.
        cx.read(|cx| {
            assert_eq!(store.read(cx).clips().len(), 100);
            assert_eq!(store.read(cx).total_clips(), 116);
            assert!(store.read(cx).has_more_clips());
        });
        cx.update(|_window, cx| {
            store.update(cx, |s, cx| s.load_more_clips(cx));
        });
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(store.read(cx).clips().len(), 116);
            assert!(!store.read(cx).has_more_clips());
        });

        // Type-to-search immediately focuses search input and filters clips.
        cx.simulate_keystrokes("z e b");
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(store.read(cx).search_query(), "zeb");
            assert_eq!(store.read(cx).clips().len(), 1);
            assert_eq!(
                store.read(cx).clips()[0].plain_text.as_deref(),
                Some("zebra_unique_token")
            );
        });
    }

    #[gpui_kit::test]
    fn double_click_paste_removes_drawer_window_and_reopen_stays_open(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();
        let mut settings = engine.get_settings().unwrap();
        settings.direct_paste = false;
        engine.save_settings(&settings).unwrap();

        let clip = engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("double click paste clip".to_owned()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();

        let platform = Arc::new(PlatformService::new());
        let store = cx.new(|_| AppStore::new(Arc::clone(&engine), platform));
        let coordinator = WindowCoordinator::new(store.clone());

        // 1. Open drawer #1 via WindowCoordinator.
        cx.update(|cx| coordinator.open_drawer(None, cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        cx.read(|cx| assert!(store.read(cx).is_drawer_open()));

        // 2. Double-click the clip card to trigger paste_and_close from inside the window callback.
        let win1 = cx.windows()[0];
        let mut vcx1 = VisualTestContext::from_window(win1, cx);
        let sel: &'static str = Box::leak(format!("clip-card-{}", clip.id).into_boxed_str());
        let card = vcx1.debug_bounds(sel).expect("clip card rendered");
        vcx1.simulate_click(card.center(), Modifiers::none());
        vcx1.simulate_click(card.center(), Modifiers::none());
        cx.run_until_parked();

        // Drawer #1 must be genuinely removed from GPUI (no hidden zombie window leaked).
        assert_eq!(
            cx.windows().len(),
            0,
            "closing drawer from double-click callback must remove the GPUI window"
        );
        cx.read(|cx| assert!(!store.read(cx).is_drawer_open()));

        // 3. Re-open drawer #2 and simulate a transient activation bounce within the grace period.
        cx.update(|cx| coordinator.open_drawer(None, cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        cx.read(|cx| assert!(store.read(cx).is_drawer_open()));

        let win2 = cx.windows()[0];
        let mut vcx2 = VisualTestContext::from_window(win2, cx);
        vcx2.update(|w, _| w.activate_window());
        cx.run_until_parked();
        vcx2.deactivate_window();
        cx.run_until_parked();

        assert_eq!(
            cx.windows().len(),
            1,
            "transient activation bounce during startup grace period must not close reopened drawer"
        );
        cx.read(|cx| assert!(store.read(cx).is_drawer_open()));

        // 4. After the grace period expires, a real blur cleanly closes and destroys drawer #2.
        vcx2.update(|w, _| w.activate_window());
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(240));
        vcx2.deactivate_window();
        cx.run_until_parked();

        assert_eq!(
            cx.windows().len(),
            0,
            "real blur after grace period must close and remove the drawer window"
        );
        cx.read(|cx| assert!(!store.read(cx).is_drawer_open()));
    }

    #[gpui_kit::test]
    fn card_strip_scrolls_with_vertical_wheel_and_shows_horizontal_scrollbar(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();
        for i in 0..20 {
            engine
                .ingest_snapshot(ClipboardSnapshot {
                    plain_text: Some(format!("scrollable clip card {i:02}")),
                    ..Default::default()
                })
                .unwrap();
        }

        let platform = Arc::new(PlatformService::new());
        let store = cx.new(|_| AppStore::new(Arc::clone(&engine), platform));
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let callbacks = DrawerCallbacks {
                on_open_settings: Rc::new(|_, _, _| {}),
                on_close_drawer: Rc::new(|_, _, _| {}),
            };
            DrawerView::new(store, callbacks, window, cx)
        });
        cx.run_until_parked();

        let strip = cx
            .debug_bounds("card-strip-container")
            .expect("card strip container rendered");
        let scrollbar = cx
            .debug_bounds("card-strip-scrollbar")
            .expect("horizontal scrollbar overlay rendered");
        assert!(f32::from(scrollbar.size.width) > 0.);
        assert_eq!(
            view.read_with(cx, |v, _| f32::from(v.scroll_offset().x)),
            0.0
        );

        // 1. Plain Windows mouse wheel (vertical Lines delta) scrolls the strip horizontally.
        cx.simulate_event(ScrollEvent {
            position: strip.center(),
            delta: ScrollDelta::Lines(point(0., -3.)),
            ..Default::default()
        });
        cx.run_until_parked();
        let after_wheel = view.read_with(cx, |v, _| f32::from(v.scroll_offset().x));
        assert!(
            after_wheel < -10.0,
            "vertical mouse wheel should scroll card strip right (negative x), got {after_wheel}"
        );

        // 2. Vertical-dominant precision touchpad Pixels delta continues scrolling horizontally.
        cx.simulate_event(ScrollEvent {
            position: strip.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
            ..Default::default()
        });
        cx.run_until_parked();
        let after_touchpad = view.read_with(cx, |v, _| f32::from(v.scroll_offset().x));
        assert!(
            after_touchpad < after_wheel - 50.0,
            "vertical touchpad swipe should advance horizontal scroll: before={after_wheel}, after={after_touchpad}"
        );

        // 3. Scrolling upward moves back toward the start (x = 0).
        cx.simulate_event(ScrollEvent {
            position: strip.center(),
            delta: ScrollDelta::Lines(point(0., 30.)),
            ..Default::default()
        });
        cx.run_until_parked();
        let back_to_start = view.read_with(cx, |v, _| f32::from(v.scroll_offset().x));
        assert!(
            back_to_start.abs() < 1.0,
            "scrolling back up should clamp at x=0, got {back_to_start}"
        );
    }

    #[test]
    fn windows_app_icon_ico_is_valid_multi_size() {
        let ico_bytes: &[u8] = include_bytes!("../../../assets/icon.ico");
        assert!(ico_bytes.len() > 6 + 16 * 4, "icon.ico too small");
        assert_eq!(u16::from_le_bytes([ico_bytes[0], ico_bytes[1]]), 0);
        assert_eq!(u16::from_le_bytes([ico_bytes[2], ico_bytes[3]]), 1);
        let count = u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]) as usize;
        assert!(count >= 4, "expected multi-resolution ICO, got {count}");

        let mut widths = Vec::with_capacity(count);
        for i in 0..count {
            let off = 6 + i * 16;
            let w = if ico_bytes[off] == 0 {
                256u32
            } else {
                u32::from(ico_bytes[off])
            };
            let size = u32::from_le_bytes([
                ico_bytes[off + 8],
                ico_bytes[off + 9],
                ico_bytes[off + 10],
                ico_bytes[off + 11],
            ]) as usize;
            let data_off = u32::from_le_bytes([
                ico_bytes[off + 12],
                ico_bytes[off + 13],
                ico_bytes[off + 14],
                ico_bytes[off + 15],
            ]) as usize;
            assert!(size > 0);
            assert!(data_off + size <= ico_bytes.len());
            widths.push(w);
        }
        for required in [16, 32, 48, 256] {
            assert!(
                widths.contains(&required),
                "icon.ico missing {required}px frame: {widths:?}"
            );
        }
    }
}
