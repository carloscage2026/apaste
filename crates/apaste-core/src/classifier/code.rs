//! Heuristic programming language detection for clipboard snippets.

const RUST_KEYWORDS: &[&str] = &[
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
];

const TYPESCRIPT_KEYWORDS: &[&str] = &[
    "interface ",
    ": string",
    ": number",
    ": boolean",
    "export type ",
    "export interface ",
];

const JAVASCRIPT_KEYWORDS: &[&str] = &[
    "const ",
    "function ",
    "import ",
    "export ",
    "console.log(",
    "=> {",
    "async function ",
];

const CSS_KEYWORDS: &[&str] = &[
    "color:",
    "display:",
    "background:",
    "margin:",
    "padding:",
    "@media",
];

/// Detect programming language heuristics for code snippets.
pub fn detect_code_language(text: &str) -> Option<&'static str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    if looks_like_json(trimmed) {
        return Some("json");
    }

    if looks_like_sql(trimmed) {
        return Some("sql");
    }

    if trimmed.starts_with("#!/bin/") || trimmed.starts_with("#!/usr/bin/env") {
        return Some("shell");
    }

    if (RUST_KEYWORDS.iter().any(|k| trimmed.contains(k))
        && (trimmed.contains('{') || trimmed.contains("->") || trimmed.contains("::")))
        || trimmed.starts_with("fn ")
        || trimmed.starts_with("pub fn ")
        || trimmed.starts_with("struct ")
    {
        return Some("rust");
    }

    if TYPESCRIPT_KEYWORDS.iter().any(|k| trimmed.contains(k)) {
        return Some("typescript");
    }

    if JAVASCRIPT_KEYWORDS.iter().any(|k| trimmed.contains(k))
        && (trimmed.contains(';')
            || trimmed.contains('{')
            || trimmed.contains("from ")
            || trimmed.contains('='))
    {
        return Some("javascript");
    }

    if trimmed.contains("def ")
        || trimmed.contains("elif ")
        || trimmed.contains("if __name__ ==")
        || trimmed.contains("print(")
        || (trimmed.contains("from ") && trimmed.contains(" import ") && trimmed.contains('\n'))
    {
        return Some("python");
    }

    if (trimmed.contains("package main")
        || trimmed.contains("func ")
        || trimmed.contains("fmt.Print"))
        && trimmed.contains('{')
    {
        return Some("go");
    }

    let lower = trimmed.to_ascii_lowercase();
    if (lower.starts_with("<!doctype") || lower.starts_with("<html") || lower.starts_with("<svg"))
        && lower.ends_with('>')
    {
        return Some("html");
    }

    if trimmed.contains('{')
        && trimmed.contains('}')
        && CSS_KEYWORDS.iter().any(|k| lower.contains(k))
    {
        return Some("css");
    }

    if looks_like_generic_code(trimmed) {
        return Some("code");
    }

    None
}

fn looks_like_json(trimmed: &str) -> bool {
    let framed = (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.contains('\n'));
    framed && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
}

fn looks_like_sql(trimmed: &str) -> bool {
    let upper = trimmed.to_ascii_uppercase();
    (upper.contains("SELECT ") && upper.contains(" FROM "))
        || upper.contains("INSERT INTO ")
        || (upper.contains("UPDATE ") && upper.contains(" SET "))
        || upper.contains("DELETE FROM ")
        || upper.contains("CREATE TABLE ")
        || upper.contains("ALTER TABLE ")
}

fn looks_like_generic_code(trimmed: &str) -> bool {
    if trimmed.ends_with("};") {
        return true;
    }
    if !trimmed.contains('\n') {
        return false;
    }
    let score = trimmed
        .lines()
        .map(str::trim)
        .filter(|l| {
            l.ends_with(';')
                || l.ends_with('{')
                || l.ends_with("};")
                || l.starts_with("// ")
                || l.starts_with("/*")
                || l.starts_with("return ")
                || l.contains("=>")
                || l.contains("::")
                || l.contains("class ")
        })
        .count();
    score >= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_languages_and_ignores_plain_prose() {
        assert_eq!(detect_code_language(r#"{"a": 1, "b": true}"#), Some("json"));
        assert_eq!(
            detect_code_language("SELECT id FROM clip_items WHERE is_pinned = 1"),
            Some("sql")
        );
        assert_eq!(
            detect_code_language("#!/usr/bin/env bash\necho hi"),
            Some("shell")
        );
        assert_eq!(
            detect_code_language("export interface Clip { id: string }"),
            Some("typescript")
        );
        assert_eq!(
            detect_code_language("def greet(name):\n    return name"),
            Some("python")
        );
        assert_eq!(detect_code_language("Just an ordinary sentence."), None);
    }
}
