use super::AppStore;
use apaste_core::error::CoreError;
use apaste_core::updater::install::{apply_staged, can_replace_exe, stage_update};
use apaste_core::updater::{
    UpdateCheckResult, check_for_update, current_platform_key, download_update_asset,
    effective_current_version, self_update_supported, update_archive_name,
};
use gpui_kit::Context;
use rust_i18n::t;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const DOWNLOAD_PROGRESS_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Update download/install lifecycle state.
#[derive(Debug, Clone, Default)]
pub struct UpdaterState {
    pub status: UpdateStatus,
    pub available_version: Option<String>,
    pub notes: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
    pub release_page_url: Option<String>,
    pub can_install: bool,
    pub progress: f32,
    /// The new executable, already extracted and waiting to be swapped in.
    pub staged_exe: Option<PathBuf>,
    /// The user chose to install the staged update when the app quits.
    pub install_on_quit: bool,
    pub error: Option<String>,
    check_in_flight: bool,
}

impl UpdaterState {
    pub(super) fn should_skip_check(&self) -> bool {
        self.check_in_flight
            || matches!(
                self.status,
                UpdateStatus::Checking | UpdateStatus::Downloading | UpdateStatus::Ready
            )
    }

    pub(super) fn apply_available(&mut self, result: UpdateCheckResult, replaceable: bool) {
        self.status = UpdateStatus::Available;
        self.available_version = result.available_version;
        self.notes = result.notes;
        self.download_url = result.download_url;
        self.sha256 = result.sha256;
        self.size = result.size;
        self.release_page_url = Some(result.release_page_url);
        self.can_install = result.can_install && replaceable;
    }

    pub(super) fn mark_up_to_date(&mut self) {
        self.status = UpdateStatus::UpToDate;
        self.available_version = None;
    }

    pub(super) fn mark_error(&mut self, err: String) {
        self.status = UpdateStatus::Error;
        self.error = Some(err);
    }

    pub(super) fn reset_after_install(&mut self) {
        self.staged_exe = None;
        self.install_on_quit = false;
        self.status = UpdateStatus::Idle;
        self.available_version = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Ready,
    Error,
}

impl AppStore {
    /// Check now, on the user's request. Errors are shown in the Updates tab.
    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.run_update_check(false, cx);
    }

    /// Check from the periodic timer, or when auto-update is switched on. Does nothing unless
    /// auto-update is enabled and this build can replace itself. A failed check is only logged,
    /// since nobody asked for it and there is nobody to show the error to.
    pub fn check_updates_in_background(&mut self, cx: &mut Context<Self>) {
        if self.settings.auto_update && self_update_supported() {
            self.run_update_check(true, cx);
        }
    }

    fn run_update_check(&mut self, background: bool, cx: &mut Context<Self>) {
        // An update that is already downloaded is not replaced by another check.
        if self.updater.should_skip_check() {
            return;
        }
        self.updater.check_in_flight = true;
        if !background {
            self.updater.status = UpdateStatus::Checking;
            self.updater.error = None;
            cx.notify();
        }

        let current_ver = effective_current_version(env!("CARGO_PKG_VERSION"));
        let channel = self.settings.update_channel_pref();
        let exe_path = self.exe_path.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let result = check_for_update(&current_ver, channel)?;
                    // Installing needs a writable install folder, so find out before offering
                    // a download rather than after it.
                    let replaceable = exe_path.as_deref().is_some_and(can_replace_exe);
                    Ok::<_, CoreError>((result, replaceable))
                })
                .await;
            let _ = this.update(cx, |store, cx| {
                store.updater.check_in_flight = false;
                match res {
                    Ok((result, replaceable)) if result.available_version.is_some() => {
                        store.updater.apply_available(result, replaceable);
                        cx.notify();
                        if store.settings.auto_update && store.updater.can_install {
                            store.start_download(cx);
                        }
                    }
                    Ok(_) => {
                        store.updater.mark_up_to_date();
                        cx.notify();
                    }
                    Err(err) if background => {
                        tracing::warn!("background update check failed: {err}");
                    }
                    Err(err) => {
                        store.updater.mark_error(err.to_string());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Download the update the last check found, on the user's request.
    pub fn download_update(&mut self, cx: &mut Context<Self>) {
        self.start_download(cx);
    }

    /// Download the update, then extract the new executable next to this one so that installing
    /// it is only a rename.
    fn start_download(&mut self, cx: &mut Context<Self>) {
        if self.updater.status == UpdateStatus::Downloading {
            return;
        }
        let (Some(url), Some(sha256), Some(version), Some(exe_path)) = (
            self.updater.download_url.clone(),
            self.updater.sha256.clone(),
            self.updater.available_version.clone(),
            self.exe_path.clone(),
        ) else {
            return;
        };
        let size = self.updater.size;
        let archive = self
            .engine
            .data_dir()
            .join("updates")
            .join(update_archive_name(&version, current_platform_key()));
        self.updater.status = UpdateStatus::Downloading;
        self.updater.progress = 0.0;
        self.updater.error = None;
        cx.notify();

        // The download runs on a worker thread, which reports through this counter in
        // thousandths. A second task copies it into the UI state a few times a second.
        let progress = Arc::new(AtomicU32::new(0));
        self.spawn_download_progress_poller(Arc::clone(&progress), cx);

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    download_update_asset(&url, &sha256, size, &archive, |p| {
                        progress.store((p * 1000.0) as u32, Ordering::Relaxed);
                    })?;
                    stage_update(&archive, &exe_path)
                })
                .await;
            let _ = this.update(cx, |store, cx| match res {
                Ok(staged) => {
                    store.updater.status = UpdateStatus::Ready;
                    store.updater.progress = 1.0;
                    store.updater.staged_exe = Some(staged);
                    let version = store.updater.available_version.clone().unwrap_or_default();
                    store.set_status(t!("status.updateReady", version = version).into_owned(), cx);
                    cx.notify();
                    // Lets an end-to-end test take the "Install & Restart" path without a
                    // mouse. Compiled out of release builds.
                    #[cfg(debug_assertions)]
                    if std::env::var_os("APASTE_E2E_RESTART_AFTER_STAGE").is_some() {
                        store.install_update_and_restart(cx);
                    }
                }
                Err(err) => {
                    tracing::warn!("downloading the update failed: {err}");
                    store.updater.mark_error(err.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn spawn_download_progress_poller(&self, reported: Arc<AtomicU32>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(DOWNLOAD_PROGRESS_POLL_INTERVAL)
                    .await;
                let downloading = this
                    .update(cx, |store, cx| {
                        if store.updater.status != UpdateStatus::Downloading {
                            return false;
                        }
                        store.updater.progress = reported.load(Ordering::Relaxed) as f32 / 1000.0;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !downloading {
                    break;
                }
            }
        })
        .detach();
    }

    /// Swap the downloaded executable in now and restart into it.
    pub fn install_update_and_restart(&mut self, cx: &mut Context<Self>) {
        let (Some(staged), Some(exe)) = (self.updater.staged_exe.clone(), self.exe_path.clone())
        else {
            return;
        };
        match apply_staged(&staged, &exe) {
            Ok(()) => {
                self.updater.reset_after_install();
                // `restart` waits for this process to exit before starting the new executable,
                // which it must: a second instance would hit the single-instance lock and exit.
                cx.set_restart_path(exe);
                cx.restart();
            }
            Err(err) => {
                tracing::error!("installing the update failed: {err}");
                self.updater.mark_error(err.to_string());
                cx.notify();
            }
        }
    }

    /// Install the downloaded update when the app quits, instead of right now.
    pub fn schedule_install_on_quit(&mut self, cx: &mut Context<Self>) {
        if self.updater.staged_exe.is_none() {
            return;
        }
        self.updater.install_on_quit = true;
        self.set_status(t!("status.installOnQuit").into_owned(), cx);
        cx.notify();
    }

    /// Called as the app quits: swap in the downloaded update if the user asked for that or
    /// automatic updates are on. It is two renames, so it fits in the time quitting allows.
    pub fn apply_pending_update_on_quit(&mut self) {
        if !(self.updater.install_on_quit || self.settings.auto_update) {
            return;
        }
        let (Some(staged), Some(exe)) = (self.updater.staged_exe.take(), self.exe_path.clone())
        else {
            return;
        };
        match apply_staged(&staged, &exe) {
            Ok(()) => tracing::info!("installed the downloaded update on quit"),
            Err(err) => tracing::warn!("could not install the update on quit: {err}"),
        }
    }
}
