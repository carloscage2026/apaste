use super::{CLIP_SELECT_COLUMNS, Database, NewClipRecord, row_to_clip_item};
use crate::classifier::{classify_text_and_html, derive_default_title, sha256_hex};
use crate::error::{CoreError, Result};
use crate::model::{ClipItem, ClipType, now_ms};
use rusqlite::{OptionalExtension, params};
use std::collections::HashSet;
use uuid::Uuid;

impl Database {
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
        let sql = format!("SELECT {CLIP_SELECT_COLUMNS} FROM clip_items WHERE id = ?1");
        let mut item = self
            .conn
            .query_row(&sql, params![id], row_to_clip_item)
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

    pub fn toggle_mask(&mut self, id: &str) -> Result<ClipItem> {
        let ts = now_ms();
        let changed = self.conn.execute(
            "UPDATE clip_items
             SET is_masked = CASE WHEN is_masked = 0 THEN 1 ELSE 0 END,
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
}
