//! Bidirectional mapping between W3C physical key codes, Win32 virtual keys,
//! and macOS `CGKeyCode` values, plus Windows shortcut-capture swallow state.

use serde::{Deserialize, Serialize};

/// Modifier flags carried by a natively captured key event during shortcut recording.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturedKeyModifiers {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub platform: bool,
    pub alt_graph: bool,
}

/// Hardware key event emitted by an OS-level shortcut capture hook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturedKeyEvent {
    pub is_down: bool,
    pub code: String,
    pub modifiers: CapturedKeyModifiers,
}

/// Returns `true` when `code` represents a standalone modifier key.
#[must_use]
pub fn is_modifier_code(code: &str) -> bool {
    matches!(
        code,
        "ControlLeft"
            | "ControlRight"
            | "AltLeft"
            | "AltRight"
            | "ShiftLeft"
            | "ShiftRight"
            | "MetaLeft"
            | "MetaRight"
    )
}

const WIN_LEFT_BIT: u8 = 0b01;
const WIN_RIGHT_BIT: u8 = 0b10;

/// Windows keys whose key-down the capture hook swallowed and that are still held.
///
/// The system never sees a swallowed key-down, so `GetAsyncKeyState` reports that Win key as
/// released. The hook therefore tracks swallowed Win keys explicitly and merges them into
/// subsequent captured events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WinSwallowState(u8);

impl WinSwallowState {
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & (WIN_LEFT_BIT | WIN_RIGHT_BIT))
    }

    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    #[must_use]
    pub const fn any(self) -> bool {
        self.0 != 0
    }

    #[must_use]
    pub fn transition(self, code: &str, is_down: bool) -> (Self, bool) {
        let bit = match code {
            "MetaLeft" => WIN_LEFT_BIT,
            "MetaRight" => WIN_RIGHT_BIT,
            _ => return (self, false),
        };
        if is_down {
            (Self(self.0 | bit), true)
        } else {
            (Self(self.0 & !bit), (self.0 & bit) != 0)
        }
    }
}

/// Decides whether the capture hook swallows a key event and returns the updated Win state.
#[must_use]
pub fn capture_decision(
    state: WinSwallowState,
    code: &str,
    is_down: bool,
) -> (WinSwallowState, bool) {
    if matches!(code, "MetaLeft" | "MetaRight") {
        state.transition(code, is_down)
    } else {
        (state, !is_modifier_code(code))
    }
}

/// Raw OS modifier state reported via `GetAsyncKeyState`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RawModifierState {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub alt_graph: bool,
}

/// Merges OS-reported modifiers with swallowed Win state and the current key transition.
#[must_use]
pub fn build_captured_modifiers(
    raw: RawModifierState,
    win_after: WinSwallowState,
    code: &str,
    is_down: bool,
) -> CapturedKeyModifiers {
    let mut control = raw.control;
    let mut alt = raw.alt;
    let mut shift = raw.shift;
    let mut platform = raw.win || win_after.any();
    match code {
        "ControlLeft" | "ControlRight" => control = is_down,
        "AltLeft" | "AltRight" => alt = is_down,
        "ShiftLeft" | "ShiftRight" => shift = is_down,
        "MetaLeft" | "MetaRight" => platform = is_down || win_after.any(),
        _ => {}
    }
    CapturedKeyModifiers {
        control,
        alt,
        shift,
        platform,
        alt_graph: raw.alt_graph,
    }
}

const LETTER_W3C_CODES: [&str; 26] = [
    "KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL",
    "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV", "KeyW", "KeyX",
    "KeyY", "KeyZ",
];

const DIGIT_W3C_CODES: [&str; 10] = [
    "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8",
    "Digit9",
];

const FN_W3C_CODES: [&str; 24] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14", "F15",
    "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
];

struct SpecialKey {
    win32_vk: u16,
    w3c_code: &'static str,
    canonical: &'static str,
    alias: Option<&'static str>,
    hotkey_bindable: bool,
}

impl SpecialKey {
    const fn bindable(win32_vk: u16, w3c_code: &'static str, canonical: &'static str) -> Self {
        Self {
            win32_vk,
            w3c_code,
            canonical,
            alias: None,
            hotkey_bindable: true,
        }
    }

    const fn aliased(
        win32_vk: u16,
        w3c_code: &'static str,
        canonical: &'static str,
        alias: &'static str,
    ) -> Self {
        Self {
            win32_vk,
            w3c_code,
            canonical,
            alias: Some(alias),
            hotkey_bindable: true,
        }
    }

    const fn capture_only(win32_vk: u16, w3c_code: &'static str, canonical: &'static str) -> Self {
        Self {
            win32_vk,
            w3c_code,
            canonical,
            alias: None,
            hotkey_bindable: false,
        }
    }
}

const SPECIAL_KEYS: &[SpecialKey] = &[
    SpecialKey::bindable(0x20, "Space", "space"),
    SpecialKey::bindable(0x09, "Tab", "tab"),
    SpecialKey::bindable(0x0D, "Enter", "enter"),
    SpecialKey::capture_only(0x1B, "Escape", "escape"),
    SpecialKey::bindable(0x08, "Backspace", "backspace"),
    SpecialKey::bindable(0x2E, "Delete", "delete"),
    SpecialKey::bindable(0x2D, "Insert", "insert"),
    SpecialKey::bindable(0x24, "Home", "home"),
    SpecialKey::bindable(0x23, "End", "end"),
    SpecialKey::bindable(0x21, "PageUp", "pageup"),
    SpecialKey::bindable(0x22, "PageDown", "pagedown"),
    SpecialKey::bindable(0x26, "ArrowUp", "arrowup"),
    SpecialKey::bindable(0x28, "ArrowDown", "arrowdown"),
    SpecialKey::bindable(0x25, "ArrowLeft", "arrowleft"),
    SpecialKey::bindable(0x27, "ArrowRight", "arrowright"),
    SpecialKey::aliased(0xBD, "Minus", "-", "minus"),
    SpecialKey::aliased(0xBB, "Equal", "=", "equal"),
    SpecialKey::aliased(0xDB, "BracketLeft", "[", "bracketleft"),
    SpecialKey::aliased(0xDD, "BracketRight", "]", "bracketright"),
    SpecialKey::aliased(0xDC, "Backslash", "\\", "backslash"),
    SpecialKey::aliased(0xBA, "Semicolon", ";", "semicolon"),
    SpecialKey::aliased(0xDE, "Quote", "'", "quote"),
    SpecialKey::aliased(0xC0, "Backquote", "`", "backquote"),
    SpecialKey::aliased(0xBC, "Comma", ",", "comma"),
    SpecialKey::aliased(0xBE, "Period", ".", "period"),
    SpecialKey::aliased(0xBF, "Slash", "/", "slash"),
];

/// Map a Win32 virtual-key code (+ `extended` flag from `LLKHF_EXTENDED`) to a W3C physical `code`.
pub fn win32_vk_to_w3c_code(vk: u32, extended: bool) -> Option<&'static str> {
    match vk {
        0x41..=0x5A => Some(LETTER_W3C_CODES[(vk - 0x41) as usize]),
        0x30..=0x39 => Some(DIGIT_W3C_CODES[(vk - 0x30) as usize]),
        0x70..=0x87 => Some(FN_W3C_CODES[(vk - 0x70) as usize]),
        0xA0 => Some("ShiftLeft"),
        0xA1 => Some("ShiftRight"),
        0xA2 => Some("ControlLeft"),
        0xA3 => Some("ControlRight"),
        0xA4 => Some("AltLeft"),
        0xA5 => Some("AltRight"),
        0x5B => Some("MetaLeft"),
        0x5C => Some("MetaRight"),
        0x10 => Some(if extended { "ShiftRight" } else { "ShiftLeft" }),
        0x11 => Some(if extended {
            "ControlRight"
        } else {
            "ControlLeft"
        }),
        0x12 => Some(if extended { "AltRight" } else { "AltLeft" }),
        other => u16::try_from(other).ok().and_then(|vk16| {
            SPECIAL_KEYS
                .iter()
                .find(|entry| entry.win32_vk == vk16)
                .map(|entry| entry.w3c_code)
        }),
    }
}

/// Map a canonical hotkey key name (`"v"`, `"f8"`, `"space"`, etc.) to a Win32 virtual-key code.
pub fn key_name_to_win32_vk(key: &str) -> Option<u16> {
    let lower = key.trim().to_ascii_lowercase();
    if lower.len() == 1 {
        let b = lower.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some(u16::from(b.to_ascii_uppercase()));
        }
        if b.is_ascii_digit() {
            return Some(u16::from(b));
        }
    }
    if let Some(n) = lower
        .strip_prefix('f')
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(0x70 + (n - 1));
    }
    SPECIAL_KEYS
        .iter()
        .find(|entry| {
            entry.hotkey_bindable
                && (entry.canonical == lower.as_str() || entry.alias == Some(lower.as_str()))
        })
        .map(|entry| entry.win32_vk)
}

/// Map a macOS `CGKeyCode` to a W3C physical `code`.
pub fn macos_keycode_to_w3c_code(code: u16) -> Option<&'static str> {
    match code {
        0x00 => Some("KeyA"),
        0x0B => Some("KeyB"),
        0x08 => Some("KeyC"),
        0x02 => Some("KeyD"),
        0x0E => Some("KeyE"),
        0x03 => Some("KeyF"),
        0x05 => Some("KeyG"),
        0x04 => Some("KeyH"),
        0x22 => Some("KeyI"),
        0x26 => Some("KeyJ"),
        0x28 => Some("KeyK"),
        0x25 => Some("KeyL"),
        0x2E => Some("KeyM"),
        0x2D => Some("KeyN"),
        0x1F => Some("KeyO"),
        0x23 => Some("KeyP"),
        0x0C => Some("KeyQ"),
        0x0F => Some("KeyR"),
        0x01 => Some("KeyS"),
        0x11 => Some("KeyT"),
        0x20 => Some("KeyU"),
        0x09 => Some("KeyV"),
        0x0D => Some("KeyW"),
        0x07 => Some("KeyX"),
        0x10 => Some("KeyY"),
        0x06 => Some("KeyZ"),
        0x1D => Some("Digit0"),
        0x12 => Some("Digit1"),
        0x13 => Some("Digit2"),
        0x14 => Some("Digit3"),
        0x15 => Some("Digit4"),
        0x17 => Some("Digit5"),
        0x16 => Some("Digit6"),
        0x1A => Some("Digit7"),
        0x1C => Some("Digit8"),
        0x19 => Some("Digit9"),
        0x31 => Some("Space"),
        0x30 => Some("Tab"),
        0x24 => Some("Enter"),
        0x35 => Some("Escape"),
        0x33 => Some("Backspace"),
        0x75 => Some("Delete"),
        0x73 => Some("Home"),
        0x77 => Some("End"),
        0x74 => Some("PageUp"),
        0x79 => Some("PageDown"),
        0x7E => Some("ArrowUp"),
        0x7D => Some("ArrowDown"),
        0x7B => Some("ArrowLeft"),
        0x7C => Some("ArrowRight"),
        0x7A => Some("F1"),
        0x78 => Some("F2"),
        0x63 => Some("F3"),
        0x76 => Some("F4"),
        0x60 => Some("F5"),
        0x61 => Some("F6"),
        0x62 => Some("F7"),
        0x64 => Some("F8"),
        0x65 => Some("F9"),
        0x6D => Some("F10"),
        0x67 => Some("F11"),
        0x6F => Some("F12"),
        _ => None,
    }
}

/// Convert a W3C physical `code` (e.g., `"KeyV"`, `"Digit1"`, `"Space"`) to canonical key name.
pub fn w3c_code_to_key_name(code: &str) -> Option<String> {
    if let Some(letter) = code.strip_prefix("Key")
        && letter.len() == 1
    {
        return Some(letter.to_ascii_lowercase());
    }
    if let Some(digit) = code.strip_prefix("Digit")
        && digit.len() == 1
    {
        return Some(digit.to_owned());
    }
    if let Some(entry) = SPECIAL_KEYS.iter().find(|entry| entry.w3c_code == code) {
        return Some(entry.canonical.to_owned());
    }
    if code
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some()
    {
        return Some(code.to_ascii_lowercase());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_win32_and_macos_keycodes() {
        assert_eq!(win32_vk_to_w3c_code(0x56, false), Some("KeyV"));
        assert_eq!(key_name_to_win32_vk("v"), Some(0x56));
        assert_eq!(macos_keycode_to_w3c_code(0x09), Some("KeyV"));
        assert_eq!(w3c_code_to_key_name("KeyV").as_deref(), Some("v"));
        assert_eq!(key_name_to_win32_vk("escape"), None);
        assert_eq!(win32_vk_to_w3c_code(0x1B, false), Some("Escape"));
        assert_eq!(w3c_code_to_key_name("Escape").as_deref(), Some("escape"));
    }

    #[test]
    fn win32_key_table_roundtrips_all_bindable_keys() {
        for vk in 0x41u32..=0x5A {
            let code = win32_vk_to_w3c_code(vk, false);
            let name = code.and_then(w3c_code_to_key_name);
            assert_eq!(
                name.as_deref().and_then(key_name_to_win32_vk),
                Some(vk as u16)
            );
        }
        for vk in 0x30u32..=0x39 {
            let code = win32_vk_to_w3c_code(vk, false);
            let name = code.and_then(w3c_code_to_key_name);
            assert_eq!(
                name.as_deref().and_then(key_name_to_win32_vk),
                Some(vk as u16)
            );
        }
        for vk in 0x70u32..=0x87 {
            let code = win32_vk_to_w3c_code(vk, false);
            let name = code.and_then(w3c_code_to_key_name);
            assert_eq!(
                name.as_deref().and_then(key_name_to_win32_vk),
                Some(vk as u16)
            );
        }
        for entry in SPECIAL_KEYS {
            assert_eq!(
                win32_vk_to_w3c_code(u32::from(entry.win32_vk), false),
                Some(entry.w3c_code)
            );
            assert_eq!(
                w3c_code_to_key_name(entry.w3c_code).as_deref(),
                Some(entry.canonical)
            );
            let expected_vk = entry.hotkey_bindable.then_some(entry.win32_vk);
            assert_eq!(key_name_to_win32_vk(entry.canonical), expected_vk);
            if let Some(alias) = entry.alias {
                assert_eq!(key_name_to_win32_vk(alias), expected_vk);
            }
        }
    }

    #[test]
    fn win_swallow_state_tracks_win_v_capture_combo() {
        let state = WinSwallowState::default();
        let (state, swallow_win_down) = capture_decision(state, "MetaLeft", true);
        assert!(swallow_win_down);
        assert!(state.any());

        // OS GetAsyncKeyState cannot see the swallowed Win key, yet KeyV must carry platform=true.
        let (state, swallow_v_down) = capture_decision(state, "KeyV", true);
        assert!(swallow_v_down);
        let mods = build_captured_modifiers(RawModifierState::default(), state, "KeyV", true);
        assert!(mods.platform);
        assert!(!mods.control && !mods.alt && !mods.shift);

        // Releasing MetaLeft clears the swallowed bit and swallows the key-up.
        let (state, swallow_win_up) = capture_decision(state, "MetaLeft", false);
        assert!(swallow_win_up);
        assert!(!state.any());
    }
}
