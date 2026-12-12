use super::AppStore;
use apaste_core::model::S3Config;
use apaste_core::sync::S3SecretUpdate;
use gpui_kit::Context;
use rust_i18n::t;
use std::sync::Arc;
use std::time::Duration;

const SYNC_ON_CAPTURE_DEBOUNCE: Duration = Duration::from_secs(3);

impl AppStore {
    pub(super) fn schedule_sync_on_capture(&mut self, cx: &mut Context<Self>) {
        self.capture_sync_seq = self.capture_sync_seq.wrapping_add(1);
        let seq = self.capture_sync_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SYNC_ON_CAPTURE_DEBOUNCE)
                .await;
            let _ = this.update(cx, |store, cx| {
                if store.capture_sync_seq == seq
                    && store.s3_config.enabled
                    && store.s3_config.sync_on_capture
                {
                    store.trigger_sync_now(cx);
                }
            });
        })
        .detach();
    }

    pub fn save_s3_config(
        &mut self,
        config: S3Config,
        secrets: S3SecretUpdate,
        cx: &mut Context<Self>,
    ) {
        self.spawn_engine_task(
            cx,
            move |engine| engine.save_s3_config(&config, &secrets),
            |store, saved, cx| {
                store.s3_config = saved;
                store.set_status(t!("settings.sync.saveConfig").into_owned(), cx);
            },
        );
    }

    pub fn test_s3_connection(
        &mut self,
        config: S3Config,
        override_secret: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.sync_testing {
            return;
        }
        self.sync_testing = true;
        self.sync_test_result = None;
        cx.notify();

        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(
                    async move { engine.test_s3_connection(&config, override_secret.as_deref()) },
                )
                .await;
            let _ = this.update(cx, |store, cx| {
                store.sync_testing = false;
                store.sync_test_result = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn trigger_sync_now(&mut self, cx: &mut Context<Self>) {
        if self.sync_running || !self.s3_config.enabled {
            return;
        }
        self.sync_running = true;
        self.sync_status.state = "syncing".to_owned();
        cx.notify();

        let engine = Arc::clone(&self.engine);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { engine.sync_now() })
                .await;
            let _ = this.update(cx, |store, cx| {
                store.sync_running = false;
                match res {
                    Ok(status) => {
                        store.sync_status = status;
                        store.refresh_all(cx);
                    }
                    Err(err) => {
                        store.sync_status.state = "error".to_owned();
                        store.sync_status.last_error = Some(err.to_string());
                        store.set_error(err.to_string(), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
