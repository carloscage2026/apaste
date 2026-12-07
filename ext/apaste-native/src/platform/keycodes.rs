//! Cross-platform hardware keycode mapping for native low-level shortcut capture.

use serde::{Deserialize, Serialize};

/// Modifier key states matching NSH's `KeyEvent["modifiers"]` shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedKeyModifiers {
    /// Control key held.
    pub control: bool,
    /// Alt / Option key held.
    pub alt: bool,
    /// Shift key held.
    pub shift: bool,
    /// Platform key held (`Cmd` on macOS, `Win` on Windows).
    pub platform: bool,
    /// AltGraph key held (Windows Ctrl+Alt level).
    pub alt_graph: bool,
}

/// Hardware key event emitted by native OS keyboard capture hooks.
///
/// Serialized with camelCase keys so the frontend `ShortcutRecorder` can feed it
/// directly into `normalizeKeyEvent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedKeyEvent {
    /// Transition kind: `"keyDown"` or `"keyUp"`.
    pub kind: String,
    /// W3C physical key code (e.g. `"KeyV"`, `"Space"`, `"F8"`, `"ControlLeft"`).
    pub code: String,
    /// Logical key fallback (e.g. `"v"`, `" "`, `"F8"`, `"Control"`).
    pub key: String,
    /// Whether this event is an OS auto-repeat while held.
    pub repeat: bool,
    /// Active modifier flags for this transition.
    pub modifiers: CapturedKeyModifiers,
}

/// Returns `true` if `code` identifies a standalone modifier key.
#[must_use]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn is_modifier_code(code: &str) -> bool {
    matches!(
        code,
        "ControlLeft"
            | "ControlRight"
            | "ShiftLeft"
            | "ShiftRight"
            | "AltLeft"
            | "AltRight"
            | "MetaLeft"
            | "MetaRight"
    )
}

/// Maps a W3C physical `code` string to a reasonable fallback logical `key` string.
#[must_use]
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub fn code_to_fallback_key(code: &str) -> &'static str {
    match code {
        "KeyA" => "a",
        "KeyB" => "b",
        "KeyC" => "c",
        "KeyD" => "d",
        "KeyE" => "e",
        "KeyF" => "f",
        "KeyG" => "g",
        "KeyH" => "h",
        "KeyI" => "i",
        "KeyJ" => "j",
        "KeyK" => "k",
        "KeyL" => "l",
        "KeyM" => "m",
        "KeyN" => "n",
        "KeyO" => "o",
        "KeyP" => "p",
        "KeyQ" => "q",
        "KeyR" => "r",
        "KeyS" => "s",
        "KeyT" => "t",
        "KeyU" => "u",
        "KeyV" => "v",
        "KeyW" => "w",
        "KeyX" => "x",
        "KeyY" => "y",
        "KeyZ" => "z",
        "Digit0" => "0",
        "Digit1" => "1",
        "Digit2" => "2",
        "Digit3" => "3",
        "Digit4" => "4",
        "Digit5" => "5",
        "Digit6" => "6",
        "Digit7" => "7",
        "Digit8" => "8",
        "Digit9" => "9",
        "F1" => "F1",
        "F2" => "F2",
        "F3" => "F3",
        "F4" => "F4",
        "F5" => "F5",
        "F6" => "F6",
        "F7" => "F7",
        "F8" => "F8",
        "F9" => "F9",
        "F10" => "F10",
        "F11" => "F11",
        "F12" => "F12",
        "F13" => "F13",
        "F14" => "F14",
        "F15" => "F15",
        "F16" => "F16",
        "F17" => "F17",
        "F18" => "F18",
        "F19" => "F19",
        "F20" => "F20",
        "F21" => "F21",
        "F22" => "F22",
        "F23" => "F23",
        "F24" => "F24",
        "Space" => " ",
        "Escape" => "Escape",
        "Backspace" => "Backspace",
        "Delete" => "Delete",
        "Tab" => "Tab",
        "Enter" => "Enter",
        "Insert" => "Insert",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "PageUp",
        "PageDown" => "PageDown",
        "ArrowUp" => "ArrowUp",
        "ArrowDown" => "ArrowDown",
        "ArrowLeft" => "ArrowLeft",
        "ArrowRight" => "ArrowRight",
        "Minus" => "-",
        "Equal" => "=",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backslash" => "\\",
        "Semicolon" => ";",
        "Quote" => "'",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Backquote" => "`",
        "ControlLeft" | "ControlRight" => "Control",
        "ShiftLeft" | "ShiftRight" => "Shift",
        "AltLeft" | "AltRight" => "Alt",
        "MetaLeft" | "MetaRight" => "Meta",
        _ => "",
    }
}

/// Maps a Windows Win32 virtual-key code (`vkCode`) and extended-key flag to a W3C `code` string.
#[must_use]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn windows_vk_to_code(vk: u32, extended: bool) -> Option<&'static str> {
    match vk {
        0x08 => Some("Backspace"),
        0x09 => Some("Tab"),
        0x0D => Some("Enter"),
        0x10 => Some("ShiftLeft"),
        0x11 => Some(if extended {
            "ControlRight"
        } else {
            "ControlLeft"
        }),
        0x12 => Some(if extended { "AltRight" } else { "AltLeft" }),
        0x1B => Some("Escape"),
        0x20 => Some("Space"),
        0x21 => Some("PageUp"),
        0x22 => Some("PageDown"),
        0x23 => Some("End"),
        0x24 => Some("Home"),
        0x25 => Some("ArrowLeft"),
        0x26 => Some("ArrowUp"),
        0x27 => Some("ArrowRight"),
        0x28 => Some("ArrowDown"),
        0x2D => Some("Insert"),
        0x2E => Some("Delete"),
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
        0x5B => Some("MetaLeft"),
        0x5C => Some("MetaRight"),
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
        0xA0 => Some("ShiftLeft"),
        0xA1 => Some("ShiftRight"),
        0xA2 => Some("ControlLeft"),
        0xA3 => Some("ControlRight"),
        0xA4 => Some("AltLeft"),
        0xA5 => Some("AltRight"),
        0xBA => Some("Semicolon"),
        0xBB => Some("Equal"),
        0xBC => Some("Comma"),
        0xBD => Some("Minus"),
        0xBE => Some("Period"),
        0xBF => Some("Slash"),
        0xC0 => Some("Backquote"),
        0xDB => Some("BracketLeft"),
        0xDC => Some("Backslash"),
        0xDD => Some("BracketRight"),
        0xDE => Some("Quote"),
        _ => None,
    }
}

/// Maps a macOS Carbon/CoreGraphics virtual `CGKeyCode` (`kVK_*`) to a W3C `code` string.
#[must_use]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn macos_keycode_to_code(keycode: u16) -> Option<&'static str> {
    match keycode {
        0x00 => Some("KeyA"),
        0x01 => Some("KeyS"),
        0x02 => Some("KeyD"),
        0x03 => Some("KeyF"),
        0x04 => Some("KeyH"),
        0x05 => Some("KeyG"),
        0x06 => Some("KeyZ"),
        0x07 => Some("KeyX"),
        0x08 => Some("KeyC"),
        0x09 => Some("KeyV"),
        0x0B => Some("KeyB"),
        0x0C => Some("KeyQ"),
        0x0D => Some("KeyW"),
        0x0E => Some("KeyE"),
        0x0F => Some("KeyR"),
        0x10 => Some("KeyY"),
        0x11 => Some("KeyT"),
        0x12 => Some("Digit1"),
        0x13 => Some("Digit2"),
        0x14 => Some("Digit3"),
        0x15 => Some("Digit4"),
        0x16 => Some("Digit6"),
        0x17 => Some("Digit5"),
        0x18 => Some("Equal"),
        0x19 => Some("Digit9"),
        0x1A => Some("Digit7"),
        0x1B => Some("Minus"),
        0x1C => Some("Digit8"),
        0x1D => Some("Digit0"),
        0x1E => Some("BracketRight"),
        0x1F => Some("KeyO"),
        0x20 => Some("KeyU"),
        0x21 => Some("BracketLeft"),
        0x22 => Some("KeyI"),
        0x23 => Some("KeyP"),
        0x24 => Some("Enter"),
        0x25 => Some("KeyL"),
        0x26 => Some("KeyJ"),
        0x27 => Some("Quote"),
        0x28 => Some("KeyK"),
        0x29 => Some("Semicolon"),
        0x2A => Some("Backslash"),
        0x2B => Some("Comma"),
        0x2C => Some("Slash"),
        0x2D => Some("KeyN"),
        0x2E => Some("KeyM"),
        0x2F => Some("Period"),
        0x30 => Some("Tab"),
        0x31 => Some("Space"),
        0x32 => Some("Backquote"),
        0x33 => Some("Backspace"),
        0x35 => Some("Escape"),
        0x36 => Some("MetaRight"),
        0x37 => Some("MetaLeft"),
        0x38 => Some("ShiftLeft"),
        0x3A => Some("AltLeft"),
        0x3B => Some("ControlLeft"),
        0x3C => Some("ShiftRight"),
        0x3D => Some("AltRight"),
        0x3E => Some("ControlRight"),
        0x40 => Some("F17"),
        0x4F => Some("F18"),
        0x50 => Some("F19"),
        0x5A => Some("F20"),
        0x60 => Some("F5"),
        0x61 => Some("F6"),
        0x62 => Some("F7"),
        0x63 => Some("F3"),
        0x64 => Some("F8"),
        0x65 => Some("F9"),
        0x67 => Some("F11"),
        0x69 => Some("F13"),
        0x6A => Some("F16"),
        0x6B => Some("F14"),
        0x6D => Some("F10"),
        0x6F => Some("F12"),
        0x71 => Some("F15"),
        0x73 => Some("Home"),
        0x74 => Some("PageUp"),
        0x75 => Some("Delete"),
        0x76 => Some("F4"),
        0x77 => Some("End"),
        0x78 => Some("F2"),
        0x79 => Some("PageDown"),
        0x7A => Some("F1"),
        0x7B => Some("ArrowLeft"),
        0x7C => Some("ArrowRight"),
        0x7D => Some("ArrowDown"),
        0x7E => Some("ArrowUp"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_vk_mapping_covers_alnum_fn_modifiers_and_punctuation() {
        assert_eq!(windows_vk_to_code(0x56, false), Some("KeyV"));
        assert_eq!(windows_vk_to_code(0x31, false), Some("Digit1"));
        assert_eq!(windows_vk_to_code(0x20, false), Some("Space"));
        assert_eq!(windows_vk_to_code(0x1B, false), Some("Escape"));
        assert_eq!(windows_vk_to_code(0x77, false), Some("F8"));
        assert_eq!(windows_vk_to_code(0xA2, false), Some("ControlLeft"));
        assert_eq!(windows_vk_to_code(0xA3, true), Some("ControlRight"));
        assert_eq!(windows_vk_to_code(0x12, true), Some("AltRight"));
        assert_eq!(windows_vk_to_code(0x5B, true), Some("MetaLeft"));
        assert_eq!(windows_vk_to_code(0xBB, false), Some("Equal"));
        assert_eq!(windows_vk_to_code(0xBD, false), Some("Minus"));
        assert_eq!(windows_vk_to_code(0xFF, false), None);
    }

    #[test]
    fn macos_keycode_mapping_covers_alnum_fn_modifiers_and_navigation() {
        assert_eq!(macos_keycode_to_code(0x09), Some("KeyV"));
        assert_eq!(macos_keycode_to_code(0x01), Some("KeyS"));
        assert_eq!(macos_keycode_to_code(0x12), Some("Digit1"));
        assert_eq!(macos_keycode_to_code(0x31), Some("Space"));
        assert_eq!(macos_keycode_to_code(0x35), Some("Escape"));
        assert_eq!(macos_keycode_to_code(0x33), Some("Backspace"));
        assert_eq!(macos_keycode_to_code(0x75), Some("Delete"));
        assert_eq!(macos_keycode_to_code(0x64), Some("F8"));
        assert_eq!(macos_keycode_to_code(0x37), Some("MetaLeft"));
        assert_eq!(macos_keycode_to_code(0x38), Some("ShiftLeft"));
        assert_eq!(macos_keycode_to_code(0x3A), Some("AltLeft"));
        assert_eq!(macos_keycode_to_code(0x3B), Some("ControlLeft"));
        assert_eq!(macos_keycode_to_code(0x7B), Some("ArrowLeft"));
        assert_eq!(macos_keycode_to_code(0xFF), None);
    }

    #[test]
    fn captured_key_event_serializes_in_camel_case() {
        let ev = CapturedKeyEvent {
            kind: "keyDown".to_owned(),
            code: "KeyV".to_owned(),
            key: code_to_fallback_key("KeyV").to_owned(),
            repeat: false,
            modifiers: CapturedKeyModifiers {
                control: true,
                alt: false,
                shift: true,
                platform: false,
                alt_graph: false,
            },
        };
        assert!(is_modifier_code("ControlLeft"));
        assert!(!is_modifier_code("KeyV"));
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains("\"altGraph\":false"));
        assert!(json.contains("\"code\":\"KeyV\""));
        assert!(json.contains("\"kind\":\"keyDown\""));
    }
}
