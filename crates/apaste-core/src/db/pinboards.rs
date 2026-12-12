use super::{Database, row_to_pinboard};
use crate::classifier::derive_app_accent;
use crate::error::{CoreError, Result};
use crate::model::{Pinboard, now_ms};
use rusqlite::{OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

impl Database {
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

    fn get_active_pinboard(&self, id: &str) -> Result<Option<Pinboard>> {
        Ok(self
            .conn
            .query_row(
                "SELECT p.id, p.name, p.color, p.sort_order, p.created_at, p.updated_at, p.deleted_at,
                        (SELECT COUNT(*) FROM pinboard_items pi
                         JOIN clip_items c ON c.id = pi.clip_id
                         WHERE pi.pinboard_id = p.id AND c.deleted_at IS NULL) AS item_count
                 FROM pinboards p
                 WHERE p.id = ?1 AND p.deleted_at IS NULL",
                params![id],
                row_to_pinboard,
            )
            .optional()?)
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
            .get_active_pinboard(id)?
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

        self.get_active_pinboard(id)?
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
}
