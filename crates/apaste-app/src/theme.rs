use apaste_core::model::ThemePreference;
use gpui_kit::component::theme::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{App, Hsla, Window, WindowAppearance, rgb, rgba};

/// 8-color Pinboard preset palette (unified across PinboardDialog and Settings -> Pinboards).
pub const PINBOARD_COLOR_PALETTE: [&str; 8] = [
    "#2563EB", "#0891B2", "#059669", "#D97706", "#EA580C", "#DC2626", "#E11D48", "#9333EA",
];

/// Semantic theme tokens aligned with aPaste's Light & Dark OKLCH design system.
#[derive(Debug, Clone, Copy)]
pub struct ApasteColors {
    pub surface: Hsla,
    pub surface_elevated: Hsla,
    pub card: Hsla,
    pub popover: Hsla,
    pub foreground: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub secondary: Hsla,
    pub secondary_foreground: Hsla,
    pub accent: Hsla,
    pub accent_foreground: Hsla,
    pub danger: Hsla,
    pub danger_foreground: Hsla,
    pub border: Hsla,
    pub input: Hsla,
    pub ring: Hsla,
    pub success: Hsla,
}

impl ApasteColors {
    pub fn light() -> Self {
        Self {
            surface: rgb(0xFCFCFD).into(),
            surface_elevated: rgb(0xF6F6F8).into(),
            card: rgb(0xF6F6F8).into(),
            popover: rgb(0xFFFFFF).into(),
            foreground: rgb(0x1E2028).into(),
            muted: rgb(0xEFEFF3).into(),
            muted_foreground: rgb(0x646875).into(),
            primary: rgb(0x2563EB).into(),
            primary_foreground: rgb(0xFCFCFD).into(),
            secondary: rgb(0xEEEEF3).into(),
            secondary_foreground: rgb(0x2E313D).into(),
            accent: rgb(0xE8ECF8).into(),
            accent_foreground: rgb(0x1E2233).into(),
            danger: rgb(0xDC2626).into(),
            danger_foreground: rgb(0xFCFCFD).into(),
            border: rgb(0xE0E1E7).into(),
            input: rgb(0xD8DAE2).into(),
            ring: rgb(0x2563EB).into(),
            success: rgb(0x16A34A).into(),
        }
    }

    pub fn dark() -> Self {
        Self {
            surface: rgb(0x14151B).into(),
            surface_elevated: rgb(0x1E2028).into(),
            card: rgb(0x1E2028).into(),
            popover: rgb(0x242630).into(),
            foreground: rgb(0xF4F5F8).into(),
            muted: rgb(0x282A34).into(),
            muted_foreground: rgb(0x9BA0AE).into(),
            primary: rgb(0x4F83F1).into(),
            primary_foreground: rgb(0xFCFCFD).into(),
            secondary: rgb(0x2A2D38).into(),
            secondary_foreground: rgb(0xECEEF3).into(),
            accent: rgb(0x303444).into(),
            accent_foreground: rgb(0xF4F5F8).into(),
            danger: rgb(0xEF4444).into(),
            danger_foreground: rgb(0xFCFCFD).into(),
            border: rgba(0xFFFFFF1F).into(),
            input: rgba(0xFFFFFF29).into(),
            ring: rgb(0x4F83F1).into(),
            success: rgb(0x22C55E).into(),
        }
    }

    pub fn current(cx: &App) -> Self {
        if cx.theme().is_dark() {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

fn resolve_theme_mode(pref: ThemePreference, system_appearance: WindowAppearance) -> ThemeMode {
    match pref {
        ThemePreference::Light => ThemeMode::Light,
        ThemePreference::Dark => ThemeMode::Dark,
        ThemePreference::System => match system_appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
            WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
        },
    }
}

/// Apply `ThemePreference` to `gpui_kit::component::Theme`.
pub fn apply_theme_preference(pref: ThemePreference, window: Option<&mut Window>, cx: &mut App) {
    let appearance = window
        .as_ref()
        .map(|w| w.appearance())
        .unwrap_or_else(|| cx.window_appearance());
    let mode = resolve_theme_mode(pref, appearance);
    Theme::change(mode, window, cx);
}

/// Parse `#RRGGBB` / `#RGB` data color strings (color swatches, app accents, pinboard dots).
pub fn parse_hex_color(hex: &str) -> Option<Hsla> {
    let clean = hex.trim().strip_prefix('#')?;
    if !clean.is_ascii() {
        return None;
    }
    let val = match clean.len() {
        3 => {
            let r = u32::from_str_radix(&clean[0..1], 16).ok()? * 17;
            let g = u32::from_str_radix(&clean[1..2], 16).ok()? * 17;
            let b = u32::from_str_radix(&clean[2..3], 16).ok()? * 17;
            (r << 16) | (g << 8) | b
        }
        6 => u32::from_str_radix(clean, 16).ok()?,
        _ => return None,
    };
    Some(rgb(val).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_short_and_long_hex_and_rejects_malformed_or_non_ascii() {
        assert_eq!(parse_hex_color("#2563EB"), Some(rgb(0x2563EB).into()));
        assert_eq!(parse_hex_color("  #f0a  "), Some(rgb(0xFF00AA).into()));
        assert_eq!(parse_hex_color("2563EB"), None);
        assert_eq!(parse_hex_color("#12345"), None);
        assert_eq!(parse_hex_color("#GGGGGG"), None);
        // 3-byte UTF-8 character after `#` must never panic on byte slicing.
        assert_eq!(parse_hex_color("#中"), None);
    }

    #[test]
    fn pinboard_palette_contains_valid_hex_colors() {
        for hex in PINBOARD_COLOR_PALETTE {
            assert!(
                parse_hex_color(hex).is_some(),
                "invalid palette color {hex}"
            );
        }
    }

    #[test]
    fn resolves_theme_mode_from_preference_and_system_appearance() {
        assert_eq!(
            resolve_theme_mode(ThemePreference::Light, WindowAppearance::Dark),
            ThemeMode::Light
        );
        assert_eq!(
            resolve_theme_mode(ThemePreference::Dark, WindowAppearance::Light),
            ThemeMode::Dark
        );
        assert_eq!(
            resolve_theme_mode(ThemePreference::System, WindowAppearance::VibrantDark),
            ThemeMode::Dark
        );
        assert_eq!(
            resolve_theme_mode(ThemePreference::System, WindowAppearance::VibrantLight),
            ThemeMode::Light
        );
    }
}
