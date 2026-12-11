use crate::classifier::{
    classify_text_and_html, derive_app_accent, derive_default_title, sha256_hex,
};
use crate::error::{CoreError, Result};
use crate::model::{
    AppSettings, ClipItem, ClipMetadata, ClipType, IgnoredApp, Pinboard, QueryParams, QueryResult,
    S3Config, SyncStatus, now_ms,
};
use crate::privacy::DEFAULT_IGNORED_APPS;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;

/// Input payload for upserting a newly captured clip.
#[derive(Debug, Clone)]
pub struct NewClipRecord {
    pub content_hash: String,
    pub item_type: ClipType,
    pub title: String,
    pub plain_text: Option<String>,
    pub rich_content: Option<String>,
    pub blob_path: Option<String>,
    pub thumb_path: Option<String>,
    pub metadata: ClipMetadata,
    pub source_app_id: Option<String>,
    pub source_app_name: Option<String>,
    pub source_app_icon: Option<String>,
    pub source_accent: Option<String>,
    pub is_pinned: bool,
}

/// SQLite + FTS5 persistence store with v1–v3 schema compatibility.
pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let mut db = Self { conn };
        db.run_migrations()?;
        db.seed_defaults()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let mut db = Self { conn };
        db.run_migrations()?;
        db.seed_defaults()?;
        Ok(db)
    }

    fn run_migrations(&mut self) -> Result<()> {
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

    fn seed_defaults(&mut self) -> Result<()> {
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

    /// Upsert a captured clip, deduplicating active rows by `content_hash` while preserving `custom_title`.
    pub fn upsert_clip(&mut self, record: NewClipRecord) -> Result<ClipItem> {
        let ts = now_ms();
        let existing_id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM clip_items
                 WHERE content_hash = ?1 AND deleted_at IS NULL
                 ORDER BY updated_at DESC, rowid DESC
                 LIMIT 1",
                params![record.content_hash],
                |r| r.get(0),
            )
            .optional()?;

        if let Some(id) = existing_id {
            self.conn.execute(
                "UPDATE clip_items
                 SET use_count = use_count + 1,
                     captured_at = ?1,
                     updated_at = MAX(updated_at + 1, ?1),
                     is_pinned = MAX(is_pinned, ?2),
                     source_app_id = COALESCE(?3, source_app_id),
                     source_app_name = COALESCE(?4, source_app_name),
                     source_app_icon = COALESCE(?5, source_app_icon),
                     source_accent = COALESCE(?6, source_accent),
                     blob_path = COALESCE(blob_path, ?7),
                     thumb_path = COALESCE(thumb_path, ?8)
                 WHERE id = ?9",
                params![
                    ts,
                    i64::from(record.is_pinned),
                    record.source_app_id,
                    record.source_app_name,
                    record.source_app_icon,
                    record.source_accent,
                    record.blob_path,
                    record.thumb_path,
                    id,
                ],
            )?;
            self.get_item(&id)?
                .ok_or_else(|| CoreError::NotFound(format!("clip {id}")))
        } else {
            let id = Uuid::now_v7().to_string();
            let metadata_json = serde_json::to_string(&record.metadata)?;
            self.conn.execute(
                "INSERT INTO clip_items (
                    id, content_hash, item_type, title, custom_title, plain_text, rich_content,
                    blob_path, thumb_path, metadata_json, source_app_id, source_app_name,
                    source_app_icon, source_accent, is_pinned, use_count, created_at,
                    captured_at, updated_at, last_used_at, deleted_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, NULL, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11,
                    ?12, ?13, ?14, 1, ?15,
                    ?15, ?15, NULL, NULL
                )",
                params![
                    id,
                    record.content_hash,
                    record.item_type.as_str(),
                    record.title,
                    record.plain_text,
                    record.rich_content,
                    record.blob_path,
                    record.thumb_path,
                    metadata_json,
                    record.source_app_id,
                    record.source_app_name,
                    record.source_app_icon,
                    record.source_accent,
                    i64::from(record.is_pinned),
                    ts,
                ],
            )?;
            self.get_item(&id)?
                .ok_or_else(|| CoreError::NotFound(format!("clip {id}")))
        }
    }

    pub fn get_item(&self, id: &str) -> Result<Option<ClipItem>> {
        let mut item = self
            .conn
            .query_row(
                "SELECT id, content_hash, item_type, title, custom_title, plain_text, rich_content,
                        blob_path, thumb_path, metadata_json, source_app_id, source_app_name,
                        source_app_icon, source_accent, is_pinned, use_count, created_at,
                        captured_at, updated_at, last_used_at, deleted_at
                 FROM clip_items WHERE id = ?1",
                params![id],
                row_to_clip_item,
            )
            .optional()?;
        if let Some(ref mut clip) = item {
            let mut map = self.load_pinboard_ids_for_clips(&[clip.id.as_str()])?;
            clip.pinboard_ids = map.remove(&clip.id).unwrap_or_default();
        }
        Ok(item)
    }

    pub fn get_active_item(&self, id: &str) -> Result<Option<ClipItem>> {
        Ok(self.get_item(id)?.filter(|c| c.deleted_at.is_none()))
    }

    /// Hybrid FTS5 trigram + `<3`-char `instr(lower(...))` search, filtered by type & pinboard.
    pub fn query_items(&self, params_in: &QueryParams) -> Result<QueryResult> {
        let mut conditions = vec!["c.deleted_at IS NULL".to_owned()];
        let mut values: Vec<Value> = Vec::new();

        if let Some(item_type) = params_in.item_type.as_deref().map(str::trim)
            && !item_type.is_empty()
            && !item_type.eq_ignore_ascii_case("all")
        {
            if let Some(parsed) = ClipType::parse_lossy(item_type) {
                conditions.push("c.item_type = ?".to_owned());
                values.push(Value::Text(parsed.as_str().to_owned()));
            } else {
                conditions.push("1 = 0".to_owned());
            }
        }

        if let Some(pinboard_id) = params_in.pinboard_id.as_deref().map(str::trim)
            && !pinboard_id.is_empty()
            && !pinboard_id.eq_ignore_ascii_case("all")
        {
            conditions.push(
                "EXISTS (
                    SELECT 1 FROM pinboard_items pi
                    JOIN pinboards p ON p.id = pi.pinboard_id
                    WHERE pi.clip_id = c.id AND pi.pinboard_id = ? AND p.deleted_at IS NULL
                )"
                .to_owned(),
            );
            values.push(Value::Text(pinboard_id.to_owned()));
        }

        if let Some(search) = params_in.search.as_deref().map(str::trim)
            && !search.is_empty()
        {
            let mut fts_terms = Vec::new();
            let mut short_terms = Vec::new();
            for token in search.split_whitespace() {
                if token.chars().count() >= 3 {
                    let escaped = token.replace('"', "\"\"");
                    fts_terms.push(format!("\"{escaped}\""));
                } else if !token.is_empty() {
                    short_terms.push(token.to_lowercase());
                }
            }

            if !fts_terms.is_empty() {
                // Scope FTS5 search to user-visible text columns so raw JSON keys in
                // `metadata_json` (e.g. `char_count`, `width`) never cause false positives.
                let scoped = fts_terms
                    .iter()
                    .map(|t| format!("{{title plain_text source_app_name}} : {t}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                conditions.push(
                    "c.rowid IN (SELECT rowid FROM clip_items_fts WHERE clip_items_fts MATCH ?)"
                        .to_owned(),
                );
                values.push(Value::Text(scoped));
            }

            for term in short_terms {
                conditions.push(
                    "(instr(lower(coalesce(c.title, '')), ?) > 0
                      OR instr(lower(coalesce(c.custom_title, '')), ?) > 0
                      OR instr(lower(coalesce(c.plain_text, '')), ?) > 0
                      OR instr(lower(coalesce(c.source_app_name, '')), ?) > 0)"
                        .to_owned(),
                );
                for _ in 0..4 {
                    values.push(Value::Text(term.clone()));
                }
            }
        }

        let where_clause = conditions.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM clip_items c WHERE {where_clause}");
        let total: i64 = self
            .conn
            .query_row(&count_sql, params_from_iter(values.iter()), |r| r.get(0))?;

        let limit = params_in.limit.unwrap_or(100).clamp(1, 1000) as i64;
        let offset = params_in.offset.unwrap_or(0) as i64;

        let mut query_values = values;
        query_values.push(Value::Integer(limit));
        query_values.push(Value::Integer(offset));

        let data_sql = format!(
            "SELECT c.id, c.content_hash, c.item_type, c.title, c.custom_title, c.plain_text,
                    c.rich_content, c.blob_path, c.thumb_path, c.metadata_json, c.source_app_id,
                    c.source_app_name, c.source_app_icon, c.source_accent, c.is_pinned,
                    c.use_count, c.created_at, c.captured_at, c.updated_at, c.last_used_at,
                    c.deleted_at
             FROM clip_items c
             WHERE {where_clause}
             ORDER BY c.captured_at DESC, c.rowid DESC
             LIMIT ? OFFSET ?"
        );

        let mut stmt = self.conn.prepare(&data_sql)?;
        let mut items: Vec<ClipItem> = stmt
            .query_map(params_from_iter(query_values.iter()), row_to_clip_item)?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        if !items.is_empty() {
            let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
            let mut pin_map = self.load_pinboard_ids_for_clips(&ids)?;
            for item in &mut items {
                item.pinboard_ids = pin_map.remove(&item.id).unwrap_or_default();
            }
        }

        Ok(QueryResult {
            items,
            total: total.max(0) as u64,
        })
    }

    fn load_pinboard_ids_for_clips(
        &self,
        clip_ids: &[&str],
    ) -> Result<HashMap<String, Vec<String>>> {
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        if clip_ids.is_empty() {
            return Ok(out);
        }
        let placeholders = vec!["?"; clip_ids.len()].join(", ");
        let sql = format!(
            "SELECT pi.clip_id, pi.pinboard_id
             FROM pinboard_items pi
             JOIN pinboards p ON p.id = pi.pinboard_id
             WHERE pi.clip_id IN ({placeholders}) AND p.deleted_at IS NULL
             ORDER BY p.sort_order ASC, pi.pinned_at ASC"
        );
        let values: Vec<Value> = clip_ids
            .iter()
            .map(|id| Value::Text((*id).to_owned()))
            .collect();
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values.iter()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (clip_id, board_id) = row?;
            out.entry(clip_id).or_default().push(board_id);
        }
        Ok(out)
    }

    /// Rename a clip without altering `captured_at` (preserves drawer chronological order).
    pub fn rename_item(&mut self, id: &str, new_title: &str) -> Result<ClipItem> {
        let existing = self
            .get_active_item(id)?
            .ok_or_else(|| CoreError::NotFound(format!("clip {id}")))?;
        let trimmed = new_title.trim();
        let (title, custom_title) = if trimmed.is_empty() {
            let fallback = derive_default_title(
                existing.item_type,
                existing.plain_text.as_deref(),
                &existing.metadata,
            );
            (fallback, None)
        } else {
            let truncated: String = trimmed.chars().take(120).collect();
            (truncated.clone(), Some(truncated))
        };

        let ts = now_ms();
        self.conn.execute(
            "UPDATE clip_items
             SET title = ?1,
                 custom_title = ?2,
                 updated_at = MAX(updated_at + 1, ?3)
             WHERE id = ?4 AND deleted_at IS NULL",
            params![title, custom_title, ts, id],
        )?;
        self.get_item(id)?
            .ok_or_else(|| CoreError::NotFound(format!("clip {id}")))
    }

    /// Update plain text of an existing clip, re-classifying text items while preserving `custom_title`.
    pub fn update_item_text(&mut self, id: &str, plain_text: &str) -> Result<ClipItem> {
        let existing = self
            .get_active_item(id)?
            .ok_or_else(|| CoreError::NotFound(format!("clip {id}")))?;
        let ts = now_ms();
        match existing.item_type {
            ClipType::File | ClipType::Image => {
                let mut metadata = existing.metadata;
                metadata.char_count = Some(plain_text.chars().count() as u64);
                metadata.line_count = Some(plain_text.lines().count().max(1) as u64);
                let metadata_json = serde_json::to_string(&metadata)?;
                let hash = sha256_hex(plain_text.as_bytes());
                self.conn.execute(
                    "UPDATE clip_items
                     SET plain_text = ?1,
                         metadata_json = ?2,
                         content_hash = ?3,
                         updated_at = MAX(updated_at + 1, ?4)
                     WHERE id = ?5 AND deleted_at IS NULL",
                    params![plain_text, metadata_json, hash, ts, id],
                )?;
            }
            _ => {
                let classified =
                    classify_text_and_html(Some(plain_text), None).ok_or_else(|| {
                        CoreError::InvalidArgument("clip text cannot be empty".to_owned())
                    })?;
                let title = existing.custom_title.unwrap_or(classified.title);
                let metadata_json = serde_json::to_string(&classified.metadata)?;
                self.conn.execute(
                    "UPDATE clip_items
                     SET item_type = ?1,
                         title = ?2,
                         plain_text = ?3,
                         rich_content = NULL,
                         metadata_json = ?4,
                         content_hash = ?5,
                         updated_at = MAX(updated_at + 1, ?6)
                     WHERE id = ?7 AND deleted_at IS NULL",
                    params![
                        classified.item_type.as_str(),
                        title,
                        classified.plain_text,
                        metadata_json,
                        classified.content_hash,
                        ts,
                        id
                    ],
                )?;
            }
        }
        self.get_item(id)?
            .ok_or_else(|| CoreError::NotFound(format!("clip {id}")))
    }

    pub fn toggle_pin(&mut self, id: &str) -> Result<ClipItem> {
        let ts = now_ms();
        let changed = self.conn.execute(
            "UPDATE clip_items
             SET is_pinned = CASE WHEN is_pinned = 0 THEN 1 ELSE 0 END,
                 updated_at = MAX(updated_at + 1, ?1)
             WHERE id = ?2 AND deleted_at IS NULL",
            params![ts, id],
        )?;
        if changed == 0 {
            return Err(CoreError::NotFound(format!("clip {id}")));
        }
        self.get_item(id)?
            .ok_or_else(|| CoreError::NotFound(format!("clip {id}")))
    }

    pub fn mark_used(&mut self, id: &str) -> Result<()> {
        let ts = now_ms();
        self.conn.execute(
            "UPDATE clip_items
             SET use_count = use_count + 1,
                 last_used_at = ?1
             WHERE id = ?2 AND deleted_at IS NULL",
            params![ts, id],
        )?;
        Ok(())
    }

    /// Soft-delete a clip so deletion tombstones replicate via S3 sync.
    pub fn delete_item(&mut self, id: &str) -> Result<bool> {
        let ts = now_ms();
        let changed = self.conn.execute(
            "UPDATE clip_items
             SET deleted_at = MAX(updated_at + 1, ?1),
                 updated_at = MAX(updated_at + 1, ?1)
             WHERE id = ?2 AND deleted_at IS NULL",
            params![ts, id],
        )?;
        if changed > 0 {
            self.conn
                .execute("DELETE FROM pinboard_items WHERE clip_id = ?1", params![id])?;
        }
        Ok(changed > 0)
    }

    /// Hard-delete history items; when `keep_pinned` is true, preserves pinned items,
    /// pinboard members, and existing tombstones.
    pub fn clear_history(&mut self, keep_pinned: bool) -> Result<u64> {
        let deleted = if keep_pinned {
            self.conn.execute(
                "DELETE FROM clip_items
                 WHERE deleted_at IS NULL
                   AND is_pinned = 0
                   AND id NOT IN (SELECT clip_id FROM pinboard_items)",
                [],
            )?
        } else {
            self.conn.execute("DELETE FROM clip_items", [])?
        };
        Ok(deleted as u64)
    }

    /// Enforce `retention_days` and `max_items` on unpinned, non-pinboard clips.
    pub fn enforce_retention(&mut self, max_items: u32, retention_days: u32) -> Result<u64> {
        let mut total_deleted = 0u64;
        if retention_days > 0 {
            let cutoff = now_ms() - i64::from(retention_days) * 86_400_000;
            let n = self.conn.execute(
                "DELETE FROM clip_items
                 WHERE deleted_at IS NULL
                   AND is_pinned = 0
                   AND id NOT IN (SELECT clip_id FROM pinboard_items)
                   AND captured_at < ?1",
                params![cutoff],
            )?;
            total_deleted += n as u64;
        }
        if max_items > 0 {
            let n = self.conn.execute(
                "DELETE FROM clip_items
                 WHERE id IN (
                     SELECT id FROM clip_items
                     WHERE deleted_at IS NULL
                       AND is_pinned = 0
                       AND id NOT IN (SELECT clip_id FROM pinboard_items)
                     ORDER BY captured_at DESC, rowid DESC
                     LIMIT -1 OFFSET ?1
                 )",
                params![i64::from(max_items)],
            )?;
            total_deleted += n as u64;
        }
        Ok(total_deleted)
    }

    pub fn active_clip_ids(&self) -> Result<HashSet<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM clip_items WHERE deleted_at IS NULL")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut set = HashSet::new();
        for id in rows {
            set.insert(id?);
        }
        Ok(set)
    }

    pub fn referenced_media_paths(&self) -> Result<HashSet<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT blob_path, thumb_path FROM clip_items WHERE deleted_at IS NULL")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
            ))
        })?;
        let mut set = HashSet::new();
        for row in rows {
            let (blob, thumb) = row?;
            if let Some(b) = blob {
                set.insert(b);
            }
            if let Some(t) = thumb {
                set.insert(t);
            }
        }
        Ok(set)
    }

    // --- Pinboards ---

    pub fn list_pinboards(&self) -> Result<Vec<Pinboard>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.name, p.color, p.sort_order, p.created_at, p.updated_at, p.deleted_at,
                    (SELECT COUNT(*) FROM pinboard_items pi
                     JOIN clip_items c ON c.id = pi.clip_id
                     WHERE pi.pinboard_id = p.id AND c.deleted_at IS NULL) AS item_count
             FROM pinboards p
             WHERE p.deleted_at IS NULL
             ORDER BY p.sort_order ASC, p.created_at ASC",
        )?;
        let boards = stmt
            .query_map([], row_to_pinboard)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(boards)
    }

    pub fn create_pinboard(&mut self, name: &str, color: Option<&str>) -> Result<Pinboard> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidArgument(
                "pinboard name cannot be empty".to_owned(),
            ));
        }
        let color_val = color
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| derive_app_accent(trimmed))
            .to_owned();
        let next_order: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM pinboards WHERE deleted_at IS NULL",
            [],
            |r| r.get(0),
        )?;
        let id = Uuid::now_v7().to_string();
        let ts = now_ms();
        self.conn.execute(
            "INSERT INTO pinboards(id, name, color, sort_order, created_at, updated_at, deleted_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, NULL)",
            params![id, trimmed, color_val, next_order, ts],
        )?;
        Ok(Pinboard {
            id,
            name: trimmed.to_owned(),
            color: color_val,
            sort_order: next_order,
            created_at: ts,
            updated_at: ts,
            deleted_at: None,
            item_count: 0,
        })
    }

    pub fn update_pinboard(
        &mut self,
        id: &str,
        name: Option<&str>,
        color: Option<&str>,
        sort_order: Option<i64>,
    ) -> Result<Pinboard> {
        let existing = self
            .list_pinboards()?
            .into_iter()
            .find(|b| b.id == id)
            .ok_or_else(|| CoreError::NotFound(format!("pinboard {id}")))?;
        let new_name = match name {
            Some(n) => {
                let t = n.trim();
                if t.is_empty() {
                    return Err(CoreError::InvalidArgument(
                        "pinboard name cannot be empty".to_owned(),
                    ));
                }
                t.to_owned()
            }
            None => existing.name,
        };
        let new_color = color
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or(existing.color);
        let new_order = sort_order.unwrap_or(existing.sort_order);
        let ts = now_ms();

        self.conn.execute(
            "UPDATE pinboards
             SET name = ?1, color = ?2, sort_order = ?3, updated_at = MAX(updated_at + 1, ?4)
             WHERE id = ?5 AND deleted_at IS NULL",
            params![new_name, new_color, new_order, ts, id],
        )?;

        self.list_pinboards()?
            .into_iter()
            .find(|b| b.id == id)
            .ok_or_else(|| CoreError::NotFound(format!("pinboard {id}")))
    }

    pub fn reorder_pinboards(&mut self, ordered_ids: &[String]) -> Result<Vec<Pinboard>> {
        let active = self.list_pinboards()?;
        let active_map: HashMap<&str, i64> = active
            .iter()
            .map(|b| (b.id.as_str(), b.sort_order))
            .collect();

        let mut seen = HashSet::new();
        let mut final_order: Vec<String> = Vec::with_capacity(active.len());
        for id in ordered_ids {
            if active_map.contains_key(id.as_str()) && seen.insert(id.clone()) {
                final_order.push(id.clone());
            }
        }
        for board in &active {
            if seen.insert(board.id.clone()) {
                final_order.push(board.id.clone());
            }
        }

        let ts = now_ms();
        let tx = self.conn.transaction()?;
        for (idx, id) in final_order.iter().enumerate() {
            let new_order = idx as i64;
            if active_map.get(id.as_str()).copied() != Some(new_order) {
                tx.execute(
                    "UPDATE pinboards
                     SET sort_order = ?1, updated_at = MAX(updated_at + 1, ?2)
                     WHERE id = ?3 AND deleted_at IS NULL",
                    params![new_order, ts, id],
                )?;
            }
        }
        tx.commit()?;
        self.list_pinboards()
    }

    pub fn delete_pinboard(&mut self, id: &str) -> Result<bool> {
        let ts = now_ms();
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE pinboards
             SET deleted_at = MAX(updated_at + 1, ?1),
                 updated_at = MAX(updated_at + 1, ?1)
             WHERE id = ?2 AND deleted_at IS NULL",
            params![ts, id],
        )?;
        if changed > 0 {
            tx.execute(
                "UPDATE clip_items
                 SET updated_at = MAX(updated_at + 1, ?1)
                 WHERE id IN (SELECT clip_id FROM pinboard_items WHERE pinboard_id = ?2)",
                params![ts, id],
            )?;
            tx.execute(
                "DELETE FROM pinboard_items WHERE pinboard_id = ?1",
                params![id],
            )?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }

    pub fn assign_pinboard(&mut self, clip_id: &str, pinboard_id: &str) -> Result<()> {
        let ts = now_ms();
        let inserted = self.conn.execute(
            "INSERT OR IGNORE INTO pinboard_items(pinboard_id, clip_id, sort_order, pinned_at)
             VALUES (?1, ?2, 0, ?3)",
            params![pinboard_id, clip_id, ts],
        )?;
        if inserted > 0 {
            self.conn.execute(
                "UPDATE clip_items SET updated_at = MAX(updated_at + 1, ?1) WHERE id = ?2",
                params![ts, clip_id],
            )?;
        }
        Ok(())
    }

    pub fn remove_from_pinboard(&mut self, clip_id: &str, pinboard_id: &str) -> Result<()> {
        let ts = now_ms();
        let removed = self.conn.execute(
            "DELETE FROM pinboard_items WHERE pinboard_id = ?1 AND clip_id = ?2",
            params![pinboard_id, clip_id],
        )?;
        if removed > 0 {
            self.conn.execute(
                "UPDATE clip_items SET updated_at = MAX(updated_at + 1, ?1) WHERE id = ?2",
                params![ts, clip_id],
            )?;
        }
        Ok(())
    }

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

    pub fn get_settings(&self) -> Result<AppSettings> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = 'app_settings'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match json {
            Some(raw) => Ok(serde_json::from_str::<AppSettings>(&raw)?.normalized()),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&mut self, settings: &AppSettings) -> Result<AppSettings> {
        let normalized = settings.clone().normalized();
        let json = serde_json::to_string(&normalized)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO app_settings(key, value_json, updated_at)
             VALUES ('app_settings', ?1, ?2)",
            params![json, now_ms()],
        )?;
        Ok(normalized)
    }

    pub fn get_s3_config(&self) -> Result<S3Config> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = 's3_config'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match json {
            Some(raw) => Ok(serde_json::from_str::<S3Config>(&raw)?),
            None => Ok(S3Config::default()),
        }
    }

    pub fn save_s3_config(&mut self, config: &S3Config) -> Result<()> {
        let mut sanitized = config.clone();
        sanitized.has_secret_key = false;
        sanitized.has_passphrase = false;
        let json = serde_json::to_string(&sanitized)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO app_settings(key, value_json, updated_at)
             VALUES ('s3_config', ?1, ?2)",
            params![json, now_ms()],
        )?;
        Ok(())
    }

    // --- Sync Metadata & LWW Helpers ---

    pub fn get_sync_meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM sync_meta WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_sync_meta(&mut self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_meta(key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn delete_sync_meta(&mut self, key: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM sync_meta WHERE key = ?1", params![key])?;
        Ok(())
    }

    pub fn get_sync_status(&self) -> Result<SyncStatus> {
        match self.get_sync_meta("sync_status")? {
            Some(raw) => Ok(serde_json::from_str(&raw).unwrap_or_default()),
            None => Ok(SyncStatus::default()),
        }
    }

    pub fn save_sync_status(&mut self, status: &SyncStatus) -> Result<()> {
        let json = serde_json::to_string(status)?;
        self.set_sync_meta("sync_status", &json)
    }

    pub fn is_blob_uploaded(&self, content_hash: &str) -> Result<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT uploaded_at FROM sync_uploaded_blobs WHERE content_hash = ?1",
                params![content_hash],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    pub fn mark_blob_uploaded(&mut self, content_hash: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_uploaded_blobs(content_hash, uploaded_at) VALUES (?1, ?2)",
            params![content_hash, now_ms()],
        )?;
        Ok(())
    }

    pub fn clear_uploaded_blobs(&mut self) -> Result<()> {
        self.conn.execute("DELETE FROM sync_uploaded_blobs", [])?;
        Ok(())
    }

    pub fn list_pinboards_modified_since(&self, since_ms: i64) -> Result<Vec<Pinboard>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, color, sort_order, created_at, updated_at, deleted_at, 0
             FROM pinboards
             WHERE updated_at >= ?1
             ORDER BY updated_at ASC",
        )?;
        let rows = stmt
            .query_map(params![since_ms], row_to_pinboard)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_clips_modified_since(&self, since_ms: i64) -> Result<Vec<ClipItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, content_hash, item_type, title, custom_title, plain_text, rich_content,
                    blob_path, thumb_path, metadata_json, source_app_id, source_app_name,
                    source_app_icon, source_accent, is_pinned, use_count, created_at,
                    captured_at, updated_at, last_used_at, deleted_at
             FROM clip_items
             WHERE updated_at >= ?1
             ORDER BY updated_at ASC",
        )?;
        let mut items = stmt
            .query_map(params![since_ms], row_to_clip_item)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if !items.is_empty() {
            let ids: Vec<&str> = items.iter().map(|c| c.id.as_str()).collect();
            let mut pin_map = self.load_pinboard_ids_for_clips(&ids)?;
            for item in &mut items {
                item.pinboard_ids = pin_map.remove(&item.id).unwrap_or_default();
            }
        }
        Ok(items)
    }

    /// Apply a remote pinboard using LWW semantics (`deleted_at` wins ties).
    /// Returns `true` if local state changed.
    pub fn apply_remote_pinboard(&mut self, remote: &Pinboard) -> Result<bool> {
        let eff_updated = remote.updated_at.max(remote.created_at);
        let existing: Option<(i64, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT updated_at, deleted_at FROM pinboards WHERE id = ?1",
                params![remote.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        if let Some((local_updated, local_deleted)) = existing {
            if local_deleted.is_some() && remote.deleted_at.is_some() {
                return Ok(false);
            }
            let remote_wins = eff_updated > local_updated
                || (eff_updated == local_updated
                    && remote.deleted_at.is_some()
                    && local_deleted.is_none());
            if !remote_wins {
                return Ok(false);
            }
        }

        let tx = self.conn.transaction()?;
        // Use UPSERT instead of `INSERT OR REPLACE` so SQLite does NOT delete the row and
        // fire `ON DELETE CASCADE` on `pinboard_items`.
        tx.execute(
            "INSERT INTO pinboards(id, name, color, sort_order, created_at, updated_at, deleted_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 color = excluded.color,
                 sort_order = excluded.sort_order,
                 created_at = excluded.created_at,
                 updated_at = excluded.updated_at,
                 deleted_at = excluded.deleted_at",
            params![
                remote.id,
                remote.name,
                remote.color,
                remote.sort_order,
                remote.created_at,
                eff_updated,
                remote.deleted_at,
            ],
        )?;
        if remote.deleted_at.is_some() {
            tx.execute(
                "DELETE FROM pinboard_items WHERE pinboard_id = ?1",
                params![remote.id],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Apply a remote clip using LWW + content-hash deduplication.
    /// Returns `(changed, was_deleted)`.
    pub fn apply_remote_clip(&mut self, remote: &ClipItem) -> Result<(bool, bool)> {
        let existing = match self.get_item(&remote.id)? {
            Some(item) => Some(item),
            None if remote.deleted_at.is_none() => self
                .conn
                .query_row(
                    "SELECT id FROM clip_items
                     WHERE content_hash = ?1 AND deleted_at IS NULL
                     ORDER BY updated_at DESC LIMIT 1",
                    params![remote.content_hash],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .and_then(|id| self.get_item(&id).ok().flatten()),
            None => None,
        };

        let remote_captured = if remote.captured_at > 0 {
            remote.captured_at
        } else {
            remote.updated_at.max(remote.created_at)
        };

        if let Some(local) = existing {
            if local.deleted_at.is_some() && remote.deleted_at.is_some() {
                return Ok((false, false));
            }
            let remote_wins = remote.updated_at > local.updated_at
                || (remote.updated_at == local.updated_at
                    && remote.deleted_at.is_some()
                    && local.deleted_at.is_none());

            if !remote_wins {
                // Hydrate missing local image paths without bumping `updated_at`.
                if (local.blob_path.is_none() && remote.blob_path.is_some())
                    || (local.thumb_path.is_none() && remote.thumb_path.is_some())
                {
                    self.conn.execute(
                        "UPDATE clip_items
                         SET blob_path = COALESCE(blob_path, ?1),
                             thumb_path = COALESCE(thumb_path, ?2)
                         WHERE id = ?3",
                        params![remote.blob_path, remote.thumb_path, local.id],
                    )?;
                    return Ok((true, false));
                }
                return Ok((false, false));
            }

            let merged_pinned = if remote.deleted_at.is_some() {
                false
            } else {
                remote.is_pinned
            };
            let merged_use_count = remote.use_count.max(local.use_count);
            let merged_created = remote.created_at.min(local.created_at);
            let merged_captured = remote_captured.max(local.captured_at);
            let metadata_json = serde_json::to_string(&remote.metadata)?;
            let tx = self.conn.transaction()?;
            tx.execute(
                "UPDATE clip_items
                 SET content_hash = ?1,
                     item_type = ?2,
                     title = ?3,
                     custom_title = ?4,
                     plain_text = ?5,
                     rich_content = ?6,
                     blob_path = COALESCE(?7, blob_path),
                     thumb_path = COALESCE(?8, thumb_path),
                     metadata_json = ?9,
                     source_app_id = COALESCE(?10, source_app_id),
                     source_app_name = COALESCE(?11, source_app_name),
                     source_app_icon = COALESCE(?12, source_app_icon),
                     source_accent = COALESCE(?13, source_accent),
                     is_pinned = ?14,
                     use_count = ?15,
                     created_at = ?16,
                     captured_at = ?17,
                     updated_at = ?18,
                     last_used_at = COALESCE(?19, last_used_at),
                     deleted_at = ?20
                 WHERE id = ?21",
                params![
                    remote.content_hash,
                    remote.item_type.as_str(),
                    remote.title,
                    remote.custom_title,
                    remote.plain_text,
                    remote.rich_content,
                    remote.blob_path,
                    remote.thumb_path,
                    metadata_json,
                    remote.source_app_id,
                    remote.source_app_name,
                    remote.source_app_icon,
                    remote.source_accent,
                    i64::from(merged_pinned),
                    merged_use_count as i64,
                    merged_created,
                    merged_captured,
                    remote.updated_at,
                    remote.last_used_at,
                    remote.deleted_at,
                    local.id,
                ],
            )?;

            tx.execute(
                "DELETE FROM pinboard_items WHERE clip_id = ?1",
                params![local.id],
            )?;
            if remote.deleted_at.is_none() {
                for board_id in &remote.pinboard_ids {
                    let exists: Option<String> = tx
                        .query_row(
                            "SELECT id FROM pinboards WHERE id = ?1 AND deleted_at IS NULL",
                            params![board_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if exists.is_some() {
                        tx.execute(
                            "INSERT OR IGNORE INTO pinboard_items(pinboard_id, clip_id, sort_order, pinned_at)
                             VALUES (?1, ?2, 0, ?3)",
                            params![board_id, local.id, remote.updated_at],
                        )?;
                    }
                }
            }
            tx.commit()?;
            Ok((true, remote.deleted_at.is_some()))
        } else {
            let metadata_json = serde_json::to_string(&remote.metadata)?;
            let tx = self.conn.transaction()?;
            tx.execute(
                "INSERT INTO clip_items (
                    id, content_hash, item_type, title, custom_title, plain_text, rich_content,
                    blob_path, thumb_path, metadata_json, source_app_id, source_app_name,
                    source_app_icon, source_accent, is_pinned, use_count, created_at,
                    captured_at, updated_at, last_used_at, deleted_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17,
                    ?18, ?19, ?20, ?21
                )",
                params![
                    remote.id,
                    remote.content_hash,
                    remote.item_type.as_str(),
                    remote.title,
                    remote.custom_title,
                    remote.plain_text,
                    remote.rich_content,
                    remote.blob_path,
                    remote.thumb_path,
                    metadata_json,
                    remote.source_app_id,
                    remote.source_app_name,
                    remote.source_app_icon,
                    remote.source_accent,
                    i64::from(remote.is_pinned),
                    remote.use_count as i64,
                    remote.created_at,
                    remote_captured,
                    remote.updated_at,
                    remote.last_used_at,
                    remote.deleted_at,
                ],
            )?;
            if remote.deleted_at.is_none() {
                for board_id in &remote.pinboard_ids {
                    let exists: Option<String> = tx
                        .query_row(
                            "SELECT id FROM pinboards WHERE id = ?1 AND deleted_at IS NULL",
                            params![board_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if exists.is_some() {
                        tx.execute(
                            "INSERT OR IGNORE INTO pinboard_items(pinboard_id, clip_id, sort_order, pinned_at)
                             VALUES (?1, ?2, 0, ?3)",
                            params![board_id, remote.id, remote.updated_at],
                        )?;
                    }
                }
            }
            tx.commit()?;
            Ok((true, remote.deleted_at.is_some()))
        }
    }
}

fn row_to_clip_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipItem> {
    let type_str: String = row.get(2)?;
    let item_type = ClipType::parse_lossy(&type_str).unwrap_or(ClipType::Text);
    let metadata_json: String = row.get(9)?;
    let metadata: ClipMetadata = serde_json::from_str(&metadata_json).unwrap_or_default();
    let is_pinned: i64 = row.get(14)?;
    let use_count: i64 = row.get(15)?;
    let created_at: i64 = row.get(16)?;
    let captured_at: i64 = row.get(17)?;
    let updated_at: i64 = row.get(18)?;

    Ok(ClipItem {
        id: row.get(0)?,
        content_hash: row.get(1)?,
        item_type,
        title: row.get(3)?,
        custom_title: row.get(4)?,
        plain_text: row.get(5)?,
        rich_content: row.get(6)?,
        blob_path: row.get(7)?,
        thumb_path: row.get(8)?,
        metadata,
        source_app_id: row.get(10)?,
        source_app_name: row.get(11)?,
        source_app_icon: row.get(12)?,
        source_accent: row.get(13)?,
        is_pinned: is_pinned != 0,
        use_count: use_count.max(0) as u64,
        created_at,
        captured_at: if captured_at > 0 {
            captured_at
        } else {
            updated_at
        },
        updated_at,
        last_used_at: row.get(19)?,
        deleted_at: row.get(20)?,
        pinboard_ids: Vec::new(),
    })
}

fn row_to_pinboard(row: &rusqlite::Row<'_>) -> rusqlite::Result<Pinboard> {
    let count: i64 = row.get(7)?;
    Ok(Pinboard {
        id: row.get(0)?,
        name: row.get(1)?,
        color: row.get(2)?,
        sort_order: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
        deleted_at: row.get(6)?,
        item_count: count.max(0) as u64,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn text_record(text: &str) -> NewClipRecord {
        let c = classify_text_and_html(Some(text), None).unwrap();
        NewClipRecord {
            content_hash: c.content_hash,
            item_type: c.item_type,
            title: c.title,
            plain_text: Some(c.plain_text),
            rich_content: c.rich_content,
            blob_path: None,
            thumb_path: None,
            metadata: c.metadata,
            source_app_id: Some("com.test.App".to_owned()),
            source_app_name: Some("TestApp".to_owned()),
            source_app_icon: None,
            source_accent: Some("#2563EB".to_owned()),
            is_pinned: false,
        }
    }

    #[test]
    fn seeds_eight_default_ignored_apps() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.list_ignored_apps().unwrap().len(), 8);
    }

    #[test]
    fn hybrid_fts5_and_short_cjk_search_works() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_clip(text_record("Hello Rust GPUI Fast")).unwrap();
        db.upsert_clip(text_record("剪贴板管理器测试")).unwrap();

        let res = db
            .query_items(&QueryParams {
                search: Some("GPUI".to_owned()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.total, 1);

        // 2-char CJK term falls back to instr()
        let cjk = db
            .query_items(&QueryParams {
                search: Some("剪贴".to_owned()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(cjk.total, 1);
    }

    #[test]
    fn rename_does_not_change_captured_at_order() {
        let mut db = Database::open_in_memory().unwrap();
        let a = db.upsert_clip(text_record("first item")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let b = db.upsert_clip(text_record("second item")).unwrap();

        let renamed = db.rename_item(&a.id, "Custom Label").unwrap();
        assert_eq!(renamed.custom_title.as_deref(), Some("Custom Label"));
        assert_eq!(renamed.captured_at, a.captured_at);

        let list = db.query_items(&QueryParams::default()).unwrap().items;
        assert_eq!(list[0].id, b.id);
        assert_eq!(list[1].id, a.id);
    }

    #[test]
    fn pinboards_reorder_and_retention_preservation() {
        let mut db = Database::open_in_memory().unwrap();
        let b1 = db.create_pinboard("Work", Some("#2563EB")).unwrap();
        let b2 = db.create_pinboard("Snippets", Some("#059669")).unwrap();
        let reordered = db
            .reorder_pinboards(&[b2.id.clone(), b1.id.clone()])
            .unwrap();
        assert_eq!(reordered[0].id, b2.id);
        assert_eq!(reordered[1].id, b1.id);

        let c1 = db.upsert_clip(text_record("keep in board")).unwrap();
        let _c2 = db.upsert_clip(text_record("unpinned disposable")).unwrap();
        db.assign_pinboard(&c1.id, &b1.id).unwrap();

        let removed = db.clear_history(true).unwrap();
        assert_eq!(removed, 1);
        assert!(db.get_active_item(&c1.id).unwrap().is_some());
    }

    #[test]
    fn apply_remote_pinboard_update_preserves_pinboard_items() {
        let mut db = Database::open_in_memory().unwrap();
        let board = db.create_pinboard("Work", Some("#2563EB")).unwrap();
        let clip = db.upsert_clip(text_record("important note")).unwrap();
        db.assign_pinboard(&clip.id, &board.id).unwrap();

        let mut remote = board.clone();
        remote.name = "Work Renamed".to_owned();
        remote.color = "#DC2626".to_owned();
        remote.updated_at = board.updated_at + 500;
        let applied = db.apply_remote_pinboard(&remote).unwrap();
        assert!(applied);

        let boards = db.list_pinboards().unwrap();
        assert_eq!(boards.len(), 1);
        assert_eq!(boards[0].name, "Work Renamed");
        assert_eq!(boards[0].item_count, 1);
        let item = db.get_active_item(&clip.id).unwrap().unwrap();
        assert_eq!(item.pinboard_ids, vec![board.id]);
    }

    #[test]
    fn apply_remote_clip_allows_unpinning_when_remote_wins() {
        let mut db = Database::open_in_memory().unwrap();
        let clip = db.upsert_clip(text_record("pinned item")).unwrap();
        let pinned = db.toggle_pin(&clip.id).unwrap();
        assert!(pinned.is_pinned);

        let mut remote = pinned.clone();
        remote.is_pinned = false;
        remote.updated_at = pinned.updated_at + 1000;
        let (applied, _) = db.apply_remote_clip(&remote).unwrap();
        assert!(applied);
        let updated = db.get_active_item(&clip.id).unwrap().unwrap();
        assert!(!updated.is_pinned);
    }

    #[test]
    fn fts_search_ignores_metadata_json_keys_and_unknown_type_returns_empty() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_clip(text_record("hello world")).unwrap();

        // metadata_json contains keys like "charCount" and "lineCount", which must not match.
        let false_hit = db
            .query_items(&QueryParams {
                search: Some("charCount".to_owned()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(false_hit.total, 0);

        let unknown_type = db
            .query_items(&QueryParams {
                item_type: Some("nonexistent".to_owned()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(unknown_type.total, 0);
    }
}
