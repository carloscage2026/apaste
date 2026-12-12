use super::{CLIP_SELECT_COLUMNS_ALIASED, Database, row_to_clip_item};
use crate::error::Result;
use crate::model::{ClipItem, ClipType, QueryParams, QueryResult};
use rusqlite::params_from_iter;
use rusqlite::types::Value;

impl Database {
    /// Hybrid FTS5 trigram + `<3`-char `instr(lower(...))` search, filtered by type & pinboard.
    pub fn query_items(&self, params_in: &QueryParams) -> Result<QueryResult> {
        let mut conditions = vec!["c.deleted_at IS NULL".to_owned()];
        let mut values: Vec<Value> = Vec::new();

        append_type_filter(params_in.item_type.as_deref(), &mut conditions, &mut values);
        append_pinboard_filter(
            params_in.pinboard_id.as_deref(),
            &mut conditions,
            &mut values,
        );
        append_search_filters(params_in.search.as_deref(), &mut conditions, &mut values);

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
            "SELECT {CLIP_SELECT_COLUMNS_ALIASED}
             FROM clip_items c
             WHERE {where_clause}
             ORDER BY c.captured_at DESC, c.rowid DESC
             LIMIT ? OFFSET ?"
        );

        let mut stmt = self.conn.prepare(&data_sql)?;
        let mut items: Vec<ClipItem> = stmt
            .query_map(params_from_iter(query_values.iter()), row_to_clip_item)?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        self.hydrate_pinboard_ids(&mut items)?;

        Ok(QueryResult {
            items,
            total: total.max(0) as u64,
        })
    }
}

fn append_type_filter(
    item_type: Option<&str>,
    conditions: &mut Vec<String>,
    values: &mut Vec<Value>,
) {
    let Some(item_type) = item_type.map(str::trim) else {
        return;
    };
    if item_type.is_empty() || item_type.eq_ignore_ascii_case("all") {
        return;
    }
    if let Some(parsed) = ClipType::parse_lossy(item_type) {
        conditions.push("c.item_type = ?".to_owned());
        values.push(Value::Text(parsed.as_str().to_owned()));
    } else {
        conditions.push("1 = 0".to_owned());
    }
}

fn append_pinboard_filter(
    pinboard_id: Option<&str>,
    conditions: &mut Vec<String>,
    values: &mut Vec<Value>,
) {
    let Some(pinboard_id) = pinboard_id.map(str::trim) else {
        return;
    };
    if pinboard_id.is_empty() || pinboard_id.eq_ignore_ascii_case("all") {
        return;
    }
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

fn append_search_filters(
    search: Option<&str>,
    conditions: &mut Vec<String>,
    values: &mut Vec<Value>,
) {
    let Some(search) = search.map(str::trim) else {
        return;
    };
    if search.is_empty() {
        return;
    }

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
            "c.rowid IN (SELECT rowid FROM clip_items_fts WHERE clip_items_fts MATCH ?)".to_owned(),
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
