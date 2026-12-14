use super::{CLIP_SELECT_COLUMNS, Database, row_to_clip_item, row_to_pinboard};
use crate::error::Result;
use crate::model::{ClipItem, Pinboard, SyncStatus, now_ms};
use rusqlite::{OptionalExtension, Transaction, params};

impl Database {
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
        let sql = format!(
            "SELECT {CLIP_SELECT_COLUMNS}
             FROM clip_items
             WHERE updated_at >= ?1
             ORDER BY updated_at ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut items = stmt
            .query_map(params![since_ms], row_to_clip_item)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        self.hydrate_pinboard_ids(&mut items)?;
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
            if !remote_wins_lww(
                eff_updated,
                remote.deleted_at.is_some(),
                local_updated,
                local_deleted.is_some(),
            ) {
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
            if !remote_wins_lww(
                remote.updated_at,
                remote.deleted_at.is_some(),
                local.updated_at,
                local.deleted_at.is_some(),
            ) {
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
            let merged_masked = if remote.deleted_at.is_some() {
                false
            } else {
                remote.is_masked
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
                     is_masked = ?15,
                     use_count = ?16,
                     created_at = ?17,
                     captured_at = ?18,
                     updated_at = ?19,
                     last_used_at = COALESCE(?20, last_used_at),
                     deleted_at = ?21
                 WHERE id = ?22",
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
                    i64::from(merged_masked),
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
                assign_active_pinboards(&tx, &local.id, &remote.pinboard_ids, remote.updated_at)?;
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
                    source_app_icon, source_accent, is_pinned, is_masked, use_count, created_at,
                    captured_at, updated_at, last_used_at, deleted_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17, ?18,
                    ?19, ?20, ?21, ?22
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
                    i64::from(remote.is_masked),
                    remote.use_count as i64,
                    remote.created_at,
                    remote_captured,
                    remote.updated_at,
                    remote.last_used_at,
                    remote.deleted_at,
                ],
            )?;
            if remote.deleted_at.is_none() {
                assign_active_pinboards(&tx, &remote.id, &remote.pinboard_ids, remote.updated_at)?;
            }
            tx.commit()?;
            Ok((true, remote.deleted_at.is_some()))
        }
    }
}

fn remote_wins_lww(
    remote_updated: i64,
    remote_deleted: bool,
    local_updated: i64,
    local_deleted: bool,
) -> bool {
    remote_updated > local_updated
        || (remote_updated == local_updated && remote_deleted && !local_deleted)
}

fn assign_active_pinboards(
    tx: &Transaction<'_>,
    clip_id: &str,
    board_ids: &[String],
    pinned_at: i64,
) -> Result<()> {
    for board_id in board_ids {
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
                params![board_id, clip_id, pinned_at],
            )?;
        }
    }
    Ok(())
}
