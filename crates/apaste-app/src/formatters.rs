use apaste_core::model::{ClipItem, ClipType};
use chrono::{Local, TimeZone};
use rust_i18n::t;

const SECS_PER_MINUTE: i64 = 60;
const SECS_PER_HOUR: i64 = 3_600;
const SECS_PER_DAY: i64 = 86_400;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * 1024;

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
    let diff_secs = (now_ms - ts_ms).max(0) / 1000;
    let is_zh = rust_i18n::locale().starts_with("zh");

    if diff_secs < SECS_PER_MINUTE {
        if is_zh {
            "刚刚".to_owned()
        } else {
            "now".to_owned()
        }
    } else if diff_secs < SECS_PER_HOUR {
        let mins = diff_secs / SECS_PER_MINUTE;
        if is_zh {
            format!("{mins}分钟前")
        } else {
            format!("{mins}m")
        }
    } else if diff_secs < SECS_PER_DAY {
        let hours = diff_secs / SECS_PER_HOUR;
        if is_zh {
            format!("{hours}小时前")
        } else {
            format!("{hours}h")
        }
    } else {
        let days = diff_secs / SECS_PER_DAY;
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
    if bytes < KIB {
        format!("{bytes} B")
    } else if bytes < MIB {
        format!("{:.1} KB", bytes as f64 / KIB as f64)
    } else {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    }
}

fn clip_char_count(clip: &ClipItem) -> u64 {
    clip.metadata.char_count.unwrap_or_else(|| {
        clip.plain_text
            .as_deref()
            .unwrap_or(&clip.title)
            .chars()
            .count() as u64
    })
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
                t!("card.chars", count = clip_char_count(clip)).into_owned()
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
        _ => t!("card.chars", count = clip_char_count(clip)).into_owned(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use apaste_core::model::ClipMetadata;

    fn sample_clip(item_type: ClipType) -> ClipItem {
        ClipItem {
            id: "clip-1".to_owned(),
            content_hash: "hash".to_owned(),
            item_type,
            title: "fallback".to_owned(),
            custom_title: None,
            plain_text: Some("hello world".to_owned()),
            rich_content: None,
            blob_path: None,
            thumb_path: None,
            metadata: ClipMetadata::default(),
            source_app_id: None,
            source_app_name: None,
            source_app_icon: None,
            source_accent: None,
            is_pinned: false,
            is_masked: false,
            use_count: 1,
            created_at: 0,
            captured_at: 0,
            updated_at: 0,
            last_used_at: None,
            deleted_at: None,
            pinboard_ids: Vec::new(),
        }
    }

    #[test]
    fn formats_byte_sizes_across_units() {
        assert_eq!(format_byte_size(0), "0 B");
        assert_eq!(format_byte_size(1023), "1023 B");
        assert_eq!(format_byte_size(1024), "1.0 KB");
        assert_eq!(format_byte_size(1536), "1.5 KB");
        assert_eq!(format_byte_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_byte_size(5 * 1024 * 1024 / 2), "2.5 MB");
    }

    #[test]
    fn formats_relative_time_clamping_future_timestamps() {
        let now = 10 * SECS_PER_DAY * 1000;
        let _prev = rust_i18n::locale().to_string();
        rust_i18n::set_locale("en");
        assert_eq!(format_relative_time(now + 5_000, now), "now");
        assert_eq!(format_relative_time(now - 59_000, now), "now");
        assert_eq!(format_relative_time(now - 120_000, now), "2m");
        assert_eq!(
            format_relative_time(now - 3 * SECS_PER_HOUR * 1000, now),
            "3h"
        );
        assert_eq!(
            format_relative_time(now - 4 * SECS_PER_DAY * 1000, now),
            "4d"
        );

        rust_i18n::set_locale("zh-CN");
        assert_eq!(format_relative_time(now - 10_000, now), "刚刚");
        assert_eq!(format_relative_time(now - 300_000, now), "5分钟前");
        assert_eq!(
            format_relative_time(now - 2 * SECS_PER_HOUR * 1000, now),
            "2小时前"
        );
        assert_eq!(
            format_relative_time(now - 3 * SECS_PER_DAY * 1000, now),
            "3天前"
        );
        rust_i18n::set_locale(&_prev);
    }

    #[test]
    fn formats_clip_metrics_for_each_type() {
        let mut img = sample_clip(ClipType::Image);
        img.metadata.byte_size = Some(2048);
        assert_eq!(format_clip_metric(&img), "2.0 KB");

        img.metadata.byte_size = None;
        img.metadata.width = Some(1920);
        img.metadata.height = Some(1080);
        assert_eq!(format_clip_metric(&img), "1920 × 1080");

        let mut text = sample_clip(ClipType::Text);
        assert_eq!(clip_char_count(&text), 11);
        text.metadata.char_count = Some(42);
        assert_eq!(clip_char_count(&text), 42);
    }

    #[test]
    fn quick_index_labels_cover_one_through_nine() {
        assert!(quick_index_label(0).is_some());
        assert!(quick_index_label(8).is_some());
        assert!(quick_index_label(9).is_none());
    }
}
