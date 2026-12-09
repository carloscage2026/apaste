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
    classifier::{classify_files, classify_text_and_html, derive_app_accent, sha256_hex},
    model::{
        AppSettings, ClipItem, ClipMetadata, ClipType, IgnoredApp, NewClipRecord, Pinboard,
        QueryParams, S3Config,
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
const S3_CONFIG_KEY: &str = "s3_config";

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

        if current_version < 2 {
            let tx = conn.transaction()?;
            apply_migration_v2(&tx)?;
            tx.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (2, ?1)",
                params![now_ms()],
            )?;
            tx.commit()?;
        }

        if current_version < 3 {
            let tx = conn.transaction()?;
            apply_migration_v3(&tx)?;
            tx.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (3, ?1)",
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
                    captured_at = ?1,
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
                    id, content_hash, item_type, title, custom_title, plain_text, rich_content,
                    blob_path, thumb_path, metadata_json,
                    source_app_id, source_app_name, source_app_icon, source_accent,
                    is_pinned, use_count, created_at, captured_at, updated_at, last_used_at, deleted_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, NULL, ?5, ?6,
                    ?7, ?8, ?9,
                    ?10, ?11, ?12, ?13,
                    ?14, 1, ?15, ?15, ?15, NULL, NULL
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
                    "EXISTS (SELECT 1 FROM pinboard_items pi JOIN pinboards p ON p.id = pi.pinboard_id WHERE pi.clip_id = c.id AND pi.pinboard_id = ?{} AND p.deleted_at IS NULL)",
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
                c.id, c.content_hash, c.item_type, c.title, c.custom_title, c.plain_text, c.rich_content,
                c.blob_path, c.thumb_path, c.metadata_json,
                c.source_app_id, c.source_app_name, c.source_app_icon, c.source_accent,
                c.is_pinned, c.use_count, c.created_at, c.captured_at, c.updated_at, c.last_used_at, c.deleted_at
            FROM clip_items c
            WHERE {where_sql}
            ORDER BY c.captured_at DESC, c.rowid DESC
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

    /// Soft-deletes a clipboard item by ID so deletions propagate across synced devices.
    ///
    /// Returns `true` if an active row was marked deleted.
    pub fn delete_item(&self, id: &str) -> Result<bool, DbError> {
        let conn = self.lock_conn()?;
        let now = now_ms();
        let affected = conn.execute(
            "
            UPDATE clip_items
            SET deleted_at = MAX(updated_at + 1, ?1),
                updated_at = MAX(updated_at + 1, ?1)
            WHERE id = ?2 AND deleted_at IS NULL
            ",
            params![now, id],
        )?;
        Ok(affected > 0)
    }

    /// Renames a clipboard item's custom display title without changing its chronological order.
    ///
    /// Passing a blank/whitespace-only `title` clears the custom name and restores the auto-generated title.
    pub fn rename_item(&self, id: &str, title: &str) -> Result<ClipItem, DbError> {
        let conn = self.lock_conn()?;
        let existing = fetch_item_by_id(&conn, id)?
            .ok_or_else(|| DbError::NotFound(format!("clip item {id}")))?;
        let trimmed = title.trim();
        let (next_title, next_custom_title) = if trimmed.is_empty() {
            (derive_default_title(&existing), None)
        } else {
            (trimmed.to_owned(), Some(trimmed.to_owned()))
        };
        let affected = conn.execute(
            "
            UPDATE clip_items
            SET title = ?1,
                custom_title = ?2,
                updated_at = MAX(updated_at + 1, ?3)
            WHERE id = ?4 AND deleted_at IS NULL
            ",
            params![next_title, next_custom_title, now_ms(), id],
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
                let preserved_title = if existing.custom_title.is_some() {
                    existing.title.clone()
                } else {
                    classified.title
                };
                (
                    classified.item_type,
                    preserved_title,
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
                updated_at = MAX(updated_at + 1, ?7)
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
            SET is_pinned = CASE WHEN is_pinned = 0 THEN 1 ELSE 0 END,
                updated_at = MAX(updated_at + 1, ?1)
            WHERE id = ?2 AND deleted_at IS NULL
            ",
            params![now_ms(), id],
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
                WHERE deleted_at IS NULL
                  AND is_pinned = 0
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

    /// Lists all active pinboards ordered by `sort_order`, `created_at`.
    pub fn list_pinboards(&self) -> Result<Vec<Pinboard>, DbError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "
            SELECT
                p.id, p.name, p.color, p.sort_order, p.created_at, p.updated_at, p.deleted_at,
                (
                    SELECT COUNT(*)
                    FROM pinboard_items pi
                    JOIN clip_items c ON c.id = pi.clip_id
                    WHERE pi.pinboard_id = p.id AND c.deleted_at IS NULL
                ) AS item_count
            FROM pinboards p
            WHERE p.deleted_at IS NULL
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
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM pinboards WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        conn.execute(
            "
            INSERT INTO pinboards (id, name, color, sort_order, created_at, updated_at, deleted_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?5, NULL)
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
            "
            UPDATE pinboards
            SET name = ?1,
                color = ?2,
                sort_order = ?3,
                updated_at = MAX(updated_at + 1, ?4)
            WHERE id = ?5 AND deleted_at IS NULL
            ",
            params![next_name, next_color, next_order, now_ms(), id],
        )?;
        fetch_pinboard_by_id(&conn, id)?.ok_or_else(|| DbError::NotFound(format!("pinboard {id}")))
    }

    /// Atomically reorders active pinboards according to `ordered_ids` and returns the updated list.
    ///
    /// Unknown/deleted IDs are ignored, duplicates are collapsed, and any active pinboard omitted
    /// from `ordered_ids` is appended in its existing relative order.
    pub fn reorder_pinboards(&self, ordered_ids: &[String]) -> Result<Vec<Pinboard>, DbError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let mut current: Vec<(String, i64)> = Vec::new();
        {
            let mut stmt = tx.prepare(
                "
                SELECT id, sort_order
                FROM pinboards
                WHERE deleted_at IS NULL
                ORDER BY sort_order ASC, created_at ASC
                ",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                current.push(row?);
            }
        }

        let current_orders: HashMap<&str, i64> = current
            .iter()
            .map(|(id, order)| (id.as_str(), *order))
            .collect();

        let mut seen: HashSet<String> = HashSet::with_capacity(current.len());
        let mut final_ids: Vec<String> = Vec::with_capacity(current.len());

        for raw_id in ordered_ids {
            let trimmed = raw_id.trim();
            if current_orders.contains_key(trimmed) && seen.insert(trimmed.to_owned()) {
                final_ids.push(trimmed.to_owned());
            }
        }

        for (id, _) in &current {
            if seen.insert(id.clone()) {
                final_ids.push(id.clone());
            }
        }

        let now = now_ms();
        for (idx, id) in final_ids.iter().enumerate() {
            let next_order = idx as i64;
            if current_orders.get(id.as_str()).copied() != Some(next_order) {
                tx.execute(
                    "
                    UPDATE pinboards
                    SET sort_order = ?1,
                        updated_at = MAX(updated_at + 1, ?2)
                    WHERE id = ?3 AND deleted_at IS NULL
                    ",
                    params![next_order, now, id],
                )?;
            }
        }

        tx.commit()?;
        drop(conn);
        self.list_pinboards()
    }

    /// Soft-deletes a pinboard by ID and removes its clip associations.
    pub fn delete_pinboard(&self, id: &str) -> Result<bool, DbError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let now = now_ms();
        let affected = tx.execute(
            "
            UPDATE pinboards
            SET deleted_at = MAX(updated_at + 1, ?1),
                updated_at = MAX(updated_at + 1, ?1)
            WHERE id = ?2 AND deleted_at IS NULL
            ",
            params![now, id],
        )?;
        if affected > 0 {
            tx.execute(
                "
                UPDATE clip_items
                SET updated_at = MAX(updated_at + 1, ?1)
                WHERE id IN (SELECT clip_id FROM pinboard_items WHERE pinboard_id = ?2)
                  AND deleted_at IS NULL
                ",
                params![now, id],
            )?;
            tx.execute(
                "DELETE FROM pinboard_items WHERE pinboard_id = ?1",
                params![id],
            )?;
        }
        tx.commit()?;
        Ok(affected > 0)
    }

    /// Assigns a clip item to a pinboard (idempotent).
    pub fn assign_pinboard(&self, clip_id: &str, pinboard_id: &str) -> Result<bool, DbError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        if fetch_item_by_id(&tx, clip_id)?.is_none() {
            return Err(DbError::NotFound(format!("clip item {clip_id}")));
        }
        if fetch_pinboard_by_id(&tx, pinboard_id)?.is_none() {
            return Err(DbError::NotFound(format!("pinboard {pinboard_id}")));
        }
        let next_order: i64 = tx.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM pinboard_items WHERE pinboard_id = ?1",
            params![pinboard_id],
            |row| row.get(0),
        )?;
        let now = now_ms();
        let affected = tx.execute(
            "
            INSERT OR IGNORE INTO pinboard_items (pinboard_id, clip_id, sort_order, pinned_at)
            VALUES (?1, ?2, ?3, ?4)
            ",
            params![pinboard_id, clip_id, next_order, now],
        )?;
        if affected > 0 {
            tx.execute(
                "
                UPDATE clip_items
                SET updated_at = MAX(updated_at + 1, ?1)
                WHERE id = ?2 AND deleted_at IS NULL
                ",
                params![now, clip_id],
            )?;
        }
        tx.commit()?;
        Ok(affected > 0)
    }

    /// Removes a clip item from a pinboard.
    pub fn remove_from_pinboard(&self, clip_id: &str, pinboard_id: &str) -> Result<bool, DbError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let affected = tx.execute(
            "DELETE FROM pinboard_items WHERE clip_id = ?1 AND pinboard_id = ?2",
            params![clip_id, pinboard_id],
        )?;
        if affected > 0 {
            tx.execute(
                "
                UPDATE clip_items
                SET updated_at = MAX(updated_at + 1, ?1)
                WHERE id = ?2 AND deleted_at IS NULL
                ",
                params![now_ms(), clip_id],
            )?;
        }
        tx.commit()?;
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
        normalized.display_mode = match normalized.display_mode.trim().to_ascii_lowercase().as_str()
        {
            "cursor" => "cursor".to_owned(),
            "primary" => "primary".to_owned(),
            _ => "active_window".to_owned(),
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

    /// Loads persisted [`S3Config`] (without secrets) or returns defaults if not yet configured.
    pub fn get_s3_config(&self) -> Result<S3Config, DbError> {
        let conn = self.lock_conn()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = ?1",
                params![S3_CONFIG_KEY],
                |row| row.get(0),
            )
            .optional()?;
        match json {
            Some(raw) => {
                let mut cfg: S3Config = serde_json::from_str(&raw)?;
                cfg.has_secret_key = false;
                cfg.has_passphrase = false;
                Ok(cfg)
            }
            None => Ok(S3Config::default()),
        }
    }

    /// Normalizes and persists non-secret [`S3Config`] fields in `app_settings`.
    pub fn save_s3_config(&self, config: &S3Config) -> Result<S3Config, DbError> {
        let normalized = normalize_s3_config(config);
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
            params![S3_CONFIG_KEY, value_json, now_ms()],
        )?;
        Ok(normalized)
    }

    /// Lists all clips modified at or after `since_ms`, including soft-deleted tombstones.
    pub fn list_all_clips_for_sync(&self, since_ms: i64) -> Result<Vec<ClipItem>, DbError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "
            SELECT
                c.id, c.content_hash, c.item_type, c.title, c.custom_title, c.plain_text, c.rich_content,
                c.blob_path, c.thumb_path, c.metadata_json,
                c.source_app_id, c.source_app_name, c.source_app_icon, c.source_accent,
                c.is_pinned, c.use_count, c.created_at, c.captured_at, c.updated_at, c.last_used_at, c.deleted_at
            FROM clip_items c
            WHERE c.updated_at >= ?1
            ORDER BY c.updated_at ASC, c.rowid ASC
            ",
        )?;
        let rows = stmt.query_map(params![since_ms], row_to_clip_item)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        attach_pinboard_ids(&conn, &mut items)?;
        Ok(items)
    }

    /// Lists all pinboards modified at or after `since_ms`, including soft-deleted tombstones.
    pub fn list_all_pinboards_for_sync(&self, since_ms: i64) -> Result<Vec<Pinboard>, DbError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "
            SELECT
                p.id, p.name, p.color, p.sort_order, p.created_at, p.updated_at, p.deleted_at,
                (
                    SELECT COUNT(*)
                    FROM pinboard_items pi
                    JOIN clip_items c ON c.id = pi.clip_id
                    WHERE pi.pinboard_id = p.id AND c.deleted_at IS NULL
                ) AS item_count
            FROM pinboards p
            WHERE p.updated_at >= ?1
            ORDER BY p.updated_at ASC, p.rowid ASC
            ",
        )?;
        let rows = stmt.query_map(params![since_ms], row_to_pinboard)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Applies a remote [`Pinboard`] snapshot using last-writer-wins (`updated_at`).
    ///
    /// Returns `true` if the local database changed.
    pub fn apply_remote_pinboard(&self, board: &Pinboard) -> Result<bool, DbError> {
        let effective_updated = board
            .updated_at
            .max(board.created_at)
            .max(board.deleted_at.unwrap_or(0));

        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let existing: Option<(i64, Option<i64>)> = tx
            .query_row(
                "SELECT updated_at, deleted_at FROM pinboards WHERE id = ?1",
                params![board.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        let changed = match existing {
            Some((local_updated, local_deleted)) => {
                let remote_wins = effective_updated > local_updated
                    || (effective_updated == local_updated
                        && board.deleted_at.is_some()
                        && local_deleted.is_none());
                if !remote_wins {
                    false
                } else {
                    tx.execute(
                        "
                        UPDATE pinboards
                        SET name = ?1,
                            color = ?2,
                            sort_order = ?3,
                            created_at = ?4,
                            updated_at = ?5,
                            deleted_at = ?6
                        WHERE id = ?7
                        ",
                        params![
                            board.name,
                            board.color,
                            board.sort_order,
                            board.created_at,
                            effective_updated,
                            board.deleted_at,
                            board.id,
                        ],
                    )?;
                    if board.deleted_at.is_some() {
                        tx.execute(
                            "DELETE FROM pinboard_items WHERE pinboard_id = ?1",
                            params![board.id],
                        )?;
                    }
                    true
                }
            }
            None => {
                tx.execute(
                    "
                    INSERT INTO pinboards (
                        id, name, color, sort_order, created_at, updated_at, deleted_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                    ",
                    params![
                        board.id,
                        board.name,
                        board.color,
                        board.sort_order,
                        board.created_at,
                        effective_updated,
                        board.deleted_at,
                    ],
                )?;
                true
            }
        };

        tx.commit()?;
        Ok(changed)
    }

    /// Applies a remote [`ClipItem`] snapshot using LWW (`updated_at`), content-hash merging,
    /// and pinboard association syncing.
    ///
    /// Returns `true` if the local database changed.
    pub fn apply_remote_clip(&self, item: &ClipItem) -> Result<bool, DbError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let metadata_json = serde_json::to_string(&item.metadata)?;
        let existing_by_id: Option<(i64, Option<i64>, i64, i64, i64)> = tx
            .query_row(
                "
                SELECT updated_at, deleted_at, is_pinned, use_count, created_at
                FROM clip_items
                WHERE id = ?1
                ",
                params![item.id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .optional()?;

        if let Some((local_updated, local_deleted, local_pinned, local_use_count, local_created)) =
            existing_by_id
        {
            if local_deleted.is_some() && item.deleted_at.is_some() {
                return Ok(false);
            }
            let remote_wins = item.updated_at > local_updated
                || (item.updated_at == local_updated
                    && item.deleted_at.is_some()
                    && local_deleted.is_none());
            if !remote_wins {
                return Ok(false);
            }

            let merged_pinned = if item.deleted_at.is_some() {
                item.is_pinned
            } else {
                item.is_pinned || local_pinned != 0
            };
            let merged_use_count = local_use_count.max(item.use_count as i64);
            let merged_created = local_created.min(item.created_at);
            let remote_captured = if item.captured_at > 0 {
                item.captured_at
            } else {
                item.updated_at.max(item.created_at)
            };

            tx.execute(
                "
                UPDATE clip_items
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
                WHERE id = ?21
                ",
                params![
                    item.content_hash,
                    item.item_type.as_str(),
                    item.title,
                    item.custom_title,
                    item.plain_text,
                    item.rich_content,
                    item.blob_path,
                    item.thumb_path,
                    metadata_json,
                    item.source_app_id,
                    item.source_app_name,
                    item.source_app_icon,
                    item.source_accent,
                    i64::from(merged_pinned),
                    merged_use_count,
                    merged_created,
                    remote_captured,
                    item.updated_at,
                    item.last_used_at,
                    item.deleted_at,
                    item.id,
                ],
            )?;

            if item.deleted_at.is_some() {
                tx.execute(
                    "DELETE FROM pinboard_items WHERE clip_id = ?1",
                    params![item.id],
                )?;
            } else {
                sync_clip_pinboards(&tx, &item.id, &item.pinboard_ids, item.updated_at)?;
            }

            tx.commit()?;
            return Ok(true);
        }

        let existing_by_hash: Option<(String, i64, Option<i64>, i64, i64, i64)> = tx
            .query_row(
                "
                SELECT id, updated_at, deleted_at, is_pinned, use_count, created_at
                FROM clip_items
                WHERE content_hash = ?1
                ORDER BY updated_at DESC, rowid DESC
                LIMIT 1
                ",
                params![item.content_hash],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .optional()?;

        if let Some((
            local_id,
            local_updated,
            local_deleted,
            local_pinned,
            local_use_count,
            local_created,
        )) = existing_by_hash
        {
            if local_deleted.is_some() && item.deleted_at.is_some() {
                return Ok(false);
            }
            let remote_wins = item.updated_at > local_updated
                || (item.updated_at == local_updated
                    && item.deleted_at.is_some()
                    && local_deleted.is_none());
            if !remote_wins {
                return Ok(false);
            }

            let merged_pinned = if item.deleted_at.is_some() {
                item.is_pinned
            } else {
                item.is_pinned || local_pinned != 0
            };
            let merged_use_count = local_use_count.max(item.use_count as i64);
            let merged_created = local_created.min(item.created_at);
            let remote_captured = if item.captured_at > 0 {
                item.captured_at
            } else {
                item.updated_at.max(item.created_at)
            };

            tx.execute(
                "
                UPDATE clip_items
                SET item_type = ?1,
                    title = ?2,
                    custom_title = ?3,
                    plain_text = ?4,
                    rich_content = ?5,
                    blob_path = COALESCE(?6, blob_path),
                    thumb_path = COALESCE(?7, thumb_path),
                    metadata_json = ?8,
                    source_app_id = COALESCE(?9, source_app_id),
                    source_app_name = COALESCE(?10, source_app_name),
                    source_app_icon = COALESCE(?11, source_app_icon),
                    source_accent = COALESCE(?12, source_accent),
                    is_pinned = ?13,
                    use_count = ?14,
                    created_at = ?15,
                    captured_at = ?16,
                    updated_at = ?17,
                    last_used_at = COALESCE(?18, last_used_at),
                    deleted_at = ?19
                WHERE id = ?20
                ",
                params![
                    item.item_type.as_str(),
                    item.title,
                    item.custom_title,
                    item.plain_text,
                    item.rich_content,
                    item.blob_path,
                    item.thumb_path,
                    metadata_json,
                    item.source_app_id,
                    item.source_app_name,
                    item.source_app_icon,
                    item.source_accent,
                    i64::from(merged_pinned),
                    merged_use_count,
                    merged_created,
                    remote_captured,
                    item.updated_at,
                    item.last_used_at,
                    item.deleted_at,
                    local_id,
                ],
            )?;

            if item.deleted_at.is_some() {
                tx.execute(
                    "DELETE FROM pinboard_items WHERE clip_id = ?1",
                    params![local_id],
                )?;
            } else {
                sync_clip_pinboards(&tx, &local_id, &item.pinboard_ids, item.updated_at)?;
            }

            tx.commit()?;
            return Ok(true);
        }

        let remote_captured = if item.captured_at > 0 {
            item.captured_at
        } else {
            item.updated_at.max(item.created_at)
        };

        tx.execute(
            "
            INSERT INTO clip_items (
                id, content_hash, item_type, title, custom_title, plain_text, rich_content,
                blob_path, thumb_path, metadata_json,
                source_app_id, source_app_name, source_app_icon, source_accent,
                is_pinned, use_count, created_at, captured_at, updated_at, last_used_at, deleted_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10,
                ?11, ?12, ?13, ?14,
                ?15, ?16, ?17, ?18, ?19, ?20, ?21
            )
            ",
            params![
                item.id,
                item.content_hash,
                item.item_type.as_str(),
                item.title,
                item.custom_title,
                item.plain_text,
                item.rich_content,
                item.blob_path,
                item.thumb_path,
                metadata_json,
                item.source_app_id,
                item.source_app_name,
                item.source_app_icon,
                item.source_accent,
                i64::from(item.is_pinned),
                item.use_count as i64,
                item.created_at,
                remote_captured,
                item.updated_at,
                item.last_used_at,
                item.deleted_at,
            ],
        )?;

        if item.deleted_at.is_none() {
            sync_clip_pinboards(&tx, &item.id, &item.pinboard_ids, item.updated_at)?;
        }

        tx.commit()?;
        Ok(true)
    }

    /// Updates local `blob_path` and `thumb_path` on a clip without changing `updated_at`.
    pub fn update_clip_media_paths(
        &self,
        id: &str,
        blob_path: Option<&str>,
        thumb_path: Option<&str>,
    ) -> Result<(), DbError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE clip_items SET blob_path = ?1, thumb_path = ?2 WHERE id = ?3",
            params![blob_path, thumb_path, id],
        )?;
        Ok(())
    }

    /// Reads a sync metadata string value by key.
    pub fn get_sync_meta(&self, key: &str) -> Result<Option<String>, DbError> {
        let conn = self.lock_conn()?;
        let val: Option<String> = conn
            .query_row(
                "SELECT value FROM sync_meta WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(val)
    }

    /// Stores or updates a sync metadata string value by key.
    pub fn set_sync_meta(&self, key: &str, value: &str) -> Result<(), DbError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "
            INSERT INTO sync_meta (key, value)
            VALUES (?1, ?2)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value
            ",
            params![key, value],
        )?;
        Ok(())
    }

    /// Removes a sync metadata entry by key.
    pub fn delete_sync_meta(&self, key: &str) -> Result<(), DbError> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM sync_meta WHERE key = ?1", params![key])?;
        Ok(())
    }

    /// Returns whether a content-addressed media blob hash has already been uploaded to S3.
    pub fn is_blob_uploaded(&self, content_hash: &str) -> Result<bool, DbError> {
        let conn = self.lock_conn()?;
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM sync_uploaded_blobs WHERE content_hash = ?1",
                params![content_hash],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// Marks a content-addressed media blob hash as uploaded to S3.
    pub fn mark_blob_uploaded(&self, content_hash: &str) -> Result<(), DbError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "
            INSERT INTO sync_uploaded_blobs (content_hash, uploaded_at)
            VALUES (?1, ?2)
            ON CONFLICT(content_hash) DO UPDATE SET uploaded_at = excluded.uploaded_at
            ",
            params![content_hash, now_ms()],
        )?;
        Ok(())
    }

    /// Clears the cached list of uploaded blob hashes (e.g., when switching buckets/prefixes).
    pub fn clear_uploaded_blobs(&self) -> Result<(), DbError> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM sync_uploaded_blobs", [])?;
        Ok(())
    }
}

/// Normalizes an [`S3Config`] for persistence and S3 request generation.
#[must_use]
pub fn normalize_s3_config(config: &S3Config) -> S3Config {
    let mut out = config.clone();
    out.endpoint = out.endpoint.trim().trim_end_matches('/').to_owned();
    let region = out.region.trim();
    out.region = if region.is_empty() {
        "us-east-1".to_owned()
    } else {
        region.to_owned()
    };
    out.bucket = out.bucket.trim().to_owned();
    let trimmed_prefix = out.prefix.trim().trim_start_matches('/');
    out.prefix = if trimmed_prefix.is_empty() {
        String::new()
    } else if trimmed_prefix.ends_with('/') {
        trimmed_prefix.to_owned()
    } else {
        format!("{trimmed_prefix}/")
    };
    out.access_key_id = out.access_key_id.trim().to_owned();
    out.has_secret_key = false;
    out.has_passphrase = false;
    out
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

fn apply_migration_v2(tx: &Transaction<'_>) -> Result<(), DbError> {
    let mut existing_cols = HashSet::new();
    {
        let mut stmt = tx.prepare("PRAGMA table_info(pinboards)")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for col in rows {
            existing_cols.insert(col?);
        }
    }

    if !existing_cols.contains("updated_at") {
        tx.execute_batch(
            "
            ALTER TABLE pinboards ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;
            UPDATE pinboards SET updated_at = created_at WHERE updated_at = 0;
            ",
        )?;
    }

    if !existing_cols.contains("deleted_at") {
        tx.execute_batch("ALTER TABLE pinboards ADD COLUMN deleted_at INTEGER;")?;
    }

    tx.execute_batch(
        "
        CREATE INDEX IF NOT EXISTS idx_pinboards_updated_at ON pinboards (updated_at DESC);

        CREATE TABLE IF NOT EXISTS sync_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sync_uploaded_blobs (
            content_hash TEXT PRIMARY KEY,
            uploaded_at INTEGER NOT NULL
        );
        ",
    )?;
    Ok(())
}

fn apply_migration_v3(tx: &Transaction<'_>) -> Result<(), DbError> {
    let mut existing_cols = HashSet::new();
    {
        let mut stmt = tx.prepare("PRAGMA table_info(clip_items)")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for col in rows {
            existing_cols.insert(col?);
        }
    }

    if !existing_cols.contains("custom_title") {
        tx.execute_batch("ALTER TABLE clip_items ADD COLUMN custom_title TEXT;")?;
    }

    if !existing_cols.contains("captured_at") {
        tx.execute_batch(
            "
            ALTER TABLE clip_items ADD COLUMN captured_at INTEGER NOT NULL DEFAULT 0;
            UPDATE clip_items SET captured_at = updated_at WHERE captured_at = 0;
            ",
        )?;
    }

    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_clip_items_captured_at ON clip_items (captured_at DESC);",
    )?;
    Ok(())
}

fn derive_default_title(item: &ClipItem) -> String {
    match item.item_type {
        ClipType::Image => match (item.metadata.width, item.metadata.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => format!("Image ({w}x{h})"),
            _ => "Image".to_owned(),
        },
        ClipType::File => {
            let paths = item.metadata.file_paths.clone().unwrap_or_else(|| {
                item.plain_text
                    .as_deref()
                    .map(|t| {
                        t.lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default()
            });
            classify_files(&paths).title
        }
        _ => classify_text_and_html(item.plain_text.as_deref(), item.rich_content.as_deref()).title,
    }
}

fn sync_clip_pinboards(
    tx: &Transaction<'_>,
    clip_id: &str,
    pinboard_ids: &[String],
    pinned_at: i64,
) -> Result<(), DbError> {
    tx.execute(
        "DELETE FROM pinboard_items WHERE clip_id = ?1",
        params![clip_id],
    )?;
    for (idx, pb_id) in pinboard_ids.iter().enumerate() {
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM pinboards WHERE id = ?1 AND deleted_at IS NULL",
                params![pb_id],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_some() {
            tx.execute(
                "
                INSERT OR IGNORE INTO pinboard_items (pinboard_id, clip_id, sort_order, pinned_at)
                VALUES (?1, ?2, ?3, ?4)
                ",
                params![pb_id, clip_id, idx as i64, pinned_at],
            )?;
        }
    }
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
                c.id, c.content_hash, c.item_type, c.title, c.custom_title, c.plain_text, c.rich_content,
                c.blob_path, c.thumb_path, c.metadata_json,
                c.source_app_id, c.source_app_name, c.source_app_icon, c.source_accent,
                c.is_pinned, c.use_count, c.created_at, c.captured_at, c.updated_at, c.last_used_at, c.deleted_at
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
        WHERE p.deleted_at IS NULL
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
    let metadata_raw: String = row.get(9)?;
    let metadata: ClipMetadata = serde_json::from_str(&metadata_raw).unwrap_or_default();
    let is_pinned_int: i64 = row.get(14)?;
    let use_count_int: i64 = row.get(15)?;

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
        is_pinned: is_pinned_int != 0,
        use_count: use_count_int.max(0) as u64,
        created_at: row.get(16)?,
        captured_at: row.get(17)?,
        updated_at: row.get(18)?,
        last_used_at: row.get(19)?,
        deleted_at: row.get(20)?,
        pinboard_ids: Vec::new(),
    })
}

fn fetch_pinboard_by_id(conn: &Connection, id: &str) -> Result<Option<Pinboard>, DbError> {
    Ok(conn
        .query_row(
            "
            SELECT
                p.id, p.name, p.color, p.sort_order, p.created_at, p.updated_at, p.deleted_at,
                (
                    SELECT COUNT(*)
                    FROM pinboard_items pi
                    JOIN clip_items c ON c.id = pi.clip_id
                    WHERE pi.pinboard_id = p.id AND c.deleted_at IS NULL
                ) AS item_count
            FROM pinboards p
            WHERE p.id = ?1 AND p.deleted_at IS NULL
            ",
            params![id],
            row_to_pinboard,
        )
        .optional()?)
}

fn row_to_pinboard(row: &rusqlite::Row<'_>) -> rusqlite::Result<Pinboard> {
    let item_count_int: i64 = row.get(7)?;
    Ok(Pinboard {
        id: row.get(0)?,
        name: row.get(1)?,
        color: row.get(2)?,
        sort_order: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
        deleted_at: row.get(6)?,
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

    #[test]
    fn migration_v1_to_v2_is_idempotent_and_backfills_pinboards() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v1.sqlite3");

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE schema_migrations (
                    version INTEGER PRIMARY KEY,
                    applied_at INTEGER NOT NULL
                );
                ",
            )
            .unwrap();
            let tx = conn.unchecked_transaction().unwrap();
            apply_migration_v1(&tx).unwrap();
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, 1000)",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO pinboards (id, name, color, sort_order, created_at) VALUES ('pb-1', 'Work', '#2563EB', 0, 5555)",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
        }

        // Open with Database::open -> runs migration v2 automatically
        let db = Database::open(&db_path).unwrap();
        let boards = db.list_pinboards().unwrap();
        assert_eq!(boards.len(), 1);
        assert_eq!(boards[0].id, "pb-1");
        assert_eq!(boards[0].created_at, 5555);
        assert_eq!(boards[0].updated_at, 5555);
        assert_eq!(boards[0].deleted_at, None);

        // Re-opening is completely idempotent
        drop(db);
        let db2 = Database::open(&db_path).unwrap();
        assert_eq!(db2.list_pinboards().unwrap().len(), 1);
        db2.set_sync_meta("cursor", "42").unwrap();
        assert_eq!(db2.get_sync_meta("cursor").unwrap().as_deref(), Some("42"));
        assert!(!db2.is_blob_uploaded("abc").unwrap());
        db2.mark_blob_uploaded("abc").unwrap();
        assert!(db2.is_blob_uploaded("abc").unwrap());
        db2.clear_uploaded_blobs().unwrap();
        assert!(!db2.is_blob_uploaded("abc").unwrap());
    }

    #[test]
    fn soft_deletes_and_lww_sync_merge_by_content_hash() {
        let db_a = Database::open_in_memory().unwrap();
        let db_b = Database::open_in_memory().unwrap();

        let pb_a = db_a.create_pinboard("Snippets", Some("#059669")).unwrap();
        let clip_a = db_a
            .upsert_clip(make_text_record("shared snippet", 1000, false))
            .unwrap();
        db_a.assign_pinboard(&clip_a.id, &pb_a.id).unwrap();

        // Device B independently copied the exact same content earlier (t=500, different UUID)
        let clip_b = db_b
            .upsert_clip(make_text_record("shared snippet", 500, false))
            .unwrap();
        assert_ne!(clip_a.id, clip_b.id);

        // Sync A -> B: pinboard first, then clip (should merge into clip_b by content_hash)
        let boards_a = db_a.list_all_pinboards_for_sync(0).unwrap();
        for b in &boards_a {
            assert!(db_b.apply_remote_pinboard(b).unwrap());
        }
        let clips_a = db_a.list_all_clips_for_sync(0).unwrap();
        for c in &clips_a {
            assert!(db_b.apply_remote_clip(c).unwrap());
            // Second identical apply returns false (no change)
            assert!(!db_b.apply_remote_clip(c).unwrap());
        }

        let (b_items, b_total) = db_b.query_items(&QueryParams::default()).unwrap();
        assert_eq!(b_total, 1);
        assert_eq!(b_items[0].id, clip_b.id);
        assert_eq!(b_items[0].pinboard_ids, vec![pb_a.id.clone()]);

        // Soft delete on Device A emits tombstone in sync query but hides from UI queries
        assert!(db_a.delete_item(&clip_a.id).unwrap());
        assert!(!db_a.delete_item(&clip_a.id).unwrap());
        assert!(db_a.get_item(&clip_a.id).unwrap().is_none());
        assert_eq!(db_a.query_items(&QueryParams::default()).unwrap().1, 0);

        let tombstones = db_a.list_all_clips_for_sync(clip_a.updated_at).unwrap();
        assert_eq!(tombstones.len(), 1);
        assert!(tombstones[0].deleted_at.is_some());

        // Applying tombstone on Device B hides clip_b
        assert!(db_b.apply_remote_clip(&tombstones[0]).unwrap());
        assert_eq!(db_b.query_items(&QueryParams::default()).unwrap().1, 0);

        // Soft delete pinboard propagates cleanly too
        assert!(db_a.delete_pinboard(&pb_a.id).unwrap());
        assert!(db_a.list_pinboards().unwrap().is_empty());
        let pb_tombstones = db_a.list_all_pinboards_for_sync(0).unwrap();
        assert_eq!(pb_tombstones.len(), 1);
        assert!(pb_tombstones[0].deleted_at.is_some());
        assert!(db_b.apply_remote_pinboard(&pb_tombstones[0]).unwrap());
        assert!(db_b.list_pinboards().unwrap().is_empty());
    }

    #[test]
    fn settings_display_mode_defaults_and_normalizes() {
        let db = Database::open_in_memory().unwrap();

        // Default setting is active_window
        let initial = db.get_settings().unwrap();
        assert_eq!(initial.display_mode, "active_window");

        // Legacy JSON without display_mode deserializes cleanly to active_window
        let legacy: AppSettings =
            serde_json::from_str(r#"{"theme":"dark","max_items":250}"#).unwrap();
        assert_eq!(legacy.display_mode, "active_window");
        assert_eq!(legacy.theme, "dark");

        // Valid modes persist as-is (trimmed & lowercased)
        let mut cursor_cfg = initial.clone();
        cursor_cfg.display_mode = " Cursor ".to_owned();
        let saved_cursor = db.save_settings(&cursor_cfg).unwrap();
        assert_eq!(saved_cursor.display_mode, "cursor");
        assert_eq!(db.get_settings().unwrap().display_mode, "cursor");

        let mut primary_cfg = saved_cursor.clone();
        primary_cfg.display_mode = "PRIMARY".to_owned();
        let saved_primary = db.save_settings(&primary_cfg).unwrap();
        assert_eq!(saved_primary.display_mode, "primary");

        // Invalid mode falls back safely to active_window
        let mut invalid_cfg = saved_primary;
        invalid_cfg.display_mode = "unknown_mode".to_owned();
        let saved_invalid = db.save_settings(&invalid_cfg).unwrap();
        assert_eq!(saved_invalid.display_mode, "active_window");
    }

    #[test]
    fn rename_preserves_order_supports_search_and_clear() {
        let db = Database::open_in_memory().unwrap();
        let older = db
            .upsert_clip(make_text_record("ssh root@10.0.0.1", 1000, false))
            .unwrap();
        let newer = db
            .upsert_clip(make_text_record("second clip body", 2000, false))
            .unwrap();

        assert_eq!(older.custom_title, None);
        assert_eq!(older.captured_at, 1000);
        assert_eq!(newer.captured_at, 2000);

        // Rename older clip: order must remain [newer, older], custom_title set, updated_at bumped
        let renamed = db.rename_item(&older.id, "生产服务器SSH").unwrap();
        assert_eq!(renamed.title, "生产服务器SSH");
        assert_eq!(renamed.custom_title.as_deref(), Some("生产服务器SSH"));
        assert_eq!(renamed.captured_at, 1000);
        assert!(renamed.updated_at > older.updated_at);

        let (all_items, total) = db.query_items(&QueryParams::default()).unwrap();
        assert_eq!(total, 2);
        assert_eq!(all_items[0].id, newer.id);
        assert_eq!(all_items[1].id, older.id);

        // Search by 3+ char Chinese custom name (FTS5 trigram)
        let (found_fts, total_fts) = db
            .query_items(&QueryParams {
                search: Some("生产服务".to_owned()),
                ..QueryParams::default()
            })
            .unwrap();
        assert_eq!(total_fts, 1);
        assert_eq!(found_fts[0].id, older.id);

        // Search by 2-char Chinese custom name (short-term fallback)
        let (found_short, total_short) = db
            .query_items(&QueryParams {
                search: Some("生产".to_owned()),
                ..QueryParams::default()
            })
            .unwrap();
        assert_eq!(total_short, 1);
        assert_eq!(found_short[0].id, older.id);

        // Search by original content still matches
        let (found_orig, total_orig) = db
            .query_items(&QueryParams {
                search: Some("10.0.0.1".to_owned()),
                ..QueryParams::default()
            })
            .unwrap();
        assert_eq!(total_orig, 1);
        assert_eq!(found_orig[0].id, older.id);

        // Editing text preserves custom_title
        let edited = db.update_item_text(&older.id, "ssh root@10.0.0.2").unwrap();
        assert_eq!(edited.title, "生产服务器SSH");
        assert_eq!(edited.custom_title.as_deref(), Some("生产服务器SSH"));

        // Clearing custom name restores default title and removes old custom name from search
        let cleared = db.rename_item(&older.id, "   ").unwrap();
        assert_eq!(cleared.custom_title, None);
        assert_eq!(cleared.title, "ssh root@10.0.0.2");
        assert_eq!(cleared.captured_at, 1000);

        let (_, total_old_name) = db
            .query_items(&QueryParams {
                search: Some("生产服务器".to_owned()),
                ..QueryParams::default()
            })
            .unwrap();
        assert_eq!(total_old_name, 0);
    }

    #[test]
    fn reorder_pinboards_is_atomic_and_tolerant() {
        let db = Database::open_in_memory().unwrap();
        let a = db.create_pinboard("Alpha", Some("#2563EB")).unwrap();
        let b = db.create_pinboard("Beta", Some("#059669")).unwrap();
        let c = db.create_pinboard("Gamma", Some("#D97706")).unwrap();

        assert_eq!(
            db.list_pinboards()
                .unwrap()
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            vec![a.id.as_str(), b.id.as_str(), c.id.as_str()]
        );

        // Reorder with duplicate, unknown ID, and omitted board `b`
        let reordered = db
            .reorder_pinboards(&[
                c.id.clone(),
                "non-existent".to_owned(),
                c.id.clone(),
                a.id.clone(),
            ])
            .unwrap();
        assert_eq!(
            reordered.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec![c.id.as_str(), a.id.as_str(), b.id.as_str()]
        );
        assert_eq!(reordered[0].sort_order, 0);
        assert_eq!(reordered[1].sort_order, 1);
        assert_eq!(reordered[2].sort_order, 2);

        // Persisted order matches on subsequent list
        let listed = db.list_pinboards().unwrap();
        assert_eq!(
            listed.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec![c.id.as_str(), a.id.as_str(), b.id.as_str()]
        );
    }
}
