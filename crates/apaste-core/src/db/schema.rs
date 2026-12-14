use super::Database;
use crate::error::Result;
use crate::model::now_ms;
use crate::privacy::DEFAULT_IGNORED_APPS;
use rusqlite::{OptionalExtension, params};

impl Database {
    pub(super) fn run_migrations(&mut self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at INTEGER NOT NULL
            );",
        )?;

        let current_version: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |r| r.get(0),
        )?;

        if current_version < 1 {
            self.apply_v1()?;
        }
        if current_version < 2 {
            self.apply_v2()?;
        }
        if current_version < 3 {
            self.apply_v3()?;
        }
        if current_version < 4 {
            self.apply_v4()?;
        }
        self.ensure_narrow_fts_update_trigger()?;
        Ok(())
    }

    /// Narrow the FTS update trigger to content columns so high-frequency metadata updates
    /// (`mark_used`, `toggle_pin`, `captured_at`) do not rebuild FTS5 trigrams.
    fn ensure_narrow_fts_update_trigger(&mut self) -> Result<()> {
        self.conn.execute_batch(
            "DROP TRIGGER IF EXISTS clip_items_au;
             CREATE TRIGGER clip_items_au
             AFTER UPDATE OF title, custom_title, plain_text, source_app_name, metadata_json
             ON clip_items BEGIN
                 INSERT INTO clip_items_fts(clip_items_fts, rowid, title, plain_text, source_app_name, metadata_json)
                 VALUES ('delete', old.rowid, old.title, old.plain_text, old.source_app_name, old.metadata_json);
                 INSERT INTO clip_items_fts(rowid, title, plain_text, source_app_name, metadata_json)
                 VALUES (new.rowid, new.title, new.plain_text, new.source_app_name, new.metadata_json);
             END;",
        )?;
        Ok(())
    }

    fn apply_v1(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS clip_items (
                id TEXT PRIMARY KEY,
                content_hash TEXT NOT NULL,
                item_type TEXT NOT NULL,
                title TEXT NOT NULL,
                plain_text TEXT,
                rich_content TEXT,
                blob_path TEXT,
                thumb_path TEXT,
                metadata_json TEXT NOT NULL,
                source_app_id TEXT,
                source_app_name TEXT,
                source_app_icon TEXT,
                source_accent TEXT,
                is_pinned INTEGER NOT NULL DEFAULT 0,
                use_count INTEGER NOT NULL DEFAULT 1,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                last_used_at INTEGER,
                deleted_at INTEGER
            );
            CREATE INDEX IF NOT EXISTS idx_clip_items_updated_at ON clip_items(updated_at DESC);
            CREATE INDEX IF NOT EXISTS idx_clip_items_content_hash ON clip_items(content_hash);
            CREATE INDEX IF NOT EXISTS idx_clip_items_item_type ON clip_items(item_type);

            CREATE VIRTUAL TABLE IF NOT EXISTS clip_items_fts USING fts5(
                title, plain_text, source_app_name, metadata_json,
                content='clip_items', content_rowid='rowid', tokenize='trigram'
            );

            CREATE TRIGGER IF NOT EXISTS clip_items_ai AFTER INSERT ON clip_items BEGIN
                INSERT INTO clip_items_fts(rowid, title, plain_text, source_app_name, metadata_json)
                VALUES (new.rowid, new.title, new.plain_text, new.source_app_name, new.metadata_json);
            END;

            CREATE TRIGGER IF NOT EXISTS clip_items_ad AFTER DELETE ON clip_items BEGIN
                INSERT INTO clip_items_fts(clip_items_fts, rowid, title, plain_text, source_app_name, metadata_json)
                VALUES ('delete', old.rowid, old.title, old.plain_text, old.source_app_name, old.metadata_json);
            END;

            CREATE TRIGGER IF NOT EXISTS clip_items_au AFTER UPDATE ON clip_items BEGIN
                INSERT INTO clip_items_fts(clip_items_fts, rowid, title, plain_text, source_app_name, metadata_json)
                VALUES ('delete', old.rowid, old.title, old.plain_text, old.source_app_name, old.metadata_json);
                INSERT INTO clip_items_fts(rowid, title, plain_text, source_app_name, metadata_json)
                VALUES (new.rowid, new.title, new.plain_text, new.source_app_name, new.metadata_json);
            END;

            CREATE TABLE IF NOT EXISTS pinboards (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                color TEXT NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS pinboard_items (
                pinboard_id TEXT NOT NULL REFERENCES pinboards(id) ON DELETE CASCADE,
                clip_id TEXT NOT NULL REFERENCES clip_items(id) ON DELETE CASCADE,
                sort_order INTEGER NOT NULL DEFAULT 0,
                pinned_at INTEGER NOT NULL,
                PRIMARY KEY (pinboard_id, clip_id)
            );
            CREATE INDEX IF NOT EXISTS idx_pinboard_items_clip_id ON pinboard_items(clip_id);

            CREATE TABLE IF NOT EXISTS ignored_apps (
                app_id TEXT PRIMARY KEY,
                app_name TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );",
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (1, ?1)",
            params![now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn apply_v2(&mut self) -> Result<()> {
        let has_updated = self.table_has_column("pinboards", "updated_at")?;
        let has_deleted = self.table_has_column("pinboards", "deleted_at")?;

        let tx = self.conn.transaction()?;
        if !has_updated {
            tx.execute_batch(
                "ALTER TABLE pinboards ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;
                 UPDATE pinboards SET updated_at = created_at WHERE updated_at = 0;",
            )?;
        }
        if !has_deleted {
            tx.execute_batch("ALTER TABLE pinboards ADD COLUMN deleted_at INTEGER;")?;
        }
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_pinboards_updated_at ON pinboards(updated_at DESC);
             CREATE TABLE IF NOT EXISTS sync_meta (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS sync_uploaded_blobs (
                 content_hash TEXT PRIMARY KEY,
                 uploaded_at INTEGER NOT NULL
             );",
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (2, ?1)",
            params![now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn apply_v3(&mut self) -> Result<()> {
        let has_custom_title = self.table_has_column("clip_items", "custom_title")?;
        let has_captured_at = self.table_has_column("clip_items", "captured_at")?;

        let tx = self.conn.transaction()?;
        if !has_custom_title {
            tx.execute_batch("ALTER TABLE clip_items ADD COLUMN custom_title TEXT;")?;
        }
        if !has_captured_at {
            tx.execute_batch(
                "ALTER TABLE clip_items ADD COLUMN captured_at INTEGER NOT NULL DEFAULT 0;
                 UPDATE clip_items SET captured_at = updated_at WHERE captured_at = 0;",
            )?;
        }
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_clip_items_captured_at ON clip_items(captured_at DESC);",
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (3, ?1)",
            params![now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn apply_v4(&mut self) -> Result<()> {
        let has_is_masked = self.table_has_column("clip_items", "is_masked")?;

        let tx = self.conn.transaction()?;
        if !has_is_masked {
            tx.execute_batch(
                "ALTER TABLE clip_items ADD COLUMN is_masked INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (4, ?1)",
            params![now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn table_has_column(&self, table: &str, col: &str) -> Result<bool> {
        let sql = format!("PRAGMA table_info({table})");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        for name in rows {
            if name?.eq_ignore_ascii_case(col) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn seed_defaults(&mut self) -> Result<()> {
        let seeded: Option<String> = self
            .conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = '_seeded_ignored_apps'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if seeded.is_some() {
            return Ok(());
        }
        let ts = now_ms();
        let tx = self.conn.transaction()?;
        for (app_id, app_name) in DEFAULT_IGNORED_APPS {
            tx.execute(
                "INSERT OR IGNORE INTO ignored_apps(app_id, app_name, created_at)
                 VALUES (?1, ?2, ?3)",
                params![app_id, app_name, ts],
            )?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO app_settings(key, value_json, updated_at)
             VALUES ('_seeded_ignored_apps', 'true', ?1)",
            params![ts],
        )?;
        tx.commit()?;
        Ok(())
    }
}
