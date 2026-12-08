//! Native low-level global hotkeys for key combinations the OS shell reserves, such as Win+V.
//!
//! The UI first tries `GlobalShortcut` (`RegisterHotKey`), which also fires over elevated windows.
//! A combination that contains the Windows key and is refused there falls back to this module:
//! a low-level keyboard hook compares each key press with the registered bindings, swallows a
//! match so the shell never sees it, and raises a flag that the UI polls.
//!
//! Everything in this file is pure and platform independent so it can be unit tested on any host.
//! The hook itself lives in `platform/windows.rs`. The hook only compares the pressed key and the
//! held modifiers with the bindings. It never records, logs or forwards key data.

use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

use nsh_core::desktop::{Key, Shortcut};

use crate::platform::{HotkeyHookHandle, PlatformError, create_backend};

/// Most bindings that can be registered at once (the drawer and the Paste Stack shortcuts).
pub const MAX_BINDINGS: usize = 4;

/// Modifier set of a hotkey: Control, Alt, Shift and the Windows key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HotkeyMods(u8);

impl HotkeyMods {
    const CTRL: u8 = 0b0001;
    const ALT: u8 = 0b0010;
    const SHIFT: u8 = 0b0100;
    const WIN: u8 = 0b1000;

    /// Builds a set from the four modifier flags.
    #[must_use]
    pub const fn new(ctrl: bool, alt: bool, shift: bool, win: bool) -> Self {
        let mut bits = 0;
        if ctrl {
            bits |= Self::CTRL;
        }
        if alt {
            bits |= Self::ALT;
        }
        if shift {
            bits |= Self::SHIFT;
        }
        if win {
            bits |= Self::WIN;
        }
        Self(bits)
    }

    /// Whether the Windows key is part of the set.
    #[must_use]
    pub const fn win(self) -> bool {
        self.0 & Self::WIN != 0
    }

    /// Whether Alt is part of the set.
    #[must_use]
    pub const fn alt(self) -> bool {
        self.0 & Self::ALT != 0
    }
}

/// A parsed hotkey: its modifiers and the Win32 virtual-key code of its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeySpec {
    /// Modifiers that must be held, and no others.
    pub mods: HotkeyMods,
    /// Virtual-key code of the main key.
    pub vk: u8,
}

impl HotkeySpec {
    const ENABLED: u32 = 1 << 16;

    /// Parses a shortcut string as the recorder stores it (`"win+shift+v"`).
    ///
    /// Uses the same parser as `GlobalShortcut.register`, so both accept the same vocabulary.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let shortcut = Shortcut::parse(text, false).ok()?;
        Some(Self {
            mods: HotkeyMods::new(shortcut.ctrl, shortcut.alt, shortcut.shift, shortcut.meta),
            vk: key_to_vk(shortcut.key)?,
        })
    }

    /// Whether the hook may handle this hotkey. Only Windows-key combinations qualify: every other
    /// combination keeps using `RegisterHotKey`, which also works while an elevated window has the
    /// focus.
    #[must_use]
    pub const fn hook_eligible(self) -> bool {
        self.mods.win()
    }

    /// Whether releasing the modifier would activate the Start menu or a menu bar, so the hook
    /// injects a mask key when the hotkey fires.
    #[must_use]
    pub const fn needs_mask(self) -> bool {
        self.mods.win() || self.mods.alt()
    }

    const fn encode(self) -> u32 {
        Self::ENABLED | ((self.mods.0 as u32) << 8) | self.vk as u32
    }

    const fn decode(raw: u32) -> Option<Self> {
        if raw & Self::ENABLED == 0 {
            return None;
        }
        Some(Self {
            mods: HotkeyMods(((raw >> 8) & 0xFF) as u8),
            vk: (raw & 0xFF) as u8,
        })
    }
}

/// Maps a parsed key to its Win32 virtual-key code (US layout, like the recorder's capture path).
fn key_to_vk(key: Key) -> Option<u8> {
    Some(match key {
        Key::Char(c) => match c {
            'a'..='z' => c.to_ascii_uppercase() as u8,
            '0'..='9' => c as u8,
            ';' => 0xBA,
            '=' => 0xBB,
            ',' => 0xBC,
            '-' => 0xBD,
            '.' => 0xBE,
            '/' => 0xBF,
            '`' => 0xC0,
            '[' => 0xDB,
            '\\' => 0xDC,
            ']' => 0xDD,
            '\'' => 0xDE,
            _ => return None,
        },
        Key::Backspace => 0x08,
        Key::Tab => 0x09,
        Key::Enter => 0x0D,
        Key::Escape => 0x1B,
        Key::Space => 0x20,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::End => 0x23,
        Key::Home => 0x24,
        Key::Left => 0x25,
        Key::Up => 0x26,
        Key::Right => 0x27,
        Key::Down => 0x28,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        Key::F(n @ 1..=24) => 0x70 + (n - 1),
        Key::F(_) => return None,
    })
}

/// Whether `vk` is a modifier key, which the hook never swallows or matches on.
#[must_use]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub const fn is_modifier_vk(vk: u8) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// Lock-free table the hook thread reads and the registry writes.
///
/// A low-level hook must answer within a short deadline or Windows silently removes it, so the
/// hook callback only touches atomics.
pub struct HotkeySlots {
    bindings: [AtomicU32; MAX_BINDINGS],
    fired: [AtomicBool; MAX_BINDINGS],
}

impl HotkeySlots {
    /// An empty table.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bindings: [const { AtomicU32::new(0) }; MAX_BINDINGS],
            fired: [const { AtomicBool::new(false) }; MAX_BINDINGS],
        }
    }

    /// Stores (or with `None` clears) the binding of `slot` and drops any pending trigger.
    pub fn set(&self, slot: usize, spec: Option<HotkeySpec>) {
        if let (Some(binding), Some(fired)) = (self.bindings.get(slot), self.fired.get(slot)) {
            binding.store(spec.map_or(0, HotkeySpec::encode), Ordering::SeqCst);
            fired.store(false, Ordering::SeqCst);
        }
    }

    /// The binding stored in `slot`.
    #[must_use]
    pub fn get(&self, slot: usize) -> Option<HotkeySpec> {
        self.bindings
            .get(slot)
            .and_then(|binding| HotkeySpec::decode(binding.load(Ordering::SeqCst)))
    }

    /// The slots whose binding uses `vk` as its main key, in slot order.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn with_key(&self, vk: u8) -> impl Iterator<Item = (usize, HotkeySpec)> + '_ {
        (0..MAX_BINDINGS).filter_map(move |slot| {
            self.get(slot)
                .filter(|spec| spec.vk == vk)
                .map(|spec| (slot, spec))
        })
    }

    /// Raises the trigger flag of `slot`.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn mark_fired(&self, slot: usize) {
        if let Some(fired) = self.fired.get(slot) {
            fired.store(true, Ordering::SeqCst);
        }
    }

    /// Returns whether `slot` fired since the last call and clears the flag.
    #[must_use]
    pub fn take_fired(&self, slot: usize) -> bool {
        self.fired
            .get(slot)
            .is_some_and(|fired| fired.swap(false, Ordering::SeqCst))
    }
}

impl Default for HotkeySlots {
    fn default() -> Self {
        Self::new()
    }
}

/// Slots shared by the registry and the Windows hook thread.
pub static SLOTS: HotkeySlots = HotkeySlots::new();

/// Keys whose press the hook swallowed and whose release it has not seen yet.
///
/// Holding a matched key makes Windows repeat its key-down. Those repeats and the final key-up
/// must be swallowed as well, or the focused app would receive a stray `v` after the Win key is
/// released first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct SwallowSet {
    keys: [u8; 4],
    len: usize,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
impl SwallowSet {
    /// An empty set.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            keys: [0; 4],
            len: 0,
        }
    }

    /// Whether `vk` is being held after a swallowed press.
    #[must_use]
    pub fn contains(&self, vk: u8) -> bool {
        self.keys[..self.len].contains(&vk)
    }

    /// Remembers `vk`, dropping the oldest entry when the set is full.
    pub fn insert(&mut self, vk: u8) {
        if self.contains(vk) {
            return;
        }
        if self.len == self.keys.len() {
            self.keys.copy_within(1.., 0);
            self.len -= 1;
        }
        self.keys[self.len] = vk;
        self.len += 1;
    }

    /// Forgets `vk` and reports whether it was present.
    pub fn remove(&mut self, vk: u8) -> bool {
        let Some(index) = self.keys[..self.len].iter().position(|&key| key == vk) else {
            return false;
        };
        self.keys.copy_within(index + 1..self.len, index);
        self.len -= 1;
        true
    }

    /// Forgets every key.
    pub fn clear(&mut self) {
        self.len = 0;
    }
}

/// What the hook callback does with one key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum HookVerdict {
    /// Hand the event to the rest of the system untouched.
    Pass,
    /// Swallow the event without raising a hotkey (an auto-repeat or the release of a swallowed key).
    Swallow,
    /// Swallow the event and raise the binding in `slot`. With `mask` set, the hook also injects the
    /// mask key so releasing Win (or Alt) does not open the Start menu (or a menu bar).
    Fire { slot: usize, mask: bool },
}

/// Decides what to do with a key event.
///
/// Modifier keys always pass: the hook never swallows them, so the OS modifier state stays
/// reliable. `mods` reads the held modifiers from the OS and costs several system calls, so it
/// runs only for a key-down whose key is bound to some hotkey, never for ordinary typing.
/// Modifiers must then match exactly, as with `RegisterHotKey`: Win+Shift+V does not trigger a
/// Win+V binding.
#[must_use]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn decide(
    slots: &HotkeySlots,
    swallowed: &mut SwallowSet,
    vk: u8,
    is_down: bool,
    mods: impl FnOnce() -> HotkeyMods,
) -> HookVerdict {
    if is_modifier_vk(vk) {
        return HookVerdict::Pass;
    }
    if !is_down {
        return if swallowed.remove(vk) {
            HookVerdict::Swallow
        } else {
            HookVerdict::Pass
        };
    }
    if swallowed.contains(vk) {
        return HookVerdict::Swallow;
    }
    let mut bound = slots.with_key(vk).peekable();
    if bound.peek().is_none() {
        // Another key was pressed: whatever was held back before no longer repeats.
        swallowed.clear();
        return HookVerdict::Pass;
    }
    let held = mods();
    match bound.find(|(_, spec)| spec.mods == held) {
        Some((slot, spec)) => {
            swallowed.insert(vk);
            HookVerdict::Fire {
                slot,
                mask: spec.needs_mask(),
            }
        }
        None => {
            swallowed.clear();
            HookVerdict::Pass
        }
    }
}

struct Binding {
    id: String,
    spec: HotkeySpec,
    slot: usize,
}

type StartHook = Result<Option<Box<dyn HotkeyHookHandle>>, PlatformError>;

/// Bindings of the running app and the hook thread that serves them.
#[derive(Default)]
pub struct HotkeyRegistry {
    bindings: Vec<Binding>,
    hook: Option<Box<dyn HotkeyHookHandle>>,
}

impl HotkeyRegistry {
    /// An empty registry with no hook running.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bindings: Vec::new(),
            hook: None,
        }
    }

    /// Whether the hook thread is running.
    #[cfg(test)]
    #[must_use]
    pub fn hook_running(&self) -> bool {
        self.hook.is_some()
    }

    /// Registers `shortcut` under `id`, starting the hook on first use through `start_hook`.
    ///
    /// Returns `Ok(false)` when the shortcut cannot be served: it does not parse, it has no Windows
    /// key, the combination is taken by another id, every slot is used, or the platform has no hook.
    /// A failed registration changes nothing. Registering an id again replaces its shortcut.
    pub fn register(
        &mut self,
        slots: &HotkeySlots,
        id: &str,
        shortcut: &str,
        start_hook: impl FnOnce() -> StartHook,
    ) -> Result<bool, String> {
        let Some(spec) = HotkeySpec::parse(shortcut).filter(|spec| spec.hook_eligible()) else {
            return Ok(false);
        };
        if self
            .bindings
            .iter()
            .any(|binding| binding.id != id && binding.spec == spec)
        {
            return Ok(false);
        }
        let existing = self.bindings.iter().position(|binding| binding.id == id);
        let slot = match existing {
            Some(index) => self.bindings[index].slot,
            None => {
                let Some(free) =
                    (0..MAX_BINDINGS).find(|slot| self.bindings.iter().all(|b| b.slot != *slot))
                else {
                    return Ok(false);
                };
                free
            }
        };

        if self.hook.is_none() {
            match start_hook().map_err(|e| e.to_string())? {
                Some(handle) => self.hook = Some(handle),
                None => return Ok(false),
            }
        }

        slots.set(slot, Some(spec));
        match existing {
            Some(index) => self.bindings[index].spec = spec,
            None => self.bindings.push(Binding {
                id: id.to_owned(),
                spec,
                slot,
            }),
        }
        Ok(true)
    }

    /// Removes the binding of `id`, but only while it still holds `shortcut`.
    ///
    /// The UI re-registers on every settings change while the previous unregister is still in
    /// flight, so a late unregister of an old shortcut must not remove the new one. The hook stops
    /// with the last binding.
    ///
    /// Returns whether a binding was removed.
    pub fn unregister(&mut self, slots: &HotkeySlots, id: &str, shortcut: &str) -> bool {
        let Some(spec) = HotkeySpec::parse(shortcut) else {
            return false;
        };
        let Some(index) = self
            .bindings
            .iter()
            .position(|binding| binding.id == id && binding.spec == spec)
        else {
            return false;
        };
        let removed = self.bindings.remove(index);
        slots.set(removed.slot, None);
        if self.bindings.is_empty() {
            self.stop_hook();
        }
        true
    }

    /// Removes every binding and stops the hook. Returns whether anything was active.
    pub fn stop_all(&mut self, slots: &HotkeySlots) -> bool {
        let was_active = !self.bindings.is_empty() || self.hook.is_some();
        for binding in self.bindings.drain(..) {
            slots.set(binding.slot, None);
        }
        self.stop_hook();
        was_active
    }

    /// Ids of the bindings that fired since the last call, each at most once.
    #[must_use]
    pub fn drain_fired_ids(&self, slots: &HotkeySlots) -> Vec<String> {
        self.bindings
            .iter()
            .filter(|binding| slots.take_fired(binding.slot))
            .map(|binding| binding.id.clone())
            .collect()
    }

    fn stop_hook(&mut self) {
        if let Some(handle) = self.hook.take() {
            handle.stop();
        }
    }
}

fn registry() -> &'static Mutex<HotkeyRegistry> {
    static REGISTRY: OnceLock<Mutex<HotkeyRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HotkeyRegistry::new()))
}

/// Registers a hotkey in the process-wide registry. See [`HotkeyRegistry::register`].
///
/// The registry is process-wide rather than part of the engine state because the engine can be
/// re-initialized while the OS hook keeps running.
pub fn register_global(id: &str, shortcut: &str) -> Result<bool, String> {
    let mut guard = registry()
        .lock()
        .map_err(|_| "native hotkey registry lock poisoned".to_owned())?;
    guard.register(&SLOTS, id, shortcut, || {
        create_backend().start_hotkey_hook()
    })
}

/// Removes a hotkey from the process-wide registry. See [`HotkeyRegistry::unregister`].
pub fn unregister_global(id: &str, shortcut: &str) -> Result<bool, String> {
    let mut guard = registry()
        .lock()
        .map_err(|_| "native hotkey registry lock poisoned".to_owned())?;
    Ok(guard.unregister(&SLOTS, id, shortcut))
}

/// Removes every hotkey and stops the hook. Returns whether anything was active.
pub fn stop_all_global() -> Result<bool, String> {
    let mut guard = registry()
        .lock()
        .map_err(|_| "native hotkey registry lock poisoned".to_owned())?;
    Ok(guard.stop_all(&SLOTS))
}

/// Ids of the hotkeys that fired since the last call.
///
/// Called from the UI thread every few tens of milliseconds, so it never waits: when the registry
/// is busy the poll is skipped and the fired flags stay set for the next one.
#[must_use]
pub fn drain_fired_ids_global() -> Vec<String> {
    registry()
        .try_lock()
        .map(|guard| guard.drain_fired_ids(&SLOTS))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::*;
    use crate::platform::keycodes::windows_vk_to_code;

    const WIN: HotkeyMods = HotkeyMods::new(false, false, false, true);
    const WIN_SHIFT: HotkeyMods = HotkeyMods::new(false, false, true, true);
    const VK_V: u8 = 0x56;
    const VK_LWIN: u8 = 0x5B;
    const VK_LSHIFT: u8 = 0xA0;

    // ---- parsing ------------------------------------------------------------------------

    #[test]
    fn win_v() {
        let spec = HotkeySpec::parse("win+v").expect("win+v parses");
        assert_eq!(spec.vk, VK_V);
        assert_eq!(spec.mods, WIN);
        assert!(spec.hook_eligible());
    }

    #[test]
    fn case_order_alias_insensitive() {
        let expected = HotkeySpec::parse("win+shift+v");
        assert!(expected.is_some());
        for text in [
            "Shift+Win+V",
            "SUPER+shift+v",
            "meta+SHIFT+V",
            "cmd+shift+v",
        ] {
            assert_eq!(HotkeySpec::parse(text), expected, "{text}");
        }
    }

    #[test]
    fn named_and_punctuation_keys() {
        let cases: [(&str, u8); 12] = [
            ("win+space", 0x20),
            ("win+enter", 0x0D),
            ("win+escape", 0x1B),
            ("win+up", 0x26),
            ("win+pageup", 0x21),
            ("win+f1", 0x70),
            ("win+f24", 0x87),
            ("win+1", 0x31),
            ("win+minus", 0xBD),
            ("win+plus", 0xBB),
            ("win+;", 0xBA),
            ("win+`", 0xC0),
        ];
        for (text, vk) in cases {
            assert_eq!(HotkeySpec::parse(text).map(|s| s.vk), Some(vk), "{text}");
        }
    }

    #[test]
    fn invalid_rejected() {
        for text in [
            "",
            "win+",
            "win+v+x",
            "win+f25",
            "bogus+v",
            "win+v win+x",
            "win+é",
        ] {
            assert!(HotkeySpec::parse(text).is_none(), "{text:?}");
        }
    }

    #[test]
    fn eligible_needs_win() {
        assert!(HotkeySpec::parse("win+v").is_some_and(HotkeySpec::hook_eligible));
        assert!(HotkeySpec::parse("ctrl+win+v").is_some_and(HotkeySpec::hook_eligible));
        assert!(!HotkeySpec::parse("alt+shift+v").is_some_and(HotkeySpec::hook_eligible));
        assert!(!HotkeySpec::parse("ctrl+shift+s").is_some_and(HotkeySpec::hook_eligible));
    }

    #[test]
    fn mask_for_win_or_alt() {
        assert!(HotkeySpec::parse("win+v").is_some_and(HotkeySpec::needs_mask));
        assert!(HotkeySpec::parse("alt+v").is_some_and(HotkeySpec::needs_mask));
        assert!(!HotkeySpec::parse("ctrl+shift+v").is_some_and(HotkeySpec::needs_mask));
    }

    #[test]
    fn recorder_tokens_roundtrip_windows_vk() {
        // Mirrors `CODE_KEY_MAP` and `mapCodeToKey` in `src/ui/ShortcutRecorder.tsx`: each token
        // the recorder can emit must parse to the virtual key whose W3C code is the one that maps
        // back to the token.
        let mut cases: Vec<(String, String)> = [
            ("space", "Space"),
            ("minus", "Minus"),
            ("plus", "Equal"),
            ("[", "BracketLeft"),
            ("]", "BracketRight"),
            ("\\", "Backslash"),
            (";", "Semicolon"),
            ("'", "Quote"),
            (",", "Comma"),
            (".", "Period"),
            ("/", "Slash"),
            ("`", "Backquote"),
            ("up", "ArrowUp"),
            ("down", "ArrowDown"),
            ("left", "ArrowLeft"),
            ("right", "ArrowRight"),
            ("home", "Home"),
            ("end", "End"),
            ("pageup", "PageUp"),
            ("pagedown", "PageDown"),
            ("tab", "Tab"),
            ("enter", "Enter"),
            ("insert", "Insert"),
            ("escape", "Escape"),
            ("backspace", "Backspace"),
            ("delete", "Delete"),
        ]
        .map(|(token, code)| (token.to_owned(), code.to_owned()))
        .to_vec();
        cases
            .extend(('a'..='z').map(|c| (c.to_string(), format!("Key{}", c.to_ascii_uppercase()))));
        cases.extend(('0'..='9').map(|c| (c.to_string(), format!("Digit{c}"))));
        cases.extend((1..=24).map(|n| (format!("f{n}"), format!("F{n}"))));

        for (token, code) in cases {
            let spec = HotkeySpec::parse(&format!("win+{token}"))
                .unwrap_or_else(|| panic!("recorder token {token:?} must parse"));
            assert_eq!(
                windows_vk_to_code(u32::from(spec.vk), false),
                Some(code.as_str()),
                "token {token:?} (vk {:#04x})",
                spec.vk
            );
        }
    }

    #[test]
    fn slot_bits_roundtrip() {
        let slots = HotkeySlots::new();
        let spec = HotkeySpec::parse("ctrl+alt+shift+win+f12").expect("parses");
        slots.set(2, Some(spec));
        assert_eq!(slots.get(2), Some(spec));
        assert_eq!(slots.get(1), None);
        assert_eq!(slots.with_key(spec.vk).collect::<Vec<_>>(), vec![(2, spec)]);
        assert_eq!(slots.with_key(0x41).count(), 0);
        slots.set(2, None);
        assert_eq!(slots.get(2), None);
        assert_eq!(slots.get(MAX_BINDINGS), None, "out of range is empty");
    }

    // ---- hook decisions -----------------------------------------------------------------

    fn slots_with(shortcuts: &[&str]) -> HotkeySlots {
        let slots = HotkeySlots::new();
        for (slot, shortcut) in shortcuts.iter().enumerate() {
            slots.set(slot, HotkeySpec::parse(shortcut));
        }
        slots
    }

    fn press(slots: &HotkeySlots, set: &mut SwallowSet, vk: u8, mods: HotkeyMods) -> HookVerdict {
        decide(slots, set, vk, true, || mods)
    }

    fn release(slots: &HotkeySlots, set: &mut SwallowSet, vk: u8) -> HookVerdict {
        decide(slots, set, vk, false, || {
            panic!("modifiers are not read on key-up")
        })
    }

    #[test]
    fn exact_match_fires() {
        let slots = slots_with(&["win+v"]);
        let mut set = SwallowSet::new();
        assert_eq!(
            press(&slots, &mut set, VK_V, WIN),
            HookVerdict::Fire {
                slot: 0,
                mask: true
            }
        );
    }

    #[test]
    fn extra_or_missing_modifier_passes() {
        let slots = slots_with(&["win+v"]);
        let mut set = SwallowSet::new();
        assert_eq!(
            press(&slots, &mut set, VK_V, WIN_SHIFT),
            HookVerdict::Pass,
            "Win+Shift+V is not Win+V"
        );
        assert_eq!(
            press(&slots, &mut set, VK_V, HotkeyMods::default()),
            HookVerdict::Pass,
            "a plain v must keep typing"
        );
        assert_eq!(
            press(&slots, &mut set, 0x42, WIN),
            HookVerdict::Pass,
            "Win+B is another key"
        );
    }

    #[test]
    fn unbound_keys_never_read_modifiers() {
        // Ordinary typing must stay cheap: the OS modifier state is only read for a key that some
        // hotkey is bound to.
        let slots = slots_with(&["win+v"]);
        let mut set = SwallowSet::new();
        for vk in [0x41, 0x42, 0x20, 0x31, 0x70] {
            assert_eq!(
                decide(&slots, &mut set, vk, true, || {
                    panic!("modifiers must not be read for unbound key {vk:#04x}")
                }),
                HookVerdict::Pass
            );
        }
        let empty = HotkeySlots::new();
        assert_eq!(
            decide(&empty, &mut set, VK_V, true, || {
                panic!("modifiers must not be read without bindings")
            }),
            HookVerdict::Pass
        );
    }

    #[test]
    fn repeat_swallowed_no_refire() {
        let slots = slots_with(&["win+v"]);
        let mut set = SwallowSet::new();
        assert!(matches!(
            press(&slots, &mut set, VK_V, WIN),
            HookVerdict::Fire { .. }
        ));
        for _ in 0..3 {
            assert_eq!(press(&slots, &mut set, VK_V, WIN), HookVerdict::Swallow);
        }
    }

    #[test]
    fn keyup_swallowed_once() {
        let slots = slots_with(&["win+v"]);
        let mut set = SwallowSet::new();
        assert!(matches!(
            press(&slots, &mut set, VK_V, WIN),
            HookVerdict::Fire { .. }
        ));
        assert_eq!(release(&slots, &mut set, VK_V), HookVerdict::Swallow);
        assert_eq!(
            release(&slots, &mut set, VK_V),
            HookVerdict::Pass,
            "a second release has no matching press"
        );
        // The next press fires again.
        assert!(matches!(
            press(&slots, &mut set, VK_V, WIN),
            HookVerdict::Fire { .. }
        ));
    }

    #[test]
    fn repeat_survives_modifier_release() {
        // Win is released while V is still held: V's auto-repeat must stay swallowed even though
        // the modifiers no longer match, or the focused app would receive "vvv".
        let slots = slots_with(&["win+v"]);
        let mut set = SwallowSet::new();
        assert!(matches!(
            press(&slots, &mut set, VK_V, WIN),
            HookVerdict::Fire { .. }
        ));
        assert_eq!(
            decide(&slots, &mut set, VK_LWIN, false, HotkeyMods::default),
            HookVerdict::Pass
        );
        assert_eq!(
            press(&slots, &mut set, VK_V, HotkeyMods::default()),
            HookVerdict::Swallow
        );
        assert_eq!(release(&slots, &mut set, VK_V), HookVerdict::Swallow);
    }

    #[test]
    fn other_keydown_clears_set() {
        let slots = slots_with(&["win+v"]);
        let mut set = SwallowSet::new();
        assert!(matches!(
            press(&slots, &mut set, VK_V, WIN),
            HookVerdict::Fire { .. }
        ));
        assert_eq!(press(&slots, &mut set, 0x42, WIN), HookVerdict::Pass);
        assert_eq!(
            release(&slots, &mut set, VK_V),
            HookVerdict::Pass,
            "after another key was pressed nothing is held back any more"
        );
    }

    #[test]
    fn modifier_events_pass() {
        let slots = slots_with(&["win+v"]);
        let mut set = SwallowSet::new();
        for vk in [
            0x10, 0x11, 0x12, VK_LWIN, 0x5C, VK_LSHIFT, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5,
        ] {
            assert!(is_modifier_vk(vk));
            assert_eq!(
                decide(&slots, &mut set, vk, true, || {
                    panic!("modifiers are not read for modifier keys")
                }),
                HookVerdict::Pass,
                "{vk:#04x} down"
            );
            assert_eq!(
                decide(&slots, &mut set, vk, false, HotkeyMods::default),
                HookVerdict::Pass,
                "{vk:#04x} up"
            );
        }
        assert!(!is_modifier_vk(VK_V));
    }

    #[test]
    fn picks_slot() {
        let slots = slots_with(&["win+v", "ctrl+win+s"]);
        let mut set = SwallowSet::new();
        let ctrl_win = HotkeyMods::new(true, false, false, true);
        assert_eq!(
            press(&slots, &mut set, 0x53, ctrl_win),
            HookVerdict::Fire {
                slot: 1,
                mask: true
            }
        );
    }

    #[test]
    fn no_mask_without_win_alt() {
        let slots = slots_with(&["ctrl+shift+v"]);
        let mut set = SwallowSet::new();
        let ctrl_shift = HotkeyMods::new(true, false, true, false);
        assert_eq!(
            press(&slots, &mut set, VK_V, ctrl_shift),
            HookVerdict::Fire {
                slot: 0,
                mask: false
            }
        );
    }

    #[test]
    fn set_bounded() {
        let mut set = SwallowSet::new();
        for vk in 1..=9u8 {
            set.insert(vk);
        }
        assert!(set.contains(9), "the newest key is kept");
        assert!(set.contains(6));
        assert!(!set.contains(5), "the oldest keys were dropped");
        set.insert(9);
        assert!(set.remove(9));
        assert!(!set.remove(9));
        set.clear();
        assert!(!set.contains(6));
    }

    // ---- registry -----------------------------------------------------------------------

    struct FakeHook {
        stops: Arc<AtomicUsize>,
    }

    impl HotkeyHookHandle for FakeHook {
        fn stop(&self) {
            self.stops.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Harness {
        slots: HotkeySlots,
        registry: HotkeyRegistry,
        starts: Arc<AtomicUsize>,
        stops: Arc<AtomicUsize>,
    }

    impl Harness {
        fn new() -> Self {
            Self {
                slots: HotkeySlots::new(),
                registry: HotkeyRegistry::new(),
                starts: Arc::new(AtomicUsize::new(0)),
                stops: Arc::new(AtomicUsize::new(0)),
            }
        }

        fn register(&mut self, id: &str, shortcut: &str) -> Result<bool, String> {
            let starts = Arc::clone(&self.starts);
            let stops = Arc::clone(&self.stops);
            self.registry.register(&self.slots, id, shortcut, move || {
                starts.fetch_add(1, Ordering::SeqCst);
                Ok(Some(Box::new(FakeHook { stops })))
            })
        }

        fn unregister(&mut self, id: &str, shortcut: &str) {
            self.registry.unregister(&self.slots, id, shortcut);
        }

        fn starts(&self) -> usize {
            self.starts.load(Ordering::SeqCst)
        }

        fn stops(&self) -> usize {
            self.stops.load(Ordering::SeqCst)
        }
    }

    #[test]
    fn lazy_single_start() {
        let mut h = Harness::new();
        assert_eq!(
            h.starts(),
            0,
            "nothing starts before the first registration"
        );
        assert_eq!(h.register("hotkey", "win+v"), Ok(true));
        assert_eq!(h.register("stack_hotkey", "win+shift+s"), Ok(true));
        assert_eq!(
            h.starts(),
            1,
            "the second registration reuses the running hook"
        );
        assert!(h.registry.hook_running());
    }

    #[test]
    fn ineligible_never_starts() {
        let mut h = Harness::new();
        assert_eq!(h.register("hotkey", "alt+shift+v"), Ok(false));
        assert_eq!(h.register("hotkey", "not a shortcut"), Ok(false));
        assert_eq!(h.starts(), 0);
        assert!(!h.registry.hook_running());
    }

    #[test]
    fn unsupported_false() {
        let mut h = Harness::new();
        let result = h
            .registry
            .register(&h.slots, "hotkey", "win+v", || Ok(None));
        assert_eq!(result, Ok(false));
        assert!(!h.registry.hook_running());
        assert_eq!(h.slots.get(0), None, "no slot is claimed without a hook");
    }

    #[test]
    fn replace_and_conflict() {
        let mut h = Harness::new();
        assert_eq!(h.register("hotkey", "win+v"), Ok(true));
        assert_eq!(
            h.register("stack_hotkey", "win+v"),
            Ok(false),
            "another id cannot take the same combination"
        );
        assert_eq!(h.register("hotkey", "win+b"), Ok(true), "same id replaces");
        assert_eq!(
            h.slots.get(0).map(|s| s.vk),
            Some(0x42),
            "the replacement reuses the slot"
        );
        assert_eq!(
            h.register("stack_hotkey", "win+v"),
            Ok(true),
            "now it is free"
        );
        assert_eq!(h.starts(), 1);
    }

    #[test]
    fn stale_unregister_noop() {
        let mut h = Harness::new();
        assert_eq!(h.register("hotkey", "win+v"), Ok(true));
        assert_eq!(h.register("hotkey", "win+b"), Ok(true));
        // The unregister of the old shortcut arrives after the new one was registered.
        h.unregister("hotkey", "win+v");
        assert_eq!(h.slots.get(0).map(|s| s.vk), Some(0x42));
        assert!(h.registry.hook_running());
        assert_eq!(h.stops(), 0);
        // Spelling does not matter, only the parsed combination.
        h.unregister("hotkey", "WIN+B");
        assert_eq!(h.slots.get(0), None);
    }

    #[test]
    fn last_unregister_stops() {
        let mut h = Harness::new();
        assert_eq!(h.register("hotkey", "win+v"), Ok(true));
        assert_eq!(h.register("stack_hotkey", "win+shift+s"), Ok(true));
        h.unregister("hotkey", "win+v");
        assert_eq!(h.stops(), 0, "one binding is still served");
        h.unregister("stack_hotkey", "win+shift+s");
        assert_eq!(h.stops(), 1);
        assert!(!h.registry.hook_running());
        // A later registration starts a fresh hook.
        assert_eq!(h.register("hotkey", "win+v"), Ok(true));
        assert_eq!(h.starts(), 2);
    }

    #[test]
    fn stop_all_clears_everything() {
        let mut h = Harness::new();
        assert!(!h.registry.stop_all(&h.slots), "nothing was active yet");
        assert_eq!(h.register("hotkey", "win+v"), Ok(true));
        assert_eq!(h.register("stack_hotkey", "win+shift+s"), Ok(true));
        assert!(h.registry.stop_all(&h.slots));
        assert_eq!(h.stops(), 1);
        assert_eq!(h.slots.get(0), None);
        assert_eq!(h.slots.get(1), None);
        assert!(h.registry.drain_fired_ids(&h.slots).is_empty());
        assert!(!h.registry.stop_all(&h.slots));
        assert_eq!(h.stops(), 1, "stopping twice is harmless");
    }

    #[test]
    fn unregister_reports_whether_it_removed() {
        let mut h = Harness::new();
        assert_eq!(h.register("hotkey", "win+v"), Ok(true));
        assert!(
            !h.registry.unregister(&h.slots, "hotkey", "win+b"),
            "wrong shortcut"
        );
        assert!(
            !h.registry.unregister(&h.slots, "stack_hotkey", "win+v"),
            "wrong id"
        );
        assert!(
            !h.registry.unregister(&h.slots, "hotkey", "nonsense"),
            "unparsable"
        );
        assert!(h.registry.unregister(&h.slots, "hotkey", "win+v"));
        assert!(
            !h.registry.unregister(&h.slots, "hotkey", "win+v"),
            "already gone"
        );
    }

    #[test]
    fn drain_once() {
        let mut h = Harness::new();
        assert_eq!(h.register("hotkey", "win+v"), Ok(true));
        assert_eq!(h.register("stack_hotkey", "win+shift+s"), Ok(true));
        assert!(h.registry.drain_fired_ids(&h.slots).is_empty());

        h.slots.mark_fired(1);
        h.slots.mark_fired(1);
        assert_eq!(h.registry.drain_fired_ids(&h.slots), vec!["stack_hotkey"]);
        assert!(
            h.registry.drain_fired_ids(&h.slots).is_empty(),
            "a trigger is reported once"
        );

        h.slots.mark_fired(0);
        h.slots.mark_fired(1);
        assert_eq!(
            h.registry.drain_fired_ids(&h.slots),
            vec!["hotkey", "stack_hotkey"]
        );
    }

    #[test]
    fn capacity_full() {
        let mut h = Harness::new();
        for (index, shortcut) in ["win+a", "win+b", "win+c", "win+d"].into_iter().enumerate() {
            assert_eq!(h.register(&format!("id{index}"), shortcut), Ok(true));
        }
        assert_eq!(h.register("id4", "win+e"), Ok(false));
        h.unregister("id1", "win+b");
        assert_eq!(
            h.register("id4", "win+e"),
            Ok(true),
            "a freed slot is reused"
        );
    }

    #[test]
    fn start_error_no_state() {
        let mut h = Harness::new();
        let result = h.registry.register(&h.slots, "hotkey", "win+v", || {
            Err(PlatformError::Clipboard("hook failed".to_owned()))
        });
        assert!(result.is_err());
        assert!(!h.registry.hook_running());
        assert_eq!(h.slots.get(0), None);
        assert_eq!(
            h.register("hotkey", "win+v"),
            Ok(true),
            "a retry can succeed"
        );
    }
}
