use crate::config::{DockConfig, DockPosition};
use std::f32::consts::FRAC_PI_2;

// Top bar (macOS menu bar) geometry, in logical pixels, shared by the work-area reservation,
// the status icons' scene and the Dynamic Island's placement (`island_core::window_bounds`).
//
//   monitor top ─┬─ gap
//                ├─ collapsed Dynamic Island (TOP_BAR_ISLAND_HEIGHT) ── status icons centered
//                ├─ gap                                                  on the same line
//   windows ─────┴─ (top_bar_height = 2 * gap + island)
//
// Everything is spaced by the same `window_gap`, like macOS: screen edge → gap → island → gap →
// maximized windows → gap → Dock.

/// macOS-like default for [`crate::DockConfig::window_gap`].
pub const DEFAULT_WINDOW_GAP: f32 = 8.0;
/// Height of the collapsed Dynamic Island (`COLLAPSED_HEIGHT` in `src/components/DynamicIsland.tsx`).
pub const TOP_BAR_ISLAND_HEIGHT: f32 = 38.0;
/// Height of each status icon (Tray, Network, Volume, Battery, Clock).
pub const STATUS_ITEM_HEIGHT: f32 = 30.0;
/// Horizontal space between two status icons.
pub const STATUS_ITEM_SPACING: f32 = 6.0;

/// Height of the top strip reserved for the Dynamic Island and the status icons: the island
/// with `gap` above and below it.
pub fn top_bar_height(gap: f32) -> f32 {
    2.0 * gap.max(0.0) + TOP_BAR_ISLAND_HEIGHT
}

/// Vertical center line of the top bar items (island and status icons).
pub fn top_bar_center_y(gap: f32) -> f32 {
    gap.max(0.0) + TOP_BAR_ISLAND_HEIGHT / 2.0
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn center_x(&self) -> f32 {
        self.x + self.width * 0.5
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.height * 0.5
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }

    pub fn inset(&self, pad: f32) -> Self {
        Self {
            x: self.x + pad,
            y: self.y + pad,
            width: (self.width - 2.0 * pad).max(0.0),
            height: (self.height - 2.0 * pad).max(0.0),
        }
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    /// Smallest rect containing both.
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(x, y, self.right().max(other.right()) - x, self.bottom().max(other.bottom()) - y)
    }
}

/// Section grouping used to automatically place authentic macOS glass dividers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockSection {
    Pinned,
    RunningOrRecent,
    FoldersAndTrash,
}

/// Input descriptor for computing one slot's position and scale.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutItemInput {
    pub id: String,
    pub section: DockSection,
    pub bounce_offset: f32,
    pub is_running: bool,
    /// Optional smooth scale factor override (e.g. animated spring value).
    pub scale_override: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedItemLayout {
    pub id: String,
    pub section: DockSection,
    pub index: usize,
    pub icon_rect: Rect,
    pub hit_rect: Rect,
    pub scale: f32,
    pub indicator_center: Option<(f32, f32)>,
    pub tooltip_anchor: (f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DividerLayout {
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HitTarget {
    None,
    Item(usize),
    Divider(usize),
    BackgroundPill,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DockLayout {
    pub screen_width: f32,
    pub screen_height: f32,
    pub pill_rect: Rect,
    pub items: Vec<ComputedItemLayout>,
    pub dividers: Vec<DividerLayout>,
    pub visibility: f32,
    pub position: DockPosition,
}

/// Computes macOS smooth C1 cosine-squared magnification multiplier for an icon at `distance`.
///
/// - When `distance == 0.0`, returns `max_scale`.
/// - When `|distance| >= radius`, returns `1.0`.
pub fn magnification_factor(distance: f32, radius: f32, max_scale: f32) -> f32 {
    if max_scale <= 1.0 || radius <= 0.0 {
        return 1.0;
    }
    let d = distance.abs();
    if d >= radius {
        return 1.0;
    }
    let t = d / radius;
    let bell = (t * FRAC_PI_2).cos().powi(2);
    1.0 + (max_scale - 1.0) * bell
}

/// Computes target magnification scales for all items given an optional cursor position along the dock's main axis.
pub fn compute_target_scales(
    item_count: usize,
    base_pitch: f32,
    first_center: f32,
    cursor_main_axis: Option<f32>,
    config: &DockConfig,
) -> Vec<f32> {
    let max_scale = config.effective_magnification_scale();
    let radius = config.magnification_radius_slots * base_pitch;

    match cursor_main_axis {
        None => vec![1.0; item_count],
        Some(cursor) => (0..item_count)
            .map(|i| {
                let center = first_center + (i as f32) * base_pitch;
                magnification_factor(cursor - center, radius, max_scale)
            })
            .collect(),
    }
}

/// Computes the complete Dock layout (pill bounds, magnified icon rects, dividers, indicators, tooltips)
/// for Bottom, Left, or Right placement with auto-hide translation.
pub fn compute_dock_layout(
    screen_width: f32,
    screen_height: f32,
    config: &DockConfig,
    items: &[LayoutItemInput],
    cursor_pos: Option<(f32, f32)>,
    visibility: f32,
    insertion_gap_index: Option<usize>,
) -> DockLayout {
    let base_size = config.icon_size;
    let icon_gap = (base_size * 0.16).clamp(6.0, 14.0);
    let pill_pad_main = (base_size * 0.24).clamp(10.0, 18.0);
    let pill_pad_cross = (base_size * 0.22).clamp(10.0, 16.0);
    let divider_thickness = 1.5_f32;
    let divider_span = (base_size * 0.72).max(24.0);
    let divider_slot = icon_gap * 2.0 + divider_thickness;
    let vis = visibility.clamp(0.0, 1.0);

    // Count divider boundaries between distinct non-empty sections.
    let mut divider_before = vec![false; items.len()];
    for i in 1..items.len() {
        if items[i].section != items[i - 1].section {
            divider_before[i] = true;
        }
    }
    let divider_count = divider_before.iter().filter(|&&b| b).count();

    // Base unmagnified main-axis span to find natural unmagnified item centers.
    let base_pitch = base_size + icon_gap;
    let insertion_extra = if insertion_gap_index.is_some() {
        base_pitch * 0.85
    } else {
        0.0
    };
    let unmagnified_content = if items.is_empty() {
        base_size
    } else {
        (items.len() as f32) * base_size
            + (items.len().saturating_sub(1) as f32) * icon_gap
            + (divider_count as f32) * divider_slot
            + insertion_extra
    };
    let screen_main = match config.position {
        DockPosition::Bottom => screen_width,
        DockPosition::Left | DockPosition::Right => screen_height,
    };
    let base_start = (screen_main - unmagnified_content) * 0.5;

    // Determine whether cursor is within magnification activation envelope.
    let pill_thickness = base_size + pill_pad_cross * 2.0;
    let mag_reach = base_size * config.effective_magnification_scale() + pill_pad_cross * 2.0 + 36.0;
    let cursor_main = cursor_pos.and_then(|(cx, cy)| {
        let in_cross_band = match config.position {
            DockPosition::Bottom => cy >= screen_height - config.edge_margin - mag_reach,
            DockPosition::Left => cx <= config.edge_margin + mag_reach,
            DockPosition::Right => cx >= screen_width - config.edge_margin - mag_reach,
        };
        if !in_cross_band {
            return None;
        }
        let main = match config.position {
            DockPosition::Bottom => cx,
            DockPosition::Left | DockPosition::Right => cy,
        };
        let min_m = base_start - base_pitch * 1.5;
        let max_m = base_start + unmagnified_content + base_pitch * 1.5;
        if main >= min_m && main <= max_m {
            Some(main)
        } else {
            None
        }
    });

    // Compute per-item scales (respecting smooth animated scale_override when provided).
    let mut scales = Vec::with_capacity(items.len());
    let radius = config.magnification_radius_slots * base_pitch;
    let max_scale = config.effective_magnification_scale();
    let mut running_center = base_start;

    for (i, item) in items.iter().enumerate() {
        if divider_before[i] {
            running_center += divider_slot;
        }
        if insertion_gap_index == Some(i) {
            running_center += insertion_extra;
        }
        let item_center = running_center + base_size * 0.5;
        let scale = item.scale_override.unwrap_or_else(|| match cursor_main {
            Some(cm) => magnification_factor(cm - item_center, radius, max_scale),
            None => 1.0,
        });
        scales.push(scale.clamp(1.0, 2.5));
        running_center += base_size + icon_gap;
    }

    // Total magnified content span along main axis.
    let mut total_content = 0.0_f32;
    for (i, &s) in scales.iter().enumerate() {
        if divider_before[i] {
            total_content += divider_slot;
        }
        if insertion_gap_index == Some(i) {
            total_content += insertion_extra;
        }
        total_content += base_size * s;
        if i + 1 < scales.len() && !divider_before[i + 1] {
            total_content += icon_gap;
        }
    }
    if insertion_gap_index == Some(items.len()) {
        total_content += insertion_extra;
    }
    if items.is_empty() {
        total_content = base_size;
    }

    // Automatically scale down slightly if many apps are open so icons always remain
    // centered strictly inside the Dock pill background.
    let max_pill_main = (screen_main - 16.0).max(base_size + pill_pad_main * 2.0);
    let max_content_span = (max_pill_main - pill_pad_main * 2.0).max(base_size);
    let fit_scale = if total_content > max_content_span && total_content > 0.0 {
        max_content_span / total_content
    } else {
        1.0
    };
    let effective_content = total_content * fit_scale;
    let effective_gap = icon_gap * fit_scale;
    let effective_divider_slot = divider_slot * fit_scale;
    let effective_insertion_extra = insertion_extra * fit_scale;
    let effective_base_size = base_size * fit_scale;
    let effective_divider_span = divider_span * fit_scale;

    let pill_main = (effective_content + pill_pad_main * 2.0).min(max_pill_main);
    let hide_slide = (pill_thickness + config.edge_margin + 12.0) * (1.0 - vis);

    let pill_rect = match config.position {
        DockPosition::Bottom => Rect::new(
            (screen_width - pill_main) * 0.5,
            screen_height - config.edge_margin - pill_thickness + hide_slide,
            pill_main,
            pill_thickness,
        ),
        DockPosition::Left => Rect::new(
            config.edge_margin - hide_slide,
            (screen_height - pill_main) * 0.5,
            pill_thickness,
            pill_main,
        ),
        DockPosition::Right => Rect::new(
            screen_width - config.edge_margin - pill_thickness + hide_slide,
            (screen_height - pill_main) * 0.5,
            pill_thickness,
            pill_main,
        ),
    };

    // Place items and dividers symmetrically inside the pill.
    let start_main = match config.position {
        DockPosition::Bottom => pill_rect.x + (pill_rect.width - effective_content) * 0.5,
        DockPosition::Left | DockPosition::Right => {
            pill_rect.y + (pill_rect.height - effective_content) * 0.5
        }
    };

    let mut cursor = start_main;
    let mut computed_items = Vec::with_capacity(items.len());
    let mut dividers = Vec::with_capacity(divider_count);
    let cross_fit_offset = (base_size - effective_base_size) * 0.5;
    let indicator_edge_offset = (pill_pad_cross * 0.45).clamp(4.0, 7.0);

    for (i, (item, &scale)) in items.iter().zip(scales.iter()).enumerate() {
        if divider_before[i] {
            let div_center = cursor + effective_divider_slot * 0.5;
            let div_rect = match config.position {
                DockPosition::Bottom => Rect::new(
                    div_center - divider_thickness * 0.5,
                    pill_rect.y + (pill_rect.height - effective_divider_span) * 0.5,
                    divider_thickness,
                    effective_divider_span,
                ),
                DockPosition::Left | DockPosition::Right => Rect::new(
                    pill_rect.x + (pill_rect.width - effective_divider_span) * 0.5,
                    div_center - divider_thickness * 0.5,
                    effective_divider_span,
                    divider_thickness,
                ),
            };
            dividers.push(DividerLayout { rect: div_rect });
            cursor += effective_divider_slot;
        }

        if insertion_gap_index == Some(i) {
            cursor += effective_insertion_extra;
        }

        let size = effective_base_size * scale;
        let bounce = item.bounce_offset.max(0.0);

        // Anchor icons symmetrically inside the pill so idle icons are dead-centered along the
        // cross axis (matching dividers) and magnification grows smoothly upward/inward.
        let (icon_rect, indicator_center, tooltip_anchor) = match config.position {
            DockPosition::Bottom => {
                let baseline = pill_rect.bottom() - pill_pad_cross - cross_fit_offset;
                let rect = Rect::new(cursor, baseline - size - bounce, size, size);
                let ind = if item.is_running && config.show_indicators {
                    Some((rect.center_x(), pill_rect.bottom() - indicator_edge_offset))
                } else {
                    None
                };
                let tip = (rect.center_x(), rect.y - 12.0);
                (rect, ind, tip)
            }
            DockPosition::Left => {
                let baseline = pill_rect.x + pill_pad_cross + cross_fit_offset;
                let rect = Rect::new(baseline + bounce, cursor, size, size);
                let ind = if item.is_running && config.show_indicators {
                    Some((pill_rect.x + indicator_edge_offset, rect.center_y()))
                } else {
                    None
                };
                let tip = (rect.right() + 12.0, rect.center_y());
                (rect, ind, tip)
            }
            DockPosition::Right => {
                let baseline = pill_rect.right() - pill_pad_cross - cross_fit_offset;
                let rect = Rect::new(baseline - size - bounce, cursor, size, size);
                let ind = if item.is_running && config.show_indicators {
                    Some((pill_rect.right() - indicator_edge_offset, rect.center_y()))
                } else {
                    None
                };
                let tip = (rect.x - 12.0, rect.center_y());
                (rect, ind, tip)
            }
        };

        // Generous hit rect covers full slot + bottom edge to avoid dead zones between icons.
        let hit_rect = match config.position {
            DockPosition::Bottom => Rect::new(
                icon_rect.x - effective_gap * 0.5,
                icon_rect.y,
                icon_rect.width + effective_gap,
                (pill_rect.bottom() - icon_rect.y).max(icon_rect.height),
            ),
            DockPosition::Left => Rect::new(
                pill_rect.x,
                icon_rect.y - effective_gap * 0.5,
                (icon_rect.right() - pill_rect.x).max(icon_rect.width),
                icon_rect.height + effective_gap,
            ),
            DockPosition::Right => Rect::new(
                icon_rect.x,
                icon_rect.y - effective_gap * 0.5,
                (pill_rect.right() - icon_rect.x).max(icon_rect.width),
                icon_rect.height + effective_gap,
            ),
        };

        computed_items.push(ComputedItemLayout {
            id: item.id.clone(),
            section: item.section,
            index: i,
            icon_rect,
            hit_rect,
            scale,
            indicator_center,
            tooltip_anchor,
        });

        cursor += size;
        if i + 1 < items.len() && !divider_before[i + 1] {
            cursor += effective_gap;
        }
    }

    DockLayout {
        screen_width,
        screen_height,
        pill_rect,
        items: computed_items,
        dividers,
        visibility: vis,
        position: config.position,
    }
}

impl DockLayout {
    pub fn hit_test(&self, px: f32, py: f32) -> HitTarget {
        for item in &self.items {
            if item.hit_rect.contains(px, py) {
                return HitTarget::Item(item.index);
            }
        }
        for (i, div) in self.dividers.iter().enumerate() {
            let expanded = Rect::new(div.rect.x - 5.0, div.rect.y - 5.0, div.rect.width + 10.0, div.rect.height + 10.0);
            if expanded.contains(px, py) {
                return HitTarget::Divider(i);
            }
        }
        if self.pill_rect.contains(px, py) {
            return HitTarget::BackgroundPill;
        }
        HitTarget::None
    }

    /// Returns true if `(px, py)` should receive mouse clicks (false => click-through `HTTRANSPARENT`).
    pub fn is_point_interactive(&self, px: f32, py: f32) -> bool {
        !matches!(self.hit_test(px, py), HitTarget::None)
    }

    /// Computes insertion index for drag-and-drop reordering along the dock's main axis.
    pub fn insertion_index(&self, px: f32, py: f32, max_section: DockSection) -> usize {
        let coord = match self.position {
            DockPosition::Bottom => px,
            DockPosition::Left | DockPosition::Right => py,
        };
        let mut last_valid = 0usize;
        for item in &self.items {
            if item.section != max_section {
                continue;
            }
            let center = match self.position {
                DockPosition::Bottom => item.icon_rect.center_x(),
                DockPosition::Left | DockPosition::Right => item.icon_rect.center_y(),
            };
            if coord < center {
                return item.index;
            }
            last_valid = item.index + 1;
        }
        last_valid
    }

    /// Computes whether a dragged point has moved far enough away from the Dock to trigger unpinning ("poof").
    pub fn is_detached_for_removal(&self, px: f32, py: f32) -> bool {
        let threshold = 90.0;
        match self.position {
            DockPosition::Bottom => py < self.pill_rect.y - threshold,
            DockPosition::Left => px > self.pill_rect.right() + threshold,
            DockPosition::Right => px < self.pill_rect.x - threshold,
        }
    }

    /// Returns the desktop WorkArea inset `(left, top, right, bottom)` in logical pixels.
    ///
    /// Every edge keeps `window_gap` between maximized windows and the screen edge, the Dock
    /// (when it reserves space) and the top bar, like macOS. The top bar is reserved whenever
    /// `show_status_pill` is enabled (even with `auto_hide = true`, since the icons never hide).
    pub fn work_area_inset(&self, config: &DockConfig) -> (f32, f32, f32, f32) {
        let gap = config.window_gap.max(0.0);
        let top = if config.show_status_pill {
            top_bar_height(gap)
        } else {
            gap
        };
        let dock = if config.auto_hide || !config.reserve_work_area {
            gap
        } else {
            match config.position {
                DockPosition::Bottom => self.pill_rect.height + config.edge_margin + gap,
                DockPosition::Left | DockPosition::Right => {
                    self.pill_rect.width + config.edge_margin + gap
                }
            }
        };
        match config.position {
            DockPosition::Bottom => (gap, top, gap, dock),
            DockPosition::Left => (dock, top, gap, gap),
            DockPosition::Right => (gap, top, dock, gap),
        }
    }
}

/// The top strip the Dynamic Island sits in (centered, like the notch in the macOS menu bar).
/// When the island asks for it (`requested`), the top inset is raised to [`top_bar_height`]
/// even with the status icons turned off, so maximized windows stay below the island.
pub fn reserve_top_bar(
    inset: (f32, f32, f32, f32),
    requested: bool,
    gap: f32,
) -> (f32, f32, f32, f32) {
    if requested {
        (inset.0, inset.1.max(top_bar_height(gap)), inset.2, inset.3)
    } else {
        inset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_bar_request_reserves_the_island_strip() {
        assert_eq!(reserve_top_bar((8.0, 8.0, 8.0, 60.0), false, 8.0), (8.0, 8.0, 8.0, 60.0));
        assert_eq!(
            reserve_top_bar((8.0, 8.0, 8.0, 60.0), true, 8.0),
            (8.0, top_bar_height(8.0), 8.0, 60.0)
        );
        // Already reserved by the status icons: unchanged, never shrinks.
        assert_eq!(reserve_top_bar((70.0, 54.0, 0.0, 0.0), true, 8.0), (70.0, 54.0, 0.0, 0.0));
        assert_eq!(reserve_top_bar((0.0, 80.0, 0.0, 0.0), true, 8.0), (0.0, 80.0, 0.0, 0.0));
    }

    #[test]
    fn top_bar_spaces_everything_by_the_window_gap() {
        // gap above the island, the island, gap below it: windows start right after.
        assert_eq!(top_bar_height(8.0), 54.0);
        assert_eq!(top_bar_center_y(8.0), 27.0);
        assert_eq!(top_bar_height(0.0), TOP_BAR_ISLAND_HEIGHT);
        assert_eq!(top_bar_height(-4.0), TOP_BAR_ISLAND_HEIGHT);
        // The status icons fit inside the strip, centered on the island's line.
        let icon_top = top_bar_center_y(8.0) - STATUS_ITEM_HEIGHT / 2.0;
        assert!(icon_top >= 8.0 && icon_top + STATUS_ITEM_HEIGHT <= top_bar_height(8.0) - 8.0);
    }

    #[test]
    fn work_area_keeps_the_window_gap_on_every_edge() {
        let items = sample_items();
        let cfg = DockConfig::default();
        let layout = compute_dock_layout(1920.0, 1080.0, &cfg, &items, None, 1.0, None);
        let gap = cfg.window_gap;
        let (left, top, right, bottom) = layout.work_area_inset(&cfg);
        assert_eq!((left, right), (gap, gap));
        assert_eq!(top, top_bar_height(gap));
        assert_eq!(bottom, layout.pill_rect.height + cfg.edge_margin + gap);

        // No gap: the old flush layout (windows touch the screen edges).
        let flush = DockConfig { window_gap: 0.0, ..DockConfig::default() };
        let (l, t, r, b) = layout.work_area_inset(&flush);
        assert_eq!((l, t, r), (0.0, TOP_BAR_ISLAND_HEIGHT, 0.0));
        assert_eq!(b, layout.pill_rect.height + flush.edge_margin);
    }

    fn sample_items() -> Vec<LayoutItemInput> {
        vec![
            LayoutItemInput {
                id: "explorer".into(),
                section: DockSection::Pinned,
                bounce_offset: 0.0,
                is_running: true,
                scale_override: None,
            },
            LayoutItemInput {
                id: "edge".into(),
                section: DockSection::Pinned,
                bounce_offset: 0.0,
                is_running: false,
                scale_override: None,
            },
            LayoutItemInput {
                id: "spotify".into(),
                section: DockSection::RunningOrRecent,
                bounce_offset: 12.0,
                is_running: true,
                scale_override: None,
            },
            LayoutItemInput {
                id: "downloads".into(),
                section: DockSection::FoldersAndTrash,
                bounce_offset: 0.0,
                is_running: false,
                scale_override: None,
            },
            LayoutItemInput {
                id: "trash".into(),
                section: DockSection::FoldersAndTrash,
                bounce_offset: 0.0,
                is_running: false,
                scale_override: None,
            },
        ]
    }

    #[test]
    fn magnification_curve_is_symmetric_and_bounded() {
        assert!((magnification_factor(0.0, 100.0, 1.8) - 1.8).abs() < 1e-5);
        assert_eq!(magnification_factor(100.0, 100.0, 1.8), 1.0);
        assert_eq!(magnification_factor(150.0, 100.0, 1.8), 1.0);
        assert_eq!(magnification_factor(0.0, 0.0, 1.8), 1.0);
        assert_eq!(magnification_factor(0.0, 100.0, 1.0), 1.0);

        let left = magnification_factor(-35.0, 100.0, 1.8);
        let right = magnification_factor(35.0, 100.0, 1.8);
        assert!((left - right).abs() < 1e-6);
        assert!(left > 1.0 && left < 1.8);
    }

    #[test]
    fn bottom_dock_layout_centers_pill_and_magnifies_hovered_item() {
        let cfg = DockConfig::default();
        let items = sample_items();

        let idle = compute_dock_layout(1920.0, 1080.0, &cfg, &items, None, 1.0, None);
        assert_eq!(idle.items.len(), 5);
        assert_eq!(idle.dividers.len(), 2);
        assert!((idle.pill_rect.center_x() - 960.0).abs() < 0.5);
        assert!(idle.items[0].indicator_center.is_some());
        assert!(idle.items[1].indicator_center.is_none());

        // Hover over center item (spotify)
        let target_x = idle.items[2].icon_rect.center_x();
        let target_y = idle.items[2].icon_rect.center_y();
        let hovered = compute_dock_layout(
            1920.0,
            1080.0,
            &cfg,
            &items,
            Some((target_x, target_y)),
            1.0,
            None,
        );
        assert!(hovered.items[2].scale > 1.45);
        assert!(hovered.items[2].scale > hovered.items[0].scale);
        assert!(hovered.pill_rect.width > idle.pill_rect.width);
        // Hit test hits hovered item, while sky above is click-through
        assert_eq!(hovered.hit_test(target_x, target_y), HitTarget::Item(2));
        assert!(!hovered.is_point_interactive(100.0, 100.0));
        assert!(hovered.is_point_interactive(target_x, target_y));
    }

    #[test]
    fn left_and_right_dock_positions_work_cleanly() {
        let items = sample_items();
        for pos in [DockPosition::Left, DockPosition::Right] {
            let mut cfg = DockConfig::default();
            cfg.position = pos;
            let layout = compute_dock_layout(1920.0, 1080.0, &cfg, &items, None, 1.0, Some(1));
            assert!((layout.pill_rect.center_y() - 540.0).abs() < 0.5);
            assert_eq!(layout.dividers.len(), 2);
            let inset = layout.work_area_inset(&cfg);
            if pos == DockPosition::Left {
                assert!(inset.0 > 50.0 && inset.2 == cfg.window_gap);
                assert_eq!(inset.3, cfg.window_gap);
                assert!(layout.is_detached_for_removal(layout.pill_rect.right() + 120.0, 540.0));
            } else {
                assert!(inset.2 > 50.0 && inset.0 == cfg.window_gap);
                assert!(layout.is_detached_for_removal(layout.pill_rect.x - 120.0, 540.0));
            }
        }
    }

    #[test]
    fn hit_test_divider_background_and_insertion_index() {
        let cfg = DockConfig::default();
        let items = sample_items();
        let layout = compute_dock_layout(1920.0, 1080.0, &cfg, &items, None, 1.0, None);

        let div = layout.dividers[0].rect;
        assert_eq!(
            layout.hit_test(div.center_x(), div.center_y()),
            HitTarget::Divider(0)
        );
        assert_eq!(
            layout.hit_test(layout.pill_rect.x + 2.0, layout.pill_rect.y + 2.0),
            HitTarget::BackgroundPill
        );

        let before_first = layout.items[0].icon_rect.x - 5.0;
        assert_eq!(
            layout.insertion_index(before_first, layout.pill_rect.center_y(), DockSection::Pinned),
            0
        );
        let after_second = layout.items[1].icon_rect.right() + 5.0;
        assert_eq!(
            layout.insertion_index(after_second, layout.pill_rect.center_y(), DockSection::Pinned),
            2
        );
        assert!(layout.is_detached_for_removal(960.0, layout.pill_rect.y - 110.0));
        assert!(!layout.is_detached_for_removal(960.0, layout.pill_rect.center_y()));
    }

    #[test]
    fn auto_hide_slides_dock_offscreen_and_clears_work_area() {
        let mut cfg = DockConfig::default();
        cfg.auto_hide = true;
        let items = sample_items();
        let hidden = compute_dock_layout(1920.0, 1080.0, &cfg, &items, None, 0.0, None);
        assert!(hidden.pill_rect.y > 1080.0);
        let g = cfg.window_gap;
        assert_eq!(hidden.work_area_inset(&cfg), (g, top_bar_height(g), g, g));

        cfg.show_status_pill = false;
        assert_eq!(hidden.work_area_inset(&cfg), (g, g, g, g));
        cfg.window_gap = 0.0;
        assert_eq!(hidden.work_area_inset(&cfg), (0.0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn work_area_inset_reserves_top_for_status_pill_independently() {
        let items = sample_items();
        let mut cfg = DockConfig::default();
        let layout = compute_dock_layout(1920.0, 1080.0, &cfg, &items, None, 1.0, None);

        let g = cfg.window_gap;
        // Default: status icons on + bottom dock reserved
        let inset = layout.work_area_inset(&cfg);
        assert_eq!(inset.1, top_bar_height(g));
        assert!(inset.3 > 50.0);

        // Auto-hide on, status icons still on -> top still reserved, bottom only the gap
        cfg.auto_hide = true;
        assert_eq!(layout.work_area_inset(&cfg), (g, top_bar_height(g), g, g));

        // Status icons off, auto-hide off -> top only the gap, bottom reserved
        cfg.auto_hide = false;
        cfg.show_status_pill = false;
        let no_pill = layout.work_area_inset(&cfg);
        assert_eq!(no_pill.1, g);
        assert!(no_pill.3 > 50.0);

        // Both off (reserve_work_area = false, show_status_pill = false) -> only the gap
        cfg.reserve_work_area = false;
        assert_eq!(layout.work_area_inset(&cfg), (g, g, g, g));
    }

    #[test]
    fn empty_items_and_compute_target_scales_helpers() {
        let cfg = DockConfig::default();
        let empty = compute_dock_layout(1920.0, 1080.0, &cfg, &[], None, 1.0, Some(0));
        assert!(empty.items.is_empty());
        assert!(empty.pill_rect.width > 0.0);

        let idle_scales = compute_target_scales(4, 60.0, 100.0, None, &cfg);
        assert_eq!(idle_scales, vec![1.0, 1.0, 1.0, 1.0]);

        let active_scales = compute_target_scales(4, 60.0, 100.0, Some(160.0), &cfg);
        assert!((active_scales[1] - cfg.magnification_scale).abs() < 1e-4);
        assert!(active_scales[0] < active_scales[1]);
    }

    #[test]
    fn rect_inset_works() {
        let r = Rect::new(10.0, 20.0, 100.0, 50.0);
        let inner = r.inset(5.0);
        assert_eq!(inner, Rect::new(15.0, 25.0, 90.0, 40.0));
        let collapsed = r.inset(100.0);
        assert_eq!(collapsed.width, 0.0);
        assert_eq!(collapsed.height, 0.0);
    }

    #[test]
    fn idle_icons_are_symmetrically_centered_in_pill_for_all_positions_and_overflow() {
        let mut items = sample_items();
        items[2].bounce_offset = 0.0;

        for pos in [DockPosition::Bottom, DockPosition::Left, DockPosition::Right] {
            let mut cfg = DockConfig::default();
            cfg.position = pos;
            let layout = compute_dock_layout(1920.0, 1080.0, &cfg, &items, None, 1.0, None);
            for item in &layout.items {
                match pos {
                    DockPosition::Bottom => {
                        assert!(
                            (item.icon_rect.center_y() - layout.pill_rect.center_y()).abs() < 1e-3
                        );
                        assert!(item.icon_rect.y > layout.pill_rect.y);
                        assert!(item.icon_rect.bottom() < layout.pill_rect.bottom());
                    }
                    DockPosition::Left | DockPosition::Right => {
                        assert!(
                            (item.icon_rect.center_x() - layout.pill_rect.center_x()).abs() < 1e-3
                        );
                        assert!(item.icon_rect.x > layout.pill_rect.x);
                        assert!(item.icon_rect.right() < layout.pill_rect.right());
                    }
                }
            }
            let first = &layout.items.first().unwrap().icon_rect;
            let last = &layout.items.last().unwrap().icon_rect;
            match pos {
                DockPosition::Bottom => {
                    let left_pad = first.x - layout.pill_rect.x;
                    let right_pad = layout.pill_rect.right() - last.right();
                    assert!((left_pad - right_pad).abs() < 1e-3);
                }
                DockPosition::Left | DockPosition::Right => {
                    let top_pad = first.y - layout.pill_rect.y;
                    let bot_pad = layout.pill_rect.bottom() - last.bottom();
                    assert!((top_pad - bot_pad).abs() < 1e-3);
                }
            }
        }

        // Crowded dock (35 items on 1280px screen) auto-fits cleanly inside pill_rect
        let many: Vec<LayoutItemInput> = (0..35)
            .map(|i| LayoutItemInput {
                id: format!("app_{i}"),
                section: DockSection::Pinned,
                bounce_offset: 0.0,
                is_running: false,
                scale_override: None,
            })
            .collect();
        let crowded = compute_dock_layout(1280.0, 720.0, &DockConfig::default(), &many, None, 1.0, None);
        assert!(crowded.pill_rect.width <= 1280.0 - 16.0 + 1e-3);
        for item in &crowded.items {
            assert!(item.icon_rect.x >= crowded.pill_rect.x);
            assert!(item.icon_rect.right() <= crowded.pill_rect.right() + 1e-3);
            assert!((item.icon_rect.center_y() - crowded.pill_rect.center_y()).abs() < 1e-3);
        }
    }
}
