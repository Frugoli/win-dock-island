#![cfg(windows)]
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
//! Everything runs on its own thread (WinEvent hook, UI Automation, `SetWindowPos`
//! asynchronous), so a busy shell never blocks the Dock.

use crate::types::{StatusFlyout, StatusFlyoutAnchor};
use parking_lot::Mutex;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern, SetWinEventHook,
    UnhookWinEvent, HWINEVENTHOOK, UIA_InvokePatternId,
};
use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_B, VK_ESCAPE, VK_LWIN, VK_N};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowW, GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowRect,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, KillTimer, PeekMessageW, PostThreadMessageW,
    SetForegroundWindow, SetTimer, SetWindowPos, TranslateMessage, CHILDID_SELF, EVENT_OBJECT_DESTROY,
    EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW, MSG, OBJID_WINDOW, PM_NOREMOVE, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNORMAL, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP, WM_TIMER, WM_USER,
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
/// While a flyout is open its panel is followed this often (it grows and shrinks).
const TRACK_EVERY_MS: u32 = 10;
/// The flyouts start this far below the work area (Windows' own gap for the Notification
/// Center), logical px.
const TOP_MARGIN: f32 = 8.0;
/// Quick Settings panel inside its window, measured at 100%: 12 px from the window's right
/// and bottom edges, 335 px tall (main page without media). Only the first guess: UI
/// Automation gives the real position right after.
const QUICK_SETTINGS_INSET: f32 = 12.0;
const QUICK_SETTINGS_HEIGHT: f32 = 335.0;
/// Shadow around the tray overflow panel, logical px.
const TRAY_OVERFLOW_INSET: f32 = 13.0;
/// A second click on an open flyout closes it after this long, unless the click itself
/// already closed it (light dismiss).
const TOGGLE_DELAY: Duration = Duration::from_millis(120);
/// A click right after its flyout closed was the one that closed it: it does not reopen it.
const DISMISS_GRACE: Duration = Duration::from_millis(350);
/// How long Win+B may take to focus the hidden taskbar's "^".
const TRAY_FOCUS_WAIT: Duration = Duration::from_millis(500);
/// UI Automation may not see the Quick Settings panel right away.
const PART_LOOKUPS: u32 = 60;
/// A requested move not applied by then (the shell moved the window itself) is forgotten.
const MOVE_SETTLE: Duration = Duration::from_millis(100);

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

fn surface_of(flyout: StatusFlyout) -> Surface {
    match flyout {
        StatusFlyout::QuickSettings | StatusFlyout::NetworkList => Surface::QuickSettings,
        StatusFlyout::TrayOverflow => Surface::TrayOverflow,
        StatusFlyout::Notifications => Surface::Notifications,
    }
}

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
    /// Quick Settings panel parts (UI Automation), once found.
    parts: Vec<IUIAutomationElement>,
    lookups: u32,
    /// Position requested by the last asynchronous move, until the window gets there.
    moving_to: Option<(i32, i32, Instant)>,
}

struct TrayOpening {
    deadline: Instant,
    previous_foreground: isize,
}

#[derive(Default)]
struct State {
    anchor: Option<StatusFlyoutAnchor>,
    hook: Option<HWINEVENTHOOK>,
    uia: Option<IUIAutomation>,
    uia_failed: bool,
    tracked: Vec<Tracked>,
    /// The Notification Center window while it is open.
    notifications: Option<isize>,
    hidden_at: [Option<Instant>; 3],
    /// A second click: close this flyout at that time if it is still open.
    toggle: Option<(Surface, Instant)>,
    tray_opening: Option<TrayOpening>,
    /// Quick Settings panel relative to its window, physical px: (top - window bottom,
    /// right - window right). Remembered between openings for the first placement.
    quick_settings_offset: Option<(i32, i32)>,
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
        if anchor.is_some() && self.hook.is_none() {
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_DESTROY,
                    EVENT_OBJECT_HIDE,
                    None,
                    Some(on_win_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if hook.is_invalid() {
                tracing::warn!("SetWinEventHook failed: the status flyouts open where Windows puts them");
            } else {
                self.hook = Some(hook);
                // Already open (e.g. the Dock restarted): placed now.
                for class in [QUICK_SETTINGS_CLASS, TRAY_OVERFLOW_CLASS] {
                    if let Some(hwnd) = find_visible(class) {
                        self.on_event(EVENT_OBJECT_SHOW, hwnd.0 as isize);
                    }
                }
            }
        } else if anchor.is_none() {
            if let Some(hook) = self.hook.take() {
                unsafe {
                    let _ = UnhookWinEvent(hook);
                }
            }
            self.tracked.clear();
            self.notifications = None;
            self.tray_opening = None;
            self.toggle = None;
        }
        // Moved icons (clock width, Ajustes): open flyouts follow them.
        for t in &mut self.tracked {
            t.moving_to = None;
        }
        self.tick();
    }

    fn on_event(&mut self, event: u32, raw: isize) {
        let hwnd = HWND(raw as *mut _);
        if event == EVENT_OBJECT_SHOW {
            if self.anchor.is_none() || self.tracked.iter().any(|t| t.hwnd == raw) {
                return;
            }
            let class = class_name(hwnd);
            let surface = if class == QUICK_SETTINGS_CLASS {
                Surface::QuickSettings
            } else if class == TRAY_OVERFLOW_CLASS {
                Surface::TrayOverflow
            } else {
                if class == CORE_WINDOW_CLASS && is_notification_center(hwnd) {
                    self.notifications = Some(raw);
                }
                return;
            };
            tracing::debug!("{surface:?} shown: placed under the status icons");
            let mut tracked = Tracked {
                surface,
                hwnd: raw,
                parts: Vec::new(),
                lookups: 0,
                moving_to: None,
            };
            // At once, before the panel is measured: the window is shown with its panel at
            // the bottom of the screen.
            self.place(&mut tracked);
            self.tracked.push(tracked);
            self.ensure_timer();
        } else {
            // Hidden or destroyed.
            if let Some(i) = self.tracked.iter().position(|t| t.hwnd == raw) {
                let t = self.tracked.swap_remove(i);
                self.hidden_at[t.surface.index()] = Some(Instant::now());
            }
            if self.notifications == Some(raw) {
                self.notifications = None;
                self.hidden_at[Surface::Notifications.index()] = Some(Instant::now());
            }
        }
    }

    fn is_open(&self, surface: Surface) -> bool {
        match surface {
            Surface::QuickSettings => find_visible(QUICK_SETTINGS_CLASS).is_some(),
            Surface::TrayOverflow => find_visible(TRAY_OVERFLOW_CLASS).is_some(),
            Surface::Notifications => self
                .notifications
                .is_some_and(|h| unsafe { IsWindowVisible(HWND(h as *mut _)) }.as_bool()),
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
        match flyout {
            StatusFlyout::QuickSettings => crate::win11::send_chord(&[VK_LWIN, VK_A]),
            StatusFlyout::Notifications => crate::win11::send_chord(&[VK_LWIN, VK_N]),
            StatusFlyout::NetworkList => {
                let ok = unsafe {
                    ShellExecuteW(None, w!("open"), w!("ms-availablenetworks:"), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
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
        if let Some(opening) = self.tray_opening.as_ref() {
            let (deadline, previous) = (opening.deadline, opening.previous_foreground);
            if self.invoke_focused_tray_chevron() {
                self.tray_opening = None;
            } else if now >= deadline {
                self.tray_opening = None;
                tracing::warn!("Win+B did not focus the taskbar's hidden icons button: tray not opened");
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
        tracked.retain(|t| {
            let hwnd = HWND(t.hwnd as *mut _);
            let open = unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() };
            if !open {
                self.hidden_at[t.surface.index()] = Some(now);
            }
            open
        });
        for t in &mut tracked {
            self.place(t);
        }
        // Events handled meanwhile may have added windows.
        tracked.append(&mut self.tracked);
        self.tracked = tracked;

        let busy = !self.tracked.is_empty() || self.toggle.is_some() || self.tray_opening.is_some();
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
            match unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) } {
                Ok(uia) => self.uia = Some(uia),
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
            let id = focused.CurrentAutomationId().map(|s| s.to_string()).unwrap_or_default();
            if id != TRAY_CHEVRON_ID {
                return false;
            }
            match focused.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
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

    /// Moves a flyout window so its panel sits under the status icons.
    fn place(&mut self, t: &mut Tracked) {
        let Some(anchor) = self.anchor else {
            return;
        };
        let hwnd = HWND(t.hwnd as *mut _);
        let mut window = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut window) }.is_err() {
            return;
        }
        if let Some((x, y, since)) = t.moving_to {
            if (window.left, window.top) != (x, y) && since.elapsed() < MOVE_SETTLE {
                return; // the last move is not applied yet: measuring now would overshoot
            }
            t.moving_to = None;
        }
        let scale = anchor.scale.max(0.5);
        let px = |v: f32| (v * scale).round() as i32;
        let monitor = monitor_rects(POINT {
            x: anchor.icons_right - 1,
            y: anchor.icons_bottom - 1,
        });
        let target_top = monitor.work_top.max(anchor.icons_bottom) + px(TOP_MARGIN);

        let (dx, dy) = match t.surface {
            Surface::QuickSettings => {
                let panel = self.quick_settings_panel(t, window);
                let (top, right) = match panel {
                    Some(panel) => {
                        self.quick_settings_offset = Some((panel.top - window.bottom, panel.right - window.right));
                        (panel.top, panel.right)
                    }
                    None => {
                        let (top, right) = self.quick_settings_offset.unwrap_or((
                            -px(QUICK_SETTINGS_INSET + QUICK_SETTINGS_HEIGHT),
                            -px(QUICK_SETTINGS_INSET),
                        ));
                        (window.bottom + top, window.right + right)
                    }
                };
                (anchor.icons_right - right, target_top - top)
            }
            Surface::TrayOverflow => {
                let inset = px(TRAY_OVERFLOW_INSET);
                let (left, top) = (window.left + inset, window.top + inset);
                let width = (window.right - window.left - 2 * inset).max(0);
                let target_left = (anchor.tray_center_x - width / 2)
                    .min(anchor.icons_right - width)
                    .max(monitor.left + px(TOP_MARGIN));
                (target_left - left, target_top - top)
            }
            Surface::Notifications => return,
        };
        if dx == 0 && dy == 0 {
            return;
        }
        let (x, y) = (window.left + dx, window.top + dy);
        // Asynchronous: a busy shell never blocks this thread.
        let moved = unsafe {
            SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)
        };
        if moved.is_ok() {
            t.moving_to = Some((x, y, Instant::now()));
        }
    }

    /// The Quick Settings panel (and the media card above it), from UI Automation.
    fn quick_settings_panel(&mut self, t: &mut Tracked, window: RECT) -> Option<RECT> {
        if t.parts.is_empty() && t.lookups < PART_LOOKUPS {
            t.lookups += 1;
            if let Some(uia) = self.uia() {
                t.parts = find_parts(&uia, HWND(t.hwnd as *mut _), &QUICK_SETTINGS_PARTS);
            }
        }
        let mut panel: Option<RECT> = None;
        let mut stale = false;
        for part in &t.parts {
            match unsafe { part.CurrentBoundingRectangle() } {
                Ok(r) if r.right > r.left && r.bottom > r.top => {
                    panel = Some(match panel {
                        Some(p) => RECT {
                            left: p.left.min(r.left),
                            top: p.top.min(r.top),
                            right: p.right.max(r.right),
                            bottom: p.bottom.max(r.bottom),
                        },
                        None => r,
                    });
                }
                Ok(_) => {}
                Err(_) => stale = true,
            }
        }
        if stale {
            t.parts.clear(); // looked up again on the next tick
        }
        // A panel outside its own window is a stale reading.
        panel.filter(|p| p.top >= window.top - 1 && p.bottom <= window.bottom + 1)
    }
}

/// Elements of `hwnd` (UI Automation raw view, a few levels deep) whose AutomationId is in `ids`.
fn find_parts(uia: &IUIAutomation, hwnd: HWND, ids: &[&str]) -> Vec<IUIAutomationElement> {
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
                    let id = c.CurrentAutomationId().map(|s| s.to_string()).unwrap_or_default();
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

fn find_visible(class: &str) -> Option<HWND> {
    let hwnd = unsafe { FindWindowW(&HSTRING::from(class), PCWSTR::null()) }.ok()?;
    (!hwnd.0.is_null() && unsafe { IsWindowVisible(hwnd) }.as_bool()).then_some(hwnd)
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
        let monitor = MonitorFromPoint(POINT { x: rect.left, y: rect.top }, MONITOR_DEFAULTTOPRIMARY);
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
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        ok && String::from_utf16_lossy(&buf[..len as usize])
            .to_ascii_lowercase()
            .ends_with("\\shellexperiencehost.exe")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_status_flyout_maps_to_its_window() {
        assert_eq!(surface_of(StatusFlyout::QuickSettings), Surface::QuickSettings);
        assert_eq!(surface_of(StatusFlyout::NetworkList), Surface::QuickSettings);
        assert_eq!(surface_of(StatusFlyout::TrayOverflow), Surface::TrayOverflow);
        assert_eq!(surface_of(StatusFlyout::Notifications), Surface::Notifications);
    }
}
