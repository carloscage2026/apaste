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
    use gpui_kit::{AppContext as _, TestAppContext};
    use std::rc::Rc;
    use std::sync::Arc;
    use tempfile::TempDir;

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
