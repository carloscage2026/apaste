use super::Database;
use crate::error::{CoreError, Result};
use crate::model::{AppSettings, IgnoredApp, S3Config, now_ms};
use rusqlite::{OptionalExtension, params};

impl Database {
    // --- Ignored Apps ---

    pub fn list_ignored_apps(&self) -> Result<Vec<IgnoredApp>> {
        let mut stmt = self.conn.prepare(
            "SELECT app_id, app_name, created_at FROM ignored_apps ORDER BY created_at ASC",
        )?;
        let apps = stmt
            .query_map([], |r| {
                Ok(IgnoredApp {
                    app_id: r.get(0)?,
                    app_name: r.get(1)?,
                    created_at: r.get(2)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(apps)
    }

    pub fn add_ignored_app(&mut self, app_id: &str, app_name: &str) -> Result<IgnoredApp> {
        let id = app_id.trim();
        if id.is_empty() {
            return Err(CoreError::InvalidArgument(
                "app_id cannot be empty".to_owned(),
            ));
        }
        let name = if app_name.trim().is_empty() {
            id
        } else {
            app_name.trim()
        };
        let ts = now_ms();
        self.conn.execute(
            "INSERT OR REPLACE INTO ignored_apps(app_id, app_name, created_at)
             VALUES (?1, ?2, ?3)",
            params![id, name, ts],
        )?;
        Ok(IgnoredApp {
            app_id: id.to_owned(),
            app_name: name.to_owned(),
            created_at: ts,
        })
    }

    pub fn remove_ignored_app(&mut self, app_id: &str) -> Result<bool> {
        let n = self.conn.execute(
            "DELETE FROM ignored_apps WHERE app_id = ?1",
            params![app_id],
        )?;
        Ok(n > 0)
    }

    // --- App Settings & S3 Config ---

    fn get_app_setting_json(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    fn set_app_setting_json(&mut self, key: &str, value_json: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO app_settings(key, value_json, updated_at)
             VALUES (?1, ?2, ?3)",
            params![key, value_json, now_ms()],
        )?;
        Ok(())
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        match self.get_app_setting_json("app_settings")? {
            Some(raw) => Ok(serde_json::from_str::<AppSettings>(&raw)?.normalized()),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&mut self, settings: &AppSettings) -> Result<AppSettings> {
        let normalized = settings.clone().normalized();
        let json = serde_json::to_string(&normalized)?;
        self.set_app_setting_json("app_settings", &json)?;
        Ok(normalized)
    }

    pub fn get_s3_config(&self) -> Result<S3Config> {
        match self.get_app_setting_json("s3_config")? {
            Some(raw) => Ok(serde_json::from_str::<S3Config>(&raw)?),
            None => Ok(S3Config::default()),
        }
    }

    pub fn save_s3_config(&mut self, config: &S3Config) -> Result<()> {
        let mut sanitized = config.clone();
        sanitized.has_secret_key = false;
        sanitized.has_passphrase = false;
        let json = serde_json::to_string(&sanitized)?;
        self.set_app_setting_json("s3_config", &json)
    }
}
