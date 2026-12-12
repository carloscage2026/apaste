use crate::PlatformService;
use crate::error::{PlatformError, Result};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Logical hotkey identifiers owned by aPaste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyId {
    Drawer,
    PasteStack,
}

/// Registration status for both global shortcuts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HotkeyRegistrationStatus {
    pub drawer_ok: bool,
    pub stack_ok: bool,
}

/// Main-thread global hotkey controller (wraps OS `GlobalHotKeyManager` which is `!Send` on Windows,
/// with automatic fallback to `PlatformService`'s Windows `WH_KEYBOARD_LL` hook for `Win+*` shortcuts).
pub struct HotkeyController {
    manager: Option<GlobalHotKeyManager>,
    registered: HashMap<HotkeyId, HotKey>,
}

impl HotkeyController {
    pub fn new() -> Self {
        Self {
            manager: GlobalHotKeyManager::new().ok(),
            registered: HashMap::new(),
        }
    }

    pub fn sync_hotkeys(
        &mut self,
        platform: &PlatformService,
        drawer_shortcut: &str,
        stack_shortcut: &str,
        paused: bool,
    ) -> HotkeyRegistrationStatus {
        self.unregister_all(platform);
        if paused {
            return HotkeyRegistrationStatus {
                drawer_ok: true,
                stack_ok: true,
            };
        }

        let drawer_ok = self.register_single(platform, HotkeyId::Drawer, drawer_shortcut);
        let same_shortcut = !drawer_shortcut.trim().is_empty()
            && drawer_shortcut
                .trim()
                .eq_ignore_ascii_case(stack_shortcut.trim());
        let stack_ok = if same_shortcut {
            true
        } else {
            self.register_single(platform, HotkeyId::PasteStack, stack_shortcut)
        };

        HotkeyRegistrationStatus {
            drawer_ok,
            stack_ok,
        }
    }

    fn register_single(&mut self, platform: &PlatformService, id: HotkeyId, raw: &str) -> bool {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return true;
        }
        let Ok(spec) = HotkeySpec::parse(trimmed) else {
            return false;
        };

        if let Ok(hotkey) = spec.to_global_hotkey()
            && let Some(ref mgr) = self.manager
            && mgr.register(hotkey).is_ok()
        {
            self.registered.insert(id, hotkey);
            return true;
        }

        spec.hook_eligible() && platform.register_native_hotkey(id, &spec).is_ok()
    }

    pub fn unregister_all(&mut self, platform: &PlatformService) {
        if let Some(ref mgr) = self.manager {
            for (_, hk) in self.registered.drain() {
                let _ = mgr.unregister(hk);
            }
        } else {
            self.registered.clear();
        }
        platform.unregister_all_native_hotkeys();
    }

    pub fn poll_events(&self, platform: &PlatformService) -> Vec<HotkeyId> {
        let mut fired = Vec::new();
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state == HotKeyState::Pressed {
                for (&logical_id, hk) in &self.registered {
                    if hk.id() == ev.id {
                        fired.push(logical_id);
                    }
                }
            }
        }
        fired.extend(platform.drain_native_hotkey_events());
        fired
    }
}

impl Default for HotkeyController {
    fn default() -> Self {
        Self::new()
    }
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

        if !ctrl && !alt && !shift && !super_key && !is_function_key(&key) {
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
            parts.push(if cfg!(target_os = "macos") {
                "cmd"
            } else {
                "win"
            });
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
    let is_macos = cfg!(target_os = "macos");
    let parts: Vec<String> = trimmed
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|tok| match tok.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => if is_macos { "⌃" } else { "Ctrl" }.to_owned(),
            "alt" | "option" | "opt" => if is_macos { "⌥" } else { "Alt" }.to_owned(),
            "shift" => if is_macos { "⇧" } else { "Shift" }.to_owned(),
            "cmd" | "command" | "meta" | "win" | "super" => {
                if is_macos { "⌘" } else { "Win" }.to_owned()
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
    if is_macos {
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

const GLOBAL_LETTER_CODES: [Code; 26] = [
    Code::KeyA,
    Code::KeyB,
    Code::KeyC,
    Code::KeyD,
    Code::KeyE,
    Code::KeyF,
    Code::KeyG,
    Code::KeyH,
    Code::KeyI,
    Code::KeyJ,
    Code::KeyK,
    Code::KeyL,
    Code::KeyM,
    Code::KeyN,
    Code::KeyO,
    Code::KeyP,
    Code::KeyQ,
    Code::KeyR,
    Code::KeyS,
    Code::KeyT,
    Code::KeyU,
    Code::KeyV,
    Code::KeyW,
    Code::KeyX,
    Code::KeyY,
    Code::KeyZ,
];

const GLOBAL_DIGIT_CODES: [Code; 10] = [
    Code::Digit0,
    Code::Digit1,
    Code::Digit2,
    Code::Digit3,
    Code::Digit4,
    Code::Digit5,
    Code::Digit6,
    Code::Digit7,
    Code::Digit8,
    Code::Digit9,
];

const GLOBAL_FN_CODES: [Code; 24] = [
    Code::F1,
    Code::F2,
    Code::F3,
    Code::F4,
    Code::F5,
    Code::F6,
    Code::F7,
    Code::F8,
    Code::F9,
    Code::F10,
    Code::F11,
    Code::F12,
    Code::F13,
    Code::F14,
    Code::F15,
    Code::F16,
    Code::F17,
    Code::F18,
    Code::F19,
    Code::F20,
    Code::F21,
    Code::F22,
    Code::F23,
    Code::F24,
];

fn key_to_global_code(key: &str) -> Option<Code> {
    let lower = key.to_ascii_lowercase();
    if lower.len() == 1 {
        let b = lower.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some(GLOBAL_LETTER_CODES[(b - b'a') as usize]);
        }
        if b.is_ascii_digit() {
            return Some(GLOBAL_DIGIT_CODES[(b - b'0') as usize]);
        }
    }
    if let Some(n) = lower
        .strip_prefix('f')
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(GLOBAL_FN_CODES[n - 1]);
    }

    match lower.as_str() {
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

    #[test]
    fn formats_shortcuts_and_checks_reserved() {
        assert!(is_function_key("f1"));
        assert!(is_function_key("F24"));
        assert!(!is_function_key("F25"));
        assert!(!is_function_key("F0"));
        assert_eq!(format_shortcut_display(""), "");
        if !cfg!(target_os = "macos") {
            assert_eq!(format_shortcut_display("ctrl+shift+v"), "Ctrl+Shift+V");
            assert!(is_reserved_shortcut("Alt+F4"));
            assert!(!is_reserved_shortcut("Alt+Shift+V"));
        }
    }
}
