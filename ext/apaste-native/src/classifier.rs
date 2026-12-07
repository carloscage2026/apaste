//! Smart clipboard content classification, normalization, and hashing.

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::model::{ClipMetadata, ClipType};

/// Curated palette of harmonious, high-contrast accent colors for source apps.
const APP_ACCENT_PALETTE: &[&str] = &[
    "#2563EB", "#0891B2", "#0D9488", "#059669", "#65A30D", "#D97706", "#EA580C", "#DC2626",
    "#E11D48", "#C026D3", "#9333EA", "#4F46E5",
];

/// Output of classifying text/rich-text/file clipboard data.
#[derive(Debug, Clone)]
pub struct ClassifiedText {
    pub content_hash: String,
    pub item_type: ClipType,
    pub title: String,
    pub plain_text: Option<String>,
    pub rich_content: Option<String>,
    pub metadata: ClipMetadata,
}

/// Computes lowercase SHA-256 hex digest of arbitrary bytes.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Derives a deterministic pleasant `#RRGGBB` accent color from an app identifier.
#[must_use]
pub fn derive_app_accent(app_id: &str) -> String {
    let normalized = app_id.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return APP_ACCENT_PALETTE[0].to_owned();
    }
    let digest = Sha256::digest(normalized.as_bytes());
    let idx = (digest[0] as usize) % APP_ACCENT_PALETTE.len();
    APP_ACCENT_PALETTE[idx].to_owned()
}

/// Classifies a file-list clipboard payload.
#[must_use]
pub fn classify_files(paths: &[String]) -> ClassifiedText {
    let cleaned: Vec<String> = paths
        .iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    let joined = cleaned.join("\n");
    let first_name = cleaned
        .first()
        .and_then(|p| {
            Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
        .filter(|n| !n.is_empty())
        .or_else(|| cleaned.first().cloned())
        .unwrap_or_else(|| "Files".to_owned());

    let title = if cleaned.len() > 1 {
        format!("{first_name} (+{})", cleaned.len() - 1)
    } else {
        first_name
    };

    let mut hash_input = Vec::with_capacity(joined.len() + 6);
    hash_input.extend_from_slice(b"files:");
    hash_input.extend_from_slice(joined.as_bytes());

    let metadata = ClipMetadata {
        byte_size: Some(joined.len() as u64),
        file_paths: Some(cleaned),
        char_count: Some(joined.chars().count() as u64),
        line_count: Some(joined.lines().count() as u64),
        ..ClipMetadata::default()
    };

    ClassifiedText {
        content_hash: sha256_hex(&hash_input),
        item_type: ClipType::File,
        title,
        plain_text: if joined.is_empty() {
            None
        } else {
            Some(joined)
        },
        rich_content: None,
        metadata,
    }
}

/// Classifies textual and optional HTML clipboard content.
#[must_use]
pub fn classify_text_and_html(text: Option<&str>, html: Option<&str>) -> ClassifiedText {
    let clean_html = html
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_owned);

    let derived_plain = match text {
        Some(t) if !t.is_empty() => t.to_owned(),
        _ => clean_html
            .as_deref()
            .map(strip_html_tags)
            .unwrap_or_default(),
    };

    let trimmed = derived_plain.trim();
    let byte_size = derived_plain.len() as u64;
    let char_count = derived_plain.chars().count() as u64;
    let line_count = if derived_plain.is_empty() {
        0
    } else {
        derived_plain.lines().count().max(1) as u64
    };

    let mut metadata = ClipMetadata {
        byte_size: Some(byte_size),
        char_count: Some(char_count),
        line_count: Some(line_count),
        ..ClipMetadata::default()
    };

    let item_type = if let Some(color_hex) = parse_color_hex(trimmed) {
        metadata.color_hex = Some(color_hex);
        ClipType::Color
    } else if let Some(domain) = parse_url_domain(trimmed) {
        metadata.domain = Some(domain);
        ClipType::Link
    } else if let Some(lang) = detect_code_language(&derived_plain) {
        metadata.language = Some(lang);
        ClipType::Code
    } else if clean_html
        .as_deref()
        .is_some_and(has_meaningful_html_markup)
    {
        ClipType::RichText
    } else {
        ClipType::Text
    };

    let title = make_title(&derived_plain, item_type, &metadata);

    let content_hash = if item_type == ClipType::RichText {
        let mut buf = Vec::with_capacity(
            derived_plain.len() + clean_html.as_ref().map_or(0, String::len) + 6,
        );
        buf.extend_from_slice(b"rich:");
        buf.extend_from_slice(derived_plain.as_bytes());
        buf.push(0);
        if let Some(h) = &clean_html {
            buf.extend_from_slice(h.as_bytes());
        }
        sha256_hex(&buf)
    } else {
        sha256_hex(derived_plain.as_bytes())
    };

    ClassifiedText {
        content_hash,
        item_type,
        title,
        plain_text: Some(derived_plain),
        rich_content: clean_html,
        metadata,
    }
}

fn make_title(text: &str, item_type: ClipType, metadata: &ClipMetadata) -> String {
    if item_type == ClipType::Color
        && let Some(hex) = &metadata.color_hex
    {
        let trimmed = text.trim();
        if trimmed.eq_ignore_ascii_case(hex) {
            return hex.clone();
        }
        return truncate_chars(&format!("{trimmed} ({hex})"), 120);
    }

    let first_line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first_line.is_empty() {
        return match item_type {
            ClipType::RichText => "Rich Text".to_owned(),
            ClipType::Code => "Code Snippet".to_owned(),
            _ => "Empty Text".to_owned(),
        };
    }
    truncate_chars(first_line, 120)
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let trimmed: String = collected
            .chars()
            .take(max_chars.saturating_sub(3))
            .collect();
        format!("{trimmed}...")
    } else {
        collected
    }
}

fn has_meaningful_html_markup(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    // Ignore trivial clipboard wrapper `<meta charset='utf-8'>` when no formatting tag exists.
    let stripped_meta = lower.replace("<meta charset='utf-8'>", "");
    let stripped_meta = stripped_meta.replace("<meta charset=\"utf-8\">", "");
    let s = stripped_meta.trim();
    s.contains('<') && s.contains('>')
}

/// Extracts plain text from an HTML fragment as a fallback when no plain text is present.
#[must_use]
pub fn strip_html_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in html.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
            continue;
        }
        if ch == '>' && in_tag {
            in_tag = false;
            let tag = tag_buf.trim().to_ascii_lowercase();
            if matches!(
                tag.split_whitespace().next(),
                Some("br" | "br/" | "/p" | "/div" | "/li" | "/tr" | "/h1" | "/h2" | "/h3")
            ) && !out.ends_with('\n')
                && !out.is_empty()
            {
                out.push('\n');
            }
            continue;
        }
        if in_tag {
            tag_buf.push(ch);
        } else {
            out.push(ch);
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .trim()
        .to_owned()
}

/// Parses CSS color expressions (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)`)
/// and normalizes them to `#RRGGBB`.
#[must_use]
pub fn parse_color_hex(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
        return None;
    }

    if let Some(hex_body) = trimmed.strip_prefix('#') {
        return parse_hex_color(hex_body);
    }

    let lower = trimmed.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_rgb_fn(inner);
    }

    if let Some(inner) = lower
        .strip_prefix("hsl(")
        .or_else(|| lower.strip_prefix("hsla("))
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_hsl_fn(inner);
    }

    None
}

fn parse_hex_color(hex_body: &str) -> Option<String> {
    if !hex_body.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let bytes = hex_body.as_bytes();
    match bytes.len() {
        3 | 4 => {
            let r = hex_nibble(bytes[0])?;
            let g = hex_nibble(bytes[1])?;
            let b = hex_nibble(bytes[2])?;
            Some(format!("#{:02X}{:02X}{:02X}", r * 17, g * 17, b * 17))
        }
        6 | 8 => Some(format!("#{}", hex_body[..6].to_ascii_uppercase())),
        _ => None,
    }
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn split_color_args(inner: &str) -> Option<(Vec<&str>, Option<&str>)> {
    let trimmed = inner.trim();
    if trimmed.contains(',') {
        let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        if parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        return match parts.len() {
            3 => Some((parts, None)),
            4 => Some((parts[..3].to_vec(), Some(parts[3]))),
            _ => None,
        };
    }

    if let Some((rgb_part, alpha_part)) = trimmed.split_once('/') {
        let parts: Vec<&str> = rgb_part.split_whitespace().collect();
        let alpha = alpha_part.trim();
        if parts.len() == 3 && !alpha.is_empty() {
            return Some((parts, Some(alpha)));
        }
        return None;
    }

    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() == 3 {
        Some((parts, None))
    } else {
        None
    }
}

fn parse_rgb_fn(inner: &str) -> Option<String> {
    let (channels, alpha) = split_color_args(inner)?;
    if let Some(a) = alpha {
        parse_alpha(a)?;
    }
    let r = parse_rgb_channel(channels[0])?;
    let g = parse_rgb_channel(channels[1])?;
    let b = parse_rgb_channel(channels[2])?;
    Some(format!("#{:02X}{:02X}{:02X}", r, g, b))
}

fn parse_rgb_channel(token: &str) -> Option<u8> {
    if let Some(pct) = token.strip_suffix('%') {
        let v: f64 = pct.trim().parse().ok()?;
        if !(0.0..=100.0).contains(&v) {
            return None;
        }
        return Some(((v / 100.0) * 255.0).round() as u8);
    }
    let v: f64 = token.parse().ok()?;
    if !(0.0..=255.0).contains(&v) {
        return None;
    }
    Some(v.round() as u8)
}

fn parse_alpha(token: &str) -> Option<f64> {
    if let Some(pct) = token.strip_suffix('%') {
        let v: f64 = pct.trim().parse().ok()?;
        return (0.0..=100.0).contains(&v).then_some(v / 100.0);
    }
    let v: f64 = token.parse().ok()?;
    (0.0..=1.0).contains(&v).then_some(v)
}

fn parse_hsl_fn(inner: &str) -> Option<String> {
    let (channels, alpha) = split_color_args(inner)?;
    if let Some(a) = alpha {
        parse_alpha(a)?;
    }
    let h_str = channels[0]
        .strip_suffix("deg")
        .unwrap_or(channels[0])
        .trim();
    let h_deg: f64 = h_str.parse().ok()?;
    if !h_deg.is_finite() {
        return None;
    }
    let s = parse_percent(channels[1])?;
    let l = parse_percent(channels[2])?;

    let (r, g, b) = hsl_to_rgb(h_deg, s, l);
    Some(format!("#{:02X}{:02X}{:02X}", r, g, b))
}

fn parse_percent(token: &str) -> Option<f64> {
    let pct = token.strip_suffix('%')?.trim();
    let v: f64 = pct.parse().ok()?;
    (0.0..=100.0).contains(&v).then_some(v / 100.0)
}

fn hsl_to_rgb(h_deg: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let h = ((h_deg % 360.0) + 360.0) % 360.0 / 360.0;
    if s == 0.0 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let r = hue_to_rgb(p, q, h + 1.0 / 3.0);
    let g = hue_to_rgb(p, q, h);
    let b = hue_to_rgb(p, q, h - 1.0 / 3.0);
    (
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}

fn hue_to_rgb(p: f64, q: f64, mut t: f64) -> f64 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 1.0 / 2.0 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

/// Validates a single-line `http://` or `https://` URL and extracts its lowercased domain/host.
#[must_use]
pub fn parse_url_domain(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }

    let rest = if trimmed
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
    {
        &trimmed[7..]
    } else if trimmed
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
    {
        &trimmed[8..]
    } else {
        return None;
    };

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return None;
    }

    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    if host_port.is_empty() {
        return None;
    }

    let host = if let Some(after_bracket) = host_port.strip_prefix('[') {
        let close = after_bracket.find(']')?;
        let ipv6 = &after_bracket[..close];
        let trailing = &after_bracket[close + 1..];
        if !trailing.is_empty() {
            let port = trailing.strip_prefix(':')?;
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
        }
        ipv6
    } else {
        match host_port.rsplit_once(':') {
            Some((h, port)) if !h.contains(':') => {
                if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                h
            }
            _ => host_port,
        }
    };

    if host.is_empty() {
        return None;
    }

    let lower = host.to_ascii_lowercase();
    let is_valid = lower == "localhost" || lower.contains('.') || lower.contains(':');
    if !is_valid {
        return None;
    }

    if !lower
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'_'))
    {
        return None;
    }

    Some(lower)
}

/// Heuristically detects source code snippets and estimates the language.
#[must_use]
pub fn detect_code_language(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Valid JSON object or multi-line JSON array
    if ((trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.contains('\n')))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        return Some("json".to_owned());
    }

    let upper = trimmed.to_ascii_uppercase();
    if is_sql_snippet(&upper) {
        return Some("sql".to_owned());
    }

    if trimmed.starts_with("#!/bin/") || trimmed.starts_with("#!/usr/bin/env") {
        return Some("shell".to_owned());
    }

    let has_rust = contains_any(
        trimmed,
        &[
            "fn ",
            "pub fn ",
            "async fn ",
            "let mut ",
            "impl ",
            "struct ",
            "enum ",
            "#[derive(",
            "println!(",
            "use std::",
        ],
    );
    if has_rust && (trimmed.contains('{') || trimmed.contains("->") || trimmed.contains("::")) {
        return Some("rust".to_owned());
    }
    if trimmed.starts_with("fn ")
        || trimmed.starts_with("pub fn ")
        || trimmed.starts_with("struct ")
    {
        return Some("rust".to_owned());
    }

    let has_ts_types = contains_any(
        trimmed,
        &[
            "interface ",
            ": string",
            ": number",
            ": boolean",
            "export type ",
            "export interface ",
        ],
    );
    let has_js = contains_any(
        trimmed,
        &[
            "const ",
            "function ",
            "import ",
            "export ",
            "console.log(",
            "=> {",
            "async function ",
        ],
    );
    if has_ts_types {
        return Some("typescript".to_owned());
    }
    if has_js
        && (trimmed.contains(';')
            || trimmed.contains('{')
            || trimmed.contains("from ")
            || trimmed.contains('='))
    {
        return Some("javascript".to_owned());
    }

    if contains_any(trimmed, &["def ", "elif ", "if __name__ ==", "print("])
        || (trimmed.contains("from ") && trimmed.contains(" import ") && trimmed.contains('\n'))
    {
        return Some("python".to_owned());
    }

    if contains_any(trimmed, &["package main", "func ", "fmt.Print"]) && trimmed.contains('{') {
        return Some("go".to_owned());
    }

    let lower = trimmed.to_ascii_lowercase();
    if (lower.starts_with("<!doctype") || lower.starts_with("<html") || lower.starts_with("<svg"))
        && lower.ends_with('>')
    {
        return Some("html".to_owned());
    }

    if trimmed.contains('{')
        && trimmed.contains('}')
        && contains_any(
            &lower,
            &[
                "color:",
                "display:",
                "background:",
                "margin:",
                "padding:",
                "@media",
            ],
        )
    {
        return Some("css".to_owned());
    }

    if looks_like_generic_code(trimmed) {
        return Some("code".to_owned());
    }

    None
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn is_sql_snippet(upper: &str) -> bool {
    (upper.contains("SELECT ") && upper.contains(" FROM "))
        || upper.contains("INSERT INTO ")
        || (upper.contains("UPDATE ") && upper.contains(" SET "))
        || upper.contains("DELETE FROM ")
        || upper.contains("CREATE TABLE ")
        || upper.contains("ALTER TABLE ")
}

fn looks_like_generic_code(trimmed: &str) -> bool {
    let lines: Vec<&str> = trimmed.lines().collect();
    if lines.len() < 2 {
        return trimmed.ends_with("};")
            || (trimmed.contains('{') && trimmed.contains('}') && trimmed.ends_with(';'));
    }

    let mut score = 0u32;
    for line in &lines {
        let t = line.trim();
        if t.ends_with(';') || t.ends_with('{') || t.ends_with("};") {
            score += 1;
        }
        if t.starts_with("// ") || t.starts_with("/*") || t.starts_with("return ") {
            score += 1;
        }
        if t.contains("=>") || t.contains("::") || t.contains("class ") {
            score += 1;
        }
    }
    score >= 2
}

/// Encodes arbitrary bytes to standard padded base64.
#[must_use]
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let triple = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Decodes standard base64 (ignoring ASCII whitespace, supporting optional `data:...;base64,` prefix).
pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let raw = match input.trim().split_once(";base64,") {
        Some((_, payload)) => payload,
        None => input.trim(),
    };
    let clean: Vec<u8> = raw.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        return Err("invalid base64 length".to_owned());
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    let (chunks, _) = clean.as_chunks::<4>();
    for chunk in chunks {
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        let v2 = if pad2 { 0 } else { b64_val(chunk[2])? };
        let v3 = if pad3 { 0 } else { b64_val(chunk[3])? };
        if pad2 && !pad3 {
            return Err("invalid base64 padding".to_owned());
        }
        let triple = ((v0 as u32) << 18) | ((v1 as u32) << 12) | ((v2 as u32) << 6) | (v3 as u32);
        out.push(((triple >> 16) & 0xFF) as u8);
        if !pad2 {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if !pad3 {
            out.push((triple & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn b64_val(b: u8) -> Result<u8, String> {
    match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(format!("invalid base64 byte: {b}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_accent_are_deterministic() {
        assert_eq!(
            sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        let a1 = derive_app_accent("com.apple.Terminal");
        let a2 = derive_app_accent("COM.APPLE.TERMINAL");
        assert_eq!(a1, a2);
        assert!(a1.starts_with('#') && a1.len() == 7);
    }

    #[test]
    fn classifies_colors_and_normalizes_hex() {
        for (input, expected) in [
            ("#3af", "#33AAFF"),
            ("#1e293b", "#1E293B"),
            ("#3b82f680", "#3B82F6"),
            ("rgb(59, 130, 246)", "#3B82F6"),
            ("rgba(255, 0, 128, 0.5)", "#FF0080"),
            ("hsl(217, 91%, 60%)", "#3C83F6"),
            ("hsl(120, 100%, 50%)", "#00FF00"),
            ("hsla(0, 100%, 50%, 0.8)", "#FF0000"),
        ] {
            let classified = classify_text_and_html(Some(input), None);
            assert_eq!(classified.item_type, ClipType::Color, "input: {input}");
            assert_eq!(
                classified.metadata.color_hex.as_deref(),
                Some(expected),
                "input: {input}"
            );
        }
    }

    #[test]
    fn classifies_links_and_extracts_domain() {
        let c = classify_text_and_html(Some("https://docs.rs/rusqlite/latest?q=fts5"), None);
        assert_eq!(c.item_type, ClipType::Link);
        assert_eq!(c.metadata.domain.as_deref(), Some("docs.rs"));

        let local = classify_text_and_html(Some("http://localhost:3000/api"), None);
        assert_eq!(local.item_type, ClipType::Link);
        assert_eq!(local.metadata.domain.as_deref(), Some("localhost"));

        let multi = classify_text_and_html(Some("https://a.com\nhttps://b.com"), None);
        assert_ne!(multi.item_type, ClipType::Link);
    }

    #[test]
    fn classifies_code_snippets() {
        let rust =
            classify_text_and_html(Some("pub fn add(a: i32, b: i32) -> i32 { a + b }"), None);
        assert_eq!(rust.item_type, ClipType::Code);
        assert_eq!(rust.metadata.language.as_deref(), Some("rust"));

        let ts = classify_text_and_html(
            Some("export interface ClipItem {\n  id: string;\n  title: string;\n}"),
            None,
        );
        assert_eq!(ts.item_type, ClipType::Code);
        assert_eq!(ts.metadata.language.as_deref(), Some("typescript"));

        let sql = classify_text_and_html(
            Some("SELECT id, title FROM clip_items WHERE is_pinned = 1;"),
            None,
        );
        assert_eq!(sql.item_type, ClipType::Code);
        assert_eq!(sql.metadata.language.as_deref(), Some("sql"));

        let json = classify_text_and_html(Some("{\"name\": \"aPaste\", \"version\": 1}"), None);
        assert_eq!(json.item_type, ClipType::Code);
        assert_eq!(json.metadata.language.as_deref(), Some("json"));
    }

    #[test]
    fn classifies_files_richtext_and_plain_text() {
        let files = classify_files(&[
            "/Users/demo/notes.md".to_owned(),
            "/Users/demo/shot.png".to_owned(),
        ]);
        assert_eq!(files.item_type, ClipType::File);
        assert_eq!(files.title, "notes.md (+1)");
        assert_eq!(files.metadata.file_paths.as_ref().map(Vec::len), Some(2));

        let rich = classify_text_and_html(Some("Hello world"), Some("<p><b>Hello</b> world</p>"));
        assert_eq!(rich.item_type, ClipType::RichText);
        assert_eq!(rich.plain_text.as_deref(), Some("Hello world"));

        let plain = classify_text_and_html(Some("Meeting at 3pm in room 4B"), None);
        assert_eq!(plain.item_type, ClipType::Text);
        assert_eq!(plain.metadata.char_count, Some(25));
    }

    #[test]
    fn base64_roundtrip() {
        let data = b"aPaste-binary-\x00\xff\x7f!";
        let encoded = encode_base64(data);
        let decoded = decode_base64(&encoded).unwrap();
        assert_eq!(decoded, data);
    }
}
