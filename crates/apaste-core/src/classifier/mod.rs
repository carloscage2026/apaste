mod code;
mod color;

pub use code::detect_code_language;
pub use color::parse_color_hex;

use crate::model::{ClipMetadata, ClipType};
use sha2::{Digest, Sha256};

/// 12-color deterministic palette for source app header accents and default pinboards.
pub const APP_ACCENT_PALETTE: [&str; 12] = [
    "#2563EB", "#0891B2", "#0D9488", "#059669", "#65A30D", "#D97706", "#EA580C", "#DC2626",
    "#E11D48", "#C026D3", "#9333EA", "#4F46E5",
];

/// Output of classifying text/HTML clipboard content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifiedText {
    pub item_type: ClipType,
    pub title: String,
    pub plain_text: String,
    pub rich_content: Option<String>,
    pub metadata: ClipMetadata,
    pub content_hash: String,
}

/// Encode arbitrary bytes as lowercase hexadecimal.
pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Compute lowercase hex SHA-256 of arbitrary bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

/// Deterministic accent color derived from an application ID or pinboard name.
pub fn derive_app_accent(seed: &str) -> &'static str {
    let normalized = seed.trim().to_ascii_lowercase();
    let digest = Sha256::digest(normalized.as_bytes());
    let idx = usize::from(digest[0]) % APP_ACCENT_PALETTE.len();
    APP_ACCENT_PALETTE[idx]
}

/// Compute content hash for a file list.
pub fn hash_file_paths(paths: &[String]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"files:");
    hasher.update(paths.join("\n").as_bytes());
    hex_lower(&hasher.finalize())
}

/// Compute content hash for rich text (plain + NUL + HTML).
pub fn hash_rich_text(plain: &str, html: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"rich:");
    hasher.update(plain.as_bytes());
    hasher.update([0u8]);
    hasher.update(html.as_bytes());
    hex_lower(&hasher.finalize())
}

/// Extract filename basename across both `/` and `\` path separators.
pub fn path_basename(path: &str) -> &str {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
}

/// Derive a clean title for a file clip.
pub fn make_files_title(paths: &[String]) -> String {
    let Some(first) = paths.first() else {
        return "Files".to_owned();
    };
    let base = path_basename(first);
    if base.is_empty() {
        return "Files".to_owned();
    }
    if paths.len() == 1 {
        truncate_chars(base, 120)
    } else {
        truncate_chars(&format!("{base} (+{})", paths.len() - 1), 120)
    }
}

/// Derive a single-line title from text with 120 Unicode scalar limit.
pub fn make_title(text: &str, fallback: &str) -> String {
    let first_line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first_line.is_empty() {
        return fallback.to_owned();
    }
    truncate_chars(first_line, 120)
}

/// Derive the default title for a clip when `custom_title` is cleared.
pub fn derive_default_title(
    item_type: ClipType,
    plain_text: Option<&str>,
    metadata: &ClipMetadata,
) -> String {
    match item_type {
        ClipType::File => metadata
            .file_paths
            .as_deref()
            .map(make_files_title)
            .unwrap_or_else(|| "Files".to_owned()),
        ClipType::Image => match (metadata.width, metadata.height) {
            (Some(w), Some(h)) => format!("Image ({w}x{h})"),
            _ => "Image".to_owned(),
        },
        ClipType::Color => {
            let hex = metadata.color_hex.as_deref().unwrap_or("#000000");
            let raw = plain_text.unwrap_or("").trim();
            if raw.is_empty() || raw.eq_ignore_ascii_case(hex) {
                hex.to_owned()
            } else {
                truncate_chars(&format!("{raw} ({hex})"), 120)
            }
        }
        ClipType::Code => make_title(plain_text.unwrap_or(""), "Code Snippet"),
        ClipType::RichText => make_title(plain_text.unwrap_or(""), "Rich Text"),
        ClipType::Link | ClipType::Text => make_title(plain_text.unwrap_or(""), "Empty Text"),
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let count = input.chars().count();
    if count <= max_chars {
        return input.to_owned();
    }
    if max_chars <= 3 {
        return input.chars().take(max_chars).collect();
    }
    let mut out: String = input.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

/// Classify plain text and optional HTML following the strict priority order:
/// `Color` -> `Link` -> `Code` -> `RichText` -> `Text`.
pub fn classify_text_and_html(
    plain_text: Option<&str>,
    html: Option<&str>,
) -> Option<ClassifiedText> {
    let derived_plain = match plain_text {
        Some(t) if !t.trim().is_empty() => t.to_owned(),
        _ => html.map(strip_html_tags).unwrap_or_default(),
    };

    if derived_plain.trim().is_empty() && html.is_none_or(|h| h.trim().is_empty()) {
        return None;
    }

    let trimmed = derived_plain.trim();
    let char_count = Some(derived_plain.chars().count() as u64);
    let line_count = Some(derived_plain.lines().count().max(1) as u64);

    // 1. Color
    if let Some(color_hex) = parse_color_hex(trimmed) {
        let title = if trimmed.eq_ignore_ascii_case(&color_hex) {
            color_hex.clone()
        } else {
            truncate_chars(&format!("{trimmed} ({color_hex})"), 120)
        };
        let metadata = ClipMetadata {
            color_hex: Some(color_hex),
            char_count,
            line_count,
            ..ClipMetadata::default()
        };
        let content_hash = sha256_hex(derived_plain.as_bytes());
        return Some(ClassifiedText {
            item_type: ClipType::Color,
            title,
            plain_text: derived_plain,
            rich_content: None,
            metadata,
            content_hash,
        });
    }

    // 2. Link
    if let Some(domain) = parse_url_domain(trimmed) {
        let metadata = ClipMetadata {
            domain: Some(domain),
            char_count,
            line_count,
            ..ClipMetadata::default()
        };
        let title = make_title(trimmed, "Link");
        let content_hash = sha256_hex(derived_plain.as_bytes());
        return Some(ClassifiedText {
            item_type: ClipType::Link,
            title,
            plain_text: derived_plain,
            rich_content: None,
            metadata,
            content_hash,
        });
    }

    // 3. Code
    if let Some(language) = detect_code_language(&derived_plain) {
        let metadata = ClipMetadata {
            language: Some(language.to_owned()),
            char_count,
            line_count,
            ..ClipMetadata::default()
        };
        let title = make_title(&derived_plain, "Code Snippet");
        let content_hash = sha256_hex(derived_plain.as_bytes());
        return Some(ClassifiedText {
            item_type: ClipType::Code,
            title,
            plain_text: derived_plain,
            rich_content: None,
            metadata,
            content_hash,
        });
    }

    // 4. RichText
    if let Some(raw_html) = html
        && has_meaningful_html_markup(raw_html)
    {
        let metadata = ClipMetadata {
            char_count,
            line_count,
            ..ClipMetadata::default()
        };
        let title = make_title(&derived_plain, "Rich Text");
        let content_hash = hash_rich_text(&derived_plain, raw_html);
        return Some(ClassifiedText {
            item_type: ClipType::RichText,
            title,
            plain_text: derived_plain,
            rich_content: Some(raw_html.to_owned()),
            metadata,
            content_hash,
        });
    }

    // 5. Text
    let metadata = ClipMetadata {
        char_count,
        line_count,
        ..ClipMetadata::default()
    };
    let title = make_title(&derived_plain, "Empty Text");
    let content_hash = sha256_hex(derived_plain.as_bytes());
    Some(ClassifiedText {
        item_type: ClipType::Text,
        title,
        plain_text: derived_plain,
        rich_content: None,
        metadata,
        content_hash,
    })
}

/// Strip HTML tags into readable plain text with block newlines and entity decoding.
pub fn strip_html_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars().peekable();
    let mut skip_tag: Option<&'static str> = None;
    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut tag = String::new();
            for tc in chars.by_ref() {
                if tc == '>' {
                    break;
                }
                tag.push(tc);
            }
            let lower = tag.trim().to_ascii_lowercase();
            let tag_name = lower.split_whitespace().next().unwrap_or("");
            if let Some(active_skip) = skip_tag {
                if tag_name == active_skip {
                    skip_tag = None;
                }
                continue;
            }
            if tag_name == "style" {
                skip_tag = Some("/style");
                continue;
            }
            if tag_name == "script" {
                skip_tag = Some("/script");
                continue;
            }
            if matches!(
                tag_name,
                "br" | "br/" | "/p" | "/div" | "/li" | "/tr" | "/h1" | "/h2" | "/h3"
            ) && !out.ends_with('\n')
            {
                out.push('\n');
            }
        } else if skip_tag.is_none() {
            out.push(ch);
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim()
        .to_owned()
}

/// Returns true if HTML contains actual markup beyond bare `<meta charset=...>` wrappers.
pub fn has_meaningful_html_markup(html: &str) -> bool {
    let stripped = html
        .replace("<meta charset='utf-8'>", "")
        .replace("<meta charset=\"utf-8\">", "")
        .replace("<meta charset='UTF-8'>", "")
        .replace("<meta charset=\"UTF-8\">", "");
    let trimmed = stripped.trim();
    trimmed.contains('<') && trimmed.contains('>')
}

/// Extract normalized lowercase host from a single-line HTTP/HTTPS URL.
pub fn parse_url_domain(input: &str) -> Option<String> {
    if input.is_empty() || input.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = input.to_ascii_lowercase();
    let rest = if lower.starts_with("http://") {
        &input[7..]
    } else if lower.starts_with("https://") {
        &input[8..]
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    if host_port.is_empty() {
        return None;
    }
    let host = if let Some(after_bracket) = host_port.strip_prefix('[') {
        let (ipv6, tail) = after_bracket.split_once(']')?;
        if let Some(port) = tail.strip_prefix(':') {
            if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
        } else if !tail.is_empty() {
            return None;
        }
        ipv6
    } else if let Some((h, port)) = host_port.rsplit_once(':') {
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        h
    } else {
        host_port
    };

    if host.is_empty() {
        return None;
    }
    let host_lower = host.to_ascii_lowercase();
    if !(host_lower == "localhost" || host_lower.contains('.') || host_lower.contains(':')) {
        return None;
    }
    if !host_lower
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'))
    {
        return None;
    }
    Some(host_lower)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls_with_ports_and_ipv6() {
        assert_eq!(
            parse_url_domain("https://User:Pass@Example.COM:8443/path?a=1"),
            Some("example.com".to_owned())
        );
        assert_eq!(
            parse_url_domain("http://[::1]:3000/api"),
            Some("::1".to_owned())
        );
        assert_eq!(
            parse_url_domain("https://localhost/test"),
            Some("localhost".to_owned())
        );
        assert_eq!(parse_url_domain("not a url"), None);
    }

    #[test]
    fn classifies_priority_order() {
        let color = classify_text_and_html(Some("#2563eb"), None).unwrap();
        assert_eq!(color.item_type, ClipType::Color);
        assert_eq!(color.metadata.color_hex.as_deref(), Some("#2563EB"));

        let link = classify_text_and_html(Some("https://gpui-kit.com/docs"), None).unwrap();
        assert_eq!(link.item_type, ClipType::Link);
        assert_eq!(link.metadata.domain.as_deref(), Some("gpui-kit.com"));

        let rust = classify_text_and_html(Some("pub fn hello() -> i32 { 42 }"), None).unwrap();
        assert_eq!(rust.item_type, ClipType::Code);
        assert_eq!(rust.metadata.language.as_deref(), Some("rust"));

        let rich = classify_text_and_html(Some("Hello"), Some("<p><b>Hello</b></p>")).unwrap();
        assert_eq!(rich.item_type, ClipType::RichText);

        let plain = classify_text_and_html(Some("Just plain text"), None).unwrap();
        assert_eq!(plain.item_type, ClipType::Text);
    }
}
