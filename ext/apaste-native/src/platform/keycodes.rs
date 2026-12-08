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

const WIN_LEFT_BIT: u8 = 0b01;
const WIN_RIGHT_BIT: u8 = 0b10;

/// Windows keys whose key-down the capture hook swallowed and that are still held.
///
/// The system never sees a swallowed key-down, so `GetAsyncKeyState` reports that Win key as
/// released. Microsoft documents that a low-level hook runs before the asynchronous key state is
/// updated, so even the key being processed cannot be read back. The hook therefore tracks the
/// Win keys it swallowed itself and adds them to the modifiers of every later event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct WinSwallowState(u8);

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
impl WinSwallowState {
    /// Rebuilds the state from the bits stored in an atomic.
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & (WIN_LEFT_BIT | WIN_RIGHT_BIT))
    }

    /// Bits to store in an atomic.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether any swallowed Win key is still held.
    #[must_use]
    pub const fn any(self) -> bool {
        self.0 != 0
    }

    /// Applies a Win key transition and returns the new state plus whether the hook swallows it.
    ///
    /// A key-down is always swallowed and remembered. A key-up is swallowed only when its
    /// key-down was, so the system never receives a release without a press.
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
            (Self(self.0 & !bit), self.0 & bit != 0)
        }
    }
}

/// Decides whether the capture hook swallows a key event and returns the updated Win state.
///
/// Non-modifier keys and Win key-downs are swallowed so another app's `RegisterHotKey` binding or
/// the Start menu cannot react to the keystroke being recorded. Ctrl, Alt and Shift always pass
/// through in both directions so the system never keeps a stuck modifier.
#[must_use]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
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

/// Modifier state the OS reports through `GetAsyncKeyState`, valid for keys the hook passed on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct RawModifierState {
    /// Either Control key is down.
    pub control: bool,
    /// Either Alt key is down.
    pub alt: bool,
    /// Either Shift key is down.
    pub shift: bool,
    /// Either Win key is down, as far as the OS knows.
    pub win: bool,
    /// Right Alt together with left Control (AltGr on layouts that synthesize it).
    pub alt_graph: bool,
}

/// Builds the modifiers of a captured event.
///
/// `win_after` is the swallowed-Win state after this event was applied. The modifier key being
/// pressed or released always reflects the event itself, because the OS state lags behind it.
#[must_use]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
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

    fn modifiers_after(
        state: WinSwallowState,
        raw: RawModifierState,
        code: &str,
        is_down: bool,
    ) -> (WinSwallowState, bool, CapturedKeyModifiers) {
        let (next, swallow) = capture_decision(state, code, is_down);
        (
            next,
            swallow,
            build_captured_modifiers(raw, next, code, is_down),
        )
    }

    #[test]
    fn win_down_swallowed_then_key_reports_platform() {
        // Regression: the hook swallows the Win key-down, so the OS never reports Win as held
        // (`raw.win` stays false) and the following V used to lose its platform modifier.
        let raw = RawModifierState::default();
        let (state, swallowed, win_mods) =
            modifiers_after(WinSwallowState::default(), raw, "MetaLeft", true);
        assert!(swallowed);
        assert!(win_mods.platform);

        let (state, swallowed, v_mods) = modifiers_after(state, raw, "KeyV", true);
        assert!(swallowed);
        assert!(v_mods.platform);
        assert!(!v_mods.control && !v_mods.alt && !v_mods.shift);
        assert!(state.any());
    }

    #[test]
    fn win_up_swallowed_only_if_down_was() {
        let (state, swallow) = capture_decision(WinSwallowState::default(), "MetaLeft", false);
        assert!(
            !swallow,
            "a release whose press was not swallowed must pass through"
        );
        assert!(!state.any());

        let (state, _) = capture_decision(WinSwallowState::default(), "MetaLeft", true);
        let (state, swallow) = capture_decision(state, "MetaLeft", false);
        assert!(swallow);
        assert!(!state.any());
    }

    #[test]
    fn left_right_win_independent() {
        let (state, _) = capture_decision(WinSwallowState::default(), "MetaLeft", true);
        let (state, _) = capture_decision(state, "MetaRight", true);
        let (state, swallow) = capture_decision(state, "MetaLeft", false);
        assert!(swallow);
        assert!(state.any(), "the right Win key is still held");
        let mods = build_captured_modifiers(RawModifierState::default(), state, "KeyV", true);
        assert!(mods.platform);

        let (state, swallow) = capture_decision(state, "MetaRight", false);
        assert!(swallow);
        assert!(!state.any());
    }

    #[test]
    fn from_bits_ignores_unknown_bits_and_default_is_empty() {
        assert!(!WinSwallowState::default().any());
        assert_eq!(
            WinSwallowState::from_bits(0b1111_1100),
            WinSwallowState::default()
        );
        let both = WinSwallowState::from_bits(0b11);
        assert!(both.any());
        assert_eq!(both.bits(), 0b11);
    }

    #[test]
    fn capture_decision_swallows_keys_but_passes_ctrl_alt_shift() {
        let state = WinSwallowState::default();
        for code in ["KeyV", "Space", "F8", "Escape", "Digit1"] {
            assert!(capture_decision(state, code, true).1, "{code} down");
            assert!(capture_decision(state, code, false).1, "{code} up");
        }
        for code in [
            "ControlLeft",
            "ControlRight",
            "ShiftLeft",
            "ShiftRight",
            "AltLeft",
            "AltRight",
        ] {
            assert!(!capture_decision(state, code, true).1, "{code} down");
            assert!(!capture_decision(state, code, false).1, "{code} up");
        }
        // A Win key-down is always swallowed, which a plain modifier is not.
        assert!(capture_decision(state, "MetaRight", true).1);
    }

    #[test]
    fn modifier_event_reflects_itself_not_the_lagging_os_state() {
        // The OS has not yet marked Control as held when its own key-down reaches the hook.
        let (_, _, down) = modifiers_after(
            WinSwallowState::default(),
            RawModifierState::default(),
            "ControlLeft",
            true,
        );
        assert!(down.control);

        // ...and still reports it held when its key-up reaches the hook.
        let raw = RawModifierState {
            control: true,
            ..RawModifierState::default()
        };
        let (_, _, up) = modifiers_after(WinSwallowState::default(), raw, "ControlLeft", false);
        assert!(!up.control);
    }

    #[test]
    fn win_release_without_swallowed_press_clears_platform() {
        // Win was pressed before the hook started: the OS still reports it held during the
        // release, but the release event itself says it is gone.
        let raw = RawModifierState {
            win: true,
            ..RawModifierState::default()
        };
        let (_, swallowed, mods) =
            modifiers_after(WinSwallowState::default(), raw, "MetaLeft", false);
        assert!(!swallowed);
        assert!(!mods.platform);
    }

    #[test]
    fn os_reported_win_still_counts_for_unswallowed_press() {
        // A Win press the hook did not swallow (focus was elsewhere) is visible to the OS.
        let raw = RawModifierState {
            win: true,
            ..RawModifierState::default()
        };
        let (_, _, mods) = modifiers_after(WinSwallowState::default(), raw, "KeyV", true);
        assert!(mods.platform);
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
