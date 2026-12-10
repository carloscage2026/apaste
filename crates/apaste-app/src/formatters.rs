use apaste_core::model::{ClipItem, ClipType};
use chrono::{Local, TimeZone};
use rust_i18n::t;

/// Localized label for a `ClipType`.
pub fn clip_type_label(item_type: ClipType) -> String {
    match item_type {
        ClipType::Text => t!("types.text").into_owned(),
        ClipType::Link => t!("types.link").into_owned(),
        ClipType::Image => t!("types.image").into_owned(),
        ClipType::File => t!("types.file").into_owned(),
        ClipType::Color => t!("types.color").into_owned(),
        ClipType::Code => t!("types.code").into_owned(),
        ClipType::RichText => t!("types.rich_text").into_owned(),
    }
}

/// Format a Unix-ms timestamp into compact relative time (`now` / `5m` / `2h` / `3d`).
pub fn format_relative_time(ts_ms: i64, now_ms: i64) -> String {
    let diff_secs = ((now_ms - ts_ms).max(0)) / 1000;
    let is_zh = rust_i18n::locale().starts_with("zh");
    if diff_secs < 60 {
        if is_zh {
            "刚刚".to_owned()
        } else {
            "now".to_owned()
        }
    } else if diff_secs < 3600 {
        let mins = diff_secs / 60;
        if is_zh {
            format!("{mins}分钟前")
        } else {
            format!("{mins}m")
        }
    } else if diff_secs < 86_400 {
        let hours = diff_secs / 3600;
        if is_zh {
            format!("{hours}小时前")
        } else {
            format!("{hours}h")
        }
    } else {
        let days = diff_secs / 86_400;
        if is_zh {
            format!("{days}天前")
        } else {
            format!("{days}d")
        }
    }
}

/// Format a Unix-ms timestamp as a local absolute date-time string.
pub fn format_absolute_time(ts_ms: i64) -> String {
    match Local.timestamp_millis_opt(ts_ms).single() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        None => "-".to_owned(),
    }
}

/// Format byte sizes (`0 B`, `12.4 KB`, `3.2 MB`).
pub fn format_byte_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Footer metric string matching aPaste's per-type formatting.
pub fn format_clip_metric(clip: &ClipItem) -> String {
    match clip.item_type {
        ClipType::File => {
            let count = clip.metadata.file_paths.as_ref().map_or(0, Vec::len);
            t!("card.files", count = count).into_owned()
        }
        ClipType::Code => {
            if let Some(lines) = clip.metadata.line_count {
                t!("card.lines", count = lines).into_owned()
            } else {
                let chars = clip.metadata.char_count.unwrap_or_else(|| {
                    clip.plain_text
                        .as_deref()
                        .unwrap_or(&clip.title)
                        .chars()
                        .count() as u64
                });
                t!("card.chars", count = chars).into_owned()
            }
        }
        ClipType::Image => {
            if let Some(size) = clip.metadata.byte_size {
                format_byte_size(size)
            } else if let (Some(w), Some(h)) = (clip.metadata.width, clip.metadata.height) {
                format!("{w} × {h}")
            } else {
                t!("types.image").into_owned()
            }
        }
        _ => {
            let chars = clip.metadata.char_count.unwrap_or_else(|| {
                clip.plain_text
                    .as_deref()
                    .unwrap_or(&clip.title)
                    .chars()
                    .count() as u64
            });
            t!("card.chars", count = chars).into_owned()
        }
    }
}

/// Quick-paste keycap label for indices `0..9` (`⌘1..⌘9` on macOS, `Ctrl+1..Ctrl+9` elsewhere).
pub fn quick_index_label(index: usize) -> Option<String> {
    if index >= 9 {
        return None;
    }
    let n = index + 1;
    if cfg!(target_os = "macos") {
        Some(format!("⌘{n}"))
    } else {
        Some(format!("Ctrl+{n}"))
    }
}
