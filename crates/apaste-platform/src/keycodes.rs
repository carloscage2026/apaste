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

/// Map a Win32 virtual-key code (+ `extended` flag from `LLKHF_EXTENDED`) to a W3C physical `code`.
pub fn win32_vk_to_w3c_code(vk: u32, extended: bool) -> Option<&'static str> {
    match vk {
        0x41 => Some("KeyA"),
        0x42 => Some("KeyB"),
        0x43 => Some("KeyC"),
        0x44 => Some("KeyD"),
        0x45 => Some("KeyE"),
        0x46 => Some("KeyF"),
        0x47 => Some("KeyG"),
        0x48 => Some("KeyH"),
        0x49 => Some("KeyI"),
        0x4A => Some("KeyJ"),
        0x4B => Some("KeyK"),
        0x4C => Some("KeyL"),
        0x4D => Some("KeyM"),
        0x4E => Some("KeyN"),
        0x4F => Some("KeyO"),
        0x50 => Some("KeyP"),
        0x51 => Some("KeyQ"),
        0x52 => Some("KeyR"),
        0x53 => Some("KeyS"),
        0x54 => Some("KeyT"),
        0x55 => Some("KeyU"),
        0x56 => Some("KeyV"),
        0x57 => Some("KeyW"),
        0x58 => Some("KeyX"),
        0x59 => Some("KeyY"),
        0x5A => Some("KeyZ"),
        0x30 => Some("Digit0"),
        0x31 => Some("Digit1"),
        0x32 => Some("Digit2"),
        0x33 => Some("Digit3"),
        0x34 => Some("Digit4"),
        0x35 => Some("Digit5"),
        0x36 => Some("Digit6"),
        0x37 => Some("Digit7"),
        0x38 => Some("Digit8"),
        0x39 => Some("Digit9"),
        0x70 => Some("F1"),
        0x71 => Some("F2"),
        0x72 => Some("F3"),
        0x73 => Some("F4"),
        0x74 => Some("F5"),
        0x75 => Some("F6"),
        0x76 => Some("F7"),
        0x77 => Some("F8"),
        0x78 => Some("F9"),
        0x79 => Some("F10"),
        0x7A => Some("F11"),
        0x7B => Some("F12"),
        0x7C => Some("F13"),
        0x7D => Some("F14"),
        0x7E => Some("F15"),
        0x7F => Some("F16"),
        0x80 => Some("F17"),
        0x81 => Some("F18"),
        0x82 => Some("F19"),
        0x83 => Some("F20"),
        0x84 => Some("F21"),
        0x85 => Some("F22"),
        0x86 => Some("F23"),
        0x87 => Some("F24"),
        0x20 => Some("Space"),
        0x09 => Some("Tab"),
        0x0D => Some("Enter"),
        0x1B => Some("Escape"),
        0x08 => Some("Backspace"),
        0x2E => Some("Delete"),
        0x2D => Some("Insert"),
        0x24 => Some("Home"),
        0x23 => Some("End"),
        0x21 => Some("PageUp"),
        0x22 => Some("PageDown"),
        0x26 => Some("ArrowUp"),
        0x28 => Some("ArrowDown"),
        0x25 => Some("ArrowLeft"),
        0x27 => Some("ArrowRight"),
        0xA0 => Some("ShiftLeft"),
        0xA1 => Some("ShiftRight"),
        0xA2 => Some("ControlLeft"),
        0xA3 => Some("ControlRight"),
        0xA4 => Some("AltLeft"),
        0xA5 => Some("AltRight"),
        0x5B => Some("MetaLeft"),
        0x5C => Some("MetaRight"),
        0xBD => Some("Minus"),
        0xBB => Some("Equal"),
        0xDB => Some("BracketLeft"),
        0xDD => Some("BracketRight"),
        0xDC => Some("Backslash"),
        0xBA => Some("Semicolon"),
        0xDE => Some("Quote"),
        0xC0 => Some("Backquote"),
        0xBC => Some("Comma"),
        0xBE => Some("Period"),
        0xBF => Some("Slash"),
        0x10 => Some(if extended { "ShiftRight" } else { "ShiftLeft" }),
        0x11 => Some(if extended {
            "ControlRight"
        } else {
            "ControlLeft"
        }),
        0x12 => Some(if extended { "AltRight" } else { "AltLeft" }),
        _ => None,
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
    match lower.as_str() {
        "f1" => Some(0x70),
        "f2" => Some(0x71),
        "f3" => Some(0x72),
        "f4" => Some(0x73),
        "f5" => Some(0x74),
        "f6" => Some(0x75),
        "f7" => Some(0x76),
        "f8" => Some(0x77),
        "f9" => Some(0x78),
        "f10" => Some(0x79),
        "f11" => Some(0x7A),
        "f12" => Some(0x7B),
        "f13" => Some(0x7C),
        "f14" => Some(0x7D),
        "f15" => Some(0x7E),
        "f16" => Some(0x7F),
        "f17" => Some(0x80),
        "f18" => Some(0x81),
        "f19" => Some(0x82),
        "f20" => Some(0x83),
        "f21" => Some(0x84),
        "f22" => Some(0x85),
        "f23" => Some(0x86),
        "f24" => Some(0x87),
        "space" => Some(0x20),
        "tab" => Some(0x09),
        "enter" => Some(0x0D),
        "backspace" => Some(0x08),
        "delete" => Some(0x2E),
        "insert" => Some(0x2D),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" => Some(0x21),
        "pagedown" => Some(0x22),
        "arrowup" => Some(0x26),
        "arrowdown" => Some(0x28),
        "arrowleft" => Some(0x25),
        "arrowright" => Some(0x27),
        "-" | "minus" => Some(0xBD),
        "=" | "equal" => Some(0xBB),
        "[" | "bracketleft" => Some(0xDB),
        "]" | "bracketright" => Some(0xDD),
        "\\" | "backslash" => Some(0xDC),
        ";" | "semicolon" => Some(0xBA),
        "'" | "quote" => Some(0xDE),
        "`" | "backquote" => Some(0xC0),
        "," | "comma" => Some(0xBC),
        "." | "period" => Some(0xBE),
        "/" | "slash" => Some(0xBF),
        _ => None,
    }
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
    match code {
        "Space" => Some("space".to_owned()),
        "Tab" => Some("tab".to_owned()),
        "Enter" => Some("enter".to_owned()),
        "Escape" => Some("escape".to_owned()),
        "Backspace" => Some("backspace".to_owned()),
        "Delete" => Some("delete".to_owned()),
        "Insert" => Some("insert".to_owned()),
        "Home" => Some("home".to_owned()),
        "End" => Some("end".to_owned()),
        "PageUp" => Some("pageup".to_owned()),
        "PageDown" => Some("pagedown".to_owned()),
        "ArrowUp" => Some("arrowup".to_owned()),
        "ArrowDown" => Some("arrowdown".to_owned()),
        "ArrowLeft" => Some("arrowleft".to_owned()),
        "ArrowRight" => Some("arrowright".to_owned()),
        "Minus" => Some("-".to_owned()),
        "Equal" => Some("=".to_owned()),
        "BracketLeft" => Some("[".to_owned()),
        "BracketRight" => Some("]".to_owned()),
        "Backslash" => Some("\\".to_owned()),
        "Semicolon" => Some(";".to_owned()),
        "Quote" => Some("'".to_owned()),
        "Backquote" => Some("`".to_owned()),
        "Comma" => Some(",".to_owned()),
        "Period" => Some(".".to_owned()),
        "Slash" => Some("/".to_owned()),
        other if other.starts_with('F') && other[1..].parse::<u8>().is_ok() => {
            Some(other.to_ascii_lowercase())
        }
        _ => None,
    }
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
