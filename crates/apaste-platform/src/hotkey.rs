use crate::error::{PlatformError, Result};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use serde::{Deserialize, Serialize};

/// Logical hotkey identifiers owned by aPaste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyId {
    Drawer,
    PasteStack,
}

/// Parsed canonical shortcut specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeySpec {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
    pub key: String,
    pub canonical: String,
}

impl HotkeySpec {
    /// Parse a shortcut string such as `"Cmd+Shift+V"`, `"Alt+Shift+V"`, `"Win+V"`, `"F8"`.
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(PlatformError::Hotkey("empty shortcut".to_owned()));
        }

        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut super_key = false;
        let mut main_key: Option<String> = None;

        for part in trimmed.split('+') {
            let tok = part.trim();
            if tok.is_empty() {
                continue;
            }
            match tok.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" | "option" | "opt" => alt = true,
                "shift" => shift = true,
                "cmd" | "command" | "meta" | "win" | "super" => super_key = true,
                other => {
                    if main_key.is_some() {
                        return Err(PlatformError::Hotkey(format!(
                            "multiple non-modifier keys in shortcut: {raw}"
                        )));
                    }
                    main_key = Some(normalize_key_token(other));
                }
            }
        }

        let key = main_key
            .ok_or_else(|| PlatformError::Hotkey(format!("missing key in shortcut: {raw}")))?;

        let is_fn_key = is_function_key(&key);
        if !ctrl && !alt && !shift && !super_key && !is_fn_key {
            return Err(PlatformError::Hotkey(
                "shortcut requires a modifier or function key".to_owned(),
            ));
        }

        let mut parts = Vec::new();
        if ctrl {
            parts.push("ctrl");
        }
        if alt {
            parts.push("alt");
        }
        if shift {
            parts.push("shift");
        }
        if super_key {
            if cfg!(target_os = "macos") {
                parts.push("cmd");
            } else {
                parts.push("win");
            }
        }
        parts.push(&key);
        let canonical = parts.join("+");

        Ok(Self {
            ctrl,
            alt,
            shift,
            super_key,
            key,
            canonical,
        })
    }

    /// True if eligible for Windows `WH_KEYBOARD_LL` fallback hook (e.g., `Win+V`).
    pub fn hook_eligible(&self) -> bool {
        self.super_key
    }

    /// True if releasing the hotkey could activate Windows Start Menu or Alt menu bar.
    pub fn needs_mask(&self) -> bool {
        self.super_key || self.alt
    }

    /// Convert to `global_hotkey::hotkey::HotKey` for standard OS registration.
    pub fn to_global_hotkey(&self) -> Result<HotKey> {
        let mut mods = Modifiers::empty();
        if self.ctrl {
            mods |= Modifiers::CONTROL;
        }
        if self.alt {
            mods |= Modifiers::ALT;
        }
        if self.shift {
            mods |= Modifiers::SHIFT;
        }
        if self.super_key {
            mods |= Modifiers::SUPER;
        }
        let code = key_to_global_code(&self.key)
            .ok_or_else(|| PlatformError::Hotkey(format!("unsupported key: {}", self.key)))?;
        let opt_mods = if mods.is_empty() { None } else { Some(mods) };
        Ok(HotKey::new(opt_mods, code))
    }
}

/// Check if a canonical shortcut is reserved by the OS.
pub fn is_reserved_shortcut(canonical: &str) -> bool {
    let lower = canonical.trim().to_ascii_lowercase();
    if cfg!(target_os = "macos") {
        matches!(lower.as_str(), "cmd+q" | "cmd+h" | "cmd+m" | "ctrl+cmd+f")
    } else {
        matches!(lower.as_str(), "ctrl+q" | "alt+f4" | "win+l" | "f11")
    }
}

/// Format a canonical shortcut string for human-friendly display.
pub fn format_shortcut_display(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = trimmed
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|tok| match tok.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => {
                if cfg!(target_os = "macos") {
                    "⌃".to_owned()
                } else {
                    "Ctrl".to_owned()
                }
            }
            "alt" | "option" | "opt" => {
                if cfg!(target_os = "macos") {
                    "⌥".to_owned()
                } else {
                    "Alt".to_owned()
                }
            }
            "shift" => {
                if cfg!(target_os = "macos") {
                    "⇧".to_owned()
                } else {
                    "Shift".to_owned()
                }
            }
            "cmd" | "command" | "meta" | "win" | "super" => {
                if cfg!(target_os = "macos") {
                    "⌘".to_owned()
                } else {
                    "Win".to_owned()
                }
            }
            other => {
                if other.len() == 1 || is_function_key(other) {
                    other.to_ascii_uppercase()
                } else {
                    let mut chars = other.chars();
                    match chars.next() {
                        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                        None => String::new(),
                    }
                }
            }
        })
        .collect();
    if cfg!(target_os = "macos") {
        parts.join("")
    } else {
        parts.join("+")
    }
}

fn normalize_key_token(lower: &str) -> String {
    match lower {
        " " | "spacebar" => "space".to_owned(),
        "return" => "enter".to_owned(),
        "esc" => "escape".to_owned(),
        "del" => "delete".to_owned(),
        "ins" => "insert".to_owned(),
        "pgup" => "pageup".to_owned(),
        "pgdn" => "pagedown".to_owned(),
        "up" => "arrowup".to_owned(),
        "down" => "arrowdown".to_owned(),
        "left" => "arrowleft".to_owned(),
        "right" => "arrowright".to_owned(),
        other => other.to_owned(),
    }
}

pub fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f')
        .or_else(|| key.strip_prefix('F'))
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
}

fn key_to_global_code(key: &str) -> Option<Code> {
    match key.to_ascii_lowercase().as_str() {
        "a" => Some(Code::KeyA),
        "b" => Some(Code::KeyB),
        "c" => Some(Code::KeyC),
        "d" => Some(Code::KeyD),
        "e" => Some(Code::KeyE),
        "f" => Some(Code::KeyF),
        "g" => Some(Code::KeyG),
        "h" => Some(Code::KeyH),
        "i" => Some(Code::KeyI),
        "j" => Some(Code::KeyJ),
        "k" => Some(Code::KeyK),
        "l" => Some(Code::KeyL),
        "m" => Some(Code::KeyM),
        "n" => Some(Code::KeyN),
        "o" => Some(Code::KeyO),
        "p" => Some(Code::KeyP),
        "q" => Some(Code::KeyQ),
        "r" => Some(Code::KeyR),
        "s" => Some(Code::KeyS),
        "t" => Some(Code::KeyT),
        "u" => Some(Code::KeyU),
        "v" => Some(Code::KeyV),
        "w" => Some(Code::KeyW),
        "x" => Some(Code::KeyX),
        "y" => Some(Code::KeyY),
        "z" => Some(Code::KeyZ),
        "0" => Some(Code::Digit0),
        "1" => Some(Code::Digit1),
        "2" => Some(Code::Digit2),
        "3" => Some(Code::Digit3),
        "4" => Some(Code::Digit4),
        "5" => Some(Code::Digit5),
        "6" => Some(Code::Digit6),
        "7" => Some(Code::Digit7),
        "8" => Some(Code::Digit8),
        "9" => Some(Code::Digit9),
        "f1" => Some(Code::F1),
        "f2" => Some(Code::F2),
        "f3" => Some(Code::F3),
        "f4" => Some(Code::F4),
        "f5" => Some(Code::F5),
        "f6" => Some(Code::F6),
        "f7" => Some(Code::F7),
        "f8" => Some(Code::F8),
        "f9" => Some(Code::F9),
        "f10" => Some(Code::F10),
        "f11" => Some(Code::F11),
        "f12" => Some(Code::F12),
        "space" => Some(Code::Space),
        "tab" => Some(Code::Tab),
        "enter" => Some(Code::Enter),
        "backspace" => Some(Code::Backspace),
        "delete" => Some(Code::Delete),
        "insert" => Some(Code::Insert),
        "home" => Some(Code::Home),
        "end" => Some(Code::End),
        "pageup" => Some(Code::PageUp),
        "pagedown" => Some(Code::PageDown),
        "arrowup" => Some(Code::ArrowUp),
        "arrowdown" => Some(Code::ArrowDown),
        "arrowleft" => Some(Code::ArrowLeft),
        "arrowright" => Some(Code::ArrowRight),
        "-" | "minus" => Some(Code::Minus),
        "=" | "equal" => Some(Code::Equal),
        "[" | "bracketleft" => Some(Code::BracketLeft),
        "]" | "bracketright" => Some(Code::BracketRight),
        "\\" | "backslash" => Some(Code::Backslash),
        ";" | "semicolon" => Some(Code::Semicolon),
        "'" | "quote" => Some(Code::Quote),
        "`" | "backquote" => Some(Code::Backquote),
        "," | "comma" => Some(Code::Comma),
        "." | "period" => Some(Code::Period),
        "/" | "slash" => Some(Code::Slash),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_normalizes_shortcuts() {
        let spec = HotkeySpec::parse("Alt+Shift+V").unwrap();
        assert!(spec.alt && spec.shift && !spec.ctrl && !spec.super_key);
        assert_eq!(spec.key, "v");
        assert!(spec.needs_mask());
        assert!(!spec.hook_eligible());
        assert!(spec.to_global_hotkey().is_ok());

        let win_v = HotkeySpec::parse("Win+V").unwrap();
        assert!(win_v.hook_eligible());
        assert!(win_v.needs_mask());

        let f9 = HotkeySpec::parse("F9").unwrap();
        assert_eq!(f9.canonical, "f9");
        assert!(HotkeySpec::parse("v").is_err());
    }
}
