//! The Windows 11 flyouts the status icons open (Quick Settings, the hidden tray icons and the
//! Notification Center), placed under the icons in the top bar like macOS menus.
//!
//! Windows places Quick Settings and the tray overflow above its own taskbar, at the bottom
//! right, even while the Dock hides it. Measured on Windows 11 build 26300:
//!
//! - Quick Settings is `ControlCenterWindow` (ShellHost.exe): a transparent window from the top
//!   of the monitor to the bottom of the work area, with its panel at the bottom. The panel
//!   grows upwards (Wi-Fi list, sound output). Resizing the window only clips the panel, but
//!   moving it moves the panel, and the transparent part lets clicks through to the Dock. So
//!   the window is moved up (partly above the screen) until the panel sits under the icons,
//!   and UI Automation (`ControlCenterRegion`, `MediaTransportControls`) says where the panel
//!   is while it stays open, so it grows downwards instead.
//! - The tray overflow is `TopLevelWindowForOverflowXamlIsland` (explorer.exe), sized to its
//!   panel plus a 13 px shadow. The hidden taskbar's "^" button cannot be clicked, but Win+B
//!   gives it the keyboard focus and UI Automation can invoke it (`SystemTrayIcon`).
//! - The Notification Center (`Windows.UI.Core.CoreWindow` of ShellExperienceHost.exe) already
//!   fills the right side of the work area, from the top bar down: it is only watched, for the
//!   second click that closes it.
//!
//! To avoid a visible flash at the bottom of the screen before the flyout moves to the top:
//! 1. Existing hidden/cloaked flyout windows are pre-positioned to the top target before the
//!    shortcut is sent.
//! 2. `EVENT_OBJECT_CREATE`, `EVENT_OBJECT_SHOW`, `EVENT_OBJECT_UNCLOAKED`, and (while opening
//!    or open) `EVENT_OBJECT_LOCATIONCHANGE` immediately move the window using pure arithmetic
//!    from cached per-flyout offsets with synchronous `SetWindowPos` — zero UI Automation calls
//!    on the event hot path and no 100 ms settle blind period if the shell snaps it back.
//! 3. UI Automation is pre-initialized on the worker thread and runs only on timer ticks after
//!    the window is already at the top, using a single-IPC `FindAll` condition and validating
//!    panel bounds so uninitialized or mid-animation rects never pull the flyout off-target.
//!
//! Everything runs on its own thread so a busy shell never blocks the Dock.

use crate::types::{StatusFlyout, StatusFlyoutAnchor};
use crate::window_corners::PxRect;
use std::time::{Duration, Instant};

/// The flyouts start this far below the work area (Windows' own gap for the Notification
/// Center), logical px.
const TOP_MARGIN: f32 = 8.0;
/// Quick Settings panel inside its window, measured at 100%: 12 px from the window's right
/// and bottom edges, 335 px tall (main page without media). Only the first guess: UI
/// Automation gives the real position right after and caches it per page kind.
const QUICK_SETTINGS_INSET: f32 = 12.0;
const QUICK_SETTINGS_HEIGHT: f32 = 335.0;
/// Shadow around the tray overflow panel, logical px.
const TRAY_OVERFLOW_INSET: f32 = 13.0;
/// Sanity bounds (logical px) for a settled Quick Settings panel inside `ControlCenterWindow`.
const QS_MIN_PANEL_WIDTH: f32 = 200.0;
const QS_MAX_PANEL_WIDTH: f32 = 640.0;
const QS_MIN_PANEL_HEIGHT: f32 = 150.0;
const QS_MAX_EDGE_INSET: f32 = 64.0;
/// Maximum moves allowed within one burst window so a clamped or fighting window never spins.
const MAX_MOVES_PER_BURST: u8 = 24;
const MOVE_BURST_WINDOW: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Surface {
    QuickSettings,
    TrayOverflow,
    Notifications,
}

impl Surface {
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuickSettingsKind {
    Main,
    NetworkList,
}

impl QuickSettingsKind {
    fn index(self) -> usize {
        self as usize
    }
}

fn surface_of(flyout: StatusFlyout) -> Surface {
    match flyout {
        StatusFlyout::QuickSettings | StatusFlyout::NetworkList => Surface::QuickSettings,
        StatusFlyout::TrayOverflow => Surface::TrayOverflow,
        StatusFlyout::Notifications => Surface::Notifications,
    }
}

fn quick_settings_kind(flyout: StatusFlyout) -> QuickSettingsKind {
    match flyout {
        StatusFlyout::NetworkList => QuickSettingsKind::NetworkList,
        _ => QuickSettingsKind::Main,
    }
}

fn scale_px(v: f32, scale: f32) -> i32 {
    (v * scale.max(0.5)).round() as i32
}

/// Cached `(panel.top - window.bottom, panel.right - window.right)` physical offsets per Quick
/// Settings page kind (`Main` vs `NetworkList`), invalidated automatically on DPI change.
#[derive(Debug, Default, Clone, Copy)]
struct QuickSettingsOffsets {
    scale_bits: u32,
    entries: [Option<(i32, i32)>; 2],
}

impl QuickSettingsOffsets {
    fn get_or_default(&self, kind: QuickSettingsKind, scale: f32) -> (i32, i32) {
        let scale = scale.max(0.5);
        if self.scale_bits == scale.to_bits() {
            if let Some(off) = self.entries[kind.index()] {
                return off;
            }
            if let Some(off) = self.entries[QuickSettingsKind::Main.index()] {
                return off;
            }
        }
        (
            -scale_px(QUICK_SETTINGS_INSET + QUICK_SETTINGS_HEIGHT, scale),
            -scale_px(QUICK_SETTINGS_INSET, scale),
        )
    }

    fn set(&mut self, kind: QuickSettingsKind, scale: f32, offset: (i32, i32)) {
        let bits = scale.max(0.5).to_bits();
        if self.scale_bits != bits {
            self.scale_bits = bits;
            self.entries = [None; 2];
        }
        self.entries[kind.index()] = Some(offset);
    }
}

/// Validates a UI Automation Quick Settings panel rect against its host `ControlCenterWindow`.
/// Rejects full-window placeholders, mid-slide clipped slivers, and out-of-window stale rects.
fn validate_quick_settings_panel(window: PxRect, panel: PxRect, scale: f32) -> bool {
    if window.is_empty() || panel.is_empty() {
        return false;
    }
    if panel.left < window.left - 2
        || panel.right > window.right + 2
        || panel.top < window.top - 2
        || panel.bottom > window.bottom + 2
    {
        return false;
    }
    let width = panel.width();
    let height = panel.height();
    let min_w = scale_px(QS_MIN_PANEL_WIDTH, scale);
    let max_w = scale_px(QS_MAX_PANEL_WIDTH, scale);
    let min_h = scale_px(QS_MIN_PANEL_HEIGHT, scale);
    let max_inset = scale_px(QS_MAX_EDGE_INSET, scale);
    let bottom_inset = window.bottom - panel.bottom;
    let right_inset = window.right - panel.right;
    width >= min_w
        && width <= max_w
        && height >= min_h
        && (-2..=max_inset).contains(&bottom_inset)
        && (-2..=max_inset).contains(&right_inset)
}

/// Computes the target top-left `(x, y)` for `ControlCenterWindow` so its panel sits under
/// `anchor` at `monitor_work_top.max(anchor.icons_bottom) + TOP_MARGIN`.
fn quick_settings_target(
    window: PxRect,
    anchor: StatusFlyoutAnchor,
    monitor_work_top: i32,
    panel: Option<PxRect>,
    cached_offset: (i32, i32),
) -> Option<(i32, i32)> {
    if window.is_empty() {
        return None;
    }
    let target_top = monitor_work_top.max(anchor.icons_bottom) + scale_px(TOP_MARGIN, anchor.scale);
    let (top, right) = match panel {
        Some(panel) => (panel.top, panel.right),
        None => (window.bottom + cached_offset.0, window.right + cached_offset.1),
    };
    let dx = anchor.icons_right - right;
    let dy = target_top - top;
    Some((window.left + dx, window.top + dy))
}

/// Computes the target top-left `(x, y)` for `TopLevelWindowForOverflowXamlIsland`.
fn tray_overflow_target(
    window: PxRect,
    anchor: StatusFlyoutAnchor,
    monitor_left: i32,
    monitor_work_top: i32,
) -> Option<(i32, i32)> {
    if window.is_empty() {
        return None;
    }
    let inset = scale_px(TRAY_OVERFLOW_INSET, anchor.scale);
    let margin = scale_px(TOP_MARGIN, anchor.scale);
    let target_top = monitor_work_top.max(anchor.icons_bottom) + margin;
    let width = (window.width() - 2 * inset).max(0);
    let target_left = (anchor.tray_center_x - width / 2)
        .min(anchor.icons_right - width)
        .max(monitor_left + margin);
    Some((target_left - inset, target_top - inset))
}

/// A window this close to where it was asked to go was clamped by the OS (physical px);
/// farther away, the shell put it back and the move is tried again.
const CLAMP_TOLERANCE_PX: i32 = 16;
/// Pause before repeating a move the shell undid before it could be read back.
const REJECTED_RETRY: Duration = Duration::from_millis(30);

/// Guards synchronous `SetWindowPos` against ping-ponging when the OS clamps a requested target
/// by a few pixels, while still snapping back immediately if the shell moves the window away.
#[derive(Debug, Default, Clone, Copy)]
struct MoveGuard {
    /// `(requested, actual_after_move)` if the OS clamped the last move to a nearby coordinate.
    clamped: Option<((i32, i32), (i32, i32))>,
    /// `(requested, actual, when)` if the window was nowhere near the target after the move.
    rejected: Option<((i32, i32), (i32, i32), Instant)>,
    burst_start: Option<Instant>,
    burst_count: u8,
}

impl MoveGuard {
    fn reset(&mut self) {
        self.clamped = None;
        self.rejected = None;
    }

    fn should_move(&mut self, current: (i32, i32), requested: (i32, i32), now: Instant) -> bool {
        if current == requested {
            self.reset();
            return false;
        }
        if let Some((prev_req, actual)) = self.clamped
            && prev_req == requested
            && current == actual
        {
            return false;
        }
        if let Some((prev_req, actual, at)) = self.rejected
            && prev_req == requested
            && current == actual
            && now.saturating_duration_since(at) < REJECTED_RETRY
        {
            return false;
        }
        match self.burst_start {
            Some(start) if now.saturating_duration_since(start) < MOVE_BURST_WINDOW => {
                if self.burst_count >= MAX_MOVES_PER_BURST {
                    return false;
                }
                self.burst_count += 1;
            }
            _ => {
                self.burst_start = Some(now);
                self.burst_count = 1;
            }
        }
        true
    }

    fn record_outcome(&mut self, requested: (i32, i32), actual: (i32, i32), now: Instant) {
        self.reset();
        if actual == requested {
            return;
        }
        let near = (actual.0 - requested.0).abs() <= CLAMP_TOLERANCE_PX
            && (actual.1 - requested.1).abs() <= CLAMP_TOLERANCE_PX;
        if near {
            self.clamped = Some((requested, actual));
        } else {
            self.rejected = Some((requested, actual, now));
        }
    }
}

/// UI Automation may not see the Quick Settings panel right away: searches allowed in a row
/// without finding any part of it.
const MAX_PART_MISSES: u32 = 60;
/// Re-checks for a media card appearing next to an already known panel.
const MAX_PART_REFRESHES: u32 = 60;
/// Cadence of those re-checks.
const PART_REFRESH_INTERVAL: Duration = Duration::from_millis(300);

/// When to search the Quick Settings window for its parts (panel and media card). Finding the
/// panel and looking for a media card have separate budgets: usually there is no media card, and
/// that search must not use up the one that finds a replaced panel again.
#[derive(Debug, Default, Clone, Copy)]
struct PartSearch {
    misses: u32,
    refreshes: u32,
    last: Option<Instant>,
}

impl PartSearch {
    /// Whether to search now, with `known` of the `wanted` parts already found.
    fn should_search(&mut self, known: usize, wanted: usize, now: Instant) -> bool {
        let search = if known == 0 {
            self.misses < MAX_PART_MISSES
        } else {
            known < wanted
                && self.refreshes < MAX_PART_REFRESHES
                && self
                    .last
                    .is_none_or(|prev| now.saturating_duration_since(prev) >= PART_REFRESH_INTERVAL)
        };
        if search {
            self.last = Some(now);
            if known == 0 {
                self.misses += 1;
            } else {
                self.refreshes += 1;
            }
        }
        search
    }

    fn found(&mut self) {
        self.misses = 0;
    }

    /// The known parts are gone (Quick Settings switched pages): start over.
    fn parts_lost(&mut self) {
        *self = Self::default();
    }
}

#[cfg(windows)]
pub use win::{open, set_anchor};

#[cfg(windows)]
mod win {
    use super::{
        quick_settings_kind, quick_settings_target, surface_of, tray_overflow_target,
        validate_quick_settings_panel, MoveGuard, PartSearch, QuickSettingsKind,
        QuickSettingsOffsets, Surface,
    };
    use crate::types::{StatusFlyout, StatusFlyoutAnchor};
    use crate::window_corners::PxRect;
    use parking_lot::Mutex;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{
        GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
        IUIAutomationInvokePattern, SetWinEventHook, TreeScope_Subtree, UnhookWinEvent,
        HWINEVENTHOOK, UIA_AutomationIdPropertyId, UIA_InvokePatternId,
    };
    use windows::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_B, VK_ESCAPE, VK_LWIN, VK_N};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, FindWindowW, GetClassNameW, GetForegroundWindow, GetMessageW,
        GetWindowRect, GetWindowThreadProcessId, IsHungAppWindow, IsWindow, IsWindowVisible,
        KillTimer, PeekMessageW, PostThreadMessageW, SetForegroundWindow, SetTimer, SetWindowPos,
        TranslateMessage, CHILDID_SELF, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_CREATE,
        EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW,
        EVENT_OBJECT_UNCLOAKED, MSG, OBJID_WINDOW, PM_NOREMOVE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
        SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNORMAL, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
        WM_APP, WM_TIMER, WM_USER,
    };

    const QUICK_SETTINGS_CLASS: &str = "ControlCenterWindow";
    const TRAY_OVERFLOW_CLASS: &str = "TopLevelWindowForOverflowXamlIsland";
    const CORE_WINDOW_CLASS: &str = "Windows.UI.Core.CoreWindow";
    const TASKBAR_CLASS: &str = "Shell_TrayWnd";
    /// UI Automation ids of the Quick Settings panel and of the media card above it.
    const QUICK_SETTINGS_PARTS: [&str; 2] = ["ControlCenterRegion", "MediaTransportControls"];
    /// UI Automation id of the native taskbar's "^" (show hidden icons) button.
    const TRAY_CHEVRON_ID: &str = "SystemTrayIcon";

    const WM_APP_WAKE: u32 = WM_APP + 0x31;
    /// While a flyout is open or opening, timer ticks run at this cadence.
    const TRACK_EVERY_MS: u32 = 10;
    /// Cadence for UI Automation panel height refinement while settling / after settling.
    const UIA_SETTLE_INTERVAL: Duration = Duration::from_millis(20);
    const UIA_STEADY_INTERVAL: Duration = Duration::from_millis(40);
    /// Window during which UIA measurements update the cached initial offset for this page kind.
    const OFFSET_CACHE_WINDOW: Duration = Duration::from_millis(600);
    /// How long to keep the `LOCATIONCHANGE` hook active while waiting for a clicked flyout to appear.
    const OPENING_WAIT: Duration = Duration::from_millis(1_500);
    /// Grace window for a flyout tracked on CREATE/LOCATIONCHANGE before it is uncloaked/shown.
    const PRE_SHOW_GRACE: Duration = Duration::from_millis(500);
    /// A second click on an open flyout closes it after this long, unless the click itself
    /// already closed it (light dismiss).
    const TOGGLE_DELAY: Duration = Duration::from_millis(120);
    /// A click right after its flyout closed was the one that closed it: it does not reopen it.
    const DISMISS_GRACE: Duration = Duration::from_millis(350);
    /// How long Win+B may take to focus the hidden taskbar's "^".
    const TRAY_FOCUS_WAIT: Duration = Duration::from_millis(500);

    enum Command {
        Anchor(Option<StatusFlyoutAnchor>),
        Open(StatusFlyout),
    }

    struct Worker {
        thread_id: u32,
    }

    static WORKER: OnceLock<Option<Worker>> = OnceLock::new();
    static COMMANDS: Mutex<VecDeque<Command>> = Mutex::new(VecDeque::new());
    static LAST_ANCHOR: Mutex<Option<StatusFlyoutAnchor>> = Mutex::new(None);

    /// Where the status icons are (`None`: Windows places its flyouts itself). Cheap when the
    /// anchor did not change.
    pub fn set_anchor(anchor: Option<StatusFlyoutAnchor>) {
        {
            let mut last = LAST_ANCHOR.lock();
            if *last == anchor {
                return;
            }
            *last = anchor;
        }
        if anchor.is_none() && WORKER.get().is_none() {
            return;
        }
        send(Command::Anchor(anchor));
    }

    /// Opens the flyout of a status icon, or closes it when it is open.
    pub fn open(flyout: StatusFlyout) {
        if !send(Command::Open(flyout)) {
            // No worker thread: the shortcut alone (Windows places the flyout).
            launch_without_worker(flyout);
        }
    }

    fn send(command: Command) -> bool {
        let Some(worker) = WORKER.get_or_init(start_worker) else {
            return false;
        };
        COMMANDS.lock().push_back(command);
        unsafe { PostThreadMessageW(worker.thread_id, WM_APP_WAKE, WPARAM(0), LPARAM(0)).is_ok() }
    }

    fn start_worker() -> Option<Worker> {
        let (tx, rx) = std::sync::mpsc::sync_channel::<u32>(1);
        let spawned = std::thread::Builder::new()
            .name("dock-flyouts".into())
            .spawn(move || run(tx));
        if let Err(err) = spawned {
            tracing::warn!("could not start the status flyouts thread: {err}");
            return None;
        }
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(thread_id) => Some(Worker { thread_id }),
            Err(_) => {
                tracing::warn!("the status flyouts thread did not start");
                None
            }
        }
    }

    fn launch_without_worker(flyout: StatusFlyout) {
        match flyout {
            StatusFlyout::QuickSettings | StatusFlyout::NetworkList => {
                crate::win11::send_chord(&[VK_LWIN, VK_A])
            }
            StatusFlyout::Notifications => crate::win11::send_chord(&[VK_LWIN, VK_N]),
            StatusFlyout::TrayOverflow => crate::win11::send_chord(&[VK_LWIN, VK_B]),
        }
    }

    // ----------------------------------------------------------------------------------------
    // Worker thread
    // ----------------------------------------------------------------------------------------

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State::default());
        /// WinEvents received while the state was busy (the hook can fire re-entrantly).
        static EVENTS: RefCell<Vec<(u32, isize)>> = const { RefCell::new(Vec::new()) };
    }

    fn run(ready: std::sync::mpsc::SyncSender<u32>) {
        let mut msg = MSG::default();
        unsafe {
            // Physical pixels everywhere (UI Automation rects, SetWindowPos).
            let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            // Creates the message queue before anyone posts to it.
            let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
        }
        let _ = ready.send(unsafe { GetCurrentThreadId() });
        loop {
            let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if got.0 <= 0 {
                break;
            }
            if msg.hwnd.0.is_null() && msg.message == WM_APP_WAKE {
                with_state(State::drain_commands);
            } else if msg.hwnd.0.is_null() && msg.message == WM_TIMER {
                with_state(State::tick);
            } else {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }

    /// Runs `f` on the thread's state, then the WinEvents that arrived meanwhile. Never panics
    /// out (a panic here would only stop the flyouts from being placed).
    fn with_state(f: fn(&mut State)) {
        let _ = std::panic::catch_unwind(|| {
            STATE.with(|cell| {
                let Ok(mut state) = cell.try_borrow_mut() else {
                    return; // re-entered: the outer call drains the events
                };
                f(&mut state);
                loop {
                    let events = EVENTS.with(|q| std::mem::take(&mut *q.borrow_mut()));
                    if events.is_empty() {
                        break;
                    }
                    for (event, hwnd) in events {
                        state.on_event(event, hwnd);
                    }
                }
            });
        });
    }

    unsafe extern "system" fn on_win_event(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 || hwnd.0.is_null() {
            return;
        }
        let _ = std::panic::catch_unwind(|| {
            EVENTS.with(|q| q.borrow_mut().push((event, hwnd.0 as isize)));
        });
        with_state(|_| {});
    }

    struct Tracked {
        surface: Surface,
        hwnd: isize,
        qs_kind: QuickSettingsKind,
        created_at: Instant,
        /// True once the window has been seen visible and uncloaked.
        seen_uncloaked: bool,
        /// Quick Settings panel parts (UI Automation), once found.
        parts: Vec<IUIAutomationElement>,
        part_search: PartSearch,
        last_uia_check: Option<Instant>,
        /// Cached offset for this open session (from UIA once measured, else initial guess).
        active_offset: Option<(i32, i32)>,
        move_guard: MoveGuard,
    }

    struct Opening {
        surface: Surface,
        qs_kind: QuickSettingsKind,
        deadline: Instant,
    }

    struct TrayOpening {
        deadline: Instant,
        previous_foreground: isize,
    }

    #[derive(Default)]
    struct State {
        anchor: Option<StatusFlyoutAnchor>,
        show_hook: Option<HWINEVENTHOOK>,
        cloak_hook: Option<HWINEVENTHOOK>,
        location_hook: Option<HWINEVENTHOOK>,
        uia: Option<IUIAutomation>,
        qs_condition: Option<IUIAutomationCondition>,
        uia_failed: bool,
        tracked: Vec<Tracked>,
        /// Last known HWND per surface (`QuickSettings`, `TrayOverflow`) for O(1) event matching.
        known_hwnd: [Option<isize>; 3],
        /// The Notification Center window while it is open.
        notifications: Option<isize>,
        hidden_at: [Option<Instant>; 3],
        /// Set when a status icon is clicked, until the flyout appears or times out.
        opening: Option<Opening>,
        /// A second click: close this flyout at that time if it is still open.
        toggle: Option<(Surface, Instant)>,
        tray_opening: Option<TrayOpening>,
        /// Quick Settings panel relative to its window, remembered per page kind and DPI scale.
        qs_offsets: QuickSettingsOffsets,
        timer: usize,
    }

    impl State {
        fn drain_commands(&mut self) {
            loop {
                let Some(command) = COMMANDS.lock().pop_front() else {
                    break;
                };
                match command {
                    Command::Anchor(anchor) => self.set_anchor(anchor),
                    Command::Open(flyout) => self.open(flyout),
                }
            }
        }

        fn set_anchor(&mut self, anchor: Option<StatusFlyoutAnchor>) {
            self.anchor = anchor;
            if anchor.is_some() {
                if self.show_hook.is_none() {
                    let hook = unsafe {
                        SetWinEventHook(
                            EVENT_OBJECT_CREATE,
                            EVENT_OBJECT_HIDE,
                            None,
                            Some(on_win_event),
                            0,
                            0,
                            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                        )
                    };
                    if hook.is_invalid() {
                        tracing::warn!(
                            "SetWinEventHook(show) failed: the status flyouts open where Windows puts them"
                        );
                    } else {
                        self.show_hook = Some(hook);
                    }
                }
                if self.cloak_hook.is_none() {
                    let hook = unsafe {
                        SetWinEventHook(
                            EVENT_OBJECT_CLOAKED,
                            EVENT_OBJECT_UNCLOAKED,
                            None,
                            Some(on_win_event),
                            0,
                            0,
                            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                        )
                    };
                    if !hook.is_invalid() {
                        self.cloak_hook = Some(hook);
                    }
                }
                // Warm up UI Automation off the click hot path so the first open never stalls on COM.
                let _ = self.uia();
                // Already open (e.g. the Dock restarted): placed now.
                for (class, surface) in [
                    (QUICK_SETTINGS_CLASS, Surface::QuickSettings),
                    (TRAY_OVERFLOW_CLASS, Surface::TrayOverflow),
                ] {
                    if let Some(hwnd) = find_existing(class) {
                        self.known_hwnd[surface.index()] = Some(hwnd.0 as isize);
                        if is_window_open(hwnd) {
                            self.track_and_place_fast(surface, hwnd.0 as isize, true);
                        }
                    }
                }
            } else {
                for slot in [&mut self.show_hook, &mut self.cloak_hook, &mut self.location_hook] {
                    if let Some(hook) = slot.take() {
                        unsafe {
                            let _ = UnhookWinEvent(hook);
                        }
                    }
                }
                self.tracked.clear();
                self.known_hwnd = [None; 3];
                self.notifications = None;
                self.opening = None;
                self.tray_opening = None;
                self.toggle = None;
            }
            // Moved icons (clock width, Ajustes): open flyouts follow them.
            for t in &mut self.tracked {
                t.move_guard.reset();
            }
            self.sync_location_hook();
            self.tick();
        }

        fn sync_location_hook(&mut self) {
            let need = self.anchor.is_some()
                && (!self.tracked.is_empty() || self.opening.is_some() || self.tray_opening.is_some());
            if need && self.location_hook.is_none() {
                let hook = unsafe {
                    SetWinEventHook(
                        EVENT_OBJECT_LOCATIONCHANGE,
                        EVENT_OBJECT_LOCATIONCHANGE,
                        None,
                        Some(on_win_event),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                };
                if !hook.is_invalid() {
                    self.location_hook = Some(hook);
                }
            } else if !need
                && let Some(hook) = self.location_hook.take()
            {
                unsafe {
                    let _ = UnhookWinEvent(hook);
                }
            }
        }

        fn identify_surface(&self, raw: isize, hwnd: HWND) -> Option<Surface> {
            if let Some(t) = self.tracked.iter().find(|t| t.hwnd == raw) {
                return Some(t.surface);
            }
            if self.known_hwnd[Surface::QuickSettings.index()] == Some(raw) {
                return Some(Surface::QuickSettings);
            }
            if self.known_hwnd[Surface::TrayOverflow.index()] == Some(raw) {
                return Some(Surface::TrayOverflow);
            }
            let class = class_name(hwnd);
            if class == QUICK_SETTINGS_CLASS {
                Some(Surface::QuickSettings)
            } else if class == TRAY_OVERFLOW_CLASS {
                Some(Surface::TrayOverflow)
            } else if class == CORE_WINDOW_CLASS && is_notification_center(hwnd) {
                Some(Surface::Notifications)
            } else {
                None
            }
        }

        fn on_event(&mut self, event: u32, raw: isize) {
            let hwnd = HWND(raw as *mut _);
            match event {
                EVENT_OBJECT_LOCATIONCHANGE => {
                    if self.anchor.is_none() {
                        return;
                    }
                    // Fast path: already tracked.
                    if let Some(idx) = self.tracked.iter().position(|t| t.hwnd == raw) {
                        self.place_fast_at(idx);
                        return;
                    }
                    // Opening path: ShellHost / Explorer often moves the flyout to the bottom
                    // *before* calling ShowWindow / uncloaking. Catching LOCATIONCHANGE here
                    // places it at the top before a single frame is composited.
                    let Some(opening_surface) = self.opening.as_ref().map(|o| o.surface) else {
                        return;
                    };
                    let matches = self.known_hwnd[opening_surface.index()] == Some(raw)
                        || match opening_surface {
                            Surface::QuickSettings => class_name(hwnd) == QUICK_SETTINGS_CLASS,
                            Surface::TrayOverflow => class_name(hwnd) == TRAY_OVERFLOW_CLASS,
                            Surface::Notifications => false,
                        };
                    if matches {
                        self.known_hwnd[opening_surface.index()] = Some(raw);
                        let visible_now = is_window_open(hwnd);
                        self.track_and_place_fast(opening_surface, raw, visible_now);
                    }
                }
                EVENT_OBJECT_CREATE => {
                    if self.anchor.is_none() {
                        return;
                    }
                    let class = class_name(hwnd);
                    let surface = if class == QUICK_SETTINGS_CLASS {
                        Surface::QuickSettings
                    } else if class == TRAY_OVERFLOW_CLASS {
                        Surface::TrayOverflow
                    } else {
                        return;
                    };
                    self.known_hwnd[surface.index()] = Some(raw);
                    if self.opening.as_ref().is_some_and(|o| o.surface == surface)
                        || is_window_open(hwnd)
                    {
                        self.track_and_place_fast(surface, raw, is_window_open(hwnd));
                    }
                }
                EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED => {
                    if self.anchor.is_none() {
                        return;
                    }
                    let Some(surface) = self.identify_surface(raw, hwnd) else {
                        return;
                    };
                    if surface == Surface::Notifications {
                        if !is_cloaked(hwnd) {
                            self.notifications = Some(raw);
                        }
                        return;
                    }
                    self.known_hwnd[surface.index()] = Some(raw);
                    let uncloaked = event == EVENT_OBJECT_UNCLOAKED || !is_cloaked(hwnd);
                    self.track_and_place_fast(surface, raw, uncloaked);
                }
                EVENT_OBJECT_CLOAKED => {
                    if let Some(i) = self.tracked.iter().position(|t| t.hwnd == raw)
                        && self.tracked[i].seen_uncloaked
                    {
                        let t = self.tracked.swap_remove(i);
                        self.hidden_at[t.surface.index()] = Some(Instant::now());
                        self.sync_location_hook();
                    }
                    if self.notifications == Some(raw) {
                        self.notifications = None;
                        self.hidden_at[Surface::Notifications.index()] = Some(Instant::now());
                    }
                }
                EVENT_OBJECT_HIDE | EVENT_OBJECT_DESTROY => {
                    if event == EVENT_OBJECT_DESTROY {
                        for slot in &mut self.known_hwnd {
                            if *slot == Some(raw) {
                                *slot = None;
                            }
                        }
                    }
                    if let Some(i) = self.tracked.iter().position(|t| t.hwnd == raw) {
                        let t = self.tracked.swap_remove(i);
                        if t.seen_uncloaked {
                            self.hidden_at[t.surface.index()] = Some(Instant::now());
                        }
                        self.sync_location_hook();
                    }
                    if self.notifications == Some(raw) {
                        self.notifications = None;
                        self.hidden_at[Surface::Notifications.index()] = Some(Instant::now());
                    }
                }
                _ => {}
            }
        }

        fn track_and_place_fast(&mut self, surface: Surface, raw: isize, uncloaked: bool) {
            if let Some(idx) = self.tracked.iter().position(|t| t.hwnd == raw) {
                if uncloaked {
                    self.tracked[idx].seen_uncloaked = true;
                }
                self.place_fast_at(idx);
                return;
            }
            let qs_kind = self
                .opening
                .as_ref()
                .filter(|o| o.surface == surface)
                .map(|o| o.qs_kind)
                .unwrap_or(QuickSettingsKind::Main);
            tracing::debug!("{surface:?} ({qs_kind:?}) active: placing under the status icons");
            self.tracked.push(Tracked {
                surface,
                hwnd: raw,
                qs_kind,
                created_at: Instant::now(),
                seen_uncloaked: uncloaked,
                parts: Vec::new(),
                part_search: PartSearch::default(),
                last_uia_check: None,
                active_offset: None,
                move_guard: MoveGuard::default(),
            });
            let idx = self.tracked.len() - 1;
            self.place_fast_at(idx);
            self.sync_location_hook();
            self.ensure_timer();
        }

        fn is_open(&self, surface: Surface) -> bool {
            match surface {
                Surface::QuickSettings => find_visible(QUICK_SETTINGS_CLASS).is_some(),
                Surface::TrayOverflow => find_visible(TRAY_OVERFLOW_CLASS).is_some(),
                Surface::Notifications => self
                    .notifications
                    .is_some_and(|h| is_window_open(HWND(h as *mut _))),
            }
        }

        /// Moves an existing hidden/cloaked flyout window to the top target *before* the shell
        /// shows it, so if the shell simply uncloaks it in place it appears at the top directly.
        fn pre_position_existing(&mut self, surface: Surface, class: &str, qs_kind: QuickSettingsKind) {
            let Some(anchor) = self.anchor else {
                return;
            };
            let Some(hwnd) = find_existing(class) else {
                return;
            };
            self.known_hwnd[surface.index()] = Some(hwnd.0 as isize);
            let Some(window) = window_rect(hwnd) else {
                return;
            };
            let monitor = monitor_rects(POINT {
                x: anchor.icons_right - 1,
                y: anchor.icons_bottom - 1,
            });
            let target = match surface {
                Surface::QuickSettings => {
                    let offset = self.qs_offsets.get_or_default(qs_kind, anchor.scale);
                    quick_settings_target(window, anchor, monitor.work_top, None, offset)
                }
                Surface::TrayOverflow => {
                    tray_overflow_target(window, anchor, monitor.left, monitor.work_top)
                }
                Surface::Notifications => None,
            };
            if let Some((x, y)) = target
                && (window.left, window.top) != (x, y)
            {
                let _ = move_window(hwnd, x, y);
            }
        }

        fn open(&mut self, flyout: StatusFlyout) {
            let surface = surface_of(flyout);
            if self.is_open(surface) {
                // A second click closes it, like a macOS menu. Not right away: the same click may
                // already be closing it (light dismiss), and toggling then would reopen it.
                self.toggle = Some((surface, Instant::now() + TOGGLE_DELAY));
                self.ensure_timer();
                return;
            }
            if self.hidden_at[surface.index()].is_some_and(|t| t.elapsed() < DISMISS_GRACE) {
                return; // this click is the one that closed it
            }
            let qs_kind = quick_settings_kind(flyout);
            if surface != Surface::Notifications {
                self.opening = Some(Opening {
                    surface,
                    qs_kind,
                    deadline: Instant::now() + OPENING_WAIT,
                });
                // Install LOCATIONCHANGE *before* sending the shortcut so any shell reposition
                // prior to ShowWindow/Uncloak is intercepted immediately.
                self.sync_location_hook();
                self.ensure_timer();
            }
            match flyout {
                StatusFlyout::QuickSettings => {
                    self.pre_position_existing(Surface::QuickSettings, QUICK_SETTINGS_CLASS, qs_kind);
                    crate::win11::send_chord(&[VK_LWIN, VK_A]);
                }
                StatusFlyout::Notifications => crate::win11::send_chord(&[VK_LWIN, VK_N]),
                StatusFlyout::NetworkList => {
                    self.pre_position_existing(Surface::QuickSettings, QUICK_SETTINGS_CLASS, qs_kind);
                    let ok = unsafe {
                        ShellExecuteW(
                            None,
                            w!("open"),
                            w!("ms-availablenetworks:"),
                            PCWSTR::null(),
                            PCWSTR::null(),
                            SW_SHOWNORMAL,
                        )
                    };
                    if ok.0 as isize <= 32 {
                        tracing::debug!("ms-availablenetworks: failed: plain Quick Settings");
                        crate::win11::send_chord(&[VK_LWIN, VK_A]);
                    }
                }
                StatusFlyout::TrayOverflow => {
                    // Win+B focuses the hidden taskbar's "^"; it is invoked once it has the focus
                    // (checked first, so another tray icon is never clicked by mistake).
                    self.tray_opening = Some(TrayOpening {
                        deadline: Instant::now() + TRAY_FOCUS_WAIT,
                        previous_foreground: unsafe { GetForegroundWindow() }.0 as isize,
                    });
                    crate::win11::send_chord(&[VK_LWIN, VK_B]);
                    self.ensure_timer();
                }
            }
        }

        fn close(&mut self, surface: Surface) {
            match surface {
                Surface::QuickSettings => crate::win11::send_chord(&[VK_LWIN, VK_A]),
                Surface::Notifications => crate::win11::send_chord(&[VK_LWIN, VK_N]),
                Surface::TrayOverflow => {
                    let fg = unsafe { GetForegroundWindow() };
                    if class_name(fg) == TRAY_OVERFLOW_CLASS {
                        crate::win11::send_chord(&[VK_ESCAPE]);
                    }
                }
            }
        }

        fn tick(&mut self) {
            let now = Instant::now();
            if let Some(opening) = self.opening.as_ref()
                && now >= opening.deadline
            {
                self.opening = None;
            }
            if let Some(opening) = self.tray_opening.as_ref() {
                let (deadline, previous) = (opening.deadline, opening.previous_foreground);
                if self.invoke_focused_tray_chevron() {
                    self.tray_opening = None;
                } else if now >= deadline {
                    self.tray_opening = None;
                    tracing::warn!(
                        "Win+B did not focus the taskbar's hidden icons button: tray not opened"
                    );
                    unsafe {
                        if class_name(GetForegroundWindow()) == TASKBAR_CLASS {
                            crate::win11::send_chord(&[VK_ESCAPE]);
                            let _ = SetForegroundWindow(HWND(previous as *mut _));
                        }
                    }
                }
            }
            if let Some((surface, at)) = self.toggle
                && now >= at
            {
                self.toggle = None;
                if self.is_open(surface) {
                    self.close(surface);
                }
            }
            let mut tracked = std::mem::take(&mut self.tracked);
            tracked.retain_mut(|t| {
                let hwnd = HWND(t.hwnd as *mut _);
                if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                    if t.seen_uncloaked {
                        self.hidden_at[t.surface.index()] = Some(now);
                    }
                    return false;
                }
                let open = is_window_open(hwnd);
                if open {
                    t.seen_uncloaked = true;
                    return true;
                }
                // Keep pre-show tracked windows briefly until ShowWindow/Uncloak completes.
                if !t.seen_uncloaked && now.saturating_duration_since(t.created_at) < PRE_SHOW_GRACE {
                    return true;
                }
                if t.seen_uncloaked {
                    self.hidden_at[t.surface.index()] = Some(now);
                }
                false
            });
            for t in &mut tracked {
                self.place_fast(t, now);
                if t.surface == Surface::QuickSettings && t.seen_uncloaked {
                    self.refine_quick_settings_with_uia(t, now);
                }
            }
            // Events handled meanwhile may have added windows.
            tracked.append(&mut self.tracked);
            self.tracked = tracked;

            // Once the flyout we clicked is visibly open and tracked, clear the opening guard.
            if let Some(opening) = self.opening.as_ref()
                && self
                    .tracked
                    .iter()
                    .any(|t| t.surface == opening.surface && t.seen_uncloaked)
            {
                self.opening = None;
            }

            self.sync_location_hook();

            let busy = !self.tracked.is_empty()
                || self.opening.is_some()
                || self.toggle.is_some()
                || self.tray_opening.is_some();
            if !busy && self.timer != 0 {
                unsafe {
                    let _ = KillTimer(None, self.timer);
                }
                self.timer = 0;
            }
        }

        fn ensure_timer(&mut self) {
            if self.timer == 0 {
                self.timer = unsafe { SetTimer(None, 0, TRACK_EVERY_MS, None) };
            }
        }

        fn uia(&mut self) -> Option<IUIAutomation> {
            if self.uia.is_none() && !self.uia_failed {
                match unsafe {
                    CoCreateInstance::<_, IUIAutomation>(
                        &CUIAutomation,
                        None,
                        CLSCTX_INPROC_SERVER,
                    )
                } {
                    Ok(uia) => {
                        self.qs_condition = build_quick_settings_condition(&uia);
                        self.uia = Some(uia);
                    }
                    Err(err) => {
                        self.uia_failed = true;
                        tracing::warn!("UI Automation unavailable ({err}): flyouts placed by estimate");
                    }
                }
            }
            self.uia.clone()
        }

        /// The hidden taskbar's "^" has the keyboard focus (after Win+B): invoke it.
        fn invoke_focused_tray_chevron(&mut self) -> bool {
            let Some(uia) = self.uia() else {
                return false;
            };
            unsafe {
                if class_name(GetForegroundWindow()) != TASKBAR_CLASS {
                    return false;
                }
                let Ok(focused) = uia.GetFocusedElement() else {
                    return false;
                };
                let id = focused
                    .CurrentAutomationId()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                if id != TRAY_CHEVRON_ID {
                    return false;
                }
                // Pre-position an existing hidden overflow window right before invoking "^".
                self.pre_position_existing(
                    Surface::TrayOverflow,
                    TRAY_OVERFLOW_CLASS,
                    QuickSettingsKind::Main,
                );
                match focused.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                {
                    Ok(invoke) => {
                        if let Err(err) = invoke.Invoke() {
                            tracing::warn!("could not open the hidden tray icons: {err}");
                        }
                    }
                    Err(err) => tracing::warn!("hidden tray icons button cannot be invoked: {err}"),
                }
            }
            true
        }

        fn place_fast_at(&mut self, idx: usize) {
            let Some(anchor) = self.anchor else {
                return;
            };
            let now = Instant::now();
            let t = &mut self.tracked[idx];
            Self::place_fast_inner(anchor, &self.qs_offsets, t, now);
        }

        fn place_fast(&self, t: &mut Tracked, now: Instant) {
            let Some(anchor) = self.anchor else {
                return;
            };
            Self::place_fast_inner(anchor, &self.qs_offsets, t, now);
        }

        /// Pure-arithmetic placement with zero COM/UIA calls, safe on the WinEvent hot path.
        fn place_fast_inner(
            anchor: StatusFlyoutAnchor,
            qs_offsets: &QuickSettingsOffsets,
            t: &mut Tracked,
            now: Instant,
        ) {
            let hwnd = HWND(t.hwnd as *mut _);
            let Some(window) = window_rect(hwnd) else {
                return;
            };
            let monitor = monitor_rects(POINT {
                x: anchor.icons_right - 1,
                y: anchor.icons_bottom - 1,
            });
            let target = match t.surface {
                Surface::QuickSettings => {
                    let offset = t
                        .active_offset
                        .unwrap_or_else(|| qs_offsets.get_or_default(t.qs_kind, anchor.scale));
                    quick_settings_target(window, anchor, monitor.work_top, None, offset)
                }
                Surface::TrayOverflow => {
                    tray_overflow_target(window, anchor, monitor.left, monitor.work_top)
                }
                Surface::Notifications => return,
            };
            let Some((x, y)) = target else {
                return;
            };
            apply_move(hwnd, window, (x, y), &mut t.move_guard, now);
        }

        /// Measures the live Quick Settings panel via UIA on timer ticks (never on the opening
        /// event hot path) so subpages and the media card grow downwards from the top bar.
        fn refine_quick_settings_with_uia(&mut self, t: &mut Tracked, now: Instant) {
            let Some(anchor) = self.anchor else {
                return;
            };
            let settling = now.saturating_duration_since(t.created_at) < OFFSET_CACHE_WINDOW;
            let interval = if settling {
                UIA_SETTLE_INTERVAL
            } else {
                UIA_STEADY_INTERVAL
            };
            if t.last_uia_check
                .is_some_and(|prev| now.saturating_duration_since(prev) < interval)
            {
                return;
            }
            t.last_uia_check = Some(now);

            let hwnd = HWND(t.hwnd as *mut _);
            let Some(window) = window_rect(hwnd) else {
                return;
            };
            let Some(panel) = self.quick_settings_panel(t, window, anchor.scale, now) else {
                return;
            };
            let offset = (panel.top - window.bottom, panel.right - window.right);
            t.active_offset = Some(offset);
            if settling {
                self.qs_offsets.set(t.qs_kind, anchor.scale, offset);
            }
            let monitor = monitor_rects(POINT {
                x: anchor.icons_right - 1,
                y: anchor.icons_bottom - 1,
            });
            let Some((x, y)) =
                quick_settings_target(window, anchor, monitor.work_top, Some(panel), offset)
            else {
                return;
            };
            apply_move(hwnd, window, (x, y), &mut t.move_guard, now);
        }

        /// The Quick Settings panel (and the media card above it), from UI Automation.
        fn quick_settings_panel(
            &mut self,
            t: &mut Tracked,
            window: PxRect,
            scale: f32,
            now: Instant,
        ) -> Option<PxRect> {
            if t.part_search.should_search(t.parts.len(), QUICK_SETTINGS_PARTS.len(), now)
                && let Some(uia) = self.uia()
            {
                let found = match self.qs_condition.as_ref() {
                    Some(cond) => find_parts_fast(&uia, cond, HWND(t.hwnd as *mut _)),
                    None => find_parts_walk(&uia, HWND(t.hwnd as *mut _), &QUICK_SETTINGS_PARTS),
                };
                if !found.is_empty() {
                    t.parts = found;
                    t.part_search.found();
                }
            }
            let mut panel: Option<PxRect> = None;
            let mut stale = false;
            for part in &t.parts {
                match unsafe { part.CurrentBoundingRectangle() } {
                    Ok(r) if r.right > r.left && r.bottom > r.top => {
                        let r = px_rect(r);
                        panel = Some(match panel {
                            Some(p) => PxRect::new(
                                p.left.min(r.left),
                                p.top.min(r.top),
                                p.right.max(r.right),
                                p.bottom.max(r.bottom),
                            ),
                            None => r,
                        });
                    }
                    Ok(_) => {}
                    Err(_) => stale = true,
                }
            }
            if stale {
                t.parts.clear(); // looked up again on the next tick
                t.part_search.parts_lost();
            }
            panel.filter(|&p| validate_quick_settings_panel(window, p, scale))
        }
    }

    fn apply_move(
        hwnd: HWND,
        window: PxRect,
        requested: (i32, i32),
        guard: &mut MoveGuard,
        now: Instant,
    ) {
        if !guard.should_move((window.left, window.top), requested, now) {
            return;
        }
        if move_window(hwnd, requested.0, requested.1)
            && let Some(after) = window_rect(hwnd)
        {
            guard.record_outcome(requested, (after.left, after.top), now);
        }
    }

    fn move_window(hwnd: HWND, x: i32, y: i32) -> bool {
        let flags = if unsafe { IsHungAppWindow(hwnd) }.as_bool() {
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS
        } else {
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE
        };
        unsafe { SetWindowPos(hwnd, None, x, y, 0, 0, flags) }.is_ok()
    }

    /// Pre-built UIA `AutomationId == "ControlCenterRegion" || AutomationId == "MediaTransportControls"`
    /// condition so `FindAll` resolves both elements in a single cross-process IPC round-trip.
    fn build_quick_settings_condition(uia: &IUIAutomation) -> Option<IUIAutomationCondition> {
        unsafe {
            let mut combined: Option<IUIAutomationCondition> = None;
            for id in QUICK_SETTINGS_PARTS {
                let val = VARIANT::from(id);
                let cond = uia
                    .CreatePropertyCondition(UIA_AutomationIdPropertyId, &val)
                    .ok()?;
                combined = Some(match combined {
                    Some(prev) => uia.CreateOrCondition(&prev, &cond).ok()?,
                    None => cond,
                });
            }
            combined
        }
    }

    /// Single-IPC subtree search using the pre-built `AutomationId` OR-condition.
    fn find_parts_fast(
        uia: &IUIAutomation,
        condition: &IUIAutomationCondition,
        hwnd: HWND,
    ) -> Vec<IUIAutomationElement> {
        let mut found = Vec::new();
        unsafe {
            let Ok(root) = uia.ElementFromHandle(hwnd) else {
                return found;
            };
            let Ok(array) = root.FindAll(TreeScope_Subtree, condition) else {
                return found;
            };
            let len = array.Length().unwrap_or(0).max(0);
            for i in 0..len {
                if let Ok(el) = array.GetElement(i) {
                    found.push(el);
                }
            }
        }
        found
    }

    /// Fallback raw-view walk if `CreatePropertyCondition` failed.
    fn find_parts_walk(uia: &IUIAutomation, hwnd: HWND, ids: &[&str]) -> Vec<IUIAutomationElement> {
        let mut found = Vec::new();
        unsafe {
            let (Ok(root), Ok(walker)) = (uia.ElementFromHandle(hwnd), uia.RawViewWalker()) else {
                return found;
            };
            let mut level = vec![root];
            for _depth in 0..4 {
                let mut next = Vec::new();
                for el in &level {
                    let mut child = walker.GetFirstChildElement(el).ok();
                    let mut count = 0;
                    while let Some(c) = child {
                        let id = c
                            .CurrentAutomationId()
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        if ids.contains(&id.as_str()) {
                            found.push(c.clone());
                        } else {
                            next.push(c.clone());
                        }
                        count += 1;
                        if count > 32 {
                            break;
                        }
                        child = walker.GetNextSiblingElement(&c).ok();
                    }
                }
                if found.len() == ids.len() || next.is_empty() {
                    break;
                }
                level = next;
            }
        }
        found
    }

    struct MonitorRects {
        left: i32,
        work_top: i32,
    }

    fn monitor_rects(point: POINT) -> MonitorRects {
        unsafe {
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                MonitorRects {
                    left: info.rcMonitor.left,
                    work_top: info.rcWork.top,
                }
            } else {
                MonitorRects { left: 0, work_top: 0 }
            }
        }
    }

    fn px_rect(r: RECT) -> PxRect {
        PxRect::new(r.left, r.top, r.right, r.bottom)
    }

    fn window_rect(hwnd: HWND) -> Option<PxRect> {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
        Some(px_rect(rect))
    }

    fn is_cloaked(hwnd: HWND) -> bool {
        let mut cloaked: u32 = 0;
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

    fn is_window_open(hwnd: HWND) -> bool {
        unsafe {
            IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() && !is_cloaked(hwnd)
        }
    }

    fn find_existing(class: &str) -> Option<HWND> {
        let hwnd = unsafe { FindWindowW(&HSTRING::from(class), PCWSTR::null()) }.ok()?;
        (!hwnd.0.is_null()).then_some(hwnd)
    }

    fn find_visible(class: &str) -> Option<HWND> {
        let hwnd = find_existing(class)?;
        is_window_open(hwnd).then_some(hwnd)
    }

    fn class_name(hwnd: HWND) -> String {
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..len.max(0) as usize])
    }

    /// The Notification Center: a tall CoreWindow of ShellExperienceHost (its toasts are short).
    fn is_notification_center(hwnd: HWND) -> bool {
        unsafe {
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return false;
            }
            let monitor =
                MonitorFromPoint(POINT { x: rect.left, y: rect.top }, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor_h = if GetMonitorInfoW(monitor, &mut info).as_bool() {
                info.rcMonitor.bottom - info.rcMonitor.top
            } else {
                return false;
            };
            if rect.bottom - rect.top < monitor_h / 2 {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return false;
            };
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(process);
            ok && String::from_utf16_lossy(&buf[..len as usize])
                .to_ascii_lowercase()
                .ends_with("\\shellexperiencehost.exe")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANCHOR_100: StatusFlyoutAnchor = StatusFlyoutAnchor {
        icons_right: 1912,
        icons_bottom: 46,
        tray_center_x: 1700,
        scale: 1.0,
    };

    #[test]
    fn every_status_flyout_maps_to_its_window() {
        assert_eq!(surface_of(StatusFlyout::QuickSettings), Surface::QuickSettings);
        assert_eq!(surface_of(StatusFlyout::NetworkList), Surface::QuickSettings);
        assert_eq!(surface_of(StatusFlyout::TrayOverflow), Surface::TrayOverflow);
        assert_eq!(surface_of(StatusFlyout::Notifications), Surface::Notifications);
        assert_eq!(Surface::QuickSettings.index(), 0);
        assert_eq!(Surface::TrayOverflow.index(), 1);
        assert_eq!(Surface::Notifications.index(), 2);
        assert_eq!(quick_settings_kind(StatusFlyout::QuickSettings), QuickSettingsKind::Main);
        assert_eq!(quick_settings_kind(StatusFlyout::NetworkList), QuickSettingsKind::NetworkList);
    }

    #[test]
    fn quick_settings_fast_target_places_panel_under_top_bar_without_uia() {
        // ControlCenterWindow starts at (0, 0..1004) with its panel near the bottom.
        let window = PxRect::new(0, 0, 1920, 1004);
        let offsets = QuickSettingsOffsets::default();
        let cached = offsets.get_or_default(QuickSettingsKind::Main, ANCHOR_100.scale);
        assert_eq!(cached, (-347, -12));

        let (x, y) = quick_settings_target(window, ANCHOR_100, 54, None, cached).unwrap();
        // target_top = 54 + 8 = 62; estimated panel.top = 1004 - 347 = 657 => dy = -595.
        // estimated panel.right = 1920 - 12 = 1908 => dx = 1912 - 1908 = +4.
        assert_eq!((x, y), (4, -595));

        // Once moved there, a second fast computation is a no-op (zero drift).
        let moved = window.offset(x - window.left, y - window.top);
        let second = quick_settings_target(moved, ANCHOR_100, 54, None, cached).unwrap();
        assert_eq!(second, (moved.left, moved.top));
    }

    #[test]
    fn quick_settings_offsets_are_cached_per_kind_and_reset_on_dpi_change() {
        let mut offsets = QuickSettingsOffsets::default();
        offsets.set(QuickSettingsKind::Main, 1.0, (-347, -12));
        offsets.set(QuickSettingsKind::NetworkList, 1.0, (-472, -12));

        assert_eq!(offsets.get_or_default(QuickSettingsKind::Main, 1.0), (-347, -12));
        assert_eq!(offsets.get_or_default(QuickSettingsKind::NetworkList, 1.0), (-472, -12));

        // Switching DPI ignores stale physical offsets and falls back to scaled defaults.
        assert_eq!(offsets.get_or_default(QuickSettingsKind::NetworkList, 1.5), (-521, -18));

        offsets.set(QuickSettingsKind::Main, 1.5, (-510, -18));
        assert_eq!(offsets.get_or_default(QuickSettingsKind::Main, 1.5), (-510, -18));
        // NetworkList at 1.5 falls back to Main at 1.5 until measured.
        assert_eq!(offsets.get_or_default(QuickSettingsKind::NetworkList, 1.5), (-510, -18));
    }

    #[test]
    fn quick_settings_panel_validation_rejects_placeholders_and_clipped_animations() {
        let window = PxRect::new(0, 0, 1920, 1004);
        // Valid main page panel (360x335, 12 px from bottom-right).
        let valid_main = PxRect::new(1548, 657, 1908, 992);
        assert!(validate_quick_settings_panel(window, valid_main, 1.0));
        // Valid panel with media card (360x480, 12 px from bottom-right).
        let valid_media = PxRect::new(1548, 512, 1908, 992);
        assert!(validate_quick_settings_panel(window, valid_media, 1.0));

        // Full-window placeholder before XAML lays out: rejected (would pull panel to bottom!).
        assert!(!validate_quick_settings_panel(window, window, 1.0));
        // Mid-slide-up tiny sliver at the bottom: rejected.
        let sliver = PxRect::new(1548, 968, 1908, 992);
        assert!(!validate_quick_settings_panel(window, sliver, 1.0));
        // Mid-slide-down closing animation pushed past window bottom: rejected.
        let closing = PxRect::new(1548, 750, 1908, 1085);
        assert!(!validate_quick_settings_panel(window, closing, 1.0));
        // Floating near top of window (not bottom-anchored): rejected.
        let floating_top = PxRect::new(1548, 50, 1908, 385);
        assert!(!validate_quick_settings_panel(window, floating_top, 1.0));
    }

    #[test]
    fn tray_overflow_target_centers_under_chevron_and_clamps_to_edges() {
        // 160x120 window (134x94 panel + 13px shadow) sitting at bottom-right.
        let window = PxRect::new(1740, 900, 1900, 1020);
        let (x, y) = tray_overflow_target(window, ANCHOR_100, 0, 54).unwrap();
        // panel width = 134 -> target_left = 1700 - 67 = 1633 -> window left = 1633 - 13 = 1620.
        // target_top = 54 + 8 = 62 -> window top = 62 - 13 = 49.
        assert_eq!((x, y), (1620, 49));

        // Empty rect on CREATE is skipped.
        assert_eq!(tray_overflow_target(PxRect::default(), ANCHOR_100, 0, 54), None);
        assert_eq!(
            quick_settings_target(PxRect::default(), ANCHOR_100, 54, None, (-347, -12)),
            None
        );
    }

    #[test]
    fn move_guard_stops_clamped_ping_pong_but_snaps_back_if_shell_resets() {
        let mut guard = MoveGuard::default();
        let t0 = Instant::now();

        // First move from bottom (0, 0) to top (4, -595) is allowed.
        assert!(guard.should_move((0, 0), (4, -595), t0));
        // Suppose OS clamped x=4 to x=0.
        guard.record_outcome((4, -595), (0, -595), t0);

        // Staying at the clamped position must NOT re-trigger SetWindowPos.
        assert!(!guard.should_move((0, -595), (4, -595), t0));
        // Resetting the guard (e.g. anchor moved) allows re-attempting.
        guard.reset();
        assert!(guard.should_move((0, -595), (4, -595), t0));
        guard.record_outcome((4, -595), (0, -595), t0);

        // If ShellHost snaps the window back to the bottom (0, 0), snap back immediately!
        assert!(guard.should_move((0, 0), (4, -595), t0));

        // Burst cap prevents runaway loops.
        for _ in 0..MAX_MOVES_PER_BURST {
            let _ = guard.should_move((0, 0), (4, -595), t0);
        }
        assert!(!guard.should_move((0, 0), (4, -595), t0));
        // Allowed again once the burst window passes.
        assert!(guard.should_move((0, 0), (4, -595), t0 + MOVE_BURST_WINDOW));
    }

    #[test]
    fn move_undone_by_the_shell_is_retried_until_the_flyout_is_at_the_top() {
        let mut guard = MoveGuard::default();
        let (bottom, top) = ((1740, 900), (1620, 49));
        let mut now = Instant::now();
        // Explorer resets the window to the bottom before every read back for ~200 ms.
        let mut moves = 0;
        for _tick in 0..20 {
            if guard.should_move(bottom, top, now) {
                moves += 1;
                guard.record_outcome(top, bottom, now);
            }
            now += Duration::from_millis(10);
        }
        assert!((5..=8).contains(&moves), "retried, but not on every tick: {moves}");
        // Explorer stops: the next retry sticks and nothing moves anymore.
        now += REJECTED_RETRY;
        assert!(guard.should_move(bottom, top, now));
        guard.record_outcome(top, top, now);
        assert!(!guard.should_move(top, top, now));
        // A reset by the shell afterwards is undone at once.
        assert!(guard.should_move(bottom, top, now));
    }

    #[test]
    fn part_search_survives_a_long_open_panel_without_media() {
        let mut search = PartSearch::default();
        let mut now = Instant::now();
        assert!(search.should_search(0, 2, now));
        search.found();
        // Open for 30 s with no media playing: one part known, re-checked every 300 ms at most.
        let mut searches = 0;
        for _ in 0..750 {
            now += Duration::from_millis(40);
            searches += search.should_search(1, 2, now) as u32;
        }
        assert_eq!(searches, MAX_PART_REFRESHES);
        // A subpage replaces the panel: it is looked for (and found) again.
        search.parts_lost();
        assert!(search.should_search(0, 2, now));
        // Never found: the search gives up instead of running forever.
        let tries = (0..500).filter(|_| search.should_search(0, 2, now)).count() as u32;
        assert_eq!(tries + 1, MAX_PART_MISSES);
        // Both parts known: nothing to look for.
        assert!(!PartSearch::default().should_search(2, 2, now));
    }
}
