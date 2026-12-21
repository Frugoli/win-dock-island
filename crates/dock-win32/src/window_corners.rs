//! macOS-style rounded corners on every app window.
//!
//! Windows 11 rounds floating windows (DWM), but never maximized ones: by design, and nothing
//! from outside the app changes that (a window region does not clip the title bar nor the Mica
//! backdrop DWM draws itself). With the Dock's `window_gap`, maximized windows float clear of
//! every edge like on macOS, so their square corners stand out. With the option on:
//! - maximizing a window "zooms" it, like the green button on macOS: it becomes a normal window
//!   whose visible frame fills the work area exactly, so DWM rounds it and gives it its shadow.
//!   Maximizing it again (button, title bar double-click, Win+Up) while it still fills the area
//!   puts it back to its previous size (a centered one if it never had a smaller size);
//! - every app window asks DWM to be rounded (`DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`),
//!   which also rounds the frameless windows DWM leaves square by default;
//! - snapped windows (Snap: dragged to an edge, Win+arrow, Snap Layouts) are squared by DWM as
//!   long as Windows keeps them "arranged", whatever their size. So each one becomes a normal
//!   window in its snap zone, like tiled windows on macOS: rounded, and `window_gap` apart from
//!   its neighbors (half the gap off every edge it shares with another zone; the work area
//!   already keeps the gap from the screen edges, the Dock and the top bar). Dragged away by its
//!   title bar, it gets its pre-snap size back when dropped (Windows does it on the first move,
//!   but its move loop overwrites any size set from outside, measured on Windows 11). Dropped on
//!   another zone, Windows snaps it again and it is tiled there;
//! - windows covering their whole monitor (fullscreen video, games) are left as they are, and so
//!   are snapped windows on a monitor without a reserved work area (nothing to keep a gap from);
//! - turning the option off, stopping the Dock or a panic maximize the zoomed windows again (with
//!   their previous size to restore to) and give DWM its default corners back. Tiled windows
//!   stay where they are, as normal windows.
//!
//! An app that keeps maximizing (or snapping) itself again is left alone for a while after a few
//! tries.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// How many zooms (and zooms back) a window may get within [`ZOOM_BURST_WINDOW`] before it is
/// left maximized for [`ZOOM_GIVE_UP`]: an app fighting back would otherwise flicker forever.
pub const MAX_ZOOMS_PER_BURST: u8 = 6;
pub const ZOOM_BURST_WINDOW: Duration = Duration::from_secs(3);
pub const ZOOM_GIVE_UP: Duration = Duration::from_secs(30);
/// A placement not seen applied after this is sent again.
pub const PLACEMENT_TIMEOUT: Duration = Duration::from_secs(1);

/// A drag (`EVENT_SYSTEM_MOVESIZESTART`) whose end was never seen counts as over after this.
pub const MOVE_TIMEOUT: Duration = Duration::from_secs(60);

/// A restore rect closer than this (logical pixels, each edge) to the zoomed rect means the
/// window already filled the work area.
const ZOOM_SIZE_TOLERANCE: f32 = 12.0;

/// A snap zone edge this close (physical pixels) to the work area's border is an outer edge.
const ZONE_EDGE_TOLERANCE: i32 = 2;

/// Smallest snap zone worth tiling (physical pixels).
const MIN_TILE: (i32, i32) = (200, 150);

/// The Dock's `window_gap` (logical pixels, `f32` bits): the space between tiled windows.
static TILE_GAP_BITS: AtomicU32 = AtomicU32::new(0x4100_0000); // 8.0

/// Sets the space between snapped (tiled) windows: the Dock's `window_gap`, logical pixels.
pub fn set_tile_gap(gap: f32) {
    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    TILE_GAP_BITS.store(gap.to_bits(), Ordering::SeqCst);
}

/// See [`set_tile_gap`].
pub fn tile_gap() -> f32 {
    f32::from_bits(TILE_GAP_BITS.load(Ordering::SeqCst))
}

/// Rectangle in physical pixels: `left`/`top` inclusive, `right`/`bottom` exclusive (GDI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PxRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    pub fn contains(&self, other: &PxRect) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }

    pub fn intersect(&self, other: &PxRect) -> PxRect {
        PxRect::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        )
    }

    pub fn offset(&self, dx: i32, dy: i32) -> PxRect {
        PxRect::new(self.left + dx, self.top + dy, self.right + dx, self.bottom + dy)
    }

    /// Every edge within `tolerance` of `other`'s.
    pub fn near(&self, other: &PxRect, tolerance: i32) -> bool {
        (self.left - other.left).abs() <= tolerance
            && (self.top - other.top).abs() <= tolerance
            && (self.right - other.right).abs() <= tolerance
            && (self.bottom - other.bottom).abs() <= tolerance
    }
}

/// Invisible resize borders of a floating window: its window rect minus its visible frame
/// (7/0/7/7 px at 100 % for a standard resizable window).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Borders {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Borders {
    pub fn between(window: &PxRect, frame: &PxRect) -> Borders {
        Borders {
            left: (frame.left - window.left).max(0),
            top: (frame.top - window.top).max(0),
            right: (window.right - frame.right).max(0),
            bottom: (window.bottom - frame.bottom).max(0),
        }
    }

    /// Windows 11's borders for a window never seen floating: corrected once it is placed.
    pub fn estimate(resizable: bool, dpi: u32) -> Borders {
        if !resizable {
            return Borders::default();
        }
        let b = (7.0 * dpi.max(96) as f32 / 96.0).round() as i32;
        Borders { left: b, top: 0, right: b, bottom: b }
    }

    /// The window rect whose visible frame is `frame`.
    pub fn around(&self, frame: &PxRect) -> PxRect {
        PxRect::new(
            frame.left - self.left,
            frame.top - self.top,
            frame.right + self.right,
            frame.bottom + self.bottom,
        )
    }
}

/// Where a window is, as Windows reports it (physical pixels, screen coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGeometry {
    /// `GetWindowRect`: includes the invisible resize borders.
    pub window: PxRect,
    /// `DWMWA_EXTENDED_FRAME_BOUNDS`: what is actually drawn.
    pub frame: PxRect,
    /// Monitor the window is on, and its work area.
    pub monitor: PxRect,
    pub work_area: PxRect,
    pub maximized: bool,
    /// Snapped (`IsWindowArranged`): Windows squares it, whatever its size.
    pub arranged: bool,
}

impl WindowGeometry {
    /// `WINDOWPLACEMENT` rects are in workspace coordinates: relative to the work area.
    pub fn workspace_offset(&self) -> (i32, i32) {
        (
            self.work_area.left - self.monitor.left,
            self.work_area.top - self.monitor.top,
        )
    }

    pub fn to_workspace(&self, r: &PxRect) -> PxRect {
        let (dx, dy) = self.workspace_offset();
        r.offset(-dx, -dy)
    }

    pub fn from_workspace(&self, r: &PxRect) -> PxRect {
        let (dx, dy) = self.workspace_offset();
        r.offset(dx, dy)
    }
}

/// What a window gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CornerPlan {
    /// Left as Windows draws it: a window covering its whole monitor.
    Native,
    /// Floating: rounded by DWM.
    Round,
    /// Maximized: becomes a floating window whose visible frame is `target`.
    Zoom { target: PxRect },
    /// Snapped: becomes a floating window in its snap `zone`, the gap taken off (see
    /// [`tile_frame`]).
    Tile { zone: PxRect },
}

/// Decides how a window gets its rounded corners.
pub fn plan_corners(g: &WindowGeometry) -> CornerPlan {
    if g.frame.is_empty() || g.frame.contains(&g.monitor) {
        return CornerPlan::Native;
    }
    if g.arranged && !g.maximized {
        // A monitor whose work area is all of it has no gap to keep: left as Windows snaps it,
        // like the maximized windows there.
        let zone = g.frame.intersect(&g.work_area);
        if g.work_area == g.monitor || zone.width() < MIN_TILE.0 || zone.height() < MIN_TILE.1 {
            return CornerPlan::Native;
        }
        return CornerPlan::Tile { zone };
    }
    if !g.maximized {
        return CornerPlan::Round;
    }
    // Windows shows a maximized window inside the work area only, whatever frame it reports
    // (Explorer's reaches into the top gap). An app with a maximum size stays smaller.
    let target = g.frame.intersect(&g.work_area);
    if target.width() < 200 || target.height() < 150 {
        return CornerPlan::Round;
    }
    CornerPlan::Zoom { target }
}

/// Whether a visible frame fills `target` (maximizing a window that did means "zoom back",
/// like the green button on macOS).
pub fn fills(frame: &PxRect, target: &PxRect, dpi: u32) -> bool {
    let tolerance = (ZOOM_SIZE_TOLERANCE * dpi.max(96) as f32 / 96.0).round() as i32;
    frame.near(target, tolerance)
}

/// Whether a restore rect (window rect, screen coordinates) is just the zoomed size: no
/// previous size to go back to.
pub fn is_zoom_sized(restore: &PxRect, target: &PxRect, borders: &Borders, dpi: u32) -> bool {
    fills(restore, &borders.around(target), dpi)
}

fn is_outer_edge(edge: i32, border: i32) -> bool {
    (edge - border).abs() <= ZONE_EDGE_TOLERANCE
}

/// The visible frame of a tiled window, like macOS: its snap zone, with half the gap (`gap`,
/// physical pixels) taken off every edge it shares with another zone, so neighbors end up
/// `gap` apart. Edges on the work area's border stay there: the work area already keeps the
/// gap from the screen edges, the Dock and the top bar.
pub fn tile_frame(zone: &PxRect, work_area: &PxRect, gap: i32) -> PxRect {
    let gap = gap.max(0);
    // An odd gap: the extra pixel goes to the left/top edge of the zone on the right/bottom.
    let (start, end) = (gap - gap / 2, gap / 2);
    let zone = zone.intersect(work_area);
    PxRect::new(
        if is_outer_edge(zone.left, work_area.left) { work_area.left } else { zone.left + start },
        if is_outer_edge(zone.top, work_area.top) { work_area.top } else { zone.top + start },
        if is_outer_edge(zone.right, work_area.right) { work_area.right } else { zone.right - end },
        if is_outer_edge(zone.bottom, work_area.bottom) {
            work_area.bottom
        } else {
            zone.bottom - end
        },
    )
}

/// A snap zone carried over to a new work area (the Dock, the top bar or the gap changed):
/// edges on the old area's border go to the new one's, the others keep their proportion (so
/// neighbors still meet).
pub fn remap_zone(zone: &PxRect, from: &PxRect, to: &PxRect) -> PxRect {
    let map = |v: i32, a0: i32, a1: i32, b0: i32, b1: i32| {
        if is_outer_edge(v, a0) {
            b0
        } else if is_outer_edge(v, a1) {
            b1
        } else if a1 > a0 {
            b0 + ((v - a0) as f64 * (b1 - b0) as f64 / (a1 - a0) as f64).round() as i32
        } else {
            v
        }
    };
    PxRect::new(
        map(zone.left, from.left, from.right, to.left, to.right),
        map(zone.top, from.top, from.bottom, to.top, to.bottom),
        map(zone.right, from.left, from.right, to.left, to.right),
        map(zone.bottom, from.top, from.bottom, to.top, to.bottom),
    )
}

/// Whether a tile's frame was moved without being resized (dragged by its title bar).
pub fn dragged_away(tile: &PxRect, frame: &PxRect) -> bool {
    frame.width() == tile.width()
        && frame.height() == tile.height()
        && (frame.left != tile.left || frame.top != tile.top)
}

/// Where a tile dragged away gets its pre-snap `size` (visible frame) back: same top, the
/// title bar under the cursor at the same relative spot (centered on the dropped frame when
/// the cursor is not over it), kept inside the work area horizontally when it fits.
pub fn unsnapped_frame(
    dropped: &PxRect,
    size: (i32, i32),
    cursor: (i32, i32),
    work_area: &PxRect,
) -> PxRect {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let left = if dropped.width() > 0 && (dropped.left..dropped.right).contains(&cursor.0) {
        let rel = (cursor.0 - dropped.left) as f64 / dropped.width() as f64;
        cursor.0 - (rel * w as f64).round() as i32
    } else {
        dropped.left + (dropped.width() - w) / 2
    };
    let left = if w <= work_area.width() {
        left.clamp(work_area.left, work_area.right - w)
    } else {
        work_area.left
    };
    PxRect::new(left, dropped.top, left + w, dropped.top + h)
}

/// Frame for a window zoomed back without a previous size: two thirds of the area, centered.
pub fn fallback_frame(target: &PxRect) -> PxRect {
    let (w, h) = (target.width() * 2 / 3, target.height() * 2 / 3);
    let left = target.left + (target.width() - w) / 2;
    let top = target.top + (target.height() - h) / 2;
    PxRect::new(left, top, left + w, top + h)
}

/// Counts zooms in bursts of [`ZOOM_BURST_WINDOW`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ZoomThrottle {
    burst_start: Option<Instant>,
    count: u8,
}

impl ZoomThrottle {
    /// Whether one more zoom is allowed at `now` (and counts it).
    pub fn allow(&mut self, now: Instant) -> bool {
        match self.burst_start {
            Some(start) if now.duration_since(start) < ZOOM_BURST_WINDOW => {
                if self.count >= MAX_ZOOMS_PER_BURST {
                    return false;
                }
                self.count += 1;
            }
            _ => {
                self.burst_start = Some(now);
                self.count = 1;
            }
        }
        true
    }
}

#[cfg(windows)]
pub use win::{install_event_hook, refresh_all, restore_all, set_enabled, uninstall_event_hook};

#[cfg(windows)]
mod win {
    use super::{
        dragged_away, fallback_frame, fills, is_zoom_sized, plan_corners, remap_zone, tile_frame,
        tile_gap, unsnapped_frame, Borders, CornerPlan, PxRect, WindowGeometry, ZoomThrottle,
        MOVE_TIMEOUT, PLACEMENT_TIMEOUT, ZOOM_GIVE_UP,
    };
    use parking_lot::Mutex;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::OnceLock;
    use std::time::Instant;
    use windows::core::{s, w, BOOL};
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_ROUND, DWM_WINDOW_CORNER_PREFERENCE,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetAncestor, GetClassNameW, GetCursorPos, GetWindow, GetWindowLongW,
        GetWindowPlacement, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow,
        IsWindowVisible, IsZoomed, SetWindowPlacement, SetWindowPos, CHILDID_SELF,
        EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, GA_ROOT,
        GWL_EXSTYLE, GWL_STYLE, GW_OWNER, OBJID_WINDOW, SHOW_WINDOW_CMD, SWP_ASYNCWINDOWPOS,
        SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE,
        WINDOWPLACEMENT, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WPF_ASYNCWINDOWPLACEMENT,
        WS_CHILD, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_THICKFRAME,
    };

    /// Shell windows that are not app windows (desktop, taskbars, Start/Search flyouts, Alt+Tab).
    const SHELL_CLASSES: &[&str] = &[
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "ControlCenterWindow",
        "Windows.UI.Core.CoreWindow",
        "XamlExplorerHostIslandWindow",
        "TopLevelWindowForOverflowXamlIsland",
        "NotifyIconOverflowWindow",
        "ForegroundStaging",
        "MultitaskingViewFrame",
    ];

    /// A window zoomed by this module.
    #[derive(Debug, Clone, Copy)]
    struct Zoom {
        /// Pre-zoom window rect, workspace coordinates (as `GetWindowPlacement` gives it).
        restore: PxRect,
        /// Visible frame it was given, and the work area it was computed from.
        target: PxRect,
        work_area: PxRect,
        /// Corrections left for a frame not yet on target (estimated borders) before a
        /// mismatch counts as the user moving it.
        settling: u8,
    }

    /// A snapped window tiled by this module (a normal window in its snap zone).
    #[derive(Debug, Clone, Copy)]
    struct Tile {
        /// Snap zone (no gap), the visible frame it was given, and the work area and gap
        /// (physical pixels) they come from.
        zone: PxRect,
        target: PxRect,
        work_area: PxRect,
        gap: i32,
        /// Pre-snap window rect, workspace coordinates: dragged away, it gets this size back.
        restore: PxRect,
        /// Corrections left for a frame not yet on target.
        settling: u8,
    }

    #[derive(Debug, Default, Clone, Copy)]
    struct Tracked {
        /// We asked DWM to round it; DWM refused (an elevated app): never retried.
        round: bool,
        round_refused: bool,
        /// Its invisible borders and its visible frame, last seen floating.
        borders: Option<Borders>,
        last_frame: Option<PxRect>,
        zoom: Option<Zoom>,
        tile: Option<Tile>,
        /// Being moved or resized by the user (`EVENT_SYSTEM_MOVESIZESTART`) since then: what
        /// happens to a tile, or to a window snapped mid-drag, is decided when the drag ends.
        moving_since: Option<Instant>,
        /// A placement was sent and the window was not seen floating since.
        placed_at: Option<Instant>,
        throttle: ZoomThrottle,
        /// It kept maximizing (or snapping) itself again: left alone until then.
        given_up_until: Option<Instant>,
    }

    impl Tracked {
        fn worth_keeping(&self) -> bool {
            self.round
                || self.round_refused
                || self.borders.is_some()
                || self.zoom.is_some()
                || self.tile.is_some()
                || self.moving_since.is_some()
        }

        fn moving(&self, now: Instant) -> bool {
            self.moving_since.is_some_and(|since| now - since < MOVE_TIMEOUT)
        }
    }

    static ENABLED: AtomicBool = AtomicBool::new(false);
    static TRACKED: Mutex<BTreeMap<isize, Tracked>> = Mutex::new(BTreeMap::new());
    static HOOK: AtomicIsize = AtomicIsize::new(0);
    static MOVE_START_HOOK: AtomicIsize = AtomicIsize::new(0);
    static MOVE_END_HOOK: AtomicIsize = AtomicIsize::new(0);

    /// Turns the rounding on (every window now) or off (everything undone).
    pub fn set_enabled(enabled: bool) {
        if enabled {
            ENABLED.store(true, Ordering::SeqCst);
            refresh_all();
        } else {
            restore_all();
        }
    }

    /// Brings every top-level window in line (new windows, windows shown again, a work area
    /// that changed, missed events).
    pub fn refresh_all() {
        if !ENABLED.load(Ordering::SeqCst) {
            return;
        }
        let mut tracked = TRACKED.lock();
        tracked.retain(|&h, _| unsafe { IsWindow(Some(hwnd_of(h))).as_bool() });
        for h in top_level_windows() {
            unsafe { sync_window(&mut tracked, hwnd_of(h)) };
        }
    }

    /// Turns the rounding off and undoes every change (option off, Dock stopping, panic):
    /// zoomed windows are maximized again, bottom of the Z order first, and are not zoomed
    /// back by their own maximize. Never blocks: a panic raised while the state is locked
    /// skips it.
    pub fn restore_all() {
        ENABLED.store(false, Ordering::SeqCst);
        let Some(mut tracked) = TRACKED.try_lock() else { return };
        let mut pending = std::mem::take(&mut *tracked);
        for h in top_level_windows().into_iter().rev() {
            if let Some(mut t) = pending.remove(&h) {
                unsafe { undo(hwnd_of(h), &mut t) };
            }
        }
    }

    /// Follows maximize/restore/snap/resize and the user's drags as they happen. Call on a
    /// thread with a message loop (the Dock's UI thread); [`uninstall_event_hook`] on the same
    /// thread.
    pub fn install_event_hook() {
        unsafe fn hook(
            slot: &AtomicIsize,
            event: u32,
            callback: unsafe extern "system" fn(HWINEVENTHOOK, u32, HWND, i32, i32, u32, u32),
        ) -> bool {
            if slot.load(Ordering::SeqCst) != 0 {
                return true;
            }
            let hook = unsafe {
                SetWinEventHook(
                    event,
                    event,
                    None,
                    Some(callback),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if hook.is_invalid() {
                return false;
            }
            slot.store(hook.0 as isize, Ordering::SeqCst);
            true
        }
        unsafe {
            if !hook(&HOOK, EVENT_OBJECT_LOCATIONCHANGE, on_location_change) {
                tracing::warn!("SetWinEventHook failed: window corners follow the 1 s poll only");
            }
            let start = hook(&MOVE_START_HOOK, EVENT_SYSTEM_MOVESIZESTART, on_move_size);
            let end = hook(&MOVE_END_HOOK, EVENT_SYSTEM_MOVESIZEEND, on_move_size);
            if !(start && end) {
                tracing::warn!("SetWinEventHook(move/size) failed: tiles dragged away keep their size");
            }
        }
    }

    pub fn uninstall_event_hook() {
        for slot in [&HOOK, &MOVE_START_HOOK, &MOVE_END_HOOK] {
            let raw = slot.swap(0, Ordering::SeqCst);
            if raw != 0 {
                unsafe {
                    let _ = UnhookWinEvent(HWINEVENTHOOK(raw as *mut std::ffi::c_void));
                }
            }
        }
    }

    /// The top-level window an event is about (also fired for the mouse cursor, carets and
    /// child windows), while the option is on.
    unsafe fn event_window(hwnd: HWND, id_object: i32, id_child: i32) -> Option<HWND> {
        if id_object != OBJID_WINDOW.0
            || id_child != CHILDID_SELF as i32
            || hwnd.0.is_null()
            || !ENABLED.load(Ordering::Relaxed)
            || unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd
        {
            return None;
        }
        Some(hwnd)
    }

    unsafe extern "system" fn on_location_change(
        _hook: HWINEVENTHOOK,
        _event: u32,
        hwnd: HWND,
        id_object: i32,
        id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        let Some(hwnd) = (unsafe { event_window(hwnd, id_object, id_child) }) else { return };
        // Never unwind into user32 (the panic hook has already undone everything).
        let _ = std::panic::catch_unwind(|| {
            if let Some(mut tracked) = TRACKED.try_lock() {
                unsafe { sync_window(&mut tracked, hwnd) };
            }
        });
    }

    unsafe extern "system" fn on_move_size(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        let Some(hwnd) = (unsafe { event_window(hwnd, id_object, id_child) }) else { return };
        let _ = std::panic::catch_unwind(|| {
            // Never blocks (the lock is not reentrant): a lost start or end only leaves the
            // drag undecided until MOVE_TIMEOUT.
            let Some(mut tracked) = TRACKED.try_lock() else { return };
            unsafe {
                if event == EVENT_SYSTEM_MOVESIZESTART {
                    tracked.entry(hwnd.0 as isize).or_default().moving_since = Some(Instant::now());
                } else {
                    drag_ended(&mut tracked, hwnd);
                }
            }
        });
    }

    fn hwnd_of(raw: isize) -> HWND {
        HWND(raw as *mut std::ffi::c_void)
    }

    /// Top-level windows, top of the Z order first.
    fn top_level_windows() -> Vec<isize> {
        let mut hwnds: Vec<isize> = Vec::with_capacity(256);
        unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
            unsafe { (*(lparam.0 as *mut Vec<isize>)).push(hwnd.0 as isize) };
            BOOL(1)
        }
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM((&mut hwnds as *mut Vec<isize>) as isize));
        }
        hwnds
    }

    unsafe fn sync_window(tracked: &mut BTreeMap<isize, Tracked>, hwnd: HWND) {
        unsafe {
            // Hidden, minimized or on another virtual desktop: nothing to see, nothing changes.
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_cloaked(hwnd) {
                return;
            }
            let key = hwnd.0 as isize;
            let mut t = tracked.get(&key).copied().unwrap_or_default();
            let geometry = if is_app_window(hwnd) { geometry(hwnd) } else { None };
            let now = Instant::now();
            // Several events per maximize or snap: one placement is enough.
            let waiting = t.placed_at.is_some_and(|at| now - at < PLACEMENT_TIMEOUT);
            let given_up = t.given_up_until.is_some_and(|until| now < until);
            match geometry.map(|g| (g, plan_corners(&g))) {
                None | Some((_, CornerPlan::Native)) => {
                    unround(hwnd, &mut t);
                    t.zoom = None;
                    t.tile = None;
                }
                Some((g, CornerPlan::Round)) => {
                    round(hwnd, &mut t);
                    follow_floating(hwnd, &mut t, &g, now);
                }
                Some((g, CornerPlan::Zoom { target })) => {
                    round(hwnd, &mut t);
                    t.tile = None;
                    if !waiting && !given_up {
                        if t.throttle.allow(now) {
                            zoom(hwnd, &mut t, &g, target);
                            t.placed_at = Some(now);
                        } else {
                            tracing::info!("window {key:#x} keeps maximizing itself: left maximized");
                            t.given_up_until = Some(now + ZOOM_GIVE_UP);
                            t.zoom = None;
                        }
                    }
                }
                // Snapped mid-drag: tiled once the drag ends (`drag_ended`), not under the
                // move loop's feet.
                Some((g, CornerPlan::Tile { zone })) => {
                    round(hwnd, &mut t);
                    if !waiting && !given_up && !t.moving(now) {
                        if t.throttle.allow(now) {
                            tile(hwnd, &mut t, &g, zone);
                            t.placed_at = Some(now);
                        } else {
                            tracing::info!("window {key:#x} keeps snapping itself: left snapped");
                            t.given_up_until = Some(now + ZOOM_GIVE_UP);
                            t.tile = None;
                        }
                    }
                }
            }
            if t.worth_keeping() {
                tracked.insert(key, t);
            } else {
                tracked.remove(&key);
            }
        }
    }

    /// The windows the Dock lists (and their maximizable cousins): not tool windows, not owned
    /// unless they ask for a taskbar button, not the Dock/island, not the shell.
    unsafe fn is_app_window(hwnd: HWND) -> bool {
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if style & WS_CHILD.0 != 0
                || ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_LAYERED.0 | WS_EX_NOACTIVATE.0) != 0
            {
                return false;
            }
            if let Ok(owner) = GetWindow(hwnd, GW_OWNER)
                && !owner.0.is_null()
                && ex_style & WS_EX_APPWINDOW.0 == 0
            {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == GetCurrentProcessId() {
                return false;
            }
            let mut class = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut class).max(0) as usize;
            let class = String::from_utf16_lossy(&class[..len]);
            !SHELL_CLASSES.contains(&class.as_str())
        }
    }

    unsafe fn is_cloaked(hwnd: HWND) -> bool {
        let mut cloaked = 0u32;
        unsafe {
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }
        cloaked != 0
    }

    fn px(r: RECT) -> PxRect {
        PxRect::new(r.left, r.top, r.right, r.bottom)
    }

    fn rect(r: PxRect) -> RECT {
        RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }

    unsafe fn frame_of(hwnd: HWND) -> Option<PxRect> {
        let mut frame = RECT::default();
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut frame as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
            .ok()?;
        }
        Some(px(frame))
    }

    unsafe fn geometry(hwnd: HWND) -> Option<WindowGeometry> {
        unsafe {
            let mut window = RECT::default();
            GetWindowRect(hwnd, &mut window).ok()?;
            let frame = frame_of(hwnd)?;
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return None;
            }
            Some(WindowGeometry {
                window: px(window),
                frame,
                monitor: px(info.rcMonitor),
                work_area: px(info.rcWork),
                maximized: IsZoomed(hwnd).as_bool(),
                arranged: is_arranged(hwnd),
            })
        }
    }

    /// `IsWindowArranged` (user32, Windows 11 / Server 2022 and later): looked up at run time
    /// so that an older Windows still starts the app (no snapped window is ever tiled there).
    fn is_arranged(hwnd: HWND) -> bool {
        type IsWindowArranged = unsafe extern "system" fn(HWND) -> BOOL;
        static FUNCTION: OnceLock<Option<IsWindowArranged>> = OnceLock::new();
        let function = FUNCTION.get_or_init(|| unsafe {
            let user32 = GetModuleHandleW(w!("user32.dll")).ok()?;
            let address = GetProcAddress(user32, s!("IsWindowArranged"))?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                IsWindowArranged,
            >(address))
        });
        function.is_some_and(|f| unsafe { f(hwnd) }.as_bool())
    }

    /// The gap between tiles in physical pixels, scaled like the work area (system DPI).
    fn tile_gap_px() -> i32 {
        let dpi = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
        (tile_gap() * dpi).round() as i32
    }

    unsafe fn placement(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        unsafe { GetWindowPlacement(hwnd, &mut wp).ok()? };
        Some(wp)
    }

    /// Asynchronous: a hung app never blocks the Dock. `false`: refused (an elevated app).
    unsafe fn place(hwnd: HWND, wp: &WINDOWPLACEMENT, show: SHOW_WINDOW_CMD, normal: PxRect) -> bool {
        let placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            flags: WPF_ASYNCWINDOWPLACEMENT,
            showCmd: show.0 as u32,
            ptMinPosition: wp.ptMinPosition,
            ptMaxPosition: wp.ptMaxPosition,
            rcNormalPosition: rect(normal),
        };
        match unsafe { SetWindowPlacement(hwnd, &placement) } {
            Ok(()) => true,
            Err(err) => {
                tracing::debug!("SetWindowPlacement({:#x}) failed: {err}", hwnd.0 as isize);
                false
            }
        }
    }

    /// Maximized (not by this module's undo): zoom it, or zoom it back.
    unsafe fn zoom(hwnd: HWND, t: &mut Tracked, g: &WindowGeometry, target: PxRect) {
        unsafe {
            let Some(wp) = placement(hwnd) else { return };
            let dpi = GetDpiForWindow(hwnd);
            let borders = t.borders.unwrap_or_else(|| {
                let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                Borders::estimate(style & WS_THICKFRAME.0 != 0, dpi)
            });
            let restore = px(wp.rcNormalPosition);
            let zoom_sized = |r: &PxRect| is_zoom_sized(&g.from_workspace(r), &target, &borders, dpi);
            // Filling the area right before this maximize (not dragged to the top edge, not
            // first seen maximized): the green button again, back to its previous size.
            let was_filling = t.last_frame.take().is_some_and(|f| fills(&f, &target, dpi));
            if was_filling {
                let back = t
                    .zoom
                    .map(|z| z.restore)
                    .filter(|r| !zoom_sized(r))
                    .or(Some(restore).filter(|r| !zoom_sized(r)))
                    .unwrap_or_else(|| g.to_workspace(&borders.around(&fallback_frame(&target))));
                let _ = place(hwnd, &wp, SW_SHOWNOACTIVATE, back);
                t.zoom = None;
            } else if place(hwnd, &wp, SW_SHOWNOACTIVATE, g.to_workspace(&borders.around(&target))) {
                t.zoom = Some(Zoom { restore, target, work_area: g.work_area, settling: 2 });
            } else {
                // Not ours to move (an elevated app): left maximized for a while.
                t.given_up_until = Some(Instant::now() + ZOOM_GIVE_UP);
            }
        }
    }

    /// Snapped (arranged, so squared by DWM): becomes a normal window in its zone, the gap
    /// taken off the edges it shares with other zones.
    unsafe fn tile(hwnd: HWND, t: &mut Tracked, g: &WindowGeometry, zone: PxRect) {
        unsafe {
            let Some(wp) = placement(hwnd) else { return };
            let dpi = GetDpiForWindow(hwnd);
            // Snapped windows keep their invisible borders (unlike maximized ones).
            let borders = Borders::between(&g.window, &g.frame);
            let gap = tile_gap_px();
            let target = tile_frame(&zone, &g.work_area, gap);
            // Windows restores a snapped window to its normal rect. A tile (or a zoomed window)
            // snapped again has its tile as normal rect: its own pre-snap size is still ours.
            let restore = px(wp.rcNormalPosition);
            let was = |frame: &PxRect| fills(&g.from_workspace(&restore), &borders.around(frame), dpi);
            let restore = match (t.tile, t.zoom) {
                (Some(prev), _) if was(&prev.target) => prev.restore,
                (_, Some(z)) if was(&z.target) => z.restore,
                _ => restore,
            };
            t.zoom = None;
            if place(hwnd, &wp, SW_SHOWNOACTIVATE, g.to_workspace(&borders.around(&target))) {
                t.tile = Some(Tile { zone, target, work_area: g.work_area, gap, restore, settling: 2 });
            } else {
                // Not ours to move (an elevated app): left snapped for a while.
                t.tile = None;
                t.given_up_until = Some(Instant::now() + ZOOM_GIVE_UP);
            }
        }
    }

    /// The user let go of a window they were moving or resizing. A tile dragged away by its
    /// title bar gets its pre-snap size back under the cursor, as Windows does for snapped
    /// windows (its move loop overwrites any size set during the drag). One dropped on another
    /// zone was already snapped there by Windows: it is tiled now.
    unsafe fn drag_ended(tracked: &mut BTreeMap<isize, Tracked>, hwnd: HWND) {
        unsafe {
            let key = hwnd.0 as isize;
            let Some(t) = tracked.get_mut(&key) else { return };
            t.moving_since = None;
            if let Some(tile) = t.tile
                && IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && let Some(g) = geometry(hwnd)
                && !g.maximized
                && !g.arranged
                && dragged_away(&tile.target, &g.frame)
            {
                let borders = Borders::between(&g.window, &g.frame);
                let restore = g.from_workspace(&tile.restore);
                let size = (
                    restore.width() - borders.left - borders.right,
                    restore.height() - borders.top - borders.bottom,
                );
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                let frame = unsnapped_frame(&g.frame, size, (cursor.x, cursor.y), &g.work_area);
                move_async(hwnd, borders.around(&frame));
                t.tile = None;
            }
            sync_window(tracked, hwnd);
        }
    }

    /// Floating: learns its borders; keeps a zoomed or tiled one on target (exact borders, work
    /// area changes) until the user moves or resizes it.
    unsafe fn follow_floating(hwnd: HWND, t: &mut Tracked, g: &WindowGeometry, now: Instant) {
        let borders = Borders::between(&g.window, &g.frame);
        t.borders = Some(borders);
        t.last_frame = Some(g.frame);
        t.placed_at = None;
        if let Some(tile) = t.tile
            && !t.moving(now)
        {
            t.tile = unsafe { follow_tile(hwnd, tile, g, &borders) };
        }
        let Some(mut z) = t.zoom else { return };
        if g.frame == z.target {
            z.settling = 0;
            if g.work_area != z.work_area {
                // The Dock or the top bar changed the work area: fill the new one (an app with a
                // maximum size keeps it, within the new area).
                z.target = if z.target == z.work_area {
                    g.work_area
                } else {
                    z.target.intersect(&g.work_area)
                };
                z.work_area = g.work_area;
                z.settling = 2;
                unsafe { move_async(hwnd, borders.around(&z.target)) };
            }
            t.zoom = Some(z);
        } else if z.settling > 0 {
            // Still on its way, or its borders were only estimated.
            z.settling -= 1;
            unsafe { move_async(hwnd, borders.around(&z.target)) };
            t.zoom = Some(z);
        } else {
            // Moved or resized by the user: an ordinary window now.
            t.zoom = None;
        }
    }

    /// A tile seen floating: kept in its zone (frame still settling, the work area or the gap
    /// changed), or an ordinary window once something else moved or resized it.
    unsafe fn follow_tile(
        hwnd: HWND,
        mut tile: Tile,
        g: &WindowGeometry,
        borders: &Borders,
    ) -> Option<Tile> {
        let gap = tile_gap_px();
        if g.frame == tile.target {
            tile.settling = 0;
            if g.work_area != tile.work_area || gap != tile.gap {
                tile.zone = remap_zone(&tile.zone, &tile.work_area, &g.work_area);
                tile.target = tile_frame(&tile.zone, &g.work_area, gap);
                tile.work_area = g.work_area;
                tile.gap = gap;
                tile.settling = 2;
                unsafe { move_async(hwnd, borders.around(&tile.target)) };
            }
            Some(tile)
        } else if tile.settling > 0 {
            tile.settling -= 1;
            unsafe { move_async(hwnd, borders.around(&tile.target)) };
            Some(tile)
        } else {
            None
        }
    }

    unsafe fn move_async(hwnd: HWND, window: PxRect) {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                window.left,
                window.top,
                window.width(),
                window.height(),
                SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            );
        }
    }

    unsafe fn corner_preference(hwnd: HWND, pref: DWM_WINDOW_CORNER_PREFERENCE) -> bool {
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
            .is_ok()
        }
    }

    unsafe fn round(hwnd: HWND, t: &mut Tracked) {
        if t.round || t.round_refused {
            return;
        }
        if unsafe { corner_preference(hwnd, DWMWCP_ROUND) } {
            t.round = true;
        } else {
            t.round_refused = true;
        }
    }

    unsafe fn unround(hwnd: HWND, t: &mut Tracked) {
        if t.round {
            unsafe {
                let _ = corner_preference(hwnd, DWMWCP_DEFAULT);
            }
            t.round = false;
        }
    }

    /// Back to what Windows would show: a still-zoomed window is maximized again (restoring to
    /// its pre-zoom size), corners back to DWM's default.
    unsafe fn undo(hwnd: HWND, t: &mut Tracked) {
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return;
            }
            if let Some(z) = t.zoom.take()
                && !IsZoomed(hwnd).as_bool()
                && frame_of(hwnd) == Some(z.target)
                && let Some(wp) = placement(hwnd)
            {
                let _ = place(hwnd, &wp, SW_SHOWMAXIMIZED, z.restore);
            }
            unround(hwnd, t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: PxRect = PxRect::new(0, 0, 1920, 1080);
    /// 8 px gap from every edge, the top bar (54 px) and the Dock.
    const WORK: PxRect = PxRect::new(8, 54, 1912, 990);
    const BORDERS: Borders = Borders { left: 7, top: 0, right: 7, bottom: 7 };

    fn maximized() -> WindowGeometry {
        WindowGeometry {
            window: PxRect::new(0, 46, 1920, 998),
            frame: WORK,
            monitor: MONITOR,
            work_area: WORK,
            maximized: true,
            arranged: false,
        }
    }

    /// A window snapped to `zone` (Windows keeps its normal borders).
    fn snapped(zone: PxRect) -> WindowGeometry {
        WindowGeometry {
            window: BORDERS.around(&zone),
            frame: zone,
            maximized: false,
            arranged: true,
            ..maximized()
        }
    }

    #[test]
    fn maximized_windows_are_zoomed_to_the_work_area() {
        assert_eq!(plan_corners(&maximized()), CornerPlan::Zoom { target: WORK });
        // Explorer reports its frame 8 px into the top gap, where Windows does not show it.
        let explorer = WindowGeometry { frame: PxRect::new(8, 46, 1912, 990), ..maximized() };
        assert_eq!(plan_corners(&explorer), CornerPlan::Zoom { target: WORK });
        // An app with a maximum size keeps it.
        let capped = WindowGeometry { frame: PxRect::new(8, 54, 1208, 854), ..maximized() };
        assert_eq!(
            plan_corners(&capped),
            CornerPlan::Zoom { target: PxRect::new(8, 54, 1208, 854) }
        );
    }

    #[test]
    fn floating_windows_are_left_to_dwm() {
        let g = WindowGeometry {
            window: PxRect::new(193, 200, 1107, 807),
            frame: PxRect::new(200, 200, 1100, 800),
            maximized: false,
            ..maximized()
        };
        assert_eq!(plan_corners(&g), CornerPlan::Round);
    }

    #[test]
    fn windows_covering_the_monitor_stay_as_they_are() {
        // Fullscreen video/game, or maximized on a monitor without Dock nor top bar.
        let g = WindowGeometry {
            window: PxRect::new(-8, -8, 1928, 1088),
            frame: MONITOR,
            work_area: MONITOR,
            ..maximized()
        };
        assert_eq!(plan_corners(&g), CornerPlan::Native);
        let fullscreen = WindowGeometry { window: MONITOR, maximized: false, ..g };
        assert_eq!(plan_corners(&fullscreen), CornerPlan::Native);
        let empty = WindowGeometry { frame: PxRect::new(10, 10, 10, 50), ..maximized() };
        assert_eq!(plan_corners(&empty), CornerPlan::Native);
    }

    #[test]
    fn placements_use_workspace_coordinates() {
        // Measured on Windows 11: a window at (200, 200) reports rcNormalPosition (192, 146).
        let g = maximized();
        assert_eq!(g.workspace_offset(), (8, 54));
        let screen = PxRect::new(200, 200, 1100, 800);
        assert_eq!(g.to_workspace(&screen), PxRect::new(192, 146, 1092, 746));
        assert_eq!(g.from_workspace(&g.to_workspace(&screen)), screen);
    }

    #[test]
    fn the_zoomed_window_rect_adds_the_invisible_borders() {
        // Measured: frame (8,54,3432,1353) needs window (1,54,3439,1360).
        let frame = PxRect::new(8, 54, 3432, 1353);
        assert_eq!(BORDERS.around(&frame), PxRect::new(1, 54, 3439, 1360));
        let window = PxRect::new(200, 200, 1100, 800);
        let frame = PxRect::new(207, 200, 1093, 793);
        assert_eq!(Borders::between(&window, &frame), BORDERS);
        assert_eq!(Borders::estimate(true, 96), BORDERS);
        assert_eq!(Borders::estimate(true, 144), Borders { left: 11, top: 0, right: 11, bottom: 11 });
        assert_eq!(Borders::estimate(false, 144), Borders::default());
    }

    #[test]
    fn maximizing_a_window_that_already_fills_the_area_zooms_it_back() {
        assert!(fills(&WORK, &WORK, 96));
        assert!(fills(&WORK.offset(0, 10), &WORK, 96));
        // Dragged to the top edge (Aero Snap): not filling any more.
        assert!(!fills(&WORK.offset(0, -54), &WORK, 96));
        let zoomed = BORDERS.around(&WORK);
        assert!(is_zoom_sized(&zoomed, &WORK, &BORDERS, 96));
        assert!(is_zoom_sized(&zoomed.offset(10, -6), &WORK, &BORDERS, 96));
        assert!(!is_zoom_sized(&PxRect::new(200, 200, 1100, 800), &WORK, &BORDERS, 96));
        // Tolerance scales with the DPI.
        assert!(!is_zoom_sized(&zoomed.offset(15, 0), &WORK, &BORDERS, 96));
        assert!(is_zoom_sized(&zoomed.offset(15, 0), &WORK, &BORDERS, 144));
    }

    #[test]
    fn the_fallback_size_is_two_thirds_centered() {
        let f = fallback_frame(&PxRect::new(0, 0, 1800, 900));
        assert_eq!(f, PxRect::new(300, 150, 1500, 750));
        let f = fallback_frame(&WORK);
        assert!(WORK.contains(&f));
        assert!(((f.left - WORK.left) - (WORK.right - f.right)).abs() <= 1);
    }

    #[test]
    fn an_app_maximizing_itself_again_and_again_is_left_alone() {
        let mut throttle = ZoomThrottle::default();
        let start = Instant::now();
        for i in 0..MAX_ZOOMS_PER_BURST {
            assert!(throttle.allow(start + Duration::from_millis(100 * i as u64)));
        }
        assert!(!throttle.allow(start + Duration::from_secs(2)));
        // A new burst later on is fine (the user maximizing now and then).
        assert!(throttle.allow(start + ZOOM_BURST_WINDOW + Duration::from_secs(1)));
    }

    #[test]
    fn snapped_windows_are_tiled_in_their_zone() {
        let left = PxRect::new(8, 54, 960, 990);
        assert_eq!(plan_corners(&snapped(left)), CornerPlan::Tile { zone: left });
        // A frame reported a pixel outside the work area is tiled inside it.
        let off = PxRect::new(7, 54, 960, 991);
        assert_eq!(plan_corners(&snapped(off)), CornerPlan::Tile { zone: left });
        // No reserved work area (a secondary monitor): left as Windows snaps it.
        let bare = WindowGeometry { work_area: MONITOR, ..snapped(PxRect::new(0, 0, 960, 1080)) };
        assert_eq!(plan_corners(&bare), CornerPlan::Native);
        // Tiny zones are not worth it; maximized wins over arranged.
        assert_eq!(plan_corners(&snapped(PxRect::new(8, 54, 150, 990))), CornerPlan::Native);
        let both = WindowGeometry { maximized: true, ..maximized() };
        assert_eq!(plan_corners(&WindowGeometry { arranged: true, ..both }), CornerPlan::Zoom { target: WORK });
    }

    #[test]
    fn tiles_are_a_gap_apart_and_keep_the_outer_edges() {
        // Measured on Windows 11 (3440x1440, gap 8): Win+Left gives the frame (8,54,1720,1338).
        let work = PxRect::new(8, 54, 3432, 1338);
        let left = tile_frame(&PxRect::new(8, 54, 1720, 1338), &work, 8);
        let right = tile_frame(&PxRect::new(1720, 54, 3432, 1338), &work, 8);
        assert_eq!(left, PxRect::new(8, 54, 1716, 1338));
        assert_eq!(right, PxRect::new(1724, 54, 3432, 1338));
        assert_eq!(right.left - left.right, 8);
        // Quarters: the same gap across and down.
        let tl = tile_frame(&PxRect::new(8, 54, 960, 522), &WORK, 8);
        let bl = tile_frame(&PxRect::new(8, 522, 960, 990), &WORK, 8);
        let tr = tile_frame(&PxRect::new(960, 54, 1912, 522), &WORK, 8);
        assert_eq!(tl, PxRect::new(8, 54, 956, 518));
        assert_eq!(bl.top - tl.bottom, 8);
        assert_eq!(tr.left - tl.right, 8);
        assert_eq!(bl, PxRect::new(8, 526, 956, 990));
        // A middle third loses half the gap on both sides.
        let mid = tile_frame(&PxRect::new(642, 54, 1278, 990), &WORK, 8);
        assert_eq!(mid, PxRect::new(646, 54, 1274, 990));
        // An odd gap still adds up; no gap leaves the zone as it is.
        let (l, r) = (tile_frame(&left_half(), &WORK, 7), tile_frame(&right_half(), &WORK, 7));
        assert_eq!(r.left - l.right, 7);
        assert_eq!(tile_frame(&left_half(), &WORK, 0), left_half());
        // Edges a pixel off the work area snap onto it.
        assert_eq!(tile_frame(&PxRect::new(7, 55, 960, 991), &WORK, 8), PxRect::new(8, 54, 956, 990));
    }

    fn left_half() -> PxRect {
        PxRect::new(8, 54, 960, 990)
    }

    fn right_half() -> PxRect {
        PxRect::new(960, 54, 1912, 990)
    }

    #[test]
    fn tiles_follow_a_new_work_area() {
        // Dock auto-hidden: the bottom edge follows, the shared edge stays.
        let tall = PxRect::new(8, 54, 1912, 1072);
        assert_eq!(remap_zone(&left_half(), &WORK, &tall), PxRect::new(8, 54, 960, 1072));
        // A bigger gap: both neighbors still meet at the same line.
        let gap12 = PxRect::new(12, 62, 1908, 986);
        let (l, r) = (remap_zone(&left_half(), &WORK, &gap12), remap_zone(&right_half(), &WORK, &gap12));
        assert_eq!(l.right, r.left);
        assert_eq!((l.left, l.top, l.bottom, r.right), (12, 62, 986, 1908));
        assert_eq!(remap_zone(&left_half(), &WORK, &WORK), left_half());
    }

    #[test]
    fn a_tile_dragged_away_gets_its_size_back_under_the_cursor() {
        let tile = PxRect::new(8, 54, 956, 990);
        assert!(dragged_away(&tile, &tile.offset(300, 120)));
        assert!(!dragged_away(&tile, &tile));
        assert!(!dragged_away(&tile, &PxRect::new(8, 54, 900, 990)));
        // Grabbed 300 px into the title bar (of 948): the same spot of a 886 px frame.
        let dropped = tile.offset(400, 150);
        let f = unsnapped_frame(&dropped, (886, 593), (708, 216), &WORK);
        assert_eq!((f.width(), f.height(), f.top), (886, 593, dropped.top));
        assert_eq!(f.left, 708 - (300.0 / 948.0 * 886.0_f64).round() as i32);
        assert!((f.left..f.right).contains(&708));
        // Kept on the work area; centered when the cursor is not over the frame.
        let f = unsnapped_frame(&PxRect::new(1500, 100, 2448, 1036), (886, 593), (1900, 112), &WORK);
        assert_eq!(f.right, WORK.right);
        let f = unsnapped_frame(&dropped, (400, 300), (5, 5), &WORK);
        assert_eq!(f.left, dropped.left + (dropped.width() - 400) / 2);
    }

    #[test]
    fn the_tile_gap_is_never_negative() {
        set_tile_gap(10.0);
        assert_eq!(tile_gap(), 10.0);
        set_tile_gap(-3.0);
        assert_eq!(tile_gap(), 0.0);
        set_tile_gap(f32::NAN);
        assert_eq!(tile_gap(), 0.0);
        set_tile_gap(8.0);
    }

    #[test]
    fn rect_helpers() {
        let a = PxRect::new(0, 0, 100, 50);
        assert_eq!(a.intersect(&PxRect::new(50, -10, 200, 20)), PxRect::new(50, 0, 100, 20));
        assert_eq!(a.offset(5, -5), PxRect::new(5, -5, 105, 45));
        assert!(PxRect::new(10, 10, 10, 20).is_empty());
        assert!(a.contains(&a));
        assert!(a.near(&PxRect::new(2, -2, 98, 52), 2));
        assert!(!a.near(&PxRect::new(3, 0, 100, 50), 2));
    }
}
