mod clips;
mod pinboards;
mod schema;
mod search;
mod settings;
mod sync;

#[cfg(test)]
mod tests;

use crate::error::Result;
use crate::model::{ClipItem, ClipMetadata, ClipType, Pinboard};
use rusqlite::types::Value;
use rusqlite::{Connection, params_from_iter};
use std::collections::HashMap;
use std::path::Path;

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

/// SQLite + FTS5 persistence store with v1–v4 schema compatibility.
pub struct Database {
    pub(super) conn: Connection,
}

pub(super) const CLIP_SELECT_COLUMNS: &str = "\
    id, content_hash, item_type, title, custom_title, plain_text, rich_content, \
    blob_path, thumb_path, metadata_json, source_app_id, source_app_name, \
    source_app_icon, source_accent, is_pinned, is_masked, use_count, created_at, \
    captured_at, updated_at, last_used_at, deleted_at";

pub(super) const CLIP_SELECT_COLUMNS_ALIASED: &str = "\
    c.id, c.content_hash, c.item_type, c.title, c.custom_title, c.plain_text, \
    c.rich_content, c.blob_path, c.thumb_path, c.metadata_json, c.source_app_id, \
    c.source_app_name, c.source_app_icon, c.source_accent, c.is_pinned, \
    c.is_masked, c.use_count, c.created_at, c.captured_at, c.updated_at, \
    c.last_used_at, c.deleted_at";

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

    pub(super) fn load_pinboard_ids_for_clips(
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

    pub(super) fn hydrate_pinboard_ids(&self, items: &mut [ClipItem]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let ids: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
        let mut pin_map = self.load_pinboard_ids_for_clips(&ids)?;
        for item in items {
            item.pinboard_ids = pin_map.remove(&item.id).unwrap_or_default();
        }
        Ok(())
    }
}

pub(super) fn row_to_clip_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipItem> {
    let type_str: String = row.get(2)?;
    let item_type = ClipType::parse_lossy(&type_str).unwrap_or(ClipType::Text);
    let metadata_json: String = row.get(9)?;
    let metadata: ClipMetadata = serde_json::from_str(&metadata_json).unwrap_or_default();
    let is_pinned: i64 = row.get(14)?;
    let is_masked: i64 = row.get(15)?;
    let use_count: i64 = row.get(16)?;
    let created_at: i64 = row.get(17)?;
    let captured_at: i64 = row.get(18)?;
    let updated_at: i64 = row.get(19)?;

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
        is_masked: is_masked != 0,
        use_count: use_count.max(0) as u64,
        created_at,
        captured_at: if captured_at > 0 {
            captured_at
        } else {
            updated_at
        },
        updated_at,
        last_used_at: row.get(20)?,
        deleted_at: row.get(21)?,
        pinboard_ids: Vec::new(),
    })
}

pub(super) fn row_to_pinboard(row: &rusqlite::Row<'_>) -> rusqlite::Result<Pinboard> {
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
