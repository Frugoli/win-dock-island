use crate::atlas::{TextWeight, TextureAtlas};
use crate::palette::GlassPalette;
use bytemuck::{Pod, Zeroable};
use crate::status_popover::{build_status_popover, StatusPopoverLayout, StatusPopoverModel};
use crate::symbols::{battery_fill_rect, StatusSymbol, BATTERY_FILL_RADIUS};
use dock_core::{
    top_bar_center_y, ContextMenuState, DockLayout, DockPosition, DockState, MenuEntry, Rect,
    StackDisplayStyle, STATUS_ITEM_HEIGHT, STATUS_ITEM_SPACING,
};
use std::collections::HashSet;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GlassPillUniform {
    pub screen_size: [f32; 2],
    pub corner_radius: f32,
    pub refraction_strength: f32,
    pub pill_rect: [f32; 4],
    pub tint_rgba: [f32; 4],
    pub border_outer_rgba: [f32; 4],
    pub border_inner_rgba: [f32; 4],
    pub shadow_rgba: [f32; 4],
    pub noise_amount: f32,
    pub _pad: [f32; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ScreenUniform {
    pub screen_size: [f32; 2],
    pub _pad: [f32; 2],
}

/// Standardized uniform inner inset ratio of every icon glyph inside its background tile.
/// Guarantees every icon is strictly smaller than its background with equal margin on all 4 sides.
pub const ICON_GLYPH_INSET_RATIO: f32 = 0.10;
/// Authentic macOS squircle corner radius ratio for standardized icon background tiles.
pub const ICON_TILE_CORNER_RATIO: f32 = 0.225;
/// Symmetric outer shadow padding ratio around each icon background tile.
pub const ICON_SHADOW_PAD_RATIO: f32 = 0.14;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SpriteInstance {
    pub rect: [f32; 4],
    pub uv_rect: [f32; 4],
    pub color: [f32; 4],
    /// `[corner_radius, kind (0=icon/text,1=rect,2=dot,3=poof,4=icon_bg,5=panel), shadow_pad, rim_or_glow]`
    pub params: [f32; 4],
}

/// One of the top-right status icons (macOS menu bar extras), each drawn on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusItemKind {
    /// Hidden notification-area icons (Win+B).
    TrayOverflow,
    /// Network (Wi-Fi / Ethernet) popover.
    Network,
    /// Sound (Volume + output devices) popover.
    Volume,
    /// Battery charge & power plan popover.
    Battery,
    /// macOS-style Control Center (Bluetooth, Project, Night Light, quick toggles).
    ControlCenter,
    /// Date, time, interactive calendar, and Windows Notification Center.
    Clock,
}

/// Battery charge shown by [`StatusItemKind::Battery`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryIndicator {
    pub percent: u8,
    pub charging: bool,
}

impl BatteryIndicator {
    /// Low charge (red fill), like macOS.
    pub fn is_low(self) -> bool {
        !self.charging && self.percent <= 20
    }
}

/// What the status icons show; `None` hides an icon.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusBarContent {
    pub network: Option<StatusSymbol>,
    pub volume: Option<StatusSymbol>,
    pub battery: Option<BatteryIndicator>,
    pub clock_text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatusItem {
    pub kind: StatusItemKind,
    pub rect: Rect,
    pub symbol: Option<StatusSymbol>,
    pub label: Option<String>,
}

/// Geometry and content of the top-right status icons, laid out right to left from the
/// screen's right edge on the top bar's center line (aligned with the Dynamic Island).
#[derive(Debug, Clone, PartialEq)]
pub struct StatusBarScene {
    /// Left to right: Tray, Network, Volume, Battery, Control Center, Clock.
    pub items: Vec<StatusItem>,
    pub battery: Option<BatteryIndicator>,
    pub hovered: Option<StatusItemKind>,
    /// Status icon whose native macOS popover is currently open.
    pub active: Option<StatusItemKind>,
}

/// Horizontal padding inside an icon-only status item.
const STATUS_ICON_PAD: f32 = 10.0;
/// Horizontal padding inside the clock.
const STATUS_TEXT_PAD: f32 = 12.0;
/// Space between the battery percentage and its icon.
const STATUS_LABEL_GAP: f32 = 5.0;
const STATUS_FONT_PX: f32 = 13.0;

impl StatusBarScene {
    /// `gap` is the Dock's `window_gap`: the icons end that far from the right edge (aligned
    /// with maximized windows) and are centered on the island's line.
    pub fn build(
        screen_width: f32,
        gap: f32,
        content: StatusBarContent,
        atlas: &TextureAtlas,
        cursor: Option<(f32, f32)>,
    ) -> Self {
        let gap = gap.max(0.0);
        let height = STATUS_ITEM_HEIGHT;
        let y = (top_bar_center_y(gap) - height * 0.5).round();
        let margin = gap.max(4.0);

        let icon_item = |kind, symbol: StatusSymbol| {
            (kind, STATUS_ICON_PAD * 2.0 + symbol.size().0, Some(symbol), None)
        };
        let mut specs: Vec<(StatusItemKind, f32, Option<StatusSymbol>, Option<String>)> = Vec::new();
        specs.push(icon_item(StatusItemKind::TrayOverflow, StatusSymbol::ChevronUp));
        if let Some(symbol) = content.network {
            specs.push(icon_item(StatusItemKind::Network, symbol));
        }
        if let Some(symbol) = content.volume {
            specs.push(icon_item(StatusItemKind::Volume, symbol));
        }
        if let Some(battery) = content.battery {
            let label = format!("{}%", battery.percent.min(100));
            let text_w = atlas.measure_text(&label, STATUS_FONT_PX, TextWeight::Regular).ceil();
            let width = STATUS_ICON_PAD * 2.0
                + text_w
                + STATUS_LABEL_GAP
                + StatusSymbol::BatteryOutline.size().0;
            specs.push((StatusItemKind::Battery, width, Some(StatusSymbol::BatteryOutline), Some(label)));
        }
        specs.push(icon_item(StatusItemKind::ControlCenter, StatusSymbol::ControlCenter));
        let clock_w = atlas
            .measure_text(&content.clock_text, STATUS_FONT_PX, TextWeight::Regular)
            .ceil()
            + STATUS_TEXT_PAD * 2.0;
        specs.push((StatusItemKind::Clock, clock_w.max(56.0), None, Some(content.clock_text)));

        let mut right = screen_width - margin;
        let mut items: Vec<StatusItem> = specs
            .into_iter()
            .rev()
            .map(|(kind, width, symbol, label)| {
                let width = width.round();
                let rect = Rect::new((right - width).max(margin), y, width, height);
                right = rect.x - STATUS_ITEM_SPACING;
                StatusItem { kind, rect, symbol, label }
            })
            .collect();
        items.reverse();

        let mut scene = Self {
            items,
            battery: content.battery,
            hovered: None,
            active: None,
        };
        scene.hovered = cursor.and_then(|(px, py)| scene.hit_test(px, py));
        scene
    }

    pub fn hit_test(&self, px: f32, py: f32) -> Option<StatusItemKind> {
        self.items
            .iter()
            .find(|item| item.rect.contains(px, py))
            .map(|item| item.kind)
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        self.hit_test(px, py).is_some()
    }

    pub fn item(&self, kind: StatusItemKind) -> Option<&StatusItem> {
        self.items.iter().find(|item| item.kind == kind)
    }

    /// Union of every item (tests, damage tracking).
    pub fn bounds(&self) -> Option<Rect> {
        let first = self.items.first()?.rect;
        Some(self.items.iter().fold(first, |acc, item| acc.union(&item.rect)))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StackCardLayout {
    pub entry_index: usize,
    pub name: String,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StackPopupLayout {
    pub container_rect: Rect,
    pub style: StackDisplayStyle,
    pub cards: Vec<StackCardLayout>,
    /// "Abrir no Explorador" button (macOS "Open in Finder").
    pub open_folder_rect: Option<Rect>,
}

impl StackPopupLayout {
    pub fn hit_test(&self, px: f32, py: f32) -> Option<usize> {
        self.cards
            .iter()
            .find(|c| c.rect.contains(px, py))
            .map(|c| c.entry_index)
    }

    pub fn hits_open_folder(&self, px: f32, py: f32) -> bool {
        self.open_folder_rect.is_some_and(|r| r.contains(px, py))
    }
}

/// One clickable menu row (headers and separators are not rows).
#[derive(Debug, Clone, PartialEq)]
pub struct MenuRowLayout {
    /// Index into the menu's `entries` (or the submenu's entries for submenu rows).
    pub index: usize,
    pub rect: Rect,
    pub selectable: bool,
    pub has_submenu: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubmenuLayout {
    pub parent_index: usize,
    pub container_rect: Rect,
    pub rows: Vec<MenuRowLayout>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenuLayout {
    pub container_rect: Rect,
    pub rows: Vec<MenuRowLayout>,
    pub submenu: Option<SubmenuLayout>,
}

/// Result of hit-testing the open context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuHit {
    /// Over a main-menu row (index into `ContextMenuState::entries`).
    Main(usize),
    /// Over a submenu row (index into the submenu entries).
    Sub(usize),
    /// Inside a menu panel but not over a row (header, separator, padding).
    Inside,
    Outside,
}

impl ContextMenuLayout {
    pub fn hit_test(&self, px: f32, py: f32) -> MenuHit {
        if let Some(ref sub) = self.submenu
            && sub.container_rect.contains(px, py)
        {
            return sub
                .rows
                .iter()
                .find(|r| r.rect.contains(px, py))
                .map(|r| MenuHit::Sub(r.index))
                .unwrap_or(MenuHit::Inside);
        }
        if self.container_rect.contains(px, py) {
            return self
                .rows
                .iter()
                .find(|r| r.rect.contains(px, py))
                .map(|r| MenuHit::Main(r.index))
                .unwrap_or(MenuHit::Inside);
        }
        MenuHit::Outside
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        !matches!(self.hit_test(px, py), MenuHit::Outside)
    }

    pub fn row_rect(&self, index: usize) -> Option<Rect> {
        self.rows.iter().find(|r| r.index == index).map(|r| r.rect)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowPreviewCard {
    pub hwnd: u64,
    pub title: String,
    pub card_rect: Rect,
    pub close_rect: Rect,
    pub thumb_rect: Rect,
    pub thumbnail_key: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowPreviewPopup {
    pub container_rect: Rect,
    /// Invisible interactive hover bridge connecting the hovered icon to `container_rect`
    /// so `WM_NCHITTEST` stays `HTCLIENT` while moving the cursor from icon to preview cards.
    pub hover_bridge_rect: Rect,
    pub cards: Vec<WindowPreviewCard>,
}

/// Complete GPU-ready scene snapshot for a single Dock frame.
#[derive(Debug, Clone)]
pub struct DockScene {
    pub palette: GlassPalette,
    pub pill_uniform: GlassPillUniform,
    pub sprites: Vec<SpriteInstance>,
    /// Per-window dedicated texture sprites `(hwnd, sprite)` rendered from `WindowThumbnailCache`.
    pub thumbnail_sprites: Vec<(u64, SpriteInstance)>,
    pub tooltip: Option<(String, Rect)>,
    pub stack_popup: Option<StackPopupLayout>,
    pub context_menu: Option<ContextMenuLayout>,
    pub status_popover: Option<StatusPopoverLayout>,
    pub window_preview: Option<WindowPreviewPopup>,
    /// A menu or Stack is open: a near-invisible full-screen backdrop is drawn so that a click
    /// anywhere hits the overlay and dismisses it (macOS / Win11 menu behaviour).
    pub modal_backdrop: bool,
}

/// Visual signature of a presented Dock frame, used to skip redundant GPU renders and readbacks.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSignature {
    pub pill_uniform: GlassPillUniform,
    pub sprites: Vec<SpriteInstance>,
    pub thumbnail_sprites: Vec<(u64, SpriteInstance)>,
    pub modal_backdrop: bool,
}

impl FrameSignature {
    pub fn from_scene(scene: &DockScene) -> Self {
        Self {
            pill_uniform: scene.pill_uniform,
            sprites: scene.sprites.clone(),
            thumbnail_sprites: scene.thumbnail_sprites.clone(),
            modal_backdrop: scene.modal_backdrop,
        }
    }
}

/// Returns `true` when `scene` would produce an identical GPU frame to `prev`, allowing the
/// renderer to skip encoding, readback, DIB copy, and `UpdateLayeredWindow`.
pub fn frame_unchanged(
    prev: Option<&FrameSignature>,
    scene: &DockScene,
    atlas_dirty: bool,
    thumbs_dirty: bool,
) -> bool {
    if atlas_dirty || thumbs_dirty {
        return false;
    }
    let Some(prev) = prev else {
        return false;
    };
    prev.modal_backdrop == scene.modal_backdrop
        && prev.pill_uniform == scene.pill_uniform
        && prev.sprites == scene.sprites
        && prev.thumbnail_sprites == scene.thumbnail_sprites
}

/// Physical-pixel bounding rectangle of the region that changed between two Dock frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl DirtyRect {
    pub fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    pub fn is_full(&self, width: u32, height: u32) -> bool {
        self.x == 0 && self.y == 0 && self.width == width && self.height == height
    }

    pub fn union(&self, other: &Self) -> Self {
        let min_x = self.x.min(other.x);
        let min_y = self.y.min(other.y);
        let max_x = self.x.saturating_add(self.width).max(other.x.saturating_add(other.width));
        let max_y = self.y.saturating_add(self.height).max(other.y.saturating_add(other.height));
        Self {
            x: min_x,
            y: min_y,
            width: max_x.saturating_sub(min_x),
            height: max_y.saturating_sub(min_y),
        }
    }

    fn from_logical_bounds(
        min_x: f32,
        min_y: f32,
        max_x: f32,
        max_y: f32,
        scale_x: f32,
        scale_y: f32,
        phys_w: u32,
        phys_h: u32,
    ) -> Option<Self> {
        if phys_w == 0 || phys_h == 0 || max_x <= min_x || max_y <= min_y {
            return None;
        }
        let x0 = (min_x * scale_x).floor().clamp(0.0, phys_w as f32) as u32;
        let y0 = (min_y * scale_y).floor().clamp(0.0, phys_h as f32) as u32;
        let x1 = (max_x * scale_x).ceil().clamp(0.0, phys_w as f32) as u32;
        let y1 = (max_y * scale_y).ceil().clamp(0.0, phys_h as f32) as u32;
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(Self {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }
}

fn union_opt(acc: &mut Option<DirtyRect>, next: Option<DirtyRect>) {
    if let Some(r) = next {
        *acc = Some(match *acc {
            Some(cur) => cur.union(&r),
            None => r,
        });
    }
}

/// Physical-pixel bounds of the glass pill including its SDF ambient drop shadow (`GLASS_PILL_WGSL`).
fn pill_dirty_rect(
    pill: &GlassPillUniform,
    scale_x: f32,
    scale_y: f32,
    phys_w: u32,
    phys_h: u32,
) -> Option<DirtyRect> {
    let [x, y, w, h] = pill.pill_rect;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    // GLASS_PILL_WGSL shadow reaches 19 px left/right/top and 24 px bottom in logical px.
    DirtyRect::from_logical_bounds(
        x - 24.0,
        y - 24.0,
        x + w + 24.0,
        y + h + 32.0,
        scale_x,
        scale_y,
        phys_w,
        phys_h,
    )
}

fn sprite_dirty_rect(
    sprite: &SpriteInstance,
    scale_x: f32,
    scale_y: f32,
    phys_w: u32,
    phys_h: u32,
) -> Option<DirtyRect> {
    let [x, y, w, h] = sprite.rect;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    DirtyRect::from_logical_bounds(
        x - 2.0,
        y - 2.0,
        x + w + 2.0,
        y + h + 2.0,
        scale_x,
        scale_y,
        phys_w,
        phys_h,
    )
}

/// Computes the physical-pixel dirty rectangle covering everything that changed between `prev`
/// and `scene` (so readback, DIB copy, and `UpdateLayeredWindowIndirect` touch only the changed
/// area instead of the entire 3440×1440 monitor). Falls back to full-screen on the first frame,
/// screen-size change, atlas rebuild, or modal backdrop transition.
pub fn compute_dirty_rect(
    prev: Option<&FrameSignature>,
    scene: &DockScene,
    atlas_dirty: bool,
    thumbs_dirty: bool,
    phys_w: u32,
    phys_h: u32,
) -> DirtyRect {
    let full = DirtyRect::full(phys_w, phys_h);
    if phys_w == 0 || phys_h == 0 || scene.modal_backdrop || atlas_dirty {
        return full;
    }
    let Some(prev) = prev else {
        return full;
    };
    if prev.modal_backdrop || prev.pill_uniform.screen_size != scene.pill_uniform.screen_size {
        return full;
    }

    let scale_x = phys_w as f32 / scene.pill_uniform.screen_size[0].max(1.0);
    let scale_y = phys_h as f32 / scene.pill_uniform.screen_size[1].max(1.0);
    let mut acc: Option<DirtyRect> = None;

    if prev.pill_uniform != scene.pill_uniform {
        union_opt(&mut acc, pill_dirty_rect(&prev.pill_uniform, scale_x, scale_y, phys_w, phys_h));
        union_opt(&mut acc, pill_dirty_rect(&scene.pill_uniform, scale_x, scale_y, phys_w, phys_h));
    }

    // Symmetric diff of sprites so untouched regions (e.g. top-right status icons while hovering
    // the bottom Dock, or the Dock when the top-right clock minute flips) are excluded.
    for s in &scene.sprites {
        if !prev.sprites.contains(s) {
            union_opt(&mut acc, sprite_dirty_rect(s, scale_x, scale_y, phys_w, phys_h));
        }
    }
    for s in &prev.sprites {
        if !scene.sprites.contains(s) {
            union_opt(&mut acc, sprite_dirty_rect(s, scale_x, scale_y, phys_w, phys_h));
        }
    }

    if thumbs_dirty {
        for &(_, s) in &scene.thumbnail_sprites {
            union_opt(&mut acc, sprite_dirty_rect(&s, scale_x, scale_y, phys_w, phys_h));
        }
        for &(_, s) in &prev.thumbnail_sprites {
            union_opt(&mut acc, sprite_dirty_rect(&s, scale_x, scale_y, phys_w, phys_h));
        }
    } else {
        for item in &scene.thumbnail_sprites {
            if !prev.thumbnail_sprites.contains(item) {
                union_opt(&mut acc, sprite_dirty_rect(&item.1, scale_x, scale_y, phys_w, phys_h));
            }
        }
        for item in &prev.thumbnail_sprites {
            if !scene.thumbnail_sprites.contains(item) {
                union_opt(&mut acc, sprite_dirty_rect(&item.1, scale_x, scale_y, phys_w, phys_h));
            }
        }
    }

    acc.unwrap_or(full)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

fn clamp_rect(r: Rect, screen_w: f32, screen_h: f32, margin: f32) -> Rect {
    let x = r.x.clamp(margin, (screen_w - r.width - margin).max(margin));
    let y = r.y.clamp(margin, (screen_h - r.height - margin).max(margin));
    Rect::new(x, y, r.width, r.height)
}

/// Places a popup of `w x h` next to `icon` on the side facing away from the Dock edge
/// (above for a bottom Dock, to the right of a left Dock, to the left of a right Dock).
pub fn place_popup(layout: &DockLayout, icon: Rect, w: f32, h: f32, gap: f32) -> Rect {
    let r = match layout.position {
        DockPosition::Bottom => Rect::new(
            icon.center_x() - w * 0.5,
            layout.pill_rect.y.min(icon.y) - h - gap,
            w,
            h,
        ),
        DockPosition::Left => Rect::new(
            layout.pill_rect.right().max(icon.right()) + gap,
            icon.center_y() - h * 0.5,
            w,
            h,
        ),
        DockPosition::Right => Rect::new(
            layout.pill_rect.x.min(icon.x) - w - gap,
            icon.center_y() - h * 0.5,
            w,
            h,
        ),
    };
    clamp_rect(r, layout.screen_width, layout.screen_height, 8.0)
}

fn snap(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

/// Draws `text` tinted with `color`. `anchor_x` is the left/center/right edge per `align`.
/// Returns the drawn width in logical pixels.
#[allow(clippy::too_many_arguments)]
pub(crate) fn push_text(
    sprites: &mut Vec<SpriteInstance>,
    atlas: &mut TextureAtlas,
    text: &str,
    anchor_x: f32,
    center_y: f32,
    px: f32,
    weight: TextWeight,
    color: [f32; 4],
    align: TextAlign,
    max_width: f32,
) -> f32 {
    if text.trim().is_empty() || color[3] <= 0.0 {
        return 0.0;
    }
    let fitted = if max_width.is_finite() {
        atlas.fit_text(text, px, weight, max_width.max(12.0))
    } else {
        text.to_string()
    };
    let Some(region) = atlas.text(&fitted, px, weight) else {
        return 0.0;
    };
    let scale = atlas.text_scale();
    let x = match align {
        TextAlign::Left => anchor_x,
        TextAlign::Center => anchor_x - region.logical_width * 0.5,
        TextAlign::Right => anchor_x - region.logical_width,
    };
    let y = center_y - region.logical_height * 0.5;
    sprites.push(SpriteInstance {
        rect: [
            snap(x, scale),
            snap(y, scale),
            region.logical_width,
            region.logical_height,
        ],
        uv_rect: region.uv_rect,
        color,
        params: [0.0, 0.0, 0.0, 0.0],
    });
    region.logical_width
}

/// Centered label inside `container` (used by the Status Pill, tooltips and buttons).
fn push_label_sprite(
    sprites: &mut Vec<SpriteInstance>,
    atlas: &mut TextureAtlas,
    text: &str,
    container: Rect,
    text_rgba: [f32; 4],
) {
    push_text(
        sprites,
        atlas,
        text,
        container.center_x(),
        container.center_y(),
        13.0,
        TextWeight::Regular,
        text_rgba,
        TextAlign::Center,
        (container.width - 8.0).max(8.0),
    );
}

/// Draws `symbol` with its left edge at `x`, vertically centered on `center_y`. Returns its
/// logical width (0 when it could not be rasterized).
pub(crate) fn push_symbol(
    sprites: &mut Vec<SpriteInstance>,
    atlas: &mut TextureAtlas,
    symbol: StatusSymbol,
    x: f32,
    center_y: f32,
    color: [f32; 4],
) -> Option<Rect> {
    let region = atlas.symbol(symbol)?;
    let scale = atlas.text_scale();
    let rect = Rect::new(
        snap(x, scale),
        snap(center_y - region.logical_height * 0.5, scale),
        region.logical_width,
        region.logical_height,
    );
    sprites.push(SpriteInstance {
        rect: [rect.x, rect.y, rect.width, rect.height],
        uv_rect: region.uv_rect,
        color,
        params: [0.0, 0.0, 0.0, 0.0],
    });
    Some(rect)
}

const BATTERY_LOW_RGBA: [f32; 4] = [1.0, 0.27, 0.23, 1.0];
const BATTERY_CHARGING_RGBA: [f32; 4] = [0.20, 0.78, 0.35, 1.0];

/// The status icons: one vibrant glass capsule per item (soft shadow so they read on any
/// wallpaper), highlighted under the cursor like macOS menu bar extras.
fn push_status_bar(
    sprites: &mut Vec<SpriteInstance>,
    atlas: &mut TextureAtlas,
    bar: &StatusBarScene,
    palette: &GlassPalette,
    colors: &MenuColors,
    is_dark: bool,
    white_uv: [f32; 4],
) {
    let text = palette.text_rgba;
    for item in &bar.items {
        let mut fill = palette.popup_bg_rgba;
        if bar.active == Some(item.kind) {
            let shift = if is_dark { 0.16 } else { -0.11 };
            for c in &mut fill[..3] {
                *c = (*c + shift).clamp(0.0, 1.0);
            }
            fill[3] = (fill[3] + 0.14).min(1.0);
        } else if bar.hovered == Some(item.kind) {
            let shift = if is_dark { 0.10 } else { -0.07 };
            for c in &mut fill[..3] {
                *c = (*c + shift).clamp(0.0, 1.0);
            }
            fill[3] = (fill[3] + 0.08).min(1.0);
        }
        sprites.push(panel(item.rect, fill, item.rect.height * 0.5, 6.0, colors.rim * 0.8, white_uv));

        let cy = item.rect.center_y();
        match (item.kind, item.symbol, item.label.as_deref()) {
            (StatusItemKind::Battery, Some(symbol), Some(label)) => {
                let label_w = atlas.measure_text(label, STATUS_FONT_PX, TextWeight::Regular).ceil();
                let content_w = label_w + STATUS_LABEL_GAP + symbol.size().0;
                let left = item.rect.center_x() - content_w * 0.5;
                push_text(
                    sprites,
                    atlas,
                    label,
                    left,
                    cy,
                    STATUS_FONT_PX,
                    TextWeight::Regular,
                    text,
                    TextAlign::Left,
                    f32::INFINITY,
                );
                let icon_x = left + label_w + STATUS_LABEL_GAP;
                if let Some(icon) = push_symbol(sprites, atlas, symbol, icon_x, cy, text)
                    && let Some(battery) = bar.battery
                {
                    let fill_color = if battery.charging {
                        BATTERY_CHARGING_RGBA
                    } else if battery.is_low() {
                        BATTERY_LOW_RGBA
                    } else {
                        text
                    };
                    let level = battery_fill_rect(icon.x, icon.y, battery.percent);
                    sprites.push(solid(level, fill_color, BATTERY_FILL_RADIUS, white_uv));
                    if battery.charging {
                        let bolt_w = StatusSymbol::Bolt.size().0;
                        let body_cx = level.x + (battery_fill_rect(icon.x, icon.y, 100).width) * 0.5;
                        push_symbol(sprites, atlas, StatusSymbol::Bolt, body_cx - bolt_w * 0.5, cy, text);
                    }
                }
            }
            (_, Some(symbol), _) => {
                let x = item.rect.center_x() - symbol.size().0 * 0.5;
                push_symbol(sprites, atlas, symbol, x, cy, text);
            }
            (_, None, Some(label)) => {
                push_text(
                    sprites,
                    atlas,
                    label,
                    item.rect.center_x(),
                    cy,
                    STATUS_FONT_PX,
                    TextWeight::Regular,
                    text,
                    TextAlign::Center,
                    item.rect.width - 8.0,
                );
            }
            _ => {}
        }
    }
}

pub(crate) fn solid(rect: Rect, color: [f32; 4], radius: f32, white_uv: [f32; 4]) -> SpriteInstance {
    SpriteInstance {
        rect: [rect.x, rect.y, rect.width, rect.height],
        uv_rect: white_uv,
        color,
        params: [radius, 1.0, 0.0, 0.0],
    }
}

/// macOS vibrant panel (menus, Stack grid, previews): fill + hairline rim + soft shadow.
pub(crate) fn panel(rect: Rect, color: [f32; 4], radius: f32, shadow_pad: f32, rim: f32, white_uv: [f32; 4]) -> SpriteInstance {
    SpriteInstance {
        rect: [
            rect.x - shadow_pad,
            rect.y - shadow_pad,
            rect.width + shadow_pad * 2.0,
            rect.height + shadow_pad * 2.0,
        ],
        uv_rect: white_uv,
        color,
        params: [radius, 5.0, shadow_pad, rim],
    }
}

fn with_alpha(mut c: [f32; 4], mul: f32) -> [f32; 4] {
    c[3] *= mul;
    c
}

/// macOS menu colour scheme derived from the Dock palette.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MenuColors {
    pub panel: [f32; 4],
    pub rim: f32,
    pub text: [f32; 4],
    pub disabled: [f32; 4],
    pub header: [f32; 4],
    pub separator: [f32; 4],
    pub highlight: [f32; 4],
    pub highlight_text: [f32; 4],
}

pub(crate) fn menu_colors(is_dark: bool, palette: &GlassPalette) -> MenuColors {
    let mut highlight = palette.accent_rgba;
    highlight[3] = 0.92;
    if is_dark {
        MenuColors {
            panel: [0.17, 0.17, 0.19, 0.94],
            rim: 0.16,
            text: [1.0, 1.0, 1.0, 0.90],
            disabled: [1.0, 1.0, 1.0, 0.28],
            header: [1.0, 1.0, 1.0, 0.48],
            separator: [1.0, 1.0, 1.0, 0.12],
            highlight,
            highlight_text: [1.0, 1.0, 1.0, 1.0],
        }
    } else {
        MenuColors {
            panel: [0.965, 0.965, 0.97, 0.95],
            rim: -0.12,
            text: [0.0, 0.0, 0.0, 0.86],
            disabled: [0.0, 0.0, 0.0, 0.28],
            header: [0.0, 0.0, 0.0, 0.48],
            separator: [0.0, 0.0, 0.0, 0.10],
            highlight,
            highlight_text: [1.0, 1.0, 1.0, 1.0],
        }
    }
}

pub const MENU_FONT_PX: f32 = 13.0;
const MENU_HEADER_PX: f32 = 11.5;
const MENU_ROW_H: f32 = 22.0;
const MENU_HEADER_H: f32 = 21.0;
const MENU_SEPARATOR_H: f32 = 9.0;
const MENU_PAD_Y: f32 = 5.0;
const MENU_PAD_X: f32 = 5.0;
const MENU_CHECK_COL: f32 = 18.0;
const MENU_ICON_SIZE: f32 = 16.0;
const MENU_RADIUS: f32 = 9.0;
const MENU_SHADOW_PAD: f32 = 16.0;
const MENU_MIN_W: f32 = 190.0;
const MENU_MAX_W: f32 = 380.0;

fn entry_height(entry: &MenuEntry) -> f32 {
    match entry {
        MenuEntry::Header(_) => MENU_HEADER_H,
        MenuEntry::Item(_) => MENU_ROW_H,
        MenuEntry::Separator => MENU_SEPARATOR_H,
    }
}

fn menu_text_left(has_icons: bool) -> f32 {
    MENU_PAD_X + MENU_CHECK_COL + if has_icons { MENU_ICON_SIZE + 6.0 } else { 0.0 } + 2.0
}

/// Returns `(width, height, has_icons)` of a menu panel.
fn measure_menu(atlas: &TextureAtlas, entries: &[MenuEntry]) -> (f32, f32, bool) {
    let has_icons = entries
        .iter()
        .filter_map(MenuEntry::as_item)
        .any(|i| i.icon_key.is_some());
    let mut widest = 0.0f32;
    let mut height = MENU_PAD_Y * 2.0;
    for entry in entries {
        height += entry_height(entry);
        let w = match entry {
            MenuEntry::Item(item) => {
                atlas.measure_text(&item.label, MENU_FONT_PX, TextWeight::Regular)
                    + if item.has_submenu() { 18.0 } else { 0.0 }
            }
            MenuEntry::Header(h) => atlas.measure_text(h, MENU_HEADER_PX, TextWeight::Semibold) - 12.0,
            MenuEntry::Separator => 0.0,
        };
        widest = widest.max(w);
    }
    let width = (menu_text_left(has_icons) + widest + 22.0).clamp(MENU_MIN_W, MENU_MAX_W);
    (width, height, has_icons)
}

#[allow(clippy::too_many_arguments)]
fn draw_menu_panel(
    sprites: &mut Vec<SpriteInstance>,
    atlas: &mut TextureAtlas,
    entries: &[MenuEntry],
    rect: Rect,
    highlighted: Option<usize>,
    has_icons: bool,
    colors: &MenuColors,
    alpha: f32,
    white_uv: [f32; 4],
) -> Vec<MenuRowLayout> {
    sprites.push(panel(
        rect,
        with_alpha(colors.panel, alpha),
        MENU_RADIUS,
        MENU_SHADOW_PAD,
        colors.rim * alpha,
        white_uv,
    ));
    let mut rows = Vec::new();
    let mut y = rect.y + MENU_PAD_Y;
    let text_left = rect.x + menu_text_left(has_icons);
    for (i, entry) in entries.iter().enumerate() {
        let h = entry_height(entry);
        let center = y + h * 0.5;
        match entry {
            MenuEntry::Header(title) => {
                push_text(
                    sprites,
                    atlas,
                    title,
                    rect.x + MENU_PAD_X + 9.0,
                    center + 1.0,
                    MENU_HEADER_PX,
                    TextWeight::Semibold,
                    with_alpha(colors.header, alpha),
                    TextAlign::Left,
                    rect.width - 28.0,
                );
            }
            MenuEntry::Separator => {
                sprites.push(solid(
                    Rect::new(rect.x + 10.0, center - 0.5, rect.width - 20.0, 1.0),
                    with_alpha(colors.separator, alpha),
                    0.0,
                    white_uv,
                ));
            }
            MenuEntry::Item(item) => {
                let row_rect = Rect::new(rect.x + MENU_PAD_X, y, rect.width - MENU_PAD_X * 2.0, h);
                let hl = item.enabled && highlighted == Some(i);
                if hl {
                    sprites.push(solid(row_rect, with_alpha(colors.highlight, alpha), 5.0, white_uv));
                }
                let color = if !item.enabled {
                    colors.disabled
                } else if hl {
                    colors.highlight_text
                } else {
                    colors.text
                };
                let color = with_alpha(color, alpha);
                if item.checked {
                    push_text(
                        sprites,
                        atlas,
                        "✓",
                        rect.x + MENU_PAD_X + MENU_CHECK_COL * 0.5 + 2.0,
                        center,
                        12.0,
                        TextWeight::Semibold,
                        color,
                        TextAlign::Center,
                        f32::INFINITY,
                    );
                }
                if has_icons
                    && let Some(region) = item.icon_key.as_deref().and_then(|k| atlas.get(k))
                {
                    let ix = rect.x + MENU_PAD_X + MENU_CHECK_COL + 2.0;
                    sprites.push(SpriteInstance {
                        rect: [ix, center - MENU_ICON_SIZE * 0.5, MENU_ICON_SIZE, MENU_ICON_SIZE],
                        uv_rect: region.uv_rect,
                        color: [1.0, 1.0, 1.0, if item.enabled { alpha } else { alpha * 0.4 }],
                        params: [3.0, 0.0, 0.0, 0.0],
                    });
                }
                let chevron_w = if item.has_submenu() { 16.0 } else { 0.0 };
                push_text(
                    sprites,
                    atlas,
                    &item.label,
                    text_left,
                    center,
                    MENU_FONT_PX,
                    TextWeight::Regular,
                    color,
                    TextAlign::Left,
                    rect.right() - text_left - 12.0 - chevron_w,
                );
                if item.has_submenu() {
                    push_text(
                        sprites,
                        atlas,
                        "›",
                        rect.right() - 14.0,
                        center - 1.0,
                        16.0,
                        TextWeight::Regular,
                        color,
                        TextAlign::Center,
                        f32::INFINITY,
                    );
                }
                rows.push(MenuRowLayout {
                    index: i,
                    rect: row_rect,
                    selectable: item.enabled,
                    has_submenu: item.has_submenu(),
                });
            }
        }
        y += h;
    }
    rows
}

fn build_context_menu(
    sprites: &mut Vec<SpriteInstance>,
    atlas: &mut TextureAtlas,
    layout: &DockLayout,
    menu: &ContextMenuState,
    colors: &MenuColors,
    white_uv: [f32; 4],
) -> ContextMenuLayout {
    let appear = menu.appear.clamp(0.0, 1.0);
    let alpha = 1.0 - (1.0 - appear).powi(3);
    let (w, h, has_icons) = measure_menu(atlas, &menu.entries);
    let anchor = menu
        .anchor_rect
        .unwrap_or_else(|| Rect::new(menu.anchor.0, menu.anchor.1, 0.0, 0.0));
    let container_rect = place_popup(layout, anchor, w, h, 10.0);
    let rows = draw_menu_panel(
        sprites,
        atlas,
        &menu.entries,
        container_rect,
        menu.highlighted,
        has_icons,
        colors,
        alpha,
        white_uv,
    );

    let submenu = match (menu.open_submenu, menu.submenu_entries()) {
        (Some(parent_index), Some(sub_entries)) => {
            rows.iter().find(|r| r.index == parent_index).map(|parent| {
                let (sw, sh, sub_icons) = measure_menu(atlas, sub_entries);
                let mut sx = container_rect.right() - 3.0;
                if sx + sw > layout.screen_width - 8.0 {
                    sx = container_rect.x - sw + 3.0;
                }
                let sy = parent.rect.y - MENU_PAD_Y;
                let sub_rect = clamp_rect(Rect::new(sx, sy, sw, sh), layout.screen_width, layout.screen_height, 8.0);
                let sub_highlight = if menu.focus_in_submenu || menu.sub_highlighted.is_some() {
                    menu.sub_highlighted
                } else {
                    None
                };
                let sub_rows = draw_menu_panel(
                    sprites, atlas, sub_entries, sub_rect, sub_highlight, sub_icons, colors, alpha, white_uv,
                );
                SubmenuLayout {
                    parent_index,
                    container_rect: sub_rect,
                    rows: sub_rows,
                }
            })
        }
        _ => None,
    };

    ContextMenuLayout {
        container_rect,
        rows,
        submenu,
    }
}

/// Atlas key of a file/folder icon (Stack entries, Jump List items).
pub fn file_icon_key(path: &str) -> String {
    format!("jl:{}", path.to_ascii_lowercase())
}

/// Builds a complete GPU-ready `DockScene` from pure core state & layout.
pub fn build_dock_scene(
    state: &DockState,
    layout: &DockLayout,
    atlas: &mut TextureAtlas,
    status_bar: Option<&StatusBarScene>,
) -> DockScene {
    build_dock_scene_with_thumbnails(state, layout, atlas, status_bar, None)
}

/// Builds a complete GPU-ready `DockScene`, emitting per-window thumbnail sprites for any
/// `hwnd` present in `available_thumbnails` and falling back to the app icon otherwise.
pub fn build_dock_scene_with_thumbnails(
    state: &DockState,
    layout: &DockLayout,
    atlas: &mut TextureAtlas,
    status_bar: Option<&StatusBarScene>,
    available_thumbnails: Option<&HashSet<u64>>,
) -> DockScene {
    build_dock_scene_full(state, layout, atlas, status_bar, None, available_thumbnails)
}

/// Builds a complete GPU-ready `DockScene` including an optional open status bar popover.
pub fn build_dock_scene_full(
    state: &DockState,
    layout: &DockLayout,
    atlas: &mut TextureAtlas,
    status_bar: Option<&StatusBarScene>,
    status_popover_model: Option<&StatusPopoverModel>,
    available_thumbnails: Option<&HashSet<u64>>,
) -> DockScene {
    let is_dark = state.config.is_dark(state.system_is_dark);
    let palette = GlassPalette::resolve(
        state.config.visual_preset,
        is_dark,
        state.config.glass_opacity,
    );
    let white_uv = atlas.white_uv();
    let colors = menu_colors(is_dark, &palette);

    let pill_uniform = GlassPillUniform {
        screen_size: [layout.screen_width, layout.screen_height],
        corner_radius: state.config.corner_radius,
        refraction_strength: palette.refraction_strength,
        pill_rect: [
            layout.pill_rect.x,
            layout.pill_rect.y,
            layout.pill_rect.width,
            layout.pill_rect.height,
        ],
        tint_rgba: palette.tint_rgba,
        border_outer_rgba: palette.border_outer_rgba,
        border_inner_rgba: palette.border_inner_specular_rgba,
        shadow_rgba: palette.shadow_rgba,
        noise_amount: palette.noise_amount,
        _pad: [0.0; 3],
    };

    let mut sprites = Vec::with_capacity(layout.items.len() * 2 + layout.dividers.len() + 64);
    let mut thumbnail_sprites: Vec<(u64, SpriteInstance)> = Vec::new();
    let modal_backdrop = state.context_menu.is_some()
        || state.active_stack.is_some()
        || status_popover_model.is_some();

    // 1. Glass section dividers
    for div in &layout.dividers {
        sprites.push(SpriteInstance {
            rect: [div.rect.x, div.rect.y, div.rect.width, div.rect.height],
            uv_rect: white_uv,
            color: palette.divider_rgba,
            params: [1.0, 1.0, 0.0, 0.0],
        });
    }

    // 2. Icons (standardized centered background tiles + uniformly inset glyphs) & indicators
    for (computed, item) in layout.items.iter().zip(state.items.iter()) {
        let icon_uv = atlas
            .get(&item.id)
            .or_else(|| atlas.get(&item.exec_path))
            .map(|r| r.uv_rect)
            .unwrap_or(white_uv);

        let is_dragged_away = state
            .drag
            .as_ref()
            .is_some_and(|d| d.item_id == item.id && d.detached_for_removal);
        let alpha = if is_dragged_away { 0.45 } else { 1.0 };

        let tile_rect = computed.icon_rect;
        let tile_radius = tile_rect.width * ICON_TILE_CORNER_RATIO;
        let shadow_pad = (tile_rect.width * ICON_SHADOW_PAD_RATIO).clamp(4.0, 14.0);
        let bg_quad = Rect::new(
            tile_rect.x - shadow_pad,
            tile_rect.y - shadow_pad,
            tile_rect.width + shadow_pad * 2.0,
            tile_rect.height + shadow_pad * 2.0,
        );
        let mut bg_color = palette.icon_bg_rgba;
        bg_color[3] *= alpha;

        // Standardized centered icon background tile with soft drop shadow & glass rim
        sprites.push(SpriteInstance {
            rect: [bg_quad.x, bg_quad.y, bg_quad.width, bg_quad.height],
            uv_rect: white_uv,
            color: bg_color,
            params: [tile_radius, 4.0, shadow_pad, palette.icon_bg_rim_alpha * alpha],
        });

        // Centered icon glyph strictly framed inside the standardized background tile
        let glyph_inset = tile_rect.width * ICON_GLYPH_INSET_RATIO;
        let glyph_rect = tile_rect.inset(glyph_inset);
        let glyph_radius = (tile_radius - glyph_inset).max(0.0);

        sprites.push(SpriteInstance {
            rect: [
                glyph_rect.x,
                glyph_rect.y,
                glyph_rect.width,
                glyph_rect.height,
            ],
            uv_rect: icon_uv,
            color: [1.0, 1.0, 1.0, alpha],
            params: [glyph_radius, 0.0, 0.0, 0.0],
        });

        if let Some((ix, iy)) = computed.indicator_center {
            let dot_size = 4.5;
            sprites.push(SpriteInstance {
                rect: [ix - dot_size * 0.5, iy - dot_size * 0.5, dot_size, dot_size],
                uv_rect: white_uv,
                color: palette.indicator_rgba,
                params: [dot_size * 0.5, 2.0, 0.0, 1.0],
            });
        }
    }

    // 3. Poof smoke clouds when dragging an icon off the dock
    for poof in &state.poofs {
        let (scale, alpha) = poof.visual_params();
        let base_r = 26.0 * scale;
        let offsets = [
            (0.0, 0.0),
            (-16.0 * scale, -8.0 * scale),
            (16.0 * scale, -6.0 * scale),
            (-10.0 * scale, 12.0 * scale),
            (12.0 * scale, 10.0 * scale),
        ];
        for (ox, oy) in offsets {
            sprites.push(SpriteInstance {
                rect: [poof.x + ox - base_r, poof.y + oy - base_r, base_r * 2.0, base_r * 2.0],
                uv_rect: white_uv,
                color: [0.95, 0.96, 0.98, alpha * 0.85],
                params: [base_r, 3.0, 0.0, 0.0],
            });
        }
    }

    // 4. Hover tooltip pill (hidden while a menu, Stack or this item's preview is shown)
    let preview_visible_for_hovered = state.preview_item_id.is_some()
        && state.hovered_index.and_then(|i| state.items.get(i)).map(|it| &it.id) == state.preview_item_id.as_ref();
    let tooltip = if modal_backdrop || state.drag.is_some() || preview_visible_for_hovered {
        None
    } else {
        state.hovered_index.and_then(|idx| {
            let item = state.items.get(idx)?;
            let comp = layout.items.get(idx)?;
            let text_w = atlas.measure_text(&item.name, 13.0, TextWeight::Regular).min(320.0);
            let w = (text_w + 20.0).max(48.0);
            let h = 24.0;
            let rect = place_popup(layout, comp.icon_rect, w, h, 8.0);
            sprites.push(panel(rect, palette.popup_bg_rgba, 7.0, 8.0, colors.rim * 0.8, white_uv));
            push_label_sprite(&mut sprites, atlas, &item.name, rect, palette.text_rgba);
            Some((item.name.clone(), rect))
        })
    };

    // 5. Stack popup (Fan or Grid)
    let stack_popup = state.active_stack.as_ref().map(|stack| {
        build_stack_popup(&mut sprites, atlas, state, layout, stack, &palette, &colors, white_uv)
    });

    // 6. Live Window Preview popup cards next to the hovered running app
    let window_preview = state.preview_item_id.as_ref().and_then(|item_id| {
        // Thumbnails are drawn after every other sprite: they would cover any popup.
        if modal_backdrop {
            return None;
        }
        let idx = state.items.iter().position(|it| &it.id == item_id)?;
        let item = &state.items[idx];
        if item.windows.is_empty() {
            return None;
        }
        let computed = layout.items.get(idx)?;
        let icon_rect = computed.icon_rect;
        let card_w = 196.0;
        let card_h = 128.0;
        let gap = 10.0;
        let count = item.windows.len().min(6);
        let vertical = layout.position != DockPosition::Bottom;
        let (total_w, total_h) = if vertical {
            (card_w + gap * 2.0, count as f32 * card_h + (count + 1) as f32 * gap)
        } else {
            (count as f32 * card_w + (count + 1) as f32 * gap, card_h + gap * 2.0)
        };
        let container_rect = place_popup(layout, icon_rect, total_w, total_h, 4.0);
        let hover_bridge_rect = match layout.position {
            // The bridge only fills the gap between the icon and the popup: it must never
            // cover the icon row, or a wide preview would swallow hovers on neighbour icons.
            DockPosition::Bottom => {
                let left = container_rect.x.min(icon_rect.x);
                let right = container_rect.right().max(icon_rect.right());
                let top = container_rect.bottom();
                let bottom = icon_rect.y.max(top);
                Rect::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
            }
            DockPosition::Left => {
                let top = container_rect.y.min(icon_rect.y);
                let bottom = container_rect.bottom().max(icon_rect.bottom());
                let left = icon_rect.right();
                let right = container_rect.x.max(left);
                Rect::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
            }
            DockPosition::Right => {
                let top = container_rect.y.min(icon_rect.y);
                let bottom = container_rect.bottom().max(icon_rect.bottom());
                let left = container_rect.right();
                let right = icon_rect.x.max(left);
                Rect::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
            }
        };
        sprites.push(panel(container_rect, palette.popup_bg_rgba, 14.0, 14.0, colors.rim, white_uv));

        let item_icon_uv = atlas
            .get(&item.id)
            .or_else(|| atlas.get(&item.exec_path))
            .map(|r| r.uv_rect);

        let cards = item
            .windows
            .iter()
            .take(6)
            .enumerate()
            .map(|(i, win)| {
                let (cx, cy) = if vertical {
                    (container_rect.x + gap, container_rect.y + gap + i as f32 * (card_h + gap))
                } else {
                    (container_rect.x + gap + i as f32 * (card_w + gap), container_rect.y + gap)
                };
                let card_rect = Rect::new(cx, cy, card_w, card_h);
                let close_rect = Rect::new(card_rect.right() - 24.0, card_rect.y + 4.0, 20.0, 20.0);
                let thumb_rect = Rect::new(
                    card_rect.x + 8.0,
                    card_rect.y + 28.0,
                    card_w - 16.0,
                    card_h - 36.0,
                );

                let card_hovered = state
                    .cursor_pos
                    .is_some_and(|(px, py)| card_rect.contains(px, py));
                let close_hovered = state
                    .cursor_pos
                    .is_some_and(|(px, py)| close_rect.contains(px, py));

                // Card background, highlighted under the cursor
                let card_bg = if is_dark {
                    [1.0, 1.0, 1.0, if card_hovered { 0.14 } else { 0.06 }]
                } else {
                    [0.0, 0.0, 0.0, if card_hovered { 0.10 } else { 0.04 }]
                };
                sprites.push(solid(card_rect, card_bg, 10.0, white_uv));

                // Window title, truncated to the card width
                let display_title = if win.title.trim().is_empty() {
                    item.name.clone()
                } else {
                    win.title.clone()
                };
                push_text(
                    &mut sprites,
                    atlas,
                    &display_title,
                    card_rect.x + 10.0,
                    card_rect.y + 14.0,
                    12.0,
                    TextWeight::Regular,
                    palette.text_rgba,
                    TextAlign::Left,
                    card_w - 40.0,
                );

                // Close button: only visible while hovering the card (Win11 behaviour)
                if card_hovered {
                    let close_bg = if close_hovered {
                        [0.90, 0.22, 0.22, 0.95]
                    } else if is_dark {
                        [1.0, 1.0, 1.0, 0.16]
                    } else {
                        [0.0, 0.0, 0.0, 0.10]
                    };
                    sprites.push(solid(close_rect, close_bg, close_rect.width * 0.5, white_uv));
                    let close_fg = if close_hovered {
                        [1.0, 1.0, 1.0, 1.0]
                    } else {
                        palette.text_rgba
                    };
                    push_text(
                        &mut sprites,
                        atlas,
                        "×",
                        close_rect.center_x(),
                        close_rect.center_y() - 0.5,
                        14.0,
                        TextWeight::Regular,
                        close_fg,
                        TextAlign::Center,
                        f32::INFINITY,
                    );
                }

                // Thumbnail area backdrop
                let thumb_bg = if is_dark {
                    [0.05, 0.06, 0.08, 0.65]
                } else {
                    [0.86, 0.88, 0.92, 0.72]
                };
                sprites.push(solid(thumb_rect, thumb_bg, 6.0, white_uv));

                let has_real_thumb =
                    available_thumbnails.is_some_and(|set| set.contains(&win.hwnd));
                let thumbnail_key = if has_real_thumb {
                    thumbnail_sprites.push((
                        win.hwnd,
                        SpriteInstance {
                            rect: [
                                thumb_rect.x,
                                thumb_rect.y,
                                thumb_rect.width,
                                thumb_rect.height,
                            ],
                            uv_rect: [0.0, 0.0, 1.0, 1.0],
                            color: [1.0, 1.0, 1.0, 1.0],
                            params: [6.0, 0.0, 0.0, 0.0],
                        },
                    ));
                    Some(win.hwnd)
                } else {
                    // Fallback placeholder: centered app icon from atlas
                    if let Some(uv) = item_icon_uv {
                        let icon_sz = 44.0_f32.min(thumb_rect.height - 8.0).max(20.0);
                        let ix = thumb_rect.center_x() - icon_sz * 0.5;
                        let iy = thumb_rect.center_y() - icon_sz * 0.5;
                        sprites.push(SpriteInstance {
                            rect: [ix, iy, icon_sz, icon_sz],
                            uv_rect: uv,
                            color: [1.0, 1.0, 1.0, 0.92],
                            params: [icon_sz * 0.2, 0.0, 0.0, 0.0],
                        });
                    }
                    None
                };

                WindowPreviewCard {
                    hwnd: win.hwnd,
                    title: win.title.clone(),
                    card_rect,
                    close_rect,
                    thumb_rect,
                    thumbnail_key,
                }
            })
            .collect();

        Some(WindowPreviewPopup {
            container_rect,
            hover_bridge_rect,
            cards,
        })
    });

    // 7. Click-catching backdrop when a modal menu/stack/popover is open
    if modal_backdrop {
        sprites.push(solid(
            Rect::new(0.0, 0.0, layout.screen_width, layout.screen_height),
            [0.0, 0.0, 0.0, 2.0 / 255.0],
            0.0,
            white_uv,
        ));
    }

    // 8. Top-right status icons (drawn above the backdrop so switching popovers takes 1 click)
    if let Some(bar) = status_bar {
        push_status_bar(&mut sprites, atlas, bar, &palette, &colors, is_dark, white_uv);
    }

    // 9. Open status bar popover (Network, Sound, Battery, Control Center, Calendar)
    let status_popover = status_popover_model.map(|model| {
        build_status_popover(
            &mut sprites,
            atlas,
            layout.screen_width,
            layout.screen_height,
            model,
            &palette,
            &colors,
            is_dark,
            white_uv,
        )
    });

    // 10. Context menu (drawn last so it sits above everything)
    let context_menu = state
        .context_menu
        .as_ref()
        .map(|menu| build_context_menu(&mut sprites, atlas, layout, menu, &colors, white_uv));

    DockScene {
        palette,
        pill_uniform,
        sprites,
        thumbnail_sprites,
        tooltip,
        stack_popup,
        context_menu,
        status_popover,
        window_preview,
        modal_backdrop,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_stack_popup(
    sprites: &mut Vec<SpriteInstance>,
    atlas: &mut TextureAtlas,
    state: &DockState,
    layout: &DockLayout,
    stack: &dock_core::StackPopupState,
    palette: &GlassPalette,
    colors: &MenuColors,
    white_uv: [f32; 4],
) -> StackPopupLayout {
    let mut style = stack.resolved_style();
    // The macOS fan only exists for a bottom Dock; side Docks use the grid.
    if layout.position != DockPosition::Bottom && style == StackDisplayStyle::Fan {
        style = StackDisplayStyle::Grid;
    }
    let progress = stack.open_spring.value.clamp(0.0, 1.0);
    let stack_icon = state
        .items
        .iter()
        .position(|it| it.id == format!("stack:{}", stack.folder_id))
        .and_then(|i| layout.items.get(i))
        .map(|c| c.icon_rect)
        .unwrap_or_else(|| Rect::new(stack.anchor.0 - 24.0, stack.anchor.1 - 24.0, 48.0, 48.0));
    let folder_uv = atlas.get(&format!("stack:{}", stack.folder_id)).map(|r| r.uv_rect);
    let entry_uv = |atlas: &TextureAtlas, entry: &dock_core::StackEntry| {
        atlas
            .get(&file_icon_key(&entry.full_path))
            .map(|r| r.uv_rect)
            .or(if entry.is_dir { folder_uv } else { None })
    };
    let hovered = |r: &Rect| state.cursor_pos.is_some_and(|(px, py)| r.contains(px, py));
    let mut cards = Vec::new();

    match style {
        StackDisplayStyle::Fan | StackDisplayStyle::Auto => {
            let icon_sz = 44.0;
            let step = 54.0;
            let count = stack.entries.len().min(9);
            let base_y = layout.pill_rect.y.min(stack_icon.y) - 8.0;
            let cx = stack_icon.center_x();
            let mut min_x = f32::MAX;
            let mut min_y = f32::MAX;
            let mut max_x = f32::MIN;
            for (i, entry) in stack.entries.iter().take(count).enumerate() {
                let t = (i + 1) as f32;
                let curve = (t.powf(1.55) * 2.4) * progress;
                let y = base_y - t * step * progress;
                let icon_rect = Rect::new(cx - icon_sz * 0.5 + curve, y, icon_sz, icon_sz);
                let name = atlas.fit_text(&entry.name, 12.5, TextWeight::Regular, 220.0);
                let text_w = atlas.measure_text(&name, 12.5, TextWeight::Regular);
                let label_rect = Rect::new(icon_rect.x - 10.0 - text_w - 18.0, icon_rect.center_y() - 12.0, text_w + 18.0, 24.0);
                let card_rect = Rect::new(label_rect.x, icon_rect.y, icon_rect.right() - label_rect.x, icon_sz);
                let is_hover = hovered(&card_rect);
                let label_bg = if is_hover { colors.highlight } else { palette.popup_bg_rgba };
                let label_fg = if is_hover { colors.highlight_text } else { palette.text_rgba };
                sprites.push(panel(label_rect, with_alpha(label_bg, progress), 12.0, 6.0, colors.rim * progress, white_uv));
                push_text(
                    sprites,
                    atlas,
                    &name,
                    label_rect.center_x(),
                    label_rect.center_y(),
                    12.5,
                    TextWeight::Regular,
                    with_alpha(label_fg, progress),
                    TextAlign::Center,
                    f32::INFINITY,
                );
                match entry_uv(atlas, entry) {
                    Some(uv) => sprites.push(SpriteInstance {
                        rect: [icon_rect.x, icon_rect.y, icon_rect.width, icon_rect.height],
                        uv_rect: uv,
                        color: [1.0, 1.0, 1.0, progress],
                        params: [icon_sz * 0.18, 0.0, 0.0, 0.0],
                    }),
                    None => sprites.push(panel(icon_rect.inset(4.0), with_alpha([0.92, 0.93, 0.95, 1.0], progress), 6.0, 4.0, -0.15 * progress, white_uv)),
                }
                min_x = min_x.min(card_rect.x);
                min_y = min_y.min(card_rect.y);
                max_x = max_x.max(card_rect.right());
                cards.push(StackCardLayout {
                    entry_index: i,
                    name: entry.name.clone(),
                    rect: card_rect,
                });
            }
            // "Abrir no Explorador" pill at the top of the fan
            let open_label = "Abrir no Explorador";
            let ow = atlas.measure_text(open_label, 12.0, TextWeight::Regular) + 22.0;
            let top = if count == 0 { base_y - 30.0 } else { min_y - 34.0 };
            let open_rect = Rect::new(cx - ow * 0.5 + (count as f32).powf(1.55) * 2.4 * progress, top, ow, 24.0);
            let open_hover = hovered(&open_rect);
            sprites.push(panel(
                open_rect,
                with_alpha(if open_hover { colors.highlight } else { palette.popup_bg_rgba }, progress),
                12.0,
                6.0,
                colors.rim * progress,
                white_uv,
            ));
            push_label_sprite(
                sprites,
                atlas,
                open_label,
                open_rect,
                with_alpha(if open_hover { colors.highlight_text } else { palette.text_rgba }, progress),
            );
            min_x = min_x.min(open_rect.x);
            max_x = max_x.max(open_rect.right());
            let container = Rect::new(min_x - 6.0, open_rect.y - 6.0, (max_x - min_x) + 12.0, base_y + icon_sz - open_rect.y + 14.0);
            StackPopupLayout {
                container_rect: container,
                style: StackDisplayStyle::Fan,
                cards,
                open_folder_rect: Some(open_rect),
            }
        }
        StackDisplayStyle::Grid => {
            let cols = 4usize;
            let tile_w = 92.0;
            let tile_h = 88.0;
            let gap = 8.0;
            let header_h = 34.0;
            let footer_h = 36.0;
            let rows = stack.entries.len().div_ceil(cols).clamp(1, 5);
            let w = cols as f32 * tile_w + (cols + 1) as f32 * gap;
            let h = header_h + rows as f32 * tile_h + (rows + 1) as f32 * gap + footer_h;
            let container = place_popup(layout, stack_icon, w, h, 12.0);
            let alpha = progress;
            sprites.push(panel(container, with_alpha(palette.popup_bg_rgba, alpha), 16.0, 18.0, colors.rim * alpha, white_uv));
            push_text(
                sprites,
                atlas,
                &stack.folder_name,
                container.center_x(),
                container.y + header_h * 0.5 + 4.0,
                13.5,
                TextWeight::Semibold,
                with_alpha(palette.text_rgba, alpha),
                TextAlign::Center,
                w - 24.0,
            );
            let grid_top = container.y + header_h;
            for (i, entry) in stack.entries.iter().take(cols * rows).enumerate() {
                let r = i / cols;
                let c = i % cols;
                let tx = container.x + gap + c as f32 * (tile_w + gap);
                let ty = grid_top + gap + r as f32 * (tile_h + gap);
                let rect = Rect::new(tx, ty, tile_w, tile_h);
                if hovered(&rect) {
                    let hl = if palette.text_rgba[0] > 0.5 { [1.0, 1.0, 1.0, 0.14] } else { [0.0, 0.0, 0.0, 0.08] };
                    sprites.push(solid(rect, with_alpha(hl, alpha), 10.0, white_uv));
                }
                let icon_sz = 48.0;
                let icon_rect = Rect::new(rect.center_x() - icon_sz * 0.5, rect.y + 8.0, icon_sz, icon_sz);
                match entry_uv(atlas, entry) {
                    Some(uv) => sprites.push(SpriteInstance {
                        rect: [icon_rect.x, icon_rect.y, icon_rect.width, icon_rect.height],
                        uv_rect: uv,
                        color: [1.0, 1.0, 1.0, alpha],
                        params: [icon_sz * 0.18, 0.0, 0.0, 0.0],
                    }),
                    None => sprites.push(panel(icon_rect.inset(6.0), with_alpha([0.92, 0.93, 0.95, 1.0], alpha), 6.0, 4.0, -0.15 * alpha, white_uv)),
                }
                push_text(
                    sprites,
                    atlas,
                    &entry.name,
                    rect.center_x(),
                    rect.bottom() - 14.0,
                    11.5,
                    TextWeight::Regular,
                    with_alpha(palette.text_rgba, alpha),
                    TextAlign::Center,
                    tile_w - 8.0,
                );
                cards.push(StackCardLayout {
                    entry_index: i,
                    name: entry.name.clone(),
                    rect,
                });
            }
            let open_label = if stack.entries.len() > cols * rows {
                format!("Abrir no Explorador (+{})", stack.entries.len() - cols * rows)
            } else {
                "Abrir no Explorador".to_string()
            };
            let ow = atlas.measure_text(&open_label, 12.0, TextWeight::Regular) + 24.0;
            let open_rect = Rect::new(container.center_x() - ow * 0.5, container.bottom() - footer_h + 4.0, ow, 24.0);
            let open_hover = hovered(&open_rect);
            let open_bg = if open_hover {
                colors.highlight
            } else if palette.text_rgba[0] > 0.5 {
                [1.0, 1.0, 1.0, 0.10]
            } else {
                [0.0, 0.0, 0.0, 0.06]
            };
            sprites.push(solid(open_rect, with_alpha(open_bg, alpha), 12.0, white_uv));
            push_label_sprite(
                sprites,
                atlas,
                &open_label,
                open_rect,
                with_alpha(if open_hover { colors.highlight_text } else { palette.text_rgba }, alpha),
            );
            StackPopupLayout {
                container_rect: container,
                style: StackDisplayStyle::Grid,
                cards,
                open_folder_rect: Some(open_rect),
            }
        }
    }
}

/// Computes 256-byte aligned row stride required by `wgpu::CommandEncoder::copy_texture_to_buffer`.
pub fn aligned_bytes_per_row(width: u32) -> u32 {
    let unpadded = width.saturating_mul(4);
    unpadded.div_ceil(256) * 256
}

/// Copies rows from a 256-byte padded `wgpu` readback buffer into a tightly packed BGRA DIB buffer.
pub fn copy_padded_bgra_rows(
    src_padded: &[u8],
    dst_tight: &mut [u8],
    width: u32,
    height: u32,
    padded_bytes_per_row: u32,
) {
    let unpadded = (width as usize) * 4;
    let padded = padded_bytes_per_row as usize;
    for row in 0..(height as usize) {
        let src_start = row * padded;
        let dst_start = row * unpadded;
        if src_start + unpadded <= src_padded.len() && dst_start + unpadded <= dst_tight.len() {
            dst_tight[dst_start..dst_start + unpadded]
                .copy_from_slice(&src_padded[src_start..src_start + unpadded]);
        }
    }
}

/// Copies a 256-byte padded sub-rectangle read back from the GPU into its exact position inside
/// a full-screen tightly packed BGRA DIB buffer, leaving pixels outside `dirty` untouched.
pub fn copy_padded_bgra_subrect(
    src_padded: &[u8],
    dst_full: &mut [u8],
    full_width: u32,
    full_height: u32,
    dirty: DirtyRect,
    src_padded_bytes_per_row: u32,
) {
    if dirty.width == 0
        || dirty.height == 0
        || dirty.x >= full_width
        || dirty.y >= full_height
    {
        return;
    }
    let copy_w = dirty.width.min(full_width - dirty.x) as usize;
    let copy_h = dirty.height.min(full_height - dirty.y) as usize;
    let row_bytes = copy_w * 4;
    let src_stride = src_padded_bytes_per_row as usize;
    let dst_stride = (full_width as usize) * 4;
    let dst_x_bytes = (dirty.x as usize) * 4;

    for row in 0..copy_h {
        let src_start = row * src_stride;
        let dst_start = (dirty.y as usize + row) * dst_stride + dst_x_bytes;
        if src_start + row_bytes <= src_padded.len() && dst_start + row_bytes <= dst_full.len() {
            dst_full[dst_start..dst_start + row_bytes]
                .copy_from_slice(&src_padded[src_start..src_start + row_bytes]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dock_core::{DockConfig, StackEntry, WindowInfo};

    #[test]
    fn builds_full_dock_scene_with_icons_dividers_tooltip_and_poof() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        state.sync_windows(&[WindowInfo {
            hwnd: 55,
            title: "GitHub".into(),
            app_id: "msedge.exe".into(),
            aumid: Some("msedge".into()),
            exe_path: r"C:\msedge.exe".into(),
            is_minimized: false,
            is_focused: true,
            rect: Rect::new(100.0, 80.0, 1200.0, 800.0),
        }]);
        let initial_layout = state.compute_layout();
        let edge_idx = state.items.iter().position(|i| i.id == "edge").unwrap();
        let edge_center = (
            initial_layout.items[edge_idx].icon_rect.center_x(),
            initial_layout.items[edge_idx].icon_rect.center_y(),
        );
        state.cursor_pos = Some(edge_center);
        state.tick(0.016);
        state.unpin_app("notepad", Some((900.0, 400.0)));

        let layout = state.compute_layout();
        let mut atlas = TextureAtlas::new(512, 512);
        let status = StatusBarScene::build(1920.0, 8.0, sample_status_content(), &atlas, None);
        let scene = build_dock_scene(&state, &layout, &mut atlas, Some(&status));

        assert!(scene.sprites.len() >= layout.items.len() * 2);
        // Win11: hovering a running app shows its window previews instead of the name tooltip
        assert!(scene.tooltip.is_none());
        assert!(scene.window_preview.is_some());

        // A pinned app without windows shows the macOS name tooltip above the icon
        let mut hover_state = state.clone();
        hover_state.preview_item_id = None;
        let explorer_idx = hover_state.items.iter().position(|i| i.id == "explorer").unwrap();
        hover_state.hovered_index = Some(explorer_idx);
        let tip_scene = build_dock_scene(&hover_state, &layout, &mut atlas, None);
        let (name, rect) = tip_scene.tooltip.expect("tooltip");
        assert_eq!(name, hover_state.items[explorer_idx].name);
        assert!(rect.bottom() <= layout.items[explorer_idx].icon_rect.y);
    }

    #[test]
    fn window_preview_draws_cards_titles_close_buttons_and_thumbnails() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        state.sync_windows(&[
            WindowInfo {
                hwnd: 101,
                title: "Documento muito longo que precisa ser truncado no card".into(),
                app_id: "notepad.exe".into(),
                aumid: None,
                exe_path: r"C:\Windows\System32\notepad.exe".into(),
                is_minimized: false,
                is_focused: true,
                rect: Rect::new(100.0, 100.0, 800.0, 600.0),
            },
            WindowInfo {
                hwnd: 102,
                title: "Notas".into(),
                app_id: "notepad.exe".into(),
                aumid: None,
                exe_path: r"C:\Windows\System32\notepad.exe".into(),
                is_minimized: true,
                is_focused: false,
                rect: Rect::new(120.0, 120.0, 800.0, 600.0),
            },
        ]);
        state.preview_item_id = Some("notepad".into());
        let layout = state.compute_layout();
        let mut atlas = TextureAtlas::new(512, 512);
        atlas.insert("notepad", 16, 16, &vec![255; 16 * 16 * 4]);

        // Only hwnd 101 has a captured thumbnail; 102 falls back to app icon
        let mut thumbs = HashSet::new();
        thumbs.insert(101u64);

        let scene_without_preview = {
            let mut s = state.clone();
            s.preview_item_id = None;
            build_dock_scene_with_thumbnails(&s, &layout, &mut atlas, None, Some(&thumbs))
        };
        let scene =
            build_dock_scene_with_thumbnails(&state, &layout, &mut atlas, None, Some(&thumbs));

        let pv = scene.window_preview.as_ref().expect("window preview");
        assert_eq!(pv.cards.len(), 2);
        assert_eq!(pv.cards[0].thumbnail_key, Some(101));
        assert_eq!(pv.cards[1].thumbnail_key, None);
        assert!(pv.cards[0].thumb_rect.width > 100.0 && pv.cards[0].thumb_rect.height > 60.0);

        // Dedicated thumbnail sprite emitted for 101
        assert_eq!(scene.thumbnail_sprites.len(), 1);
        assert_eq!(scene.thumbnail_sprites[0].0, 101);

        // Preview emits container + per-card bg, title, thumb bg, and the fallback icon
        assert!(
            scene.sprites.len() >= scene_without_preview.sprites.len() + 8,
            "expected rich card sprites, got {} vs {}",
            scene.sprites.len(),
            scene_without_preview.sprites.len()
        );

        // The close button (circle + ×) only appears on the hovered card, like Windows 11
        let mut hovering = state.clone();
        let card = &pv.cards[1];
        hovering.cursor_pos = Some((card.card_rect.center_x(), card.card_rect.center_y()));
        let hovered_scene =
            build_dock_scene_with_thumbnails(&hovering, &layout, &mut atlas, None, Some(&thumbs));
        assert_eq!(hovered_scene.sprites.len(), scene.sprites.len() + 2);
    }

    #[test]
    fn builds_stack_fan_grid_and_context_menu_hit_tests() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        let mut atlas = TextureAtlas::new(512, 512);

        // Fan stack
        state.open_stack(
            "downloads",
            vec![
                StackEntry {
                    name: "a.pdf".into(),
                    full_path: "C:\\a.pdf".into(),
                    is_dir: false,
                    modified_epoch_secs: 1,
                    size_bytes: 10,
                },
                StackEntry {
                    name: "b.png".into(),
                    full_path: "C:\\b.png".into(),
                    is_dir: false,
                    modified_epoch_secs: 2,
                    size_bytes: 20,
                },
            ],
            (1100.0, 1000.0),
        );
        state.tick(0.2);
        let fan_scene = build_dock_scene(&state, &state.compute_layout(), &mut atlas, None);
        let fan = fan_scene.stack_popup.expect("fan popup");
        assert_eq!(fan.style, StackDisplayStyle::Fan);
        assert_eq!(fan.cards.len(), 2);
        assert_eq!(
            fan.hit_test(fan.cards[0].rect.center_x(), fan.cards[0].rect.center_y()),
            Some(0)
        );

        // Grid stack (> 9 items)
        let many: Vec<StackEntry> = (0..12)
            .map(|i| StackEntry {
                name: format!("item_{i}.txt"),
                full_path: format!("C:\\item_{i}.txt"),
                is_dir: false,
                modified_epoch_secs: i as u64,
                size_bytes: 10,
            })
            .collect();
        state.open_stack("downloads", many, (1100.0, 1000.0));
        state.tick(0.2);
        let grid_scene = build_dock_scene(&state, &state.compute_layout(), &mut atlas, None);
        let grid = grid_scene.stack_popup.expect("grid popup");
        assert_eq!(grid.style, StackDisplayStyle::Grid);
        assert_eq!(grid.cards.len(), 12);

        assert!(grid.open_folder_rect.is_some());
        assert!(grid_scene.modal_backdrop);
        // Grid tiles are actually drawn (icon placeholder + label per tile)
        assert!(grid_scene.sprites.len() > fan_scene.sprites.len() + 12);

        // Context menu: rows hit-test to their entry index, submenu opens next to its parent
        state.active_stack = None;
        state.open_context_menu(None, (960.0, 1020.0));
        for _ in 0..10 {
            state.tick(0.016);
        }
        let menu_scene = build_dock_scene(&state, &state.compute_layout(), &mut atlas, None);
        assert!(menu_scene.modal_backdrop);
        let menu = menu_scene.context_menu.expect("context menu");
        let first_row = &menu.rows[0];
        assert_eq!(
            menu.hit_test(first_row.rect.center_x(), first_row.rect.center_y()),
            MenuHit::Main(first_row.index)
        );
        assert_eq!(menu.hit_test(5.0, 5.0), MenuHit::Outside);
        assert!(menu.container_rect.bottom() <= state.compute_layout().pill_rect.y);
        let parent = menu.rows.iter().find(|r| r.has_submenu).expect("submenu row").index;
        state.context_menu.as_mut().unwrap().hover_main(Some(parent));
        let with_sub = build_dock_scene(&state, &state.compute_layout(), &mut atlas, None)
            .context_menu
            .unwrap();
        let sub = with_sub.submenu.clone().expect("submenu layout");
        assert_eq!(sub.parent_index, parent);
        assert_eq!(sub.rows.len(), 3);
        assert!(sub.container_rect.x >= with_sub.container_rect.right() - 4.0);
        let r = &sub.rows[1];
        assert_eq!(with_sub.hit_test(r.rect.center_x(), r.rect.center_y()), MenuHit::Sub(1));
    }

    #[test]
    fn popups_open_away_from_side_docks() {
        for position in [DockPosition::Left, DockPosition::Right] {
            let config = DockConfig {
                position,
                ..DockConfig::default()
            };
            let mut state = DockState::new(config, 1920.0, 1080.0);
            let layout = state.compute_layout();
            let idx = state.items.iter().position(|i| i.id == "edge").unwrap();
            let icon = layout.items[idx].icon_rect;
            state.open_context_menu(Some(idx), (icon.center_x(), icon.center_y()));
            let mut atlas = TextureAtlas::new(512, 512);
            let scene = build_dock_scene(&state, &layout, &mut atlas, None);
            let menu = scene.context_menu.unwrap();
            match position {
                DockPosition::Left => assert!(menu.container_rect.x >= layout.pill_rect.right()),
                DockPosition::Right => assert!(menu.container_rect.right() <= layout.pill_rect.x),
                DockPosition::Bottom => unreachable!(),
            }
            assert!(!menu.container_rect.intersects(&icon));
        }
    }

    fn sample_status_content() -> StatusBarContent {
        StatusBarContent {
            network: Some(StatusSymbol::Wifi { bars: 3 }),
            volume: Some(StatusSymbol::Speaker { waves: 2 }),
            battery: Some(BatteryIndicator { percent: 88, charging: true }),
            clock_text: "Dom 20 dez 15:30".into(),
        }
    }

    #[test]
    fn status_bar_splits_the_icons_and_aligns_them_with_the_island() {
        let atlas = TextureAtlas::new(512, 512);
        let gap = 8.0;
        let bar = StatusBarScene::build(1920.0, gap, sample_status_content(), &atlas, None);
        let kinds: Vec<StatusItemKind> = bar.items.iter().map(|i| i.kind).collect();
        assert_eq!(
            kinds,
            vec![
                StatusItemKind::TrayOverflow,
                StatusItemKind::Network,
                StatusItemKind::Volume,
                StatusItemKind::Battery,
                StatusItemKind::ControlCenter,
                StatusItemKind::Clock,
            ]
        );
        // Right edge aligned with maximized windows (window_gap from the screen edge).
        assert_eq!(bar.items.last().unwrap().rect.right(), 1920.0 - gap);
        for pair in bar.items.windows(2) {
            // Separate items, never touching, all on the island's center line.
            assert_eq!(pair[1].rect.x - pair[0].rect.right(), STATUS_ITEM_SPACING);
            assert_eq!(pair[0].rect.center_y(), pair[1].rect.center_y());
        }
        assert_eq!(bar.items[0].rect.center_y(), top_bar_center_y(gap));
        assert_eq!(bar.items[0].rect.height, STATUS_ITEM_HEIGHT);
        // Inside the top strip, clear of the windows below it.
        let bounds = bar.bounds().unwrap();
        assert!(bounds.y >= gap && bounds.bottom() <= dock_core::top_bar_height(gap) - gap);

        for item in &bar.items {
            assert_eq!(bar.hit_test(item.rect.center_x(), item.rect.center_y()), Some(item.kind));
        }
        // The gaps between icons are click-through.
        let (a, b) = (&bar.items[0].rect, &bar.items[1].rect);
        assert_eq!(bar.hit_test((a.right() + b.x) * 0.5, a.center_y()), None);
        assert_eq!(bar.hit_test(0.0, 0.0), None);
    }

    #[test]
    fn status_bar_hides_missing_indicators_and_highlights_the_hovered_one() {
        let atlas = TextureAtlas::new(512, 512);
        let desktop = StatusBarContent {
            network: Some(StatusSymbol::Ethernet),
            volume: None,
            battery: None,
            clock_text: "15:30".into(),
        };
        let bar = StatusBarScene::build(1920.0, 8.0, desktop.clone(), &atlas, None);
        assert_eq!(bar.items.len(), 4);
        assert!(bar.item(StatusItemKind::Battery).is_none());
        assert!(bar.item(StatusItemKind::Volume).is_none());
        assert_eq!(bar.hovered, None);

        let net = bar.item(StatusItemKind::Network).unwrap().rect;
        let hovered = StatusBarScene::build(
            1920.0,
            8.0,
            desktop,
            &atlas,
            Some((net.center_x(), net.center_y())),
        );
        assert_eq!(hovered.hovered, Some(StatusItemKind::Network));

        // No gap: still a small margin from the screen edge.
        let flush = StatusBarScene::build(1920.0, 0.0, sample_status_content(), &atlas, None);
        assert_eq!(flush.items.last().unwrap().rect.right(), 1916.0);
        assert!(flush.items[0].rect.y >= 0.0);
    }

    #[test]
    fn status_bar_draws_one_capsule_per_icon_with_its_glyph() {
        let state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        let layout = state.compute_layout();
        let mut atlas = TextureAtlas::new(1024, 1024);
        let without = build_dock_scene(&state, &layout, &mut atlas, None).sprites.len();
        let bar = StatusBarScene::build(1920.0, 8.0, sample_status_content(), &atlas, None);
        let scene = build_dock_scene(&state, &layout, &mut atlas, Some(&bar));
        let added = &scene.sprites[without..];
        let capsules = added.iter().filter(|s| s.params[1] == 5.0).count();
        assert_eq!(capsules, bar.items.len());
        // Battery: label + outline + charge level + bolt; four glyph items; clock label.
        assert!(added.len() >= capsules + 4 + 3 + 1);
        for symbol in [
            StatusSymbol::ChevronUp,
            StatusSymbol::Wifi { bars: 3 },
            StatusSymbol::Speaker { waves: 2 },
            StatusSymbol::BatteryOutline,
            StatusSymbol::Bolt,
            StatusSymbol::ControlCenter,
        ] {
            assert!(atlas.contains(&symbol.atlas_key()), "{symbol:?} not rasterized");
        }
        // The charging level is green.
        assert!(added.iter().any(|s| s.params[1] == 1.0 && s.color == BATTERY_CHARGING_RGBA));
        assert!(BatteryIndicator { percent: 15, charging: false }.is_low());
        assert!(!BatteryIndicator { percent: 15, charging: true }.is_low());
    }

    #[test]
    fn aligned_bgra_row_copy_strips_wgpu_padding_cleanly() {
        assert_eq!(aligned_bytes_per_row(1), 256);
        assert_eq!(aligned_bytes_per_row(64), 256);
        assert_eq!(aligned_bytes_per_row(65), 512);

        let padded_stride = aligned_bytes_per_row(3);
        let mut src = vec![0u8; (padded_stride * 2) as usize];
        src[0..12].copy_from_slice(&[1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]);
        src[256..268].copy_from_slice(&[10, 11, 12, 255, 13, 14, 15, 255, 16, 17, 18, 255]);

        let mut dst = vec![0u8; 24];
        copy_padded_bgra_rows(&src, &mut dst, 3, 2, padded_stride);
        assert_eq!(&dst[0..4], &[1, 2, 3, 255]);
        assert_eq!(&dst[12..16], &[10, 11, 12, 255]);
    }

    #[test]
    fn every_icon_and_background_tile_are_centered_with_background_larger_than_glyph() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        // Add a brand-new unpinned running app to verify standardization applies to new arrivals too
        state.sync_windows(&[WindowInfo {
            hwnd: 99,
            title: "VS Code".into(),
            app_id: "Code.exe".into(),
            aumid: None,
            exe_path: r"C:\Users\dev\Code.exe".into(),
            is_minimized: false,
            is_focused: true,
            rect: Rect::new(50.0, 50.0, 1280.0, 720.0),
        }]);
        let layout = state.compute_layout();
        let mut atlas = TextureAtlas::new(512, 512);
        let scene = build_dock_scene(&state, &layout, &mut atlas, None);

        // Extract paired (icon_bg kind=4.0, icon_glyph kind=0.0) sprites right after dividers
        let bg_sprites: Vec<&SpriteInstance> = scene
            .sprites
            .iter()
            .filter(|s| (s.params[1] - 4.0).abs() < 0.01)
            .collect();
        let glyph_sprites: Vec<&SpriteInstance> = scene
            .sprites
            .iter()
            .filter(|s| s.params[1].abs() < 0.01)
            .collect();

        assert_eq!(bg_sprites.len(), layout.items.len());
        assert_eq!(glyph_sprites.len(), layout.items.len());

        for ((comp, bg), glyph) in layout.items.iter().zip(bg_sprites).zip(glyph_sprites) {
            let shadow_pad = bg.params[2];
            let tile_x = bg.rect[0] + shadow_pad;
            let tile_y = bg.rect[1] + shadow_pad;
            let tile_w = bg.rect[2] - shadow_pad * 2.0;
            let tile_h = bg.rect[3] - shadow_pad * 2.0;

            let bg_cx = bg.rect[0] + bg.rect[2] * 0.5;
            let bg_cy = bg.rect[1] + bg.rect[3] * 0.5;
            let glyph_cx = glyph.rect[0] + glyph.rect[2] * 0.5;
            let glyph_cy = glyph.rect[1] + glyph.rect[3] * 0.5;

            // Background tile and glyph share the exact same center as computed.icon_rect
            assert!((bg_cx - comp.icon_rect.center_x()).abs() < 1e-3);
            assert!((bg_cy - comp.icon_rect.center_y()).abs() < 1e-3);
            assert!((glyph_cx - comp.icon_rect.center_x()).abs() < 1e-3);
            assert!((glyph_cy - comp.icon_rect.center_y()).abs() < 1e-3);

            // Background tile is strictly larger than the glyph with equal margins on all 4 sides
            assert!(tile_w > glyph.rect[2]);
            assert!(tile_h > glyph.rect[3]);
            let left_margin = glyph.rect[0] - tile_x;
            let right_margin = (tile_x + tile_w) - (glyph.rect[0] + glyph.rect[2]);
            let top_margin = glyph.rect[1] - tile_y;
            let bottom_margin = (tile_y + tile_h) - (glyph.rect[1] + glyph.rect[3]);
            assert!(left_margin > 2.0);
            assert!((left_margin - right_margin).abs() < 1e-3);
            assert!((top_margin - bottom_margin).abs() < 1e-3);
            assert!((left_margin - top_margin).abs() < 1e-3);
        }
    }

    #[test]
    fn frame_unchanged_skips_identical_frames_and_detects_visual_diffs() {
        let state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        let layout = state.compute_layout();
        let mut atlas = TextureAtlas::new(512, 512);
        let mut status_content = sample_status_content();
        let status = StatusBarScene::build(1920.0, 8.0, status_content.clone(), &atlas, None);
        let scene = build_dock_scene(&state, &layout, &mut atlas, Some(&status));
        let sig = FrameSignature::from_scene(&scene);

        // No previous frame -> must draw.
        assert!(!frame_unchanged(None, &scene, false, false));
        // Identical scene with clean atlas and thumbnails -> skip.
        assert!(frame_unchanged(Some(&sig), &scene, false, false));
        // Dirty atlas or dirty thumbnails -> must draw.
        assert!(!frame_unchanged(Some(&sig), &scene, true, false));
        assert!(!frame_unchanged(Some(&sig), &scene, false, true));

        // Sprite moved by 1 px -> must draw.
        let mut moved = scene.clone();
        moved.sprites[0].rect[0] += 1.0;
        assert!(!frame_unchanged(Some(&sig), &moved, false, false));

        // Pill uniform changed -> must draw.
        let mut pill_changed = scene.clone();
        pill_changed.pill_uniform.corner_radius += 1.0;
        assert!(!frame_unchanged(Some(&sig), &pill_changed, false, false));

        // Clock text flipped to the next minute -> sprite UV/rect changes -> must draw.
        atlas.mark_uploaded();
        status_content.clock_text = "Dom 20 dez 15:46".into();
        let next_status = StatusBarScene::build(1920.0, 8.0, status_content, &atlas, None);
        let next_scene = build_dock_scene(&state, &layout, &mut atlas, Some(&next_status));
        assert!(!frame_unchanged(Some(&sig), &next_scene, false, false));

        // New thumbnail sprite -> must draw.
        let mut with_thumb = scene.clone();
        with_thumb.thumbnail_sprites.push((
            77,
            SpriteInstance {
                rect: [10.0, 10.0, 160.0, 90.0],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                color: [1.0; 4],
                params: [8.0, 0.0, 0.0, 0.0],
            },
        ));
        assert!(!frame_unchanged(Some(&sig), &with_thumb, false, false));
    }

    #[test]
    fn dirty_rect_isolates_dock_magnification_and_clock_updates() {
        let mut state = DockState::new(DockConfig::default(), 3440.0, 1440.0);
        let mut atlas = TextureAtlas::new(1024, 1024);
        let status_content = sample_status_content();

        // Prime both frames' text into the atlas so atlas_dirty is false during comparison.
        let status_a = StatusBarScene::build(3440.0, 8.0, status_content.clone(), &atlas, None);
        let layout_idle = state.compute_layout();
        let scene_idle = build_dock_scene(&state, &layout_idle, &mut atlas, Some(&status_a));

        // Pre-warm the next clock minute label too.
        let mut status_next_content = status_content.clone();
        status_next_content.clock_text = "Dom 20 dez 15:46".into();
        let status_b = StatusBarScene::build(3440.0, 8.0, status_next_content, &atlas, None);
        let _ = build_dock_scene(&state, &layout_idle, &mut atlas, Some(&status_b));
        atlas.mark_uploaded();

        let sig_idle = FrameSignature::from_scene(&scene_idle);

        // First frame (prev = None) uses full screen.
        let first = compute_dirty_rect(None, &scene_idle, false, false, 3440, 1440);
        assert!(first.is_full(3440, 1440));

        // Magnify a bottom Dock icon: dirty rect stays strictly near the bottom, excluding top bar!
        let center = (
            layout_idle.items[0].icon_rect.center_x(),
            layout_idle.items[0].icon_rect.center_y(),
        );
        state.cursor_pos = Some(center);
        state.tick(0.016);
        let layout_mag = state.compute_layout();
        let scene_mag = build_dock_scene(&state, &layout_mag, &mut atlas, Some(&status_a));
        atlas.mark_uploaded();

        let dirty_mag = compute_dirty_rect(Some(&sig_idle), &scene_mag, false, false, 3440, 1440);
        assert!(!dirty_mag.is_full(3440, 1440));
        assert!(dirty_mag.y > 1000, "dirty rect must stay near the bottom dock, got {dirty_mag:?}");
        let area_ratio = (dirty_mag.width as f64 * dirty_mag.height as f64) / (3440.0 * 1440.0);
        assert!(area_ratio < 0.12, "expected <12% of screen area, got {:.2}%", area_ratio * 100.0);

        // Clock flips minute while Dock is idle: dirty rect stays strictly at the top-right!
        let scene_clock = build_dock_scene(&state, &layout_idle, &mut atlas, Some(&status_b));
        let mut idle_state = DockState::new(DockConfig::default(), 3440.0, 1440.0);
        idle_state.cursor_pos = None;
        let scene_clock_idle = build_dock_scene(&idle_state, &layout_idle, &mut atlas, Some(&status_b));
        let _ = scene_clock;
        let dirty_clock = compute_dirty_rect(Some(&sig_idle), &scene_clock_idle, false, false, 3440, 1440);
        assert!(!dirty_clock.is_full(3440, 1440));
        assert!(dirty_clock.y < 100 && dirty_clock.x > 2500, "expected top-right dirty rect, got {dirty_clock:?}");

        // Modal backdrop falls back to full screen.
        let mut modal_scene = scene_idle.clone();
        modal_scene.modal_backdrop = true;
        assert!(compute_dirty_rect(Some(&sig_idle), &modal_scene, false, false, 3440, 1440).is_full(3440, 1440));
    }

    #[test]
    fn copy_padded_bgra_subrect_updates_only_dirty_region() {
        let full_w = 10u32;
        let full_h = 8u32;
        let mut dst = vec![0xAAu8; (full_w * full_h * 4) as usize];
        let dirty = DirtyRect { x: 3, y: 2, width: 4, height: 3 };
        let stride = aligned_bytes_per_row(dirty.width);
        let mut src = vec![0u8; (stride * dirty.height) as usize];

        for row in 0..dirty.height {
            for col in 0..dirty.width {
                let off = (row * stride + col * 4) as usize;
                src[off] = (row * 10 + col) as u8;
                src[off + 1] = 0x11;
                src[off + 2] = 0x22;
                src[off + 3] = 0xFF;
            }
        }

        copy_padded_bgra_subrect(&src, &mut dst, full_w, full_h, dirty, stride);

        for y in 0..full_h {
            for x in 0..full_w {
                let off = ((y * full_w + x) * 4) as usize;
                let inside = x >= dirty.x
                    && x < dirty.x + dirty.width
                    && y >= dirty.y
                    && y < dirty.y + dirty.height;
                if inside {
                    let expected_b = ((y - dirty.y) * 10 + (x - dirty.x)) as u8;
                    assert_eq!(&dst[off..off + 4], &[expected_b, 0x11, 0x22, 0xFF]);
                } else {
                    assert_eq!(&dst[off..off + 4], &[0xAA, 0xAA, 0xAA, 0xAA]);
                }
            }
        }
    }
}
