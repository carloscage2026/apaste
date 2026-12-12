use apaste_core::model::DisplayMode;
use serde::{Deserialize, Serialize};

pub const DRAWER_HEIGHT: f32 = 340.0;
pub const MIN_DRAWER_WIDTH: f32 = 320.0;
pub const MIN_DRAWER_HEIGHT: f32 = 240.0;
pub const GEOMETRY_TOLERANCE_PX: f32 = 8.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ScreenPoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ScreenRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl ScreenRect {
    pub fn center(&self) -> ScreenPoint {
        ScreenPoint {
            x: self.x + self.width * 0.5,
            y: self.y + self.height * 0.5,
        }
    }

    pub fn contains_exclusive(&self, pt: ScreenPoint) -> bool {
        pt.x >= self.x
            && pt.x < self.x + self.width
            && pt.y >= self.y
            && pt.y < self.y + self.height
    }

    pub fn contains_inclusive(&self, pt: ScreenPoint) -> bool {
        pt.x >= self.x
            && pt.x <= self.x + self.width
            && pt.y >= self.y
            && pt.y <= self.y + self.height
    }

    pub fn approx_eq(&self, other: &Self, tol: f32) -> bool {
        (self.x - other.x).abs() <= tol
            && (self.y - other.y).abs() <= tol
            && (self.width - other.width).abs() <= tol
            && (self.height - other.height).abs() <= tol
    }

    pub fn scaled(&self, factor: f32) -> Self {
        Self {
            x: self.x * factor,
            y: self.y * factor,
            width: self.width * factor,
            height: self.height * factor,
        }
    }
}

/// Platform display descriptor gathered from GPUI `cx.displays()`.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub index: usize,
    pub name: Option<String>,
    pub primary: bool,
    pub bounds: ScreenRect,
    pub visible_bounds: ScreenRect,
    pub scale_factor: f32,
}

impl DisplayInfo {
    pub fn physical_bounds(&self) -> ScreenRect {
        self.bounds.scaled(self.scale_factor)
    }
}

/// OS-native monitor/cursor/foreground hint used to reconcile mixed-DPI displays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NativeDisplayHint {
    pub name: Option<String>,
    pub primary: Option<bool>,
    pub scale_factor: Option<f32>,
    pub bounds: Option<ScreenRect>,
    pub physical_bounds: Option<ScreenRect>,
    pub point: Option<ScreenPoint>,
    pub physical_point: Option<ScreenPoint>,
}

/// Active display context queried from the OS before opening the drawer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActiveDisplayContext {
    pub foreground_window: Option<NativeDisplayHint>,
    pub cursor: Option<NativeDisplayHint>,
}

/// Resolve the target display index based on `DisplayMode`, optional tray click bounds,
/// and OS `ActiveDisplayContext`.
pub fn resolve_target_display_index(
    displays: &[DisplayInfo],
    mode: DisplayMode,
    tray_bounds: Option<ScreenRect>,
    ctx: &ActiveDisplayContext,
) -> Option<usize> {
    if displays.is_empty() {
        return None;
    }

    let primary_idx = displays
        .iter()
        .find(|d| d.primary)
        .map(|d| d.index)
        .unwrap_or(displays[0].index);

    if mode == DisplayMode::Primary {
        return Some(primary_idx);
    }

    if let Some(tb) = tray_bounds {
        let center = tb.center();
        if let Some(d) = displays
            .iter()
            .find(|d| d.bounds.contains_exclusive(center))
        {
            return Some(d.index);
        }
        if let Some(d) = nearest_display(displays, center) {
            return Some(d.index);
        }
    }

    match mode {
        DisplayMode::ActiveWindow => {
            if let Some(ref fg) = ctx.foreground_window
                && let Some(idx) = match_native_display_hint(displays, fg)
            {
                return Some(idx);
            }
            if let Some(ref cur) = ctx.cursor
                && let Some(idx) = match_native_display_hint(displays, cur)
            {
                return Some(idx);
            }
        }
        DisplayMode::Cursor => {
            if let Some(ref cur) = ctx.cursor
                && let Some(idx) = match_native_display_hint(displays, cur)
            {
                return Some(idx);
            }
        }
        DisplayMode::Primary => return Some(primary_idx),
    }

    Some(primary_idx)
}

/// 7-step mixed-DPI & negative-coordinate safe display reconciliation.
pub fn match_native_display_hint(
    displays: &[DisplayInfo],
    hint: &NativeDisplayHint,
) -> Option<usize> {
    if displays.is_empty() {
        return None;
    }

    // 1. Primary flag
    if hint.primary == Some(true)
        && let Some(d) = displays.iter().find(|d| d.primary)
    {
        return Some(d.index);
    }

    // 2. Case-insensitive trimmed OS device name
    if let Some(name) = hint
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(d) = displays.iter().find(|d| {
            d.name
                .as_deref()
                .is_some_and(|n| n.trim().eq_ignore_ascii_case(name))
        })
    {
        return Some(d.index);
    }

    // 3. Reconstructed physical bounds within ±8px (+ scale factor check)
    if let Some(phys) = hint.physical_bounds {
        for d in displays {
            if let Some(hs) = hint.scale_factor
                && (d.scale_factor - hs).abs() > 0.1
            {
                continue;
            }
            if d.physical_bounds().approx_eq(&phys, GEOMETRY_TOLERANCE_PX) {
                return Some(d.index);
            }
        }
    }

    // 4. Physical point hit-test (exclusive then inclusive)
    if let Some(pt) = hint.physical_point
        && let Some(idx) = find_display_containing(displays, pt, DisplayInfo::physical_bounds)
    {
        return Some(idx);
    }

    // 5. Logical point hit-test (exclusive then inclusive)
    if let Some(pt) = hint.point
        && let Some(idx) = find_display_containing(displays, pt, |d| d.bounds)
    {
        return Some(idx);
    }

    // 6. Logical bounds within ±8px
    if let Some(bounds) = hint.bounds
        && let Some(d) = displays
            .iter()
            .find(|d| d.bounds.approx_eq(&bounds, GEOMETRY_TOLERANCE_PX))
    {
        return Some(d.index);
    }

    // 7. Nearest logical center
    let ref_point = hint.point.or_else(|| hint.bounds.map(|b| b.center()))?;
    nearest_display(displays, ref_point).map(|d| d.index)
}

fn find_display_containing(
    displays: &[DisplayInfo],
    pt: ScreenPoint,
    rect_of: impl Fn(&DisplayInfo) -> ScreenRect,
) -> Option<usize> {
    displays
        .iter()
        .find(|d| rect_of(d).contains_exclusive(pt))
        .or_else(|| displays.iter().find(|d| rect_of(d).contains_inclusive(pt)))
        .map(|d| d.index)
}

fn nearest_display(displays: &[DisplayInfo], pt: ScreenPoint) -> Option<&DisplayInfo> {
    displays.iter().min_by(|a, b| {
        let ca = a.bounds.center();
        let cb = b.bounds.center();
        let da = (ca.x - pt.x).powi(2) + (ca.y - pt.y).powi(2);
        let db = (cb.x - pt.x).powi(2) + (cb.y - pt.y).powi(2);
        da.total_cmp(&db)
    })
}

/// Compute full-width bottom-docked drawer geometry inside `visible_bounds` (avoiding taskbar/Dock).
pub fn compute_drawer_bounds(visible_bounds: ScreenRect) -> ScreenRect {
    let width = visible_bounds.width.round().max(MIN_DRAWER_WIDTH);
    let height = visible_bounds
        .height
        .round()
        .clamp(MIN_DRAWER_HEIGHT, DRAWER_HEIGHT)
        .min(visible_bounds.height.round().max(1.0));
    let x = visible_bounds.x.round();
    let y = (visible_bounds.y + (visible_bounds.height - height).max(0.0)).round();
    ScreenRect {
        x,
        y,
        width,
        height,
    }
}

/// Fallback drawer bounds when no display metadata is available.
pub fn fallback_drawer_bounds() -> ScreenRect {
    ScreenRect {
        x: 0.0,
        y: 560.0,
        width: 1200.0,
        height: DRAWER_HEIGHT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docks_bottom_respecting_taskbar_and_negative_secondary_display() {
        let displays = vec![
            DisplayInfo {
                index: 0,
                name: Some(r"\\.\DISPLAY1".to_owned()),
                primary: true,
                bounds: ScreenRect {
                    x: 0.0,
                    y: 0.0,
                    width: 1920.0,
                    height: 1080.0,
                },
                visible_bounds: ScreenRect {
                    x: 0.0,
                    y: 0.0,
                    width: 1920.0,
                    height: 1040.0,
                },
                scale_factor: 1.0,
            },
            DisplayInfo {
                index: 1,
                name: Some(r"\\.\DISPLAY2".to_owned()),
                primary: false,
                bounds: ScreenRect {
                    x: -1440.0,
                    y: 0.0,
                    width: 1440.0,
                    height: 900.0,
                },
                visible_bounds: ScreenRect {
                    x: -1440.0,
                    y: 25.0,
                    width: 1440.0,
                    height: 835.0,
                },
                scale_factor: 2.0,
            },
        ];

        let hint = NativeDisplayHint {
            point: Some(ScreenPoint {
                x: -500.0,
                y: 400.0,
            }),
            ..Default::default()
        };
        assert_eq!(match_native_display_hint(&displays, &hint), Some(1));

        let drawer = compute_drawer_bounds(displays[1].visible_bounds);
        assert_eq!(drawer.x, -1440.0);
        assert_eq!(drawer.width, 1440.0);
        assert_eq!(drawer.height, 340.0);
        assert_eq!(drawer.y, 25.0 + 835.0 - 340.0);

        // Mixed-DPI physical bounds match secondary 2x display.
        let phys_hint = NativeDisplayHint {
            scale_factor: Some(2.0),
            physical_bounds: Some(ScreenRect {
                x: -2880.0,
                y: 0.0,
                width: 2880.0,
                height: 1800.0,
            }),
            ..Default::default()
        };
        assert_eq!(match_native_display_hint(&displays, &phys_hint), Some(1));

        let ctx = ActiveDisplayContext {
            foreground_window: Some(phys_hint),
            cursor: None,
        };
        assert_eq!(
            resolve_target_display_index(&displays, DisplayMode::ActiveWindow, None, &ctx),
            Some(1)
        );
        assert_eq!(
            resolve_target_display_index(&displays, DisplayMode::Primary, None, &ctx),
            Some(0)
        );
    }
}
