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

const AUTO_SYNC_IDLE_POLL_SECS: u64 = 60;
const INITIAL_UPDATE_CHECK_DELAY: Duration = Duration::from_secs(30);
const PERIODIC_UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

struct BootstrapContext {
    _instance_guard: InstanceGuard,
    engine: Arc<CoreEngine>,
    platform: Arc<PlatformService>,
}

fn init_tracing() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
}

fn detect_and_set_locale() {
    let locale = sys_locale::get_locale().unwrap_or_else(|| "en".to_owned());
    if locale.to_ascii_lowercase().starts_with("zh") {
        rust_i18n::set_locale("zh-CN");
    } else {
        rust_i18n::set_locale("en");
    }
}

fn bootstrap() -> Option<BootstrapContext> {
    init_tracing();
    detect_and_set_locale();

    let instance_guard = match InstanceGuard::try_acquire() {
        Some(guard) => guard,
        None => {
            tracing::info!("another aPaste instance is already running; exiting");
            return None;
        }
    };

    let engine = match CoreEngine::open(None) {
        Ok(e) => e,
        Err(err) => {
            tracing::error!("failed to initialize aPaste CoreEngine: {err}");
            return None;
        }
    };
    let platform = Arc::new(PlatformService::new());

    tracing::info!("aPaste v{} starting", env!("CARGO_PKG_VERSION"));
    cleanup_previous_update_artifacts(&engine);
    start_clipboard_ingestion(&engine, &platform);

    Some(BootstrapContext {
        _instance_guard: instance_guard,
        engine,
        platform,
    })
}

/// Clear what a previous update left behind: the replaced executable beside this one and
/// downloads of versions that are no longer newer than this one. Runs after the single-instance
/// lock is held so a second launch cannot delete a running update.
fn cleanup_previous_update_artifacts(engine: &CoreEngine) {
    if let Ok(exe) = std::env::current_exe() {
        updater::install::cleanup_leftovers(&exe);
    }
    updater::install::prune_update_downloads(
        &engine.data_dir().join("updates"),
        &updater::effective_current_version(env!("CARGO_PKG_VERSION")),
    );
}

/// Start OS clipboard watcher feeding directly into `CoreEngine` off the UI thread.
fn start_clipboard_ingestion(engine: &Arc<CoreEngine>, platform: &PlatformService) {
    let engine_for_watcher = Arc::clone(engine);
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
}

fn start_auto_sync_scheduler(store: Entity<AppStore>, cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let interval_mins = cx.update(|cx| {
                let cfg = store.read(cx).s3_config();
                if cfg.enabled {
                    cfg.auto_sync_interval_mins
                } else {
                    0
                }
            });
            let wait_secs = if interval_mins > 0 {
                u64::from(interval_mins) * 60
            } else {
                AUTO_SYNC_IDLE_POLL_SECS
            };
            cx.background_executor()
                .timer(Duration::from_secs(wait_secs))
                .await;
            if interval_mins > 0 {
                cx.update(|cx| {
                    store.update(cx, |s, cx| s.trigger_sync_now(cx));
                });
            }
        }
    })
    .detach();
}

/// Keep the app up to date: look shortly after launch, then every few hours. Builds that cannot
/// replace themselves, such as ones run from `target/`, never ask.
fn start_update_check_scheduler(store: Entity<AppStore>, cx: &mut App) {
    if !updater::self_update_supported() {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(INITIAL_UPDATE_CHECK_DELAY)
            .await;
        loop {
            cx.update(|cx| {
                store.update(cx, |s, cx| s.check_updates_in_background(cx));
            });
            cx.background_executor()
                .timer(PERIODIC_UPDATE_CHECK_INTERVAL)
                .await;
        }
    })
    .detach();
}

/// Install a downloaded update as the app quits, whether from the tray menu or at sign-out.
/// Quitting allows only a moment, and this is just two file renames.
fn register_quit_update_hook(store: Entity<AppStore>, cx: &mut App) {
    cx.on_app_quit(move |cx| {
        store.update(cx, |s, _| s.apply_pending_update_on_quit());
        async {}
    })
    .detach();
}

/// Initialize the runtime and launch the tray-resident GPUI application.
pub fn run() {
    let Some(ctx) = bootstrap() else {
        return;
    };
    let BootstrapContext {
        _instance_guard,
        engine,
        platform,
    } = ctx;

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

            start_auto_sync_scheduler(store.clone(), cx);
            start_update_check_scheduler(store.clone(), cx);
            register_quit_update_hook(store, cx);

            // Open drawer once on initial launch so the user gets immediate visual feedback.
            coordinator.open_drawer(None, cx);
        });
}
