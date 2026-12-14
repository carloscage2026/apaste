#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::classifier::classify_text_and_html;
use crate::model::QueryParams;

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

#[test]
fn update_pinboard_updates_single_board_preserving_item_count() {
    let mut db = Database::open_in_memory().unwrap();
    let board = db.create_pinboard("Initial", Some("#2563EB")).unwrap();
    let clip = db.upsert_clip(text_record("attached")).unwrap();
    db.assign_pinboard(&clip.id, &board.id).unwrap();

    let updated = db
        .update_pinboard(&board.id, Some("Renamed"), Some("#059669"), Some(3))
        .unwrap();
    assert_eq!(updated.name, "Renamed");
    assert_eq!(updated.color, "#059669");
    assert_eq!(updated.sort_order, 3);
    assert_eq!(updated.item_count, 1);
}

#[test]
fn toggle_mask_preserves_order_survives_dedup_and_stays_searchable() {
    let mut db = Database::open_in_memory().unwrap();
    let a = db
        .upsert_clip(text_record("sk-secret-token-alpha"))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let b = db.upsert_clip(text_record("public note beta")).unwrap();
    assert!(!a.is_masked);

    let masked = db.toggle_mask(&a.id).unwrap();
    assert!(masked.is_masked);
    assert_eq!(masked.captured_at, a.captured_at);
    assert!(masked.updated_at > a.updated_at);

    // Order by captured_at is unchanged by toggle_mask.
    let list = db.query_items(&QueryParams::default()).unwrap().items;
    assert_eq!(list[0].id, b.id);
    assert_eq!(list[1].id, a.id);

    // Re-capturing identical content preserves is_masked = true.
    let deduped = db
        .upsert_clip(text_record("sk-secret-token-alpha"))
        .unwrap();
    assert_eq!(deduped.id, a.id);
    assert!(deduped.is_masked);

    // Masked clips remain searchable via FTS5.
    let found = db
        .query_items(&QueryParams {
            search: Some("secret-token".to_owned()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(found.total, 1);
    assert!(found.items[0].is_masked);

    let unmasked = db.toggle_mask(&a.id).unwrap();
    assert!(!unmasked.is_masked);
}

#[test]
fn apply_remote_clip_syncs_is_masked_and_deserializes_legacy_json() {
    let mut db = Database::open_in_memory().unwrap();
    let clip = db.upsert_clip(text_record("api key payload")).unwrap();

    // Legacy JSON without `is_masked` deserializes safely as false.
    let mut val = serde_json::to_value(&clip).unwrap();
    val.as_object_mut().unwrap().remove("is_masked");
    let legacy: ClipItem = serde_json::from_value(val).unwrap();
    assert!(!legacy.is_masked);

    // Remote mask = true wins via LWW.
    let mut remote_masked = clip.clone();
    remote_masked.is_masked = true;
    remote_masked.updated_at = clip.updated_at + 1000;
    let (applied, _) = db.apply_remote_clip(&remote_masked).unwrap();
    assert!(applied);
    assert!(db.get_active_item(&clip.id).unwrap().unwrap().is_masked);

    // Remote mask = false wins via LWW.
    let mut remote_unmasked = remote_masked.clone();
    remote_unmasked.is_masked = false;
    remote_unmasked.updated_at = remote_masked.updated_at + 1000;
    let (applied2, _) = db.apply_remote_clip(&remote_unmasked).unwrap();
    assert!(applied2);
    assert!(!db.get_active_item(&clip.id).unwrap().unwrap().is_masked);
}
