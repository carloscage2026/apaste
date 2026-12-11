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
    use apaste_core::CoreEngine;
    use apaste_core::model::ClipboardSnapshot;
    use apaste_platform::PlatformService;
    use gpui_kit::{AppContext as _, Modifiers, MouseButton, TestAppContext, point, px};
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
        cx.update(|cx| gpui_kit::init(cx));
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
}
