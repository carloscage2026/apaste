//! SQLite + FTS5 persistence layer, schema migrations, and retention management.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, Transaction, params, types::Value};
use thiserror::Error;
use uuid::Uuid;

use crate::{
    classifier::{classify_text_and_html, derive_app_accent, sha256_hex},
    model::{
        AppSettings, ClipItem, ClipMetadata, ClipType, IgnoredApp, NewClipRecord, Pinboard,
        QueryParams,
    },
};

/// Default password managers and credential UIs excluded from clipboard capture.
const DEFAULT_IGNORED_APPS: &[(&str, &str)] = &[
    ("com.1password.1password", "1Password"),
    ("1Password.exe", "1Password"),
    ("com.bitwarden.desktop", "Bitwarden"),
    ("Bitwarden.exe", "Bitwarden"),
    ("org.keepassxc.keepassxc", "KeePassXC"),
    ("KeePassXC.exe", "KeePassXC"),
    ("com.apple.keychainaccess", "Keychain Access"),
    ("CredentialUIBroker.exe", "Windows Credential UI"),
];

const SEED_IGNORED_APPS_KEY: &str = "_seeded_ignored_apps";
const SETTINGS_KEY: &str = "app_settings";

/// Errors returned by the database layer.
#[derive(Debug, Error)]
pub enum DbError {
    /// SQLite driver or query failure.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// JSON serialization/deserialization error.
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    /// Referenced clip or pinboard record does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// Validation failure on input parameters.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    /// Internal mutex was poisoned by an unrelated panic.
    #[error("database lock poisoned")]
    LockPoisoned,
}

/// Thread-safe SQLite database handle using WAL mode and FTS5 trigram search.
pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    /// Opens (or creates) the SQLite database at `db_path` and runs pending migrations.
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, DbError> {
        if let Some(parent) = db_path.as_ref().parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| DbError::InvalidArgument(format!("failed to create db dir: {e}")))?;
        }
        let conn = Connection::open(db_path)?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.init()?;
        Ok(db)
    }

    /// Opens an in-memory SQLite database (primarily for tests).
    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.init()?;
        Ok(db)
    }

    fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, DbError> {
        self.conn.lock().map_err(|_| DbError::LockPoisoned)
    }

    fn init(&self) -> Result<(), DbError> {
        let mut conn = self.lock_conn()?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;
            ",
        )?;

        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at INTEGER NOT NULL
            );
            ",
        )?;

        let current_version: i64 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;

        if current_version < 1 {
            let tx = conn.transaction()?;
            apply_migration_v1(&tx)?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                params![now_ms()],
            )?;
            tx.commit()?;
        }

        seed_default_ignored_apps(&mut conn)?;
        Ok(())
    }

    /// Inserts a new clip or merges with an existing active clip having the same `content_hash`.
    pub fn upsert_clip(&self, record: NewClipRecord) -> Result<ClipItem, DbError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let existing_id: Option<String> = tx
            .query_row(
                "
                SELECT id FROM clip_items
                WHERE content_hash = ?1 AND deleted_at IS NULL
                ORDER BY updated_at DESC, rowid DESC
                LIMIT 1
                ",
                params![record.content_hash],
                |row| row.get(0),
            )
            .optional()?;

        let target_id = if let Some(id) = existing_id {
            tx.execute(
                "
                UPDATE clip_items
                SET use_count = use_count + 1,
                    updated_at = ?1,
                    is_pinned = MAX(is_pinned, ?2),
                    source_app_id = COALESCE(?3, source_app_id),
                    source_app_name = COALESCE(?4, source_app_name),
                    source_app_icon = COALESCE(?5, source_app_icon),
                    source_accent = COALESCE(?6, source_accent)
                WHERE id = ?7
                ",
                params![
                    record.timestamp_ms,
                    i64::from(record.is_pinned),
                    record.source_app_id,
                    record.source_app_name,
                    record.source_app_icon,
                    record.source_accent,
                    id,
                ],
            )?;
            id
        } else {
            let id = Uuid::now_v7().to_string();
            let metadata_json = serde_json::to_string(&record.metadata)?;
            tx.execute(
                "
                INSERT INTO clip_items (
                    id, content_hash, item_type, title, plain_text, rich_content,
                    blob_path, thumb_path, metadata_json,
                    source_app_id, source_app_name, source_app_icon, source_accent,
                    is_pinned, use_count, created_at, updated_at, last_used_at, deleted_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9,
                    ?10, ?11, ?12, ?13,
                    ?14, 1, ?15, ?15, NULL, NULL
                )
                ",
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
                    record.timestamp_ms,
                ],
            )?;
            id
        };

        let item = fetch_item_by_id(&tx, &target_id)?
            .ok_or_else(|| DbError::NotFound(format!("clip item {target_id}")))?;
        tx.commit()?;
        Ok(item)
    }

    /// Queries active clipboard items matching search, type, pinboard, and pagination parameters.
    pub fn query_items(&self, params_in: &QueryParams) -> Result<(Vec<ClipItem>, u64), DbError> {
        let conn = self.lock_conn()?;
        let mut clauses = vec!["c.deleted_at IS NULL".to_owned()];
        let mut sql_params: Vec<Value> = Vec::new();

        if let Some(raw_type) = params_in.item_type.as_deref() {
            let trimmed = raw_type.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("all") {
                let parsed = ClipType::from_str_lossy(trimmed).ok_or_else(|| {
                    DbError::InvalidArgument(format!("unknown item_type: {trimmed}"))
                })?;
                clauses.push(format!("c.item_type = ?{}", sql_params.len() + 1));
                sql_params.push(Value::Text(parsed.as_str().to_owned()));
            }
        }

        if let Some(raw_pinboard) = params_in.pinboard_id.as_deref() {
            let pb = raw_pinboard.trim();
            if !pb.is_empty() {
                clauses.push(format!(
                    "EXISTS (SELECT 1 FROM pinboard_items pi WHERE pi.clip_id = c.id AND pi.pinboard_id = ?{})",
                    sql_params.len() + 1
                ));
                sql_params.push(Value::Text(pb.to_owned()));
            }
        }

        if let Some(raw_search) = params_in.search.as_deref() {
            let trimmed = raw_search.trim();
            if !trimmed.is_empty() {
                let mut fts_terms = Vec::new();
                let mut short_terms = Vec::new();
                for token in trimmed.split_whitespace() {
                    if token.chars().count() >= 3 {
                        let escaped = token.replace('"', "\"\"");
                        fts_terms.push(format!("\"{escaped}\""));
                    } else {
                        short_terms.push(token);
                    }
                }

                if !fts_terms.is_empty() {
                    let match_expr = fts_terms.join(" ");
                    clauses.push(format!(
                        "c.rowid IN (SELECT rowid FROM clip_items_fts WHERE clip_items_fts MATCH ?{})",
                        sql_params.len() + 1
                    ));
                    sql_params.push(Value::Text(match_expr));
                }

                for short in short_terms {
                    let idx = sql_params.len() + 1;
                    clauses.push(format!(
                        "(instr(lower(coalesce(c.title, '')), lower(?{idx})) > 0 \
                         OR instr(lower(coalesce(c.plain_text, '')), lower(?{idx})) > 0 \
                         OR instr(lower(coalesce(c.source_app_name, '')), lower(?{idx})) > 0 \
                         OR instr(lower(coalesce(c.metadata_json, '')), lower(?{idx})) > 0)"
                    ));
                    sql_params.push(Value::Text(short.to_owned()));
                }
            }
        }

        let where_sql = clauses.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM clip_items c WHERE {where_sql}");
        let total: i64 = conn.query_row(
            &count_sql,
            rusqlite::params_from_iter(sql_params.iter()),
            |row| row.get(0),
        )?;

        let limit = params_in.limit.unwrap_or(100).clamp(1, 1000) as i64;
        let offset = params_in.offset.unwrap_or(0) as i64;
        let limit_idx = sql_params.len() + 1;
        let offset_idx = sql_params.len() + 2;

        let data_sql = format!(
            "
            SELECT
                c.id, c.content_hash, c.item_type, c.title, c.plain_text, c.rich_content,
                c.blob_path, c.thumb_path, c.metadata_json,
                c.source_app_id, c.source_app_name, c.source_app_icon, c.source_accent,
                c.is_pinned, c.use_count, c.created_at, c.updated_at, c.last_used_at, c.deleted_at
            FROM clip_items c
            WHERE {where_sql}
            ORDER BY c.updated_at DESC, c.rowid DESC
            LIMIT ?{limit_idx} OFFSET ?{offset_idx}
            "
        );
        let mut query_params = sql_params;
        query_params.push(Value::Integer(limit));
        query_params.push(Value::Integer(offset));

        let mut stmt = conn.prepare(&data_sql)?;
        let rows = stmt.query_map(
            rusqlite::params_from_iter(query_params.iter()),
            row_to_clip_item,
        )?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }

        attach_pinboard_ids(&conn, &mut items)?;
        Ok((items, total.max(0) as u64))
    }

    /// Fetches a single active clipboard item by ID.
    pub fn get_item(&self, id: &str) -> Result<Option<ClipItem>, DbError> {
        let conn = self.lock_conn()?;
        fetch_item_by_id(&conn, id)
    }

    /// Fetches multiple active clipboard items by ID while preserving input order.
    pub fn get_items_by_ids(&self, ids: &[String]) -> Result<Vec<ClipItem>, DbError> {
        let conn = self.lock_conn()?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(item) = fetch_item_by_id(&conn, id)? {
                out.push(item);
            }
        }
        Ok(out)
    }

    /// Deletes a clipboard item by ID. Returns `true` if a row was removed.
    pub fn delete_item(&self, id: &str) -> Result<bool, DbError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute("DELETE FROM clip_items WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    /// Renames a clipboard item's display title.
    pub fn rename_item(&self, id: &str, title: &str) -> Result<ClipItem, DbError> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidArgument("title cannot be empty".to_owned()));
        }
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "UPDATE clip_items SET title = ?1, updated_at = ?2 WHERE id = ?3 AND deleted_at IS NULL",
            params![trimmed, now_ms(), id],
        )?;
        if affected == 0 {
            return Err(DbError::NotFound(format!("clip item {id}")));
        }
        fetch_item_by_id(&conn, id)?.ok_or_else(|| DbError::NotFound(format!("clip item {id}")))
    }

    /// Edits an item's plain text and recalculates classification/text metadata.
    pub fn update_item_text(&self, id: &str, plain_text: &str) -> Result<ClipItem, DbError> {
        let conn = self.lock_conn()?;
        let existing = fetch_item_by_id(&conn, id)?
            .ok_or_else(|| DbError::NotFound(format!("clip item {id}")))?;

        let (new_type, new_title, new_hash, new_meta, rich_content) = match existing.item_type {
            ClipType::File | ClipType::Image => {
                let mut meta = existing.metadata.clone();
                meta.char_count = Some(plain_text.chars().count() as u64);
                meta.line_count = Some(if plain_text.is_empty() {
                    0
                } else {
                    plain_text.lines().count().max(1) as u64
                });
                (
                    existing.item_type,
                    existing.title.clone(),
                    sha256_hex(plain_text.as_bytes()),
                    meta,
                    existing.rich_content.clone(),
                )
            }
            _ => {
                let classified =
                    classify_text_and_html(Some(plain_text), existing.rich_content.as_deref());
                (
                    classified.item_type,
                    classified.title,
                    classified.content_hash,
                    classified.metadata,
                    classified.rich_content,
                )
            }
        };

        let meta_json = serde_json::to_string(&new_meta)?;
        conn.execute(
            "
            UPDATE clip_items
            SET item_type = ?1,
                title = ?2,
                plain_text = ?3,
                rich_content = ?4,
                content_hash = ?5,
                metadata_json = ?6,
                updated_at = ?7
            WHERE id = ?8 AND deleted_at IS NULL
            ",
            params![
                new_type.as_str(),
                new_title,
                plain_text,
                rich_content,
                new_hash,
                meta_json,
                now_ms(),
                id,
            ],
        )?;

        fetch_item_by_id(&conn, id)?.ok_or_else(|| DbError::NotFound(format!("clip item {id}")))
    }

    /// Toggles the `is_pinned` flag of a clipboard item.
    pub fn toggle_pin(&self, id: &str) -> Result<ClipItem, DbError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "
            UPDATE clip_items
            SET is_pinned = CASE WHEN is_pinned = 0 THEN 1 ELSE 0 END
            WHERE id = ?1 AND deleted_at IS NULL
            ",
            params![id],
        )?;
        if affected == 0 {
            return Err(DbError::NotFound(format!("clip item {id}")));
        }
        fetch_item_by_id(&conn, id)?.ok_or_else(|| DbError::NotFound(format!("clip item {id}")))
    }

    /// Records a copy/paste usage event (`use_count += 1`, `last_used_at = now`).
    pub fn mark_used(&self, id: &str) -> Result<ClipItem, DbError> {
        let conn = self.lock_conn()?;
        let now = now_ms();
        let affected = conn.execute(
            "
            UPDATE clip_items
            SET use_count = use_count + 1,
                last_used_at = ?1
            WHERE id = ?2 AND deleted_at IS NULL
            ",
            params![now, id],
        )?;
        if affected == 0 {
            return Err(DbError::NotFound(format!("clip item {id}")));
        }
        fetch_item_by_id(&conn, id)?.ok_or_else(|| DbError::NotFound(format!("clip item {id}")))
    }

    /// Clears history entries, optionally preserving pinned or pinboard-assigned items.
    pub fn clear_history(&self, keep_pinned: bool) -> Result<u64, DbError> {
        let conn = self.lock_conn()?;
        let deleted = if keep_pinned {
            conn.execute(
                "
                DELETE FROM clip_items
                WHERE is_pinned = 0
                  AND id NOT IN (SELECT clip_id FROM pinboard_items)
                ",
                [],
            )?
        } else {
            conn.execute("DELETE FROM clip_items", [])?
        };
        Ok(deleted as u64)
    }

    /// Enforces `retention_days` and `max_items` limits on unpinned history items.
    ///
    /// Pinned items and items assigned to any pinboard are always preserved.
    pub fn enforce_retention(&self, max_items: u32, retention_days: u32) -> Result<u64, DbError> {
        self.enforce_retention_at(max_items, retention_days, now_ms())
    }

    /// Time-parameterized variant of [`Self::enforce_retention`] for deterministic testing.
    pub fn enforce_retention_at(
        &self,
        max_items: u32,
        retention_days: u32,
        reference_now_ms: i64,
    ) -> Result<u64, DbError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let mut removed = 0u64;

        if retention_days > 0 {
            let cutoff = reference_now_ms - i64::from(retention_days) * 86_400_000;
            let count = tx.execute(
                "
                DELETE FROM clip_items
                WHERE is_pinned = 0
                  AND id NOT IN (SELECT clip_id FROM pinboard_items)
                  AND updated_at < ?1
                ",
                params![cutoff],
            )?;
            removed += count as u64;
        }

        if max_items > 0 {
            let count = tx.execute(
                "
                DELETE FROM clip_items
                WHERE id IN (
                    SELECT id FROM clip_items
                    WHERE is_pinned = 0
                      AND deleted_at IS NULL
                      AND id NOT IN (SELECT clip_id FROM pinboard_items)
                    ORDER BY updated_at DESC, rowid DESC
                    LIMIT -1 OFFSET ?1
                )
                ",
                params![i64::from(max_items)],
            )?;
            removed += count as u64;
        }

        tx.commit()?;
        Ok(removed)
    }

    /// Returns all relative media paths (`blob_path`, `thumb_path`) still referenced by active items.
    pub fn referenced_media_paths(&self) -> Result<HashSet<String>, DbError> {
        let conn = self.lock_conn()?;
        let mut stmt =
            conn.prepare("SELECT blob_path, thumb_path FROM clip_items WHERE deleted_at IS NULL")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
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

    /// Lists all pinboards ordered by `sort_order`, `created_at`.
    pub fn list_pinboards(&self) -> Result<Vec<Pinboard>, DbError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "
            SELECT
                p.id, p.name, p.color, p.sort_order, p.created_at,
                (
                    SELECT COUNT(*)
                    FROM pinboard_items pi
                    JOIN clip_items c ON c.id = pi.clip_id
                    WHERE pi.pinboard_id = p.id AND c.deleted_at IS NULL
                ) AS item_count
            FROM pinboards p
            ORDER BY p.sort_order ASC, p.created_at ASC
            ",
        )?;
        let rows = stmt.query_map([], row_to_pinboard)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Creates a new pinboard with an optional hex color.
    pub fn create_pinboard(&self, name: &str, color: Option<&str>) -> Result<Pinboard, DbError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidArgument(
                "pinboard name cannot be empty".to_owned(),
            ));
        }
        let id = Uuid::now_v7().to_string();
        let chosen_color = color
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map_or_else(|| derive_app_accent(trimmed), str::to_owned);
        let created_at = now_ms();

        let conn = self.lock_conn()?;
        let next_order: i64 = conn.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM pinboards",
            [],
            |row| row.get(0),
        )?;
        conn.execute(
            "
            INSERT INTO pinboards (id, name, color, sort_order, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ",
            params![id, trimmed, chosen_color, next_order, created_at],
        )?;
        fetch_pinboard_by_id(&conn, &id)?.ok_or_else(|| DbError::NotFound(format!("pinboard {id}")))
    }

    /// Updates a pinboard's name, color, and/or sort order.
    pub fn update_pinboard(
        &self,
        id: &str,
        name: Option<&str>,
        color: Option<&str>,
        sort_order: Option<i64>,
    ) -> Result<Pinboard, DbError> {
        let conn = self.lock_conn()?;
        let existing = fetch_pinboard_by_id(&conn, id)?
            .ok_or_else(|| DbError::NotFound(format!("pinboard {id}")))?;

        let next_name = match name {
            Some(n) => {
                let t = n.trim();
                if t.is_empty() {
                    return Err(DbError::InvalidArgument(
                        "pinboard name cannot be empty".to_owned(),
                    ));
                }
                t.to_owned()
            }
            None => existing.name,
        };
        let next_color = match color {
            Some(c) if !c.trim().is_empty() => c.trim().to_owned(),
            _ => existing.color,
        };
        let next_order = sort_order.unwrap_or(existing.sort_order);

        conn.execute(
            "UPDATE pinboards SET name = ?1, color = ?2, sort_order = ?3 WHERE id = ?4",
            params![next_name, next_color, next_order, id],
        )?;
        fetch_pinboard_by_id(&conn, id)?.ok_or_else(|| DbError::NotFound(format!("pinboard {id}")))
    }

    /// Deletes a pinboard by ID (associations cascade cleanly).
    pub fn delete_pinboard(&self, id: &str) -> Result<bool, DbError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute("DELETE FROM pinboards WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    /// Assigns a clip item to a pinboard (idempotent).
    pub fn assign_pinboard(&self, clip_id: &str, pinboard_id: &str) -> Result<bool, DbError> {
        let conn = self.lock_conn()?;
        if fetch_item_by_id(&conn, clip_id)?.is_none() {
            return Err(DbError::NotFound(format!("clip item {clip_id}")));
        }
        if fetch_pinboard_by_id(&conn, pinboard_id)?.is_none() {
            return Err(DbError::NotFound(format!("pinboard {pinboard_id}")));
        }
        let next_order: i64 = conn.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM pinboard_items WHERE pinboard_id = ?1",
            params![pinboard_id],
            |row| row.get(0),
        )?;
        let affected = conn.execute(
            "
            INSERT OR IGNORE INTO pinboard_items (pinboard_id, clip_id, sort_order, pinned_at)
            VALUES (?1, ?2, ?3, ?4)
            ",
            params![pinboard_id, clip_id, next_order, now_ms()],
        )?;
        Ok(affected > 0)
    }

    /// Removes a clip item from a pinboard.
    pub fn remove_from_pinboard(&self, clip_id: &str, pinboard_id: &str) -> Result<bool, DbError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM pinboard_items WHERE clip_id = ?1 AND pinboard_id = ?2",
            params![clip_id, pinboard_id],
        )?;
        Ok(affected > 0)
    }

    /// Lists all configured ignored applications.
    pub fn list_ignored_apps(&self) -> Result<Vec<IgnoredApp>, DbError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT app_id, app_name, created_at FROM ignored_apps ORDER BY created_at ASC, app_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(IgnoredApp {
                app_id: row.get(0)?,
                app_name: row.get(1)?,
                created_at: row.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Adds or updates an ignored application entry.
    pub fn add_ignored_app(&self, app_id: &str, app_name: &str) -> Result<IgnoredApp, DbError> {
        let clean_id = app_id.trim();
        if clean_id.is_empty() {
            return Err(DbError::InvalidArgument(
                "app_id cannot be empty".to_owned(),
            ));
        }
        let clean_name = if app_name.trim().is_empty() {
            clean_id.to_owned()
        } else {
            app_name.trim().to_owned()
        };
        let created_at = now_ms();
        let conn = self.lock_conn()?;
        conn.execute(
            "
            INSERT INTO ignored_apps (app_id, app_name, created_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(app_id) DO UPDATE SET app_name = excluded.app_name
            ",
            params![clean_id, clean_name, created_at],
        )?;
        let stored: IgnoredApp = conn.query_row(
            "SELECT app_id, app_name, created_at FROM ignored_apps WHERE app_id = ?1",
            params![clean_id],
            |row| {
                Ok(IgnoredApp {
                    app_id: row.get(0)?,
                    app_name: row.get(1)?,
                    created_at: row.get(2)?,
                })
            },
        )?;
        Ok(stored)
    }

    /// Removes an ignored application entry by `app_id`.
    pub fn remove_ignored_app(&self, app_id: &str) -> Result<bool, DbError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM ignored_apps WHERE lower(app_id) = lower(?1)",
            params![app_id.trim()],
        )?;
        Ok(affected > 0)
    }

    /// Loads persisted [`AppSettings`] or returns defaults if not yet saved.
    pub fn get_settings(&self) -> Result<AppSettings, DbError> {
        let conn = self.lock_conn()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = ?1",
                params![SETTINGS_KEY],
                |row| row.get(0),
            )
            .optional()?;
        match json {
            Some(raw) => Ok(serde_json::from_str(&raw)?),
            None => Ok(AppSettings::default()),
        }
    }

    /// Validates and persists [`AppSettings`].
    pub fn save_settings(&self, settings: &AppSettings) -> Result<AppSettings, DbError> {
        let mut normalized = settings.clone();
        normalized.theme = match normalized.theme.trim().to_ascii_lowercase().as_str() {
            "light" => "light".to_owned(),
            "dark" => "dark".to_owned(),
            _ => "system".to_owned(),
        };
        normalized.update_channel = match normalized
            .update_channel
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "beta" => "beta".to_owned(),
            _ => "stable".to_owned(),
        };
        if normalized.hotkey.trim().is_empty() {
            normalized.hotkey = AppSettings::default().hotkey;
        }
        if normalized.stack_hotkey.trim().is_empty() {
            normalized.stack_hotkey = AppSettings::default().stack_hotkey;
        }

        let value_json = serde_json::to_string(&normalized)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "
            INSERT INTO app_settings (key, value_json, updated_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET
                value_json = excluded.value_json,
                updated_at = excluded.updated_at
            ",
            params![SETTINGS_KEY, value_json, now_ms()],
        )?;
        Ok(normalized)
    }
}

fn apply_migration_v1(tx: &Transaction<'_>) -> Result<(), DbError> {
    tx.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS clip_items (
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

        CREATE INDEX IF NOT EXISTS idx_clip_items_updated_at ON clip_items (updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_clip_items_content_hash ON clip_items (content_hash);
        CREATE INDEX IF NOT EXISTS idx_clip_items_item_type ON clip_items (item_type);

        CREATE VIRTUAL TABLE IF NOT EXISTS clip_items_fts USING fts5(
            title,
            plain_text,
            source_app_name,
            metadata_json,
            content='clip_items',
            content_rowid='rowid',
            tokenize='trigram'
        );

        CREATE TRIGGER IF NOT EXISTS clip_items_ai AFTER INSERT ON clip_items BEGIN
            INSERT INTO clip_items_fts(rowid, title, plain_text, source_app_name, metadata_json)
            VALUES (new.rowid, new.title, new.plain_text, new.source_app_name, new.metadata_json);
        END;

        CREATE TRIGGER IF NOT EXISTS clip_items_ad AFTER DELETE ON clip_items BEGIN
            INSERT INTO clip_items_fts(clip_items_fts, rowid, title, plain_text, source_app_name, metadata_json)
            VALUES('delete', old.rowid, old.title, old.plain_text, old.source_app_name, old.metadata_json);
        END;

        CREATE TRIGGER IF NOT EXISTS clip_items_au AFTER UPDATE ON clip_items BEGIN
            INSERT INTO clip_items_fts(clip_items_fts, rowid, title, plain_text, source_app_name, metadata_json)
            VALUES('delete', old.rowid, old.title, old.plain_text, old.source_app_name, old.metadata_json);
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

        CREATE INDEX IF NOT EXISTS idx_pinboard_items_clip_id ON pinboard_items (clip_id);

        CREATE TABLE IF NOT EXISTS ignored_apps (
            app_id TEXT PRIMARY KEY,
            app_name TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY,
            value_json TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );
        ",
    )?;
    Ok(())
}

fn seed_default_ignored_apps(conn: &mut Connection) -> Result<(), DbError> {
    let seeded: Option<String> = conn
        .query_row(
            "SELECT value_json FROM app_settings WHERE key = ?1",
            params![SEED_IGNORED_APPS_KEY],
            |row| row.get(0),
        )
        .optional()?;

    if seeded.is_some() {
        return Ok(());
    }

    let now = now_ms();
    let tx = conn.transaction()?;
    for (app_id, app_name) in DEFAULT_IGNORED_APPS {
        tx.execute(
            "
            INSERT OR IGNORE INTO ignored_apps (app_id, app_name, created_at)
            VALUES (?1, ?2, ?3)
            ",
            params![app_id, app_name, now],
        )?;
    }
    tx.execute(
        "
        INSERT INTO app_settings (key, value_json, updated_at)
        VALUES (?1, 'true', ?2)
        ",
        params![SEED_IGNORED_APPS_KEY, now],
    )?;
    tx.commit()?;
    Ok(())
}

fn fetch_item_by_id(conn: &Connection, id: &str) -> Result<Option<ClipItem>, DbError> {
    let item = conn
        .query_row(
            "
            SELECT
                c.id, c.content_hash, c.item_type, c.title, c.plain_text, c.rich_content,
                c.blob_path, c.thumb_path, c.metadata_json,
                c.source_app_id, c.source_app_name, c.source_app_icon, c.source_accent,
                c.is_pinned, c.use_count, c.created_at, c.updated_at, c.last_used_at, c.deleted_at
            FROM clip_items c
            WHERE c.id = ?1 AND c.deleted_at IS NULL
            ",
            params![id],
            row_to_clip_item,
        )
        .optional()?;

    match item {
        Some(mut clip) => {
            let mut slice = [clip];
            attach_pinboard_ids(conn, &mut slice)?;
            clip = slice
                .into_iter()
                .next()
                .ok_or_else(|| DbError::NotFound(id.to_owned()))?;
            Ok(Some(clip))
        }
        None => Ok(None),
    }
}

fn attach_pinboard_ids(conn: &Connection, items: &mut [ClipItem]) -> Result<(), DbError> {
    if items.is_empty() {
        return Ok(());
    }
    let mut map: HashMap<String, Vec<String>> = HashMap::with_capacity(items.len());
    let mut stmt = conn.prepare(
        "
        SELECT pi.clip_id, pi.pinboard_id
        FROM pinboard_items pi
        JOIN pinboards p ON p.id = pi.pinboard_id
        ORDER BY p.sort_order ASC, pi.pinned_at ASC
        ",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (clip_id, pinboard_id) = row?;
        map.entry(clip_id).or_default().push(pinboard_id);
    }
    for item in items {
        if let Some(ids) = map.remove(&item.id) {
            item.pinboard_ids = ids;
        }
    }
    Ok(())
}

fn row_to_clip_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipItem> {
    let type_str: String = row.get(2)?;
    let item_type = ClipType::from_str_lossy(&type_str).unwrap_or(ClipType::Text);
    let metadata_raw: String = row.get(8)?;
    let metadata: ClipMetadata = serde_json::from_str(&metadata_raw).unwrap_or_default();
    let is_pinned_int: i64 = row.get(13)?;
    let use_count_int: i64 = row.get(14)?;

    Ok(ClipItem {
        id: row.get(0)?,
        content_hash: row.get(1)?,
        item_type,
        title: row.get(3)?,
        plain_text: row.get(4)?,
        rich_content: row.get(5)?,
        blob_path: row.get(6)?,
        thumb_path: row.get(7)?,
        metadata,
        source_app_id: row.get(9)?,
        source_app_name: row.get(10)?,
        source_app_icon: row.get(11)?,
        source_accent: row.get(12)?,
        is_pinned: is_pinned_int != 0,
        use_count: use_count_int.max(0) as u64,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
        last_used_at: row.get(17)?,
        deleted_at: row.get(18)?,
        pinboard_ids: Vec::new(),
    })
}

fn fetch_pinboard_by_id(conn: &Connection, id: &str) -> Result<Option<Pinboard>, DbError> {
    Ok(conn
        .query_row(
            "
            SELECT
                p.id, p.name, p.color, p.sort_order, p.created_at,
                (
                    SELECT COUNT(*)
                    FROM pinboard_items pi
                    JOIN clip_items c ON c.id = pi.clip_id
                    WHERE pi.pinboard_id = p.id AND c.deleted_at IS NULL
                ) AS item_count
            FROM pinboards p
            WHERE p.id = ?1
            ",
            params![id],
            row_to_pinboard,
        )
        .optional()?)
}

fn row_to_pinboard(row: &rusqlite::Row<'_>) -> rusqlite::Result<Pinboard> {
    let item_count_int: i64 = row.get(5)?;
    Ok(Pinboard {
        id: row.get(0)?,
        name: row.get(1)?,
        color: row.get(2)?,
        sort_order: row.get(3)?,
        created_at: row.get(4)?,
        item_count: item_count_int.max(0) as u64,
    })
}

/// Current Unix timestamp in milliseconds.
#[must_use]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classifier::classify_text_and_html;

    fn make_text_record(text: &str, ts: i64, pinned: bool) -> NewClipRecord {
        let c = classify_text_and_html(Some(text), None);
        NewClipRecord {
            content_hash: c.content_hash,
            item_type: c.item_type,
            title: c.title,
            plain_text: c.plain_text,
            rich_content: c.rich_content,
            blob_path: None,
            thumb_path: None,
            metadata: c.metadata,
            source_app_id: Some("com.apple.Terminal".to_owned()),
            source_app_name: Some("Terminal".to_owned()),
            source_app_icon: None,
            source_accent: Some("#2563EB".to_owned()),
            is_pinned: pinned,
            timestamp_ms: ts,
        }
    }

    #[test]
    fn schema_seeds_default_ignored_apps_and_supports_crud() {
        let db = Database::open_in_memory().unwrap();
        let defaults = db.list_ignored_apps().unwrap();
        assert!(
            defaults
                .iter()
                .any(|a| a.app_id == "com.1password.1password")
        );
        assert!(defaults.iter().any(|a| a.app_id == "1Password.exe"));
        assert!(
            defaults
                .iter()
                .any(|a| a.app_id == "CredentialUIBroker.exe")
        );

        db.add_ignored_app("com.example.vault", "Vault").unwrap();
        assert!(
            db.list_ignored_apps()
                .unwrap()
                .iter()
                .any(|a| a.app_id == "com.example.vault")
        );
        assert!(db.remove_ignored_app("com.example.vault").unwrap());
        assert!(
            !db.list_ignored_apps()
                .unwrap()
                .iter()
                .any(|a| a.app_id == "com.example.vault")
        );
    }

    #[test]
    fn upsert_deduplicates_and_bumps_use_count() {
        let db = Database::open_in_memory().unwrap();
        let first = db
            .upsert_clip(make_text_record("hello deduplication", 1000, false))
            .unwrap();
        assert_eq!(first.use_count, 1);

        let second = db
            .upsert_clip(make_text_record("hello deduplication", 2000, false))
            .unwrap();
        assert_eq!(second.id, first.id);
        assert_eq!(second.use_count, 2);
        assert_eq!(second.updated_at, 2000);

        let (_, total) = db.query_items(&QueryParams::default()).unwrap();
        assert_eq!(total, 1);
    }

    #[test]
    fn fts5_searches_english_and_chinese_substrings() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_clip(make_text_record(
            "Clipboard manager built with Rust",
            1000,
            false,
        ))
        .unwrap();
        db.upsert_clip(make_text_record(
            "https://apaste.dev/docs/getting-started",
            2000,
            false,
        ))
        .unwrap();
        db.upsert_clip(make_text_record(
            "跨平台剪贴板管理器支持中文全文检索",
            3000,
            false,
        ))
        .unwrap();

        // English prefix & substring
        let (items, total) = db
            .query_items(&QueryParams {
                search: Some("board".to_owned()),
                ..QueryParams::default()
            })
            .unwrap();
        assert_eq!(total, 1);
        assert!(items[0].title.contains("Clipboard"));

        // Chinese 3+ char substring via FTS5 trigram
        let (items, total) = db
            .query_items(&QueryParams {
                search: Some("剪贴板".to_owned()),
                ..QueryParams::default()
            })
            .unwrap();
        assert_eq!(total, 1);
        assert!(items[0].title.contains("剪贴板"));

        // Chinese 2-char substring fallback
        let (items, total) = db
            .query_items(&QueryParams {
                search: Some("中文".to_owned()),
                ..QueryParams::default()
            })
            .unwrap();
        assert_eq!(total, 1);
        assert!(items[0].plain_text.as_deref().unwrap().contains("中文"));

        // Type filter
        let (links, total) = db
            .query_items(&QueryParams {
                item_type: Some("link".to_owned()),
                ..QueryParams::default()
            })
            .unwrap();
        assert_eq!(total, 1);
        assert_eq!(links[0].item_type, ClipType::Link);
    }

    #[test]
    fn pinboards_and_retention_preserve_pinned_items() {
        let db = Database::open_in_memory().unwrap();
        let pb = db.create_pinboard("Snippets", Some("#0891B2")).unwrap();
        assert_eq!(pb.name, "Snippets");

        let pinned = db
            .upsert_clip(make_text_record("pinned secret", 100, true))
            .unwrap();
        let board_item = db
            .upsert_clip(make_text_record("board snippet", 200, false))
            .unwrap();
        db.assign_pinboard(&board_item.id, &pb.id).unwrap();

        let old_unpinned = db
            .upsert_clip(make_text_record("old item", 300, false))
            .unwrap();
        let new_unpinned_1 = db
            .upsert_clip(make_text_record("new item 1", 900_000_000, false))
            .unwrap();
        let new_unpinned_2 = db
            .upsert_clip(make_text_record("new item 2", 900_000_100, false))
            .unwrap();

        let (filtered, total) = db
            .query_items(&QueryParams {
                pinboard_id: Some(pb.id.clone()),
                ..QueryParams::default()
            })
            .unwrap();
        assert_eq!(total, 1);
        assert_eq!(filtered[0].id, board_item.id);
        assert_eq!(filtered[0].pinboard_ids, vec![pb.id.clone()]);

        // Enforce retention: max 1 unpinned item, 30 days relative to 900_000_200
        let removed = db.enforce_retention_at(1, 30, 900_000_200).unwrap();
        assert_eq!(removed, 2);
        assert!(db.get_item(&pinned.id).unwrap().is_some());
        assert!(db.get_item(&board_item.id).unwrap().is_some());
        assert!(db.get_item(&new_unpinned_2.id).unwrap().is_some());
        assert!(db.get_item(&old_unpinned.id).unwrap().is_none());
        assert!(db.get_item(&new_unpinned_1.id).unwrap().is_none());

        // Clear history preserving pinned & pinboard items
        let cleared = db.clear_history(true).unwrap();
        assert_eq!(cleared, 1);
        assert!(db.get_item(&pinned.id).unwrap().is_some());
        assert!(db.get_item(&board_item.id).unwrap().is_some());

        let boards = db.list_pinboards().unwrap();
        assert_eq!(boards[0].item_count, 1);
        assert!(db.remove_from_pinboard(&board_item.id, &pb.id).unwrap());
        assert!(db.delete_pinboard(&pb.id).unwrap());
    }

    #[test]
    fn settings_roundtrip_and_rename_edit_pin() {
        let db = Database::open_in_memory().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.theme = "dark".to_owned();
        settings.retention_days = 14;
        settings.max_items = 250;
        let saved = db.save_settings(&settings).unwrap();
        assert_eq!(saved.theme, "dark");
        assert_eq!(db.get_settings().unwrap().retention_days, 14);

        let item = db
            .upsert_clip(make_text_record("initial body", 1000, false))
            .unwrap();
        let renamed = db.rename_item(&item.id, "Custom Title").unwrap();
        assert_eq!(renamed.title, "Custom Title");

        let edited = db
            .update_item_text(&item.id, "https://example.org/updated")
            .unwrap();
        assert_eq!(edited.item_type, ClipType::Link);
        assert_eq!(edited.metadata.domain.as_deref(), Some("example.org"));

        let pinned = db.toggle_pin(&item.id).unwrap();
        assert!(pinned.is_pinned);
    }
}
