//! Pure calculation of the island window bounds
//! inside a display's work area, in logical pixels.

use crate::settings::{DisplayMode, SideAnchor};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub const TOP_WINDOW_WIDTH: f64 = 620.0;
pub const TOP_WINDOW_HEIGHT: f64 = 540.0;
pub const SIDE_WINDOW_WIDTH: f64 = 440.0;
pub const SIDE_WINDOW_HEIGHT: f64 = 636.0;
pub const SIDE_BOTTOM_MARGIN: f64 = 0.0;

fn clamp_y(raw_y: f64, work_area: &Rect, height: f64) -> f64 {
    let min_y = work_area.y;
    let max_y = min_y.max(work_area.y + work_area.height - height);
    raw_y.min(max_y).max(min_y).round()
}

/// `pt-5` above the island shell in `src/components/DynamicIsland.tsx` (room for its shadow).
pub const ISLAND_SHELL_TOP_PADDING: f64 = 20.0;

/// The area the Dock reserves *without* its macOS window gap: `work_area` grown by `gap` on every
/// edge, never beyond the monitor. The Dock keeps maximized windows `gap` away from the screen
/// edges, the Dock and the top bar; the island itself stays flush with them (side panel against
/// the right edge, panels down to the Dock).
pub fn without_window_gap(monitor: &Rect, work_area: &Rect, gap: f64) -> Rect {
    let gap = gap.max(0.0);
    let left = (work_area.x - gap).max(monitor.x);
    let top = (work_area.y - gap).max(monitor.y);
    let right = (work_area.x + work_area.width + gap).min(monitor.x + monitor.width);
    let bottom = (work_area.y + work_area.height + gap).min(monitor.y + monitor.height);
    Rect { x: left, y: top, width: (right - left).max(1.0), height: (bottom - top).max(1.0) }
}

/// Window bounds of the top island inside the Dock's top bar (`dock_core::top_bar_height`): the
/// collapsed island sits `gap` below the monitor's top edge, with the same `gap` between it and
/// the maximized windows below, centered on the monitor like the notch in the macOS menu bar.
/// The window itself starts [`ISLAND_SHELL_TOP_PADDING`] higher (transparent and click-through,
/// partly above the monitor edge) so the shell keeps its shadow room. `dock_area` is
/// [`without_window_gap`]: expanded panels never go below the Dock's top.
pub fn top_bar_island_bounds(monitor: &Rect, dock_area: &Rect, gap: f64) -> Rect {
    let width = TOP_WINDOW_WIDTH.min(monitor.width.max(1.0));
    let x = (monitor.x + (monitor.width - width) / 2.0).round();
    let y = (monitor.y + gap.max(0.0) - ISLAND_SHELL_TOP_PADDING).round();
    let bottom = dock_area.y + dock_area.height;
    let height = TOP_WINDOW_HEIGHT.min((bottom - y).max(1.0));
    Rect { x, y, width, height }
}

/// Never overlaps the taskbar, whatever edge it is on, and handles multi-monitor offsets.
pub fn compute_window_bounds(
    mode: DisplayMode,
    anchor: SideAnchor,
    work_area: &Rect,
    top_offset_px: f64,
) -> Rect {
    match mode {
        DisplayMode::SidePanel => {
            let width = SIDE_WINDOW_WIDTH.min(work_area.width.max(1.0));
            let height = SIDE_WINDOW_HEIGHT.min(work_area.height.max(1.0));
            let x = (work_area.x + work_area.width - width).round();
            let raw_y = match anchor {
                SideAnchor::MiddleRight => work_area.y + (work_area.height - height) / 2.0,
                SideAnchor::BottomRight => {
                    work_area.y + work_area.height - height - SIDE_BOTTOM_MARGIN
                }
            };
            Rect { x, y: clamp_y(raw_y, work_area, height), width, height }
        }
        DisplayMode::TopIsland => {
            let width = TOP_WINDOW_WIDTH.min(work_area.width.max(1.0));
            let height = TOP_WINDOW_HEIGHT.min(work_area.height.max(1.0));
            let x = (work_area.x + (work_area.width - width) / 2.0).round();
            let raw_y = work_area.y + top_offset_px;
            Rect { x, y: clamp_y(raw_y, work_area, height), width, height }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FHD: Rect = Rect { x: 0.0, y: 0.0, width: 1920.0, height: 1032.0 };

    #[test]
    fn top_island_is_centered_with_offset() {
        let b = compute_window_bounds(DisplayMode::TopIsland, SideAnchor::BottomRight, &FHD, 8.0);
        assert_eq!(b, Rect { x: 650.0, y: 8.0, width: 620.0, height: 540.0 });
    }

    #[test]
    fn side_panel_bottom_right_sits_on_taskbar_edge() {
        let b = compute_window_bounds(DisplayMode::SidePanel, SideAnchor::BottomRight, &FHD, 8.0);
        assert_eq!(b, Rect { x: 1480.0, y: 396.0, width: 440.0, height: 636.0 });
    }

    #[test]
    fn side_panel_middle_right_is_vertically_centered() {
        let b = compute_window_bounds(DisplayMode::SidePanel, SideAnchor::MiddleRight, &FHD, 8.0);
        assert_eq!(b, Rect { x: 1480.0, y: 198.0, width: 440.0, height: 636.0 });
    }

    #[test]
    fn small_work_area_clamps_size_and_position() {
        let wa = Rect { x: 0.0, y: 0.0, width: 400.0, height: 300.0 };
        let top = compute_window_bounds(DisplayMode::TopIsland, SideAnchor::BottomRight, &wa, 8.0);
        assert_eq!(top, Rect { x: 0.0, y: 0.0, width: 400.0, height: 300.0 });
        let side = compute_window_bounds(DisplayMode::SidePanel, SideAnchor::MiddleRight, &wa, 8.0);
        assert_eq!(side, Rect { x: 0.0, y: 0.0, width: 400.0, height: 300.0 });
    }

    #[test]
    fn negative_offsets_left_and_above_primary() {
        let left = Rect { x: -1280.0, y: 0.0, width: 1280.0, height: 984.0 };
        let b = compute_window_bounds(DisplayMode::TopIsland, SideAnchor::BottomRight, &left, 8.0);
        assert_eq!(b, Rect { x: -950.0, y: 8.0, width: 620.0, height: 540.0 });
        let s = compute_window_bounds(DisplayMode::SidePanel, SideAnchor::BottomRight, &left, 8.0);
        assert_eq!(s, Rect { x: -440.0, y: 348.0, width: 440.0, height: 636.0 });

        let above = Rect { x: 0.0, y: -1080.0, width: 1920.0, height: 1040.0 };
        let a = compute_window_bounds(DisplayMode::SidePanel, SideAnchor::BottomRight, &above, 8.0);
        assert_eq!(a, Rect { x: 1480.0, y: -676.0, width: 440.0, height: 636.0 });
    }

    /// `dock_core::top_bar_height` (2 * gap + collapsed island), mirrored here.
    fn top_bar_height(gap: f64) -> f64 {
        2.0 * gap + COLLAPSED_ISLAND
    }
    const COLLAPSED_ISLAND: f64 = 38.0;

    #[test]
    fn island_is_centered_in_the_docks_top_bar() {
        // 1920x1080, Dock with an 8 px window gap: 54 px top bar, Dock (pill 68 + margin 8) at
        // the bottom, 8 px side gaps.
        let gap = 8.0;
        let monitor = Rect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 };
        let wa = Rect { x: 8.0, y: top_bar_height(gap), width: 1904.0, height: 1080.0 - 54.0 - 84.0 };
        let dock_area = without_window_gap(&monitor, &wa, gap);
        assert_eq!(dock_area, Rect { x: 0.0, y: 46.0, width: 1920.0, height: 1080.0 - 46.0 - 76.0 });

        let b = top_bar_island_bounds(&monitor, &dock_area, gap);
        assert_eq!(b.x, 650.0);
        assert_eq!(b.width, 620.0);
        assert_eq!(b.height, 540.0);
        // The collapsed island (below the shell padding) is `gap` from the top edge and `gap`
        // from the maximized windows: centered in the space created at the top.
        let island_top = b.y + ISLAND_SHELL_TOP_PADDING;
        let island_bottom = island_top + COLLAPSED_ISLAND;
        assert_eq!(island_top - monitor.y, gap);
        assert_eq!(wa.y - island_bottom, gap);
        // Same center line as the Dock's status icons (dock_core::top_bar_center_y).
        assert_eq!(island_top + COLLAPSED_ISLAND / 2.0, gap + COLLAPSED_ISLAND / 2.0);
    }

    #[test]
    fn island_stays_centered_on_the_monitor_with_a_side_dock() {
        let gap = 8.0;
        let monitor = Rect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 };
        // Dock on the left reserving 84 px (+ gap), right gap only.
        let wa = Rect { x: 92.0, y: 54.0, width: 1920.0 - 92.0 - 8.0, height: 1080.0 - 54.0 - 8.0 };
        let b = top_bar_island_bounds(&monitor, &without_window_gap(&monitor, &wa, gap), gap);
        assert_eq!(b.x + b.width / 2.0, 960.0);
    }

    #[test]
    fn no_gap_puts_the_island_against_the_top_edge_like_a_notch() {
        let monitor = Rect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 };
        let wa = Rect { x: 0.0, y: COLLAPSED_ISLAND, width: 1920.0, height: 1000.0 };
        let b = top_bar_island_bounds(&monitor, &without_window_gap(&monitor, &wa, 0.0), 0.0);
        assert_eq!(b.y + ISLAND_SHELL_TOP_PADDING, 0.0);
    }

    #[test]
    fn side_panel_ignores_the_window_gap_and_stays_flush() {
        let gap = 8.0;
        let monitor = Rect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 };
        let wa = Rect { x: 8.0, y: 54.0, width: 1904.0, height: 942.0 }; // dock top at 1004
        let area = without_window_gap(&monitor, &wa, gap);
        let s = compute_window_bounds(DisplayMode::SidePanel, SideAnchor::BottomRight, &area, 8.0);
        assert_eq!(s.x + s.width, 1920.0);
        assert_eq!(s.y + s.height, 1004.0);
    }

    #[test]
    fn gap_removal_never_leaves_the_monitor() {
        // Secondary monitor above the primary, no reservation at all.
        let monitor = Rect { x: 0.0, y: -1080.0, width: 1920.0, height: 1080.0 };
        assert_eq!(without_window_gap(&monitor, &monitor, 8.0), monitor);
        let tiny = Rect { x: 0.0, y: 0.0, width: 100.0, height: 100.0 };
        let b = top_bar_island_bounds(&tiny, &tiny, 8.0);
        assert!(b.width <= 100.0 && b.height >= 1.0);
    }

    #[test]
    fn work_area_with_taskbar_on_top() {
        let wa = Rect { x: 0.0, y: 48.0, width: 1920.0, height: 1032.0 };
        let b = compute_window_bounds(DisplayMode::TopIsland, SideAnchor::BottomRight, &wa, 8.0);
        assert_eq!(b.y, 56.0);
    }
}
