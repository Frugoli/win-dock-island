use crate::status_pill::{StatusBarController, StatusPopoverEffect};
use crate::status_services::{AutostartSync, WakeFn};
use chrono::Local;
use crossbeam_channel::{unbounded, Receiver, Sender};
use dock_core::{
    DockConfig, DockItem, DockItemKind, DockState, HitTarget, JumpList, JumpListEntry, MenuAction,
    MenuActivation, MenuEntry, MultiWindowClick, PinnedAppConfig, ShellCommand,
    StackDisplayStyle, StackFolderConfig, StackSortBy, SystemButton, WindowCommand,
};
use dock_render::{
    build_dock_scene_full, file_icon_key, system_button_icon, DockScene,
    MenuHit, StatusBarScene, TextureAtlas,
};
use dock_settings::SettingsEvent;
use dock_win32::{
    expand_env_path, quote_arg, scan_stack_folder, IconCache, OsBridge, RgbaImage,
    StatusFlyoutAnchor, TaskbarGuard, STANDARD_ICON_SIZE,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const MAX_THUMBNAIL_WIDTH: u32 = 392;
const MAX_THUMBNAIL_HEIGHT: u32 = 256;
/// Holding the left button on an icon this long opens its menu (macOS Dock behaviour).
pub const LONG_PRESS_SECS: f32 = 0.45;
/// Pointer travel that turns a press into a drag (and cancels the long press).
const DRAG_THRESHOLD_PX: f32 = 8.0;
/// Config changes are coalesced and written to disk after this quiet period.
const SAVE_DEBOUNCE_SECS: f32 = 0.75;
const MENU_ICON_SIZE: u32 = 32;
const STACK_ICON_SIZE: u32 = 64;

/// Safety-net polling cadences when event hooks (SHELLHOOK, WinEvents, IndicatorPoller) are active.
pub const WINDOWS_SAFETY_POLL_INTERVAL: Duration = Duration::from_secs(5);
pub const CORNERS_SAFETY_POLL_INTERVAL: Duration = Duration::from_secs(5);
pub const RECYCLE_BIN_POLL_INTERVAL: Duration = Duration::from_secs(20);
pub const STATUS_OS_POLL_INTERVAL: Duration = Duration::from_secs(5);

fn poll_perf_logging_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("DOCK_PERF_POLL")
            .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"))
            .unwrap_or(false)
    })
}

/// Optional per-step timing accumulator for `poll_os_state_scheduled`, enabled via `DOCK_PERF_POLL=1`.
#[derive(Debug)]
struct PollTimings {
    window_start: Instant,
    samples: u32,
    windows_us: u64,
    corners_us: u64,
    recycle_bin_us: u64,
    status_us: u64,
    icons_us: u64,
}

impl PollTimings {
    fn new() -> Self {
        Self {
            window_start: Instant::now(),
            samples: 0,
            windows_us: 0,
            corners_us: 0,
            recycle_bin_us: 0,
            status_us: 0,
            icons_us: 0,
        }
    }

    fn record(
        &mut self,
        now: Instant,
        windows_us: u64,
        corners_us: u64,
        recycle_bin_us: u64,
        status_us: u64,
        icons_us: u64,
    ) {
        self.samples += 1;
        self.windows_us += windows_us;
        self.corners_us += corners_us;
        self.recycle_bin_us += recycle_bin_us;
        self.status_us += status_us;
        self.icons_us += icons_us;
        if now.duration_since(self.window_start) >= Duration::from_secs(60) && self.samples > 0 {
            let n = self.samples as u64;
            tracing::debug!(
                samples = self.samples,
                avg_windows_us = self.windows_us / n,
                avg_corners_us = self.corners_us / n,
                avg_recycle_bin_us = self.recycle_bin_us / n,
                avg_status_us = self.status_us / n,
                avg_icons_us = self.icons_us / n,
                "dock poll_os_state 60s averages"
            );
            self.window_start = now;
            self.samples = 0;
            self.windows_us = 0;
            self.corners_us = 0;
            self.recycle_bin_us = 0;
            self.status_us = 0;
            self.icons_us = 0;
        }
    }
}

/// Keyboard modifiers held during a mouse event.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false };
    pub const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false };
    pub const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false };
    pub const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ctrl: true, alt: false };
}

/// Keys handled while a Dock menu or Stack has keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Escape,
    Home,
    End,
}

/// Shell hook notifications (`RegisterShellHookWindow`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellEvent {
    WindowCreated(u64),
    WindowDestroyed(u64),
    WindowActivated(u64),
    /// `FlashWindowEx`: the app asks for attention (macOS bounces its icon).
    Flash(u64),
    Redraw(u64),
}

/// Keyboard focus hand-off the Win32 runtime must perform after an event.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum FocusRequest {
    #[default]
    None,
    /// A menu opened: activate the overlay so it receives arrow keys / Enter / Esc.
    TakeForMenu,
    /// The menu closed without the action moving focus: give it back to this window.
    RestorePrevious(Option<u64>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PressState {
    item_index: usize,
    start: (f32, f32),
    elapsed: f32,
    modifiers: Modifiers,
    moved: bool,
    long_press_fired: bool,
}

/// Top-level application controller orchestrating `dock-core`, `dock-win32`, `dock-render`,
/// `dock-settings`, and the top-right status icons.
pub struct DockController {
    pub os: Arc<dyn OsBridge>,
    pub state: DockState,
    pub taskbar_guard: TaskbarGuard,
    pub icon_cache: IconCache,
    pub atlas: TextureAtlas,
    pub status_bar: StatusBarController,
    pub config_path: PathBuf,
    pub exe_path: String,
    pub settings_tx: Sender<SettingsEvent>,
    pub settings_rx: Receiver<SettingsEvent>,
    pub last_scene: Option<DockScene>,
    pub last_status_bar: Option<StatusBarScene>,
    /// Last position of the status icons given to the OS (their flyouts open under them).
    flyout_anchor: Option<StatusFlyoutAnchor>,
    pub quit_requested: bool,
    pub open_settings_requested: bool,
    /// The Dock changed its config (menus); an open settings window must be refreshed.
    pub settings_sync_requested: bool,
    pub defer_os_policies: bool,
    pub os_policy_dirty: bool,
    /// Handle of the Dock's own overlay window (ignored in shell hook / foreground tracking).
    pub overlay_hwnd: Option<u64>,
    /// The host (Dynamic Island in the top strip) asked for the top bar to stay reserved,
    /// even with the status icons turned off. See [`dock_core::reserve_top_bar`].
    top_bar_requested: bool,
    pending_restore_taskbar: bool,
    press: Option<PressState>,
    /// The left button went down inside the open menu (activation happens on button up).
    menu_press: bool,
    last_preview_item_id: Option<String>,
    pub pending_thumbnail_uploads: Vec<(u64, RgbaImage)>,
    pub cached_thumbnail_hwnds: HashSet<u64>,
    pub active_window_hwnds: HashSet<u64>,
    /// Most-recently-activated windows first (multi-window click & cycling).
    mru: Vec<u64>,
    /// Last local minute rendered on the status clock (Unix timestamp / 60).
    last_clock_minute: Option<i64>,
    last_windows_poll: Option<Instant>,
    last_corners_poll: Option<Instant>,
    last_recycle_bin_poll: Option<Instant>,
    last_status_poll: Option<Instant>,
    icons_dirty: bool,
    poll_timings: PollTimings,
    save_pending: Option<f32>,
    autostart: AutostartSync,
    /// When the wait for the first network/volume reading started.
    indicators_wait_since: Option<Instant>,
    applied_corner_rounding: Option<bool>,
    icons_dark: Option<bool>,
    menu_has_focus: bool,
    menu_prev_foreground: Option<u64>,
    focus_moved_by_action: bool,
    focus_request: FocusRequest,
}

fn item_display_name(path: &str) -> String {
    let last_seg = path
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("App");
    match last_seg.rfind('.') {
        Some(dot) if dot > 0 => last_seg[..dot].to_string(),
        _ => last_seg.to_string(),
    }
}

fn sanitize_id(s: &str) -> String {
    s.to_ascii_lowercase()
        .replace(|c: char| !c.is_ascii_alphanumeric(), "_")
}

fn is_executable(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    [".exe", ".com", ".bat", ".cmd", ".lnk", ".msc"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

impl DockController {
    pub fn new(
        os: Arc<dyn OsBridge>,
        config: DockConfig,
        config_path: PathBuf,
        exe_path: String,
    ) -> Self {
        Self::new_with_options(os, config, config_path, exe_path, false, false)
    }

    pub fn new_with_options(
        os: Arc<dyn OsBridge>,
        config: DockConfig,
        config_path: PathBuf,
        exe_path: String,
        top_bar_requested: bool,
        defer_initial_autostart: bool,
    ) -> Self {
        let metrics = os.screen_metrics();
        let mut state = DockState::new(config, metrics.width, metrics.height);
        state.system_is_dark = os.is_system_dark_mode();

        let (settings_tx, settings_rx) = unbounded();
        let mut atlas = TextureAtlas::new(2048, 2048);
        atlas.set_text_scale(metrics.dpi_scale.max(1.0));
        // The runtime defers the initial autostart sync to `start_background_services`, so that
        // Task Scheduler COM I/O never delays the first frame; user toggles still apply
        // immediately.
        let initial_autostart = defer_initial_autostart.then_some(state.config.start_with_windows);
        let mut ctrl = Self {
            os: os.clone(),
            state,
            taskbar_guard: TaskbarGuard::new(os),
            icon_cache: IconCache::new(256),
            atlas,
            status_bar: StatusBarController::new(),
            config_path,
            exe_path,
            settings_tx,
            settings_rx,
            last_scene: None,
            last_status_bar: None,
            flyout_anchor: None,
            quit_requested: false,
            open_settings_requested: false,
            settings_sync_requested: false,
            defer_os_policies: false,
            os_policy_dirty: false,
            overlay_hwnd: None,
            top_bar_requested,
            pending_restore_taskbar: false,
            press: None,
            menu_press: false,
            last_preview_item_id: None,
            pending_thumbnail_uploads: Vec::new(),
            cached_thumbnail_hwnds: HashSet::new(),
            active_window_hwnds: HashSet::new(),
            mru: Vec::new(),
            last_clock_minute: None,
            last_windows_poll: None,
            last_corners_poll: None,
            last_recycle_bin_poll: None,
            last_status_poll: None,
            icons_dirty: true,
            poll_timings: PollTimings::new(),
            save_pending: None,
            autostart: AutostartSync::new(initial_autostart),
            indicators_wait_since: None,
            applied_corner_rounding: None,
            icons_dark: None,
            menu_has_focus: false,
            menu_prev_foreground: None,
            focus_moved_by_action: false,
            focus_request: FocusRequest::None,
        };
        // Hide the native taskbar and reserve the work area first, before any shortcut COM I/O,
        // recycle-bin query or icon extraction runs.
        ctrl.apply_os_policies();
        ctrl.resolve_pinned_shortcuts();
        ctrl.poll_os_state();
        let _ = ctrl.tick_and_build_scene(0.0);
        ctrl
    }

    /// Resolves `.lnk` pinned shortcut targets once and caches them in `DockState::resolved_pin_exes`.
    fn resolve_pinned_shortcuts(&mut self) {
        let to_resolve: Vec<(String, String)> = self
            .state
            .config
            .pinned_apps
            .iter()
            .filter(|p| {
                p.exec_path.trim().to_ascii_lowercase().ends_with(".lnk")
                    && !self.state.resolved_pin_exes.contains_key(&p.id)
            })
            .map(|p| (p.id.clone(), p.exec_path.clone()))
            .collect();
        for (id, path) in to_resolve {
            if let Some(target) = self.os.resolve_shortcut_target(&path) {
                self.state.resolved_pin_exes.insert(id, target);
            }
        }
    }

    // ------------------------------------------------------------------------------------
    // OS policies & persistence
    // ------------------------------------------------------------------------------------

    /// Synchronizes taskbar hiding, desktop WorkArea, and Windows startup registration with config.
    /// When `defer_os_policies` is enabled (Win32 runtime loop), marks policies dirty so they are
    /// applied outside `wnd_proc` and active borrows via [`Self::flush_os_policies`].
    pub fn apply_os_policies(&mut self) {
        if self.defer_os_policies {
            self.os_policy_dirty = true;
            return;
        }
        self.apply_os_policies_now();
    }

    pub fn apply_os_policies_now(&mut self) {
        self.os_policy_dirty = false;
        let layout = self.state.compute_layout();
        let gap = self.state.config.window_gap;
        let inset = dock_core::reserve_top_bar(
            layout.work_area_inset(&self.state.config),
            self.top_bar_requested,
            gap,
        );
        // Before the work area changes: the host places the island from it (top bar geometry),
        // and snapped windows are tiled this far apart (they follow the new work area).
        crate::embedded::publish_window_gap(gap);
        self.os.set_window_tile_gap(gap);
        if let Err(err) = self
            .taskbar_guard
            .apply(self.state.config.hide_native_taskbar, inset)
        {
            tracing::warn!("failed to apply taskbar/work-area policy: {err}");
        }
        // After the work area: zoomed windows fill it (and follow it when it changes).
        let corners = self.state.config.round_window_corners;
        if self.applied_corner_rounding != Some(corners) {
            self.os.set_window_corner_rounding(corners);
            self.applied_corner_rounding = Some(corners);
        }
        self.sync_autostart(Instant::now());
    }

    /// Only writes when the option actually changed (or an earlier write failed).
    fn sync_autostart(&mut self, now: Instant) {
        self.autostart.sync(
            self.state.config.start_with_windows,
            &self.exe_path,
            now,
            self.os.as_ref(),
        );
    }

    /// Once the Dock is visible: blocking OS services (autostart, audio, Wi-Fi, power plans) run
    /// on worker threads from now on, and the deferred autostart sync starts. `wake` must make
    /// the UI thread run its loop again; it is called from the workers.
    pub fn start_background_services(&mut self, wake: WakeFn) {
        self.status_bar.start_services(self.os.clone(), wake);
        self.autostart.start(self.os.clone());
        self.sync_autostart(Instant::now());
    }

    /// Before the Dock ends: an autostart change made just now must not be lost.
    pub fn finish_background_services(&self, timeout: Duration) {
        if !self.autostart.finish(timeout) {
            tracing::warn!("autostart update still running after {timeout:?}");
        }
    }

    /// Shortly after startup: `(redraw, check again soon)`. The network and volume readings come
    /// from a background thread that may need several seconds right after a cold boot.
    pub fn poll_initial_status(&mut self, now: Instant) -> (bool, bool) {
        let ready = self.os.status_indicators_ready();
        let first = self.indicators_wait_since.is_none();
        let since = *self.indicators_wait_since.get_or_insert(now);
        let redraw = (ready || first) && self.poll_os_state();
        // Past this, the regular 5 s status poll is enough.
        (redraw, !ready && now.duration_since(since) < Duration::from_secs(60))
    }

    /// Reserves (or releases) the top strip for the Dynamic Island; re-applies the work area
    /// only when the request actually changes.
    pub fn set_top_bar_requested(&mut self, requested: bool) {
        if self.top_bar_requested != requested {
            self.top_bar_requested = requested;
            self.apply_os_policies();
        }
    }

    pub fn top_bar_requested(&self) -> bool {
        self.top_bar_requested
    }

    /// Re-enforces native taskbar hiding and re-registers work-area AppBar reservations after
    /// Explorer starts/restarts (`TaskbarCreated`) or an early-logon shell race.
    pub fn reapply_after_shell_event(&mut self) {
        if self.state.config.hide_native_taskbar {
            let _ = self.os.set_native_taskbar_hidden(true);
        }
        self.taskbar_guard.invalidate_work_area_cache();
        self.apply_os_policies();
    }

    pub fn request_restore_taskbar(&mut self) {
        if self.defer_os_policies {
            self.pending_restore_taskbar = true;
            self.os_policy_dirty = false;
        } else {
            self.taskbar_guard.restore_now();
        }
    }

    pub fn has_pending_os_policy(&self) -> bool {
        self.pending_restore_taskbar || self.os_policy_dirty
    }

    pub fn flush_os_policies(&mut self) {
        if self.pending_restore_taskbar {
            self.pending_restore_taskbar = false;
            self.os_policy_dirty = false;
            self.taskbar_guard.restore_now();
            return;
        }
        if self.os_policy_dirty {
            self.apply_os_policies_now();
        }
    }

    /// Schedules a debounced config save (many slider moves produce a single disk write).
    pub fn mark_config_dirty(&mut self) {
        self.save_pending = Some(SAVE_DEBOUNCE_SECS);
    }

    pub fn has_pending_save(&self) -> bool {
        self.save_pending.is_some()
    }

    /// Writes a pending config change immediately (settings closed, Dock quitting).
    pub fn flush_config_save(&mut self) {
        if self.save_pending.take().is_some() {
            self.save_config();
        }
    }

    pub fn save_config(&self) {
        if let Err(err) = self.state.config.save(&self.config_path) {
            tracing::warn!("failed to save config to {}: {err}", self.config_path.display());
        }
    }

    /// A config change made from a Dock menu: persist, refresh OS policies and the settings UI.
    fn config_changed_from_dock(&mut self, os_policies: bool) {
        if os_policies {
            self.apply_os_policies();
        }
        self.mark_config_dirty();
        self.settings_sync_requested = true;
    }

    // ------------------------------------------------------------------------------------
    // OS state
    // ------------------------------------------------------------------------------------

    /// Milliseconds until the next local minute boundary (+ 50 ms margin) for scheduling
    /// the status clock without polling every second.
    pub fn ms_until_next_minute(now: chrono::DateTime<Local>) -> u32 {
        use chrono::Timelike;
        let elapsed_ms = now.second() * 1_000 + now.nanosecond() / 1_000_000;
        let remaining = 60_000u32.saturating_sub(elapsed_ms);
        remaining.saturating_add(50).clamp(100, 60_100)
    }

    /// Returns `true` when the controller has pending timer/press/settings work that requires
    /// running `tick_and_build_scene` even while no animation is active.
    pub fn has_pending_tick_work(&self) -> bool {
        self.press.is_some()
            || self.save_pending.is_some()
            || !self.settings_rx.is_empty()
            || !self.pending_thumbnail_uploads.is_empty()
            || self.status_bar.has_pending_work()
    }

    /// Refreshes all OS state immediately (startup, display/theme change, and unit tests).
    /// Returns `true` when any visually relevant OS state changed and a redraw is warranted.
    pub fn poll_os_state(&mut self) -> bool {
        self.poll_os_state_inner(Instant::now(), true, false)
    }

    /// Scheduled background poll with separated cadences:
    /// - windows & window corners: 5 s safety net (SHELLHOOK / WinEvents handle real-time updates)
    /// - recycle bin: 20 s (explicit Dock actions refresh immediately)
    /// - status indicators & system theme/metrics: 5 s (network/volume come from background thread)
    /// - item icons: only when the item list, theme, or atlas changed.
    pub fn poll_os_state_scheduled(&mut self, now: Instant, fast_windows: bool) -> bool {
        self.poll_os_state_inner(now, false, fast_windows)
    }

    fn poll_os_state_inner(&mut self, now: Instant, force_all: bool, fast_windows: bool) -> bool {
        let measure = poll_perf_logging_enabled();
        let prev_screen = (
            self.state.screen_width,
            self.state.screen_height,
            self.state.system_is_dark,
        );
        let prev_rb = self.state.recycle_bin.clone();
        let prev_status = (
            self.status_bar.indicators_ready,
            self.status_bar.power,
            self.status_bar.network,
            self.status_bar.volume,
        );
        let prev_items = self.state.items.clone();
        let prev_atlas_dirty = self.atlas.is_dirty();

        let do_windows = force_all
            || fast_windows
            || self
                .last_windows_poll
                .is_none_or(|t| now.duration_since(t) >= WINDOWS_SAFETY_POLL_INTERVAL);
        let do_corners = force_all
            || self
                .last_corners_poll
                .is_none_or(|t| now.duration_since(t) >= CORNERS_SAFETY_POLL_INTERVAL);
        let do_recycle_bin = force_all
            || self
                .last_recycle_bin_poll
                .is_none_or(|t| now.duration_since(t) >= RECYCLE_BIN_POLL_INTERVAL);
        let do_status = force_all
            || self
                .last_status_poll
                .is_none_or(|t| now.duration_since(t) >= STATUS_OS_POLL_INTERVAL);

        let mut windows_us = 0u64;
        let mut corners_us = 0u64;
        let mut recycle_bin_us = 0u64;
        let mut status_us = 0u64;
        let mut icons_us = 0u64;

        if do_status {
            let t0 = measure.then(Instant::now);
            let metrics = self.os.screen_metrics();
            self.state.screen_width = metrics.width;
            self.state.screen_height = metrics.height;
            self.state.system_is_dark = self.os.is_system_dark_mode();
            // Explorer shows its hidden taskbar again now and then (its hook hides it at once).
            self.os.enforce_native_taskbar_hidden();
            self.status_bar.refresh_os(self.os.as_ref());
            self.sync_autostart(now);
            self.last_status_poll = Some(now);
            if let Some(s) = t0 {
                status_us = s.elapsed().as_micros() as u64;
            }
        }

        if do_windows {
            let t0 = measure.then(Instant::now);
            self.refresh_windows();
            self.last_windows_poll = Some(now);
            if let Some(s) = t0 {
                windows_us = s.elapsed().as_micros() as u64;
            }
        }

        if do_corners {
            let t0 = measure.then(Instant::now);
            // Windows shown again, new ones, a changed work area (the hook follows the rest).
            self.os.refresh_window_corners();
            self.last_corners_poll = Some(now);
            if let Some(s) = t0 {
                corners_us = s.elapsed().as_micros() as u64;
            }
        }

        if do_recycle_bin {
            let t0 = measure.then(Instant::now);
            if let Ok(rb) = self.os.query_recycle_bin() {
                self.state.recycle_bin = rb;
            }
            self.last_recycle_bin_poll = Some(now);
            if let Some(s) = t0 {
                recycle_bin_us = s.elapsed().as_micros() as u64;
            }
        }

        let screen_changed = prev_screen
            != (
                self.state.screen_width,
                self.state.screen_height,
                self.state.system_is_dark,
            );
        let items_changed = prev_items != self.state.items;
        if force_all || items_changed || screen_changed {
            self.icons_dirty = true;
        }

        if self.icons_dirty || self.atlas.has_overflowed() {
            let t0 = measure.then(Instant::now);
            self.ensure_item_icons_loaded();
            if let Some(s) = t0 {
                icons_us = s.elapsed().as_micros() as u64;
            }
        }

        if measure {
            self.poll_timings.record(
                now,
                windows_us,
                corners_us,
                recycle_bin_us,
                status_us,
                icons_us,
            );
        }

        let clock_changed = self.state.config.show_status_pill
            && self.last_clock_minute != Some(Local::now().timestamp().div_euclid(60));
        let rb_changed = prev_rb != self.state.recycle_bin;
        let status_changed = prev_status
            != (
                self.status_bar.indicators_ready,
                self.status_bar.power,
                self.status_bar.network,
                self.status_bar.volume,
            );
        let atlas_became_dirty = !prev_atlas_dirty && self.atlas.is_dirty();

        clock_changed
            || screen_changed
            || rb_changed
            || status_changed
            || items_changed
            || atlas_became_dirty
    }

    /// Re-enumerates top-level windows (cheap; also driven by shell hook events).
    pub fn refresh_windows(&mut self) {
        if let Ok(windows) = self.os.enumerate_windows() {
            let live_hwnds: HashSet<u64> = windows.iter().map(|w| w.hwnd).collect();
            self.cached_thumbnail_hwnds.retain(|h| live_hwnds.contains(h));
            self.pending_thumbnail_uploads
                .retain(|(h, _)| live_hwnds.contains(h));
            self.mru.retain(|h| live_hwnds.contains(h));
            if let Some(focused) = windows.iter().find(|w| w.is_focused) {
                self.bump_mru(focused.hwnd);
            }
            self.active_window_hwnds = live_hwnds;
            let prev_len = self.state.items.len();
            self.state.sync_windows(&windows);
            if self.state.items.len() != prev_len
                || self.state.items.iter().any(|it| self.atlas.get(&it.id).is_none())
            {
                self.icons_dirty = true;
            }
        }
    }

    fn bump_mru(&mut self, hwnd: u64) {
        if Some(hwnd) == self.overlay_hwnd {
            return;
        }
        self.mru.retain(|&h| h != hwnd);
        self.mru.insert(0, hwnd);
        self.mru.truncate(256);
    }

    pub fn on_shell_event(&mut self, event: ShellEvent) {
        match event {
            ShellEvent::WindowCreated(_) | ShellEvent::WindowDestroyed(_) => self.refresh_windows(),
            ShellEvent::WindowActivated(hwnd) => {
                if Some(hwnd) == self.overlay_hwnd {
                    return;
                }
                self.bump_mru(hwnd);
                self.state.clear_attention_for_window(hwnd);
                self.refresh_windows();
            }
            ShellEvent::Flash(hwnd) => {
                if self.state.item_index_for_window(hwnd).is_none() {
                    self.refresh_windows();
                }
                // Windows flashes the foreground window too; only background apps bounce.
                if self.os.foreground_window() != Some(hwnd) {
                    self.state.request_attention(hwnd);
                }
            }
            ShellEvent::Redraw(_) => {}
        }
    }

    // ------------------------------------------------------------------------------------
    // Icons
    // ------------------------------------------------------------------------------------

    fn ensure_item_icons_loaded(&mut self) {
        let dark = self.state.config.is_dark(self.state.system_is_dark);
        let overflowed = self.atlas.has_overflowed();
        let theme_changed = self.icons_dark.is_some_and(|d| d != dark);
        if !self.icons_dirty && !overflowed && !theme_changed && self.icons_dark.is_some() {
            return;
        }
        if overflowed {
            tracing::info!("texture atlas full: rebuilding");
            self.atlas.reset();
        }
        if theme_changed {
            // Monochrome Win11 glyphs (Task View, Search) follow the theme.
            self.atlas.reset();
        }
        self.icons_dark = Some(dark);

        for item in &self.state.items {
            if self.atlas.get(&item.id).is_some() {
                continue;
            }
            if let DockItemKind::System(button) = item.kind {
                let px = system_button_icon(button, STANDARD_ICON_SIZE, dark);
                let _ = self.atlas.insert(&item.id, STANDARD_ICON_SIZE, STANDARD_ICON_SIZE, &px);
                continue;
            }
            let icon_override = self
                .state
                .config
                .pinned_apps
                .iter()
                .find(|p| p.id == item.id)
                .and_then(|p| p.icon_override.clone());
            let target = item.exec_path.clone();
            let os = &self.os;
            let img = self.icon_cache.get_or_extract(&item.id, || {
                icon_override
                    .as_deref()
                    .and_then(|p| os.extract_icon_rgba(p, STANDARD_ICON_SIZE).ok().flatten())
                    .or_else(|| os.extract_icon_rgba(&target, STANDARD_ICON_SIZE).ok().flatten())
            });
            let _ = self.atlas.insert(&item.id, img.width, img.height, &img.pixels);
        }
        self.icons_dirty = false;
    }

    /// Loads small shell icons for files (Jump List rows, Stack entries) into the atlas.
    fn ensure_file_icons(&mut self, targets: &[(String, u32)]) {
        for (target, size) in targets {
            let key = file_icon_key(target);
            if self.atlas.contains(&key) {
                continue;
            }
            let os = &self.os;
            let size = *size;
            let img = self.icon_cache.get_or_extract(&key, || {
                os.extract_icon_rgba(target, size.max(32)).ok().flatten()
            });
            let img = img.downscale_to_fit(size, size);
            let _ = self.atlas.insert(&key, img.width, img.height, &img.pixels);
        }
    }

    fn load_menu_icons(&mut self) {
        let mut targets = Vec::new();
        if let Some(menu) = &self.state.context_menu {
            let mut collect = |entries: &[MenuEntry]| {
                for item in entries.iter().filter_map(MenuEntry::as_item) {
                    if let Some(key) = item.icon_key.as_deref()
                        && let Some(path) = key.strip_prefix("jl:")
                    {
                        targets.push((path.to_string(), MENU_ICON_SIZE));
                    }
                }
            };
            collect(&menu.entries);
        }
        self.ensure_file_icons(&targets);
    }

    // ------------------------------------------------------------------------------------
    // Settings window
    // ------------------------------------------------------------------------------------

    /// Drains live events emitted from the `dock-settings` panel.
    pub fn drain_settings_events(&mut self) -> bool {
        let mut changed = false;
        while let Ok(ev) = self.settings_rx.try_recv() {
            changed = true;
            match ev {
                SettingsEvent::ConfigChanged(new_cfg) => {
                    // The panel does not edit pinned apps: never let a stale draft overwrite
                    // pins added, removed or reordered in the Dock while it was open.
                    let mut merged = new_cfg;
                    merged.pinned_apps = self.state.config.pinned_apps.clone();
                    self.state.apply_config(merged);
                    self.resolve_pinned_shortcuts();
                    self.apply_os_policies();
                    self.mark_config_dirty();
                    self.icons_dirty = true;
                    self.ensure_item_icons_loaded();
                }
                SettingsEvent::ResetDefaults => {
                    tracing::info!("settings reset to defaults (pinned apps kept)");
                }
                SettingsEvent::RestoreNativeTaskbarNow => {
                    self.state.config.hide_native_taskbar = false;
                    self.request_restore_taskbar();
                    self.mark_config_dirty();
                }
                SettingsEvent::CloseRequested => self.flush_config_save(),
            }
        }
        changed
    }

    // ------------------------------------------------------------------------------------
    // Hit testing
    // ------------------------------------------------------------------------------------

    /// Returns whether `(px, py)` hits any interactive surface (Dock pill, magnified icons, popups, status icons).
    /// Used by Win32 `WM_NCHITTEST` for seamless click-through elsewhere on the desktop.
    pub fn is_point_interactive(&self, px: f32, py: f32) -> bool {
        // An open menu, Stack, or status popover catches every click so clicking anywhere dismisses it.
        if self.state.context_menu.is_some()
            || self.state.active_stack.is_some()
            || self.status_bar.is_popover_open()
        {
            return true;
        }
        // Only the icons themselves: the space between them stays click-through.
        if let Some(ref bar) = self.last_status_bar
            && self.state.config.show_status_pill
            && bar.contains(px, py)
        {
            return true;
        }
        if self.state.preview_item_id.is_some()
            && let Some(ref scene) = self.last_scene
            && let Some(ref preview) = scene.window_preview
            && (preview.container_rect.contains(px, py) || preview.hover_bridge_rect.contains(px, py))
        {
            return true;
        }
        self.state.compute_layout().is_point_interactive(px, py)
    }

    /// The runtime should hold mouse capture (press on an icon, drag, or volume slider drag).
    pub fn wants_mouse_capture(&self) -> bool {
        self.press.is_some()
            || self.state.drag.is_some()
            || self.status_bar.is_dragging_volume()
    }

    fn menu_hit(&self, px: f32, py: f32) -> MenuHit {
        self.last_scene
            .as_ref()
            .and_then(|s| s.context_menu.as_ref())
            .map(|m| m.hit_test(px, py))
            .unwrap_or(MenuHit::Outside)
    }

    // ------------------------------------------------------------------------------------
    // Mouse input
    // ------------------------------------------------------------------------------------

    pub fn on_mouse_move(&mut self, px: f32, py: f32) {
        self.state.cursor_pos = Some((px, py));
        if self.status_bar.is_popover_open() {
            let pop_layout = self
                .last_scene
                .as_ref()
                .and_then(|s| s.status_popover.as_ref());
            self.status_bar
                .on_mouse_move(px, py, pop_layout, self.os.as_ref());
            if self.status_bar.is_dragging_volume() {
                return;
            }
        }
        if self.state.context_menu.is_some() {
            let hit = self.menu_hit(px, py);
            if let Some(menu) = self.state.context_menu.as_mut() {
                match hit {
                    MenuHit::Main(i) => menu.hover_main(Some(i)),
                    MenuHit::Sub(i) => menu.hover_sub(Some(i)),
                    MenuHit::Inside | MenuHit::Outside => {
                        if !menu.focus_in_submenu {
                            menu.hover_main(None);
                        }
                    }
                }
            }
        }
        if let Some(press) = self.press.as_mut() {
            let dist = ((px - press.start.0).powi(2) + (py - press.start.1).powi(2)).sqrt();
            if dist >= DRAG_THRESHOLD_PX && !press.moved && !press.long_press_fired {
                press.moved = true;
                let idx = press.item_index;
                if self.state.begin_drag(idx, px, py) {
                    self.press = None;
                }
            }
        }
        if self.state.drag.is_some() {
            self.state.update_drag(px, py);
        }
    }

    pub fn on_mouse_leave(&mut self) {
        if self.state.drag.is_none() && self.press.is_none() {
            self.state.cursor_pos = None;
        }
    }

    /// Synchronizes global OS cursor coordinates (e.g. from Win32 `GetCursorPos`) so
    /// auto-hide edge reveal and mouse-leave recovery work even when the layered overlay
    /// is off-screen (`HTTRANSPARENT`) and receives no `WM_MOUSEMOVE` events.
    /// Returns `true` when cursor state or edge-reveal status changed.
    pub fn sync_global_cursor(&mut self, px: f32, py: f32) -> bool {
        if self.state.drag.is_some() || self.press.is_some() {
            return false;
        }
        let at_edge = self.state.is_cursor_at_reveal_edge(px, py);
        let interactive = self.is_point_interactive(px, py);

        if at_edge || interactive {
            let changed = self.state.cursor_pos != Some((px, py));
            self.state.cursor_pos = Some((px, py));
            changed || (self.state.config.auto_hide && !self.state.auto_hide.revealed && at_edge)
        } else if self.state.cursor_pos.is_some() {
            self.state.cursor_pos = None;
            true
        } else {
            false
        }
    }

    pub fn on_left_mouse_down(&mut self, px: f32, py: f32, modifiers: Modifiers) {
        self.state.cursor_pos = Some((px, py));

        // 1. Open context menu: rows activate on button-up; outside clicks dismiss it.
        if self.state.context_menu.is_some() {
            match self.menu_hit(px, py) {
                MenuHit::Main(_) | MenuHit::Sub(_) | MenuHit::Inside => self.menu_press = true,
                MenuHit::Outside => self.close_menu(),
            }
            return;
        }

        // 2. Top-right status icons (checked before popover outside-dismiss so switching takes 1 click)
        if self.state.config.show_status_pill
            && let Some(ref bar) = self.last_status_bar
        {
            let was_open = self.status_bar.is_popover_open();
            if let Some(effect) = self.status_bar.handle_click(bar, px, py, self.os.as_ref()) {
                // "^" with a popover open: giving the focus back to the previous window would
                // close the tray flyout that just opened.
                if was_open && effect == StatusPopoverEffect::FocusMoved {
                    self.focus_moved_by_action = true;
                }
                if !was_open && self.status_bar.is_popover_open() {
                    self.menu_prev_foreground = self
                        .os
                        .foreground_window()
                        .filter(|&h| Some(h) != self.overlay_hwnd);
                }
                self.state.close_popups();
                return;
            }
        }

        // 2b. Open status popover (slider drag, device/Wi-Fi/power/calendar actions, or outside-dismiss)
        if self.status_bar.is_popover_open() {
            let pop_layout = self
                .last_scene
                .as_ref()
                .and_then(|s| s.status_popover.clone());
            if let Some(pop_layout) = pop_layout {
                let effect = self.status_bar.on_popover_mouse_down(
                    px,
                    py,
                    &pop_layout,
                    self.last_status_bar.as_ref(),
                    self.os.as_ref(),
                );
                match effect {
                    StatusPopoverEffect::OpenDockSettings => {
                        self.focus_moved_by_action = true;
                        self.open_settings_requested = true;
                    }
                    StatusPopoverEffect::FocusMoved => {
                        self.focus_moved_by_action = true;
                    }
                    StatusPopoverEffect::None => {}
                }
            } else {
                self.status_bar.close_popover();
            }
            return;
        }

        // 3. Active Stack popup
        // (`last_scene` may predate this event: gate popups on the live state too.)
        if self.state.active_stack.is_some()
            && let Some(stack_layout) = self.last_scene.as_ref().and_then(|s| s.stack_popup.clone())
        {
            if stack_layout.hits_open_folder(px, py) {
                if let Some(folder) = self.state.active_stack.as_ref().map(|st| st.folder_id.clone())
                    && let Some(cfg) = self.state.stack_config_for_item(&folder).cloned()
                {
                    let _ = self.os.launch_app(&expand_env_path(&cfg.path).to_string_lossy(), &[]);
                }
                self.state.active_stack = None;
                return;
            }
            if let Some(entry_idx) = stack_layout.hit_test(px, py) {
                if let Some(path) = self
                    .state
                    .active_stack
                    .as_ref()
                    .and_then(|st| st.entries.get(entry_idx))
                    .map(|e| e.full_path.clone())
                {
                    let _ = self.os.launch_app(&path, &[]);
                }
                self.state.active_stack = None;
                return;
            }
            // Clicking anywhere else (its own icon included) just dismisses it, like macOS.
            self.state.active_stack = None;
            return;
        }

        // 4. Live Window Preview card click (focus or close)
        if self.state.preview_item_id.is_some()
            && let Some(preview) = self.last_scene.as_ref().and_then(|s| s.window_preview.as_ref())
        {
            for card in &preview.cards {
                if card.close_rect.contains(px, py) {
                    let _ = self.os.close_window(card.hwnd);
                    self.refresh_windows();
                    return;
                }
                if card.card_rect.contains(px, py) {
                    let hwnd = card.hwnd;
                    self.focus_window(hwnd);
                    self.state.preview_item_id = None;
                    self.state.preview_hold_rect = None;
                    self.state.preview_hide_timer = 0.0;
                    return;
                }
            }
        }

        // 5. Dock item press: click on release, drag after moving, menu after a long press.
        let layout = self.state.compute_layout();
        if let HitTarget::Item(idx) = layout.hit_test(px, py) {
            self.press = Some(PressState {
                item_index: idx,
                start: (px, py),
                elapsed: 0.0,
                modifiers,
                moved: false,
                long_press_fired: false,
            });
        }
    }

    pub fn on_left_mouse_up(&mut self, px: f32, py: f32, _modifiers: Modifiers) {
        if self.status_bar.is_dragging_volume() {
            self.status_bar.on_mouse_up();
            return;
        }
        if self.state.drag.is_some() {
            if self.state.finish_drag() {
                self.mark_config_dirty();
                self.settings_sync_requested = true;
            }
            self.press = None;
            return;
        }

        // Releasing over a menu row activates it (also the end of macOS press-drag-release).
        let press = self.press.take();
        if self.state.context_menu.is_some() {
            let pressed_in_menu = std::mem::take(&mut self.menu_press);
            let from_long_press = press.is_some_and(|p| p.long_press_fired);
            if pressed_in_menu || from_long_press {
                match self.menu_hit(px, py) {
                    MenuHit::Main(i) => {
                        let activation = self.state.context_menu.as_mut().map(|m| m.activate_main(i));
                        self.handle_activation(activation);
                    }
                    MenuHit::Sub(i) => {
                        let activation = self.state.context_menu.as_mut().map(|m| m.activate_sub(i));
                        self.handle_activation(activation);
                    }
                    MenuHit::Inside | MenuHit::Outside => {}
                }
            }
            return;
        }

        if let Some(press) = press
            && !press.long_press_fired
        {
            let layout = self.state.compute_layout();
            if matches!(layout.hit_test(px, py), HitTarget::Item(hit) if hit == press.item_index) {
                self.activate_dock_item(press.item_index, (px, py), press.modifiers);
            }
        }
    }

    /// Right button released: Windows 11 Jump List menu (Shift = window menu).
    pub fn on_right_click(&mut self, px: f32, py: f32, modifiers: Modifiers) {
        self.press = None;
        if self.status_bar.is_popover_open() {
            self.status_bar.close_popover();
            return;
        }
        if self.state.drag.is_some() {
            return;
        }
        // Inside an open menu: Windows 11 opens a row's own right-click menu (the app name
        // row of a Jump List); anywhere else in the menu it does nothing.
        if self.state.context_menu.is_some() {
            match self.menu_hit(px, py) {
                MenuHit::Outside => {}
                MenuHit::Main(i) => {
                    if let Some(menu) = self.state.context_menu.as_mut() {
                        menu.open_secondary(i);
                    }
                    return;
                }
                _ => return,
            }
        }
        let layout = self.state.compute_layout();
        match layout.hit_test(px, py) {
            HitTarget::Item(idx) => self.open_item_menu(idx, (px, py), modifiers.shift),
            HitTarget::Divider(_) | HitTarget::BackgroundPill => {
                self.open_menu_for(None, (px, py), false);
            }
            HitTarget::None => self.close_menu(),
        }
    }

    /// Middle click: Windows 11 opens a new instance of the app.
    pub fn on_middle_click(&mut self, px: f32, py: f32) {
        if self.state.context_menu.is_some() || self.state.drag.is_some() {
            return;
        }
        let layout = self.state.compute_layout();
        if let HitTarget::Item(idx) = layout.hit_test(px, py)
            && let Some(item) = self.state.items.get(idx).cloned()
        {
            if item.is_app() {
                self.launch_item(&item, false);
            } else {
                self.activate_dock_item(idx, (px, py), Modifiers::NONE);
            }
        }
    }

    /// Keyboard input while the overlay has focus. Returns `true` when handled.
    pub fn on_key(&mut self, key: MenuKey) -> bool {
        if self.state.drag.is_some() && key == MenuKey::Escape {
            self.state.cancel_drag();
            self.press = None;
            return true;
        }
        if let Some(menu) = self.state.context_menu.as_mut() {
            match key {
                MenuKey::Down => menu.move_highlight(true),
                MenuKey::Up => menu.move_highlight(false),
                MenuKey::Home => {
                    menu.highlighted = None;
                    menu.move_highlight(true);
                }
                MenuKey::End => {
                    menu.highlighted = None;
                    menu.move_highlight(false);
                }
                MenuKey::Right => {
                    menu.open_highlighted_submenu();
                }
                MenuKey::Left => {
                    menu.close_submenu();
                }
                MenuKey::Enter => {
                    let activation = menu.activate_highlighted();
                    self.handle_activation(Some(activation));
                }
                MenuKey::Escape => self.close_menu(),
            }
            return true;
        }
        if key == MenuKey::Escape && self.status_bar.is_popover_open() {
            self.status_bar.close_popover();
            return true;
        }
        if key == MenuKey::Escape && self.state.active_stack.is_some() {
            self.state.active_stack = None;
            return true;
        }
        false
    }

    /// The overlay lost activation (Alt+Tab, Win key, another app took focus).
    pub fn on_focus_lost(&mut self) {
        if self.state.context_menu.is_some() {
            self.state.context_menu = None;
        }
        self.status_bar.close_popover();
        // Focus already went elsewhere: nothing to restore.
        self.menu_has_focus = false;
        self.menu_prev_foreground = None;
        self.menu_press = false;
    }

    /// Mouse capture was taken away mid-gesture: cancel press/drag safely.
    pub fn on_capture_lost(&mut self) {
        self.press = None;
        self.status_bar.cancel_drag();
        if self.state.cancel_drag() {
            tracing::debug!("drag cancelled: mouse capture lost");
        }
    }

    /// Focus hand-off the runtime must perform (called after every input event and tick).
    pub fn take_focus_request(&mut self) -> FocusRequest {
        let open = self.state.context_menu.is_some() || self.status_bar.is_popover_open();
        if open && !self.menu_has_focus {
            self.menu_has_focus = true;
            self.focus_request = FocusRequest::TakeForMenu;
        } else if !open && self.menu_has_focus {
            self.menu_has_focus = false;
            let prev = self.menu_prev_foreground.take();
            self.focus_request = if std::mem::take(&mut self.focus_moved_by_action) {
                FocusRequest::None
            } else {
                FocusRequest::RestorePrevious(prev)
            };
        }
        std::mem::take(&mut self.focus_request)
    }

    // ------------------------------------------------------------------------------------
    // Drag & drop from Explorer
    // ------------------------------------------------------------------------------------

    /// Handles files or folders dragged from Windows Explorer onto the Dock.
    pub fn on_external_file_drop(&mut self, paths: &[String], px: f32, py: f32) {
        if paths.is_empty() {
            return;
        }
        let layout = self.state.compute_layout();
        if let HitTarget::Item(idx) = layout.hit_test(px, py)
            && let Some(item) = self.state.items.get(idx).cloned()
        {
            match item.kind {
                // Dropping onto Trash moves the files to the Windows Recycle Bin.
                DockItemKind::Trash => {
                    for path in paths {
                        if let Err(err) = self.os.move_to_recycle_bin(path) {
                            tracing::warn!("failed to recycle {path}: {err}");
                        }
                    }
                    if let Ok(rb) = self.os.query_recycle_bin() {
                        self.state.recycle_bin = rb;
                    }
                    return;
                }
                // Dropping onto an app opens the files with it (macOS & Windows 11).
                _ if item.is_app() => {
                    let exe = self.item_exe_path(&item);
                    if is_executable(&exe) && !item.is_packaged_app() {
                        self.state.trigger_launch_bounce(&item.id);
                        if let Err(err) = self.os.open_with(&exe, paths) {
                            tracing::warn!("failed to open dropped files with {exe}: {err}");
                        }
                    } else {
                        for path in paths {
                            let _ = self.os.launch_command(path, "", false);
                        }
                    }
                    return;
                }
                // Stacks and Win11 buttons are not drop targets (no silent file moves).
                DockItemKind::StackFolder | DockItemKind::System(_) => return,
                _ => {}
            }
        }

        for path_str in paths {
            let path = Path::new(path_str);
            let name = item_display_name(path_str);
            let id = format!("pin_{}", sanitize_id(&name));
            if path.is_dir() {
                self.state.add_stack_folder(StackFolderConfig {
                    id,
                    name,
                    path: path_str.clone(),
                    display_style: StackDisplayStyle::Auto,
                    sort_by: StackSortBy::DateModified,
                    max_items: 24,
                });
            } else {
                self.state.pin_app(PinnedAppConfig {
                    id,
                    name,
                    exec_path: path_str.clone(),
                    args: Vec::new(),
                    icon_override: None,
                    app_user_model_id: None,
                });
            }
        }
        self.resolve_pinned_shortcuts();
        self.config_changed_from_dock(false);
        self.icons_dirty = true;
        self.ensure_item_icons_loaded();
    }

    // ------------------------------------------------------------------------------------
    // Activation (left click)
    // ------------------------------------------------------------------------------------

    fn item_exe_path(&self, item: &DockItem) -> String {
        item.windows
            .iter()
            .map(|w| w.exe_path.clone())
            .find(|p| !p.is_empty())
            .or_else(|| self.state.resolved_pin_exes.get(&item.id).cloned())
            .unwrap_or_else(|| expand_env_path(&item.exec_path).to_string_lossy().to_string())
    }

    /// Windows sorted most-recently-used first.
    fn windows_by_mru<'a>(&self, item: &'a DockItem) -> Vec<&'a dock_core::WindowInfo> {
        let mut wins: Vec<&dock_core::WindowInfo> = item.windows.iter().collect();
        wins.sort_by_key(|w| self.mru.iter().position(|&h| h == w.hwnd).unwrap_or(usize::MAX));
        wins
    }

    fn launch_item(&mut self, item: &DockItem, elevated: bool) {
        self.state.trigger_launch_bounce(&item.id);
        let result = if item.is_packaged_app() && !elevated {
            self.os.launch_aumid(item.aumid.as_deref().unwrap_or_default())
        } else if elevated {
            let args = item.args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ");
            self.os.launch_command(&item.exec_path, &args, true)
        } else {
            self.os.launch_app(&item.exec_path, &item.args)
        };
        if let Err(err) = result {
            tracing::warn!("failed to launch {}: {err}", item.name);
        }
        self.focus_moved_by_action = true;
    }

    /// Focuses (restoring if minimized) a window; Windows 11 plays its own animation.
    fn focus_window(&mut self, hwnd: u64) {
        let _ = self.os.focus_or_restore_window(hwnd);
        self.bump_mru(hwnd);
        self.focus_moved_by_action = true;
    }

    fn minimize_window(&mut self, hwnd: u64) {
        // Snapshot BEFORE minimizing: a minimized window cannot be captured, and its
        // hover preview should keep showing its content.
        self.capture_and_queue_thumbnail(hwnd);
        let _ = self.os.minimize_window(hwnd);
    }

    fn activate_dock_item(&mut self, index: usize, anchor: (f32, f32), modifiers: Modifiers) {
        let Some(item) = self.state.items.get(index).cloned() else {
            return;
        };

        match item.kind {
            DockItemKind::System(button) => {
                let command = match button {
                    SystemButton::Start => ShellCommand::StartMenu,
                    SystemButton::Search => ShellCommand::Search,
                    SystemButton::TaskView => ShellCommand::TaskView,
                    SystemButton::Widgets => ShellCommand::Widgets,
                };
                let _ = self.os.run_shell_command(command);
            }
            DockItemKind::PinnedApp | DockItemKind::RunningApp | DockItemKind::RecentApp => {
                self.state.clear_attention_for_item(&item.id);
                // Win11: Ctrl+Shift+click = run as administrator, Shift+click = new instance.
                if modifiers.ctrl && modifiers.shift {
                    self.launch_item(&item, true);
                    return;
                }
                if modifiers.shift || item.windows.is_empty() {
                    self.launch_item(&item, false);
                    return;
                }
                let foreground = self.os.foreground_window();
                let ordered: Vec<u64> = self.windows_by_mru(&item).iter().map(|w| w.hwnd).collect();
                let app_is_foreground = foreground.is_some_and(|f| ordered.contains(&f));

                // Win11: Ctrl+click cycles through the group's windows.
                if modifiers.ctrl && ordered.len() > 1 {
                    let next = self.next_window_in_cycle(&ordered, foreground);
                    self.focus_window(next);
                    return;
                }

                if ordered.len() == 1 {
                    let hwnd = ordered[0];
                    let minimized = item.windows[0].is_minimized;
                    if app_is_foreground && !minimized {
                        self.minimize_window(hwnd);
                    } else {
                        self.focus_window(hwnd);
                    }
                    return;
                }

                match self.state.config.multi_window_click {
                    MultiWindowClick::LastActive => {
                        let target = if app_is_foreground {
                            self.next_window_in_cycle(&ordered, foreground)
                        } else {
                            ordered[0]
                        };
                        self.focus_window(target);
                    }
                    MultiWindowClick::ShowPreviews => {
                        if self.state.preview_item_id.as_deref() == Some(item.id.as_str()) {
                            self.state.preview_item_id = None;
                        } else {
                            self.state.preview_item_id = Some(item.id.clone());
                            self.state.preview_hide_timer = 0.0;
                        }
                    }
                    MultiWindowClick::AllWindows => {
                        // Least recent first so the most recent window ends up on top.
                        for &hwnd in ordered.iter().rev() {
                            self.focus_window(hwnd);
                        }
                    }
                }
            }
            DockItemKind::StackFolder => {
                let was_open = self
                    .state
                    .active_stack
                    .as_ref()
                    .is_some_and(|st| format!("stack:{}", st.folder_id) == item.id);
                if was_open {
                    self.state.active_stack = None;
                } else {
                    self.open_stack_popup(&item.id, anchor);
                }
            }
            DockItemKind::Trash => {
                let _ = self.os.launch_app("shell:RecycleBinFolder", &[]);
            }
        }
    }

    fn next_window_in_cycle(&self, ordered: &[u64], foreground: Option<u64>) -> u64 {
        match foreground.and_then(|f| ordered.iter().position(|&h| h == f)) {
            // MRU order puts the foreground window first; step to the next most recent one.
            Some(pos) => ordered[(pos + 1) % ordered.len()],
            None => ordered[0],
        }
    }

    fn open_stack_popup(&mut self, item_id: &str, anchor: (f32, f32)) {
        let Some(cfg) = self.state.stack_config_for_item(item_id).cloned() else {
            return;
        };
        let expanded = expand_env_path(&cfg.path);
        let entries = scan_stack_folder(&expanded, cfg.sort_by, cfg.max_items).unwrap_or_default();
        let targets: Vec<(String, u32)> = entries
            .iter()
            .take(24)
            .map(|e| (e.full_path.clone(), STACK_ICON_SIZE))
            .collect();
        self.ensure_file_icons(&targets);
        self.state.open_stack(&cfg.id, entries, anchor);
    }

    // ------------------------------------------------------------------------------------
    // Menus
    // ------------------------------------------------------------------------------------

    fn open_item_menu(&mut self, idx: usize, anchor: (f32, f32), window_menu: bool) {
        self.open_menu_for(Some(idx), anchor, window_menu);
    }

    fn open_menu_for(&mut self, idx: Option<usize>, anchor: (f32, f32), window_menu: bool) {
        // A fresh menu: only an action chosen from *this* menu may skip the focus hand-back.
        self.focus_moved_by_action = false;
        // Remember who had focus before the first menu opened (not the overlay itself).
        if !self.menu_has_focus {
            self.menu_prev_foreground = self
                .os
                .foreground_window()
                .filter(|&h| Some(h) != self.overlay_hwnd);
        }
        let foreground = self.menu_prev_foreground;
        let jump_list = match idx.and_then(|i| self.state.items.get(i)) {
            Some(item) if item.is_app() && !window_menu => {
                let exe = self.item_exe_path(item);
                self.os.query_jump_list(
                    item.aumid.as_deref(),
                    &exe,
                    self.state.config.jump_list_max_items as usize,
                )
            }
            _ => JumpList::default(),
        };
        let entries = self.state.build_menu_entries(idx, &jump_list, foreground, window_menu);
        let layout = self.state.compute_layout();
        let target = idx.and_then(|i| self.state.items.get(i)).map(|it| it.id.clone());
        let rect = idx.and_then(|i| layout.items.get(i)).map(|c| c.icon_rect);
        self.press = None;
        self.state.open_menu(target, anchor, rect, entries);
        self.load_menu_icons();
    }

    fn close_menu(&mut self) {
        self.state.context_menu = None;
        self.menu_press = false;
    }

    fn handle_activation(&mut self, activation: Option<MenuActivation>) {
        if let Some(MenuActivation::Action(action)) = activation {
            let target = self
                .state
                .context_menu
                .as_ref()
                .and_then(|m| m.target_item_id.clone());
            self.close_menu();
            self.execute_menu_action(action, target.as_deref());
        }
    }

    /// Executes a menu action for the menu's target item (`None` = Dock background).
    pub fn execute_menu_action(&mut self, action: MenuAction, target_item_id: Option<&str>) {
        let item = target_item_id.and_then(|id| self.state.items.iter().find(|it| it.id == id).cloned());
        match action {
            MenuAction::LaunchNew => {
                if let Some(item) = item {
                    self.launch_item(&item, false);
                }
            }
            MenuAction::LaunchAsAdmin => {
                if let Some(item) = item {
                    self.launch_item(&item, true);
                }
            }
            MenuAction::OpenJumpEntry(entry) => self.open_jump_entry(item.as_ref(), &entry),
            MenuAction::FocusWindow(hwnd) => self.focus_window(hwnd),
            MenuAction::WindowCommand(hwnd, command) => {
                if command == WindowCommand::Minimize {
                    self.minimize_window(hwnd);
                } else {
                    let _ = self.os.set_window_state(hwnd, command);
                    self.focus_moved_by_action = true;
                }
            }
            MenuAction::CloseWindow(hwnd) => {
                let _ = self.os.close_window(hwnd);
                self.refresh_windows();
            }
            MenuAction::CloseAllWindows => {
                if let Some(item) = item {
                    for win in &item.windows {
                        let _ = self.os.close_window(win.hwnd);
                    }
                    self.refresh_windows();
                }
            }
            MenuAction::MinimizeAllWindows => {
                if let Some(item) = item {
                    for win in item.windows.iter().filter(|w| !w.is_minimized) {
                        self.minimize_window(win.hwnd);
                    }
                }
            }
            MenuAction::ShowAllWindows => {
                if let Some(item) = item {
                    let ordered: Vec<u64> = self.windows_by_mru(&item).iter().map(|w| w.hwnd).collect();
                    for hwnd in ordered.into_iter().rev() {
                        self.focus_window(hwnd);
                    }
                }
            }
            MenuAction::PinToDock => {
                if let Some(item) = item {
                    let exe = if item.is_packaged_app() {
                        item.exec_path.clone()
                    } else {
                        self.item_exe_path(&item)
                    };
                    self.state.pin_app(PinnedAppConfig {
                        id: format!("pin_{}", sanitize_id(&item.app_id)),
                        name: item.name.clone(),
                        exec_path: exe,
                        args: item.args.clone(),
                        icon_override: None,
                        app_user_model_id: item.aumid.clone(),
                    });
                    self.config_changed_from_dock(false);
                    self.icons_dirty = true;
                    self.ensure_item_icons_loaded();
                }
            }
            MenuAction::UnpinFromDock => {
                if let Some(id) = target_item_id {
                    // A running app stays in the Dock (as unpinned); no poof for it.
                    let running = item.as_ref().is_some_and(|i| i.is_running());
                    let poof = if running { None } else { self.state.cursor_pos };
                    self.state.unpin_app(id, poof);
                    self.config_changed_from_dock(false);
                }
            }
            MenuAction::OpenFileLocation => {
                if let Some(item) = item {
                    let exe = self.item_exe_path(&item);
                    let _ = self.os.show_in_explorer(&exe);
                    self.focus_moved_by_action = true;
                }
            }
            MenuAction::OpenProperties => {
                if let Some(item) = item {
                    // Properties of the pinned shortcut itself when there is one (Win11).
                    let path = if item.exec_path.trim().to_ascii_lowercase().ends_with(".lnk") {
                        expand_env_path(&item.exec_path).to_string_lossy().into_owned()
                    } else {
                        self.item_exe_path(&item)
                    };
                    if let Err(err) = self.os.show_properties(&path) {
                        tracing::warn!("failed to open properties of {path}: {err}");
                    }
                    self.focus_moved_by_action = true;
                }
            }
            MenuAction::OpenStackFolder => {
                if let Some(cfg) = target_item_id.and_then(|id| self.state.stack_config_for_item(id).cloned()) {
                    let _ = self.os.launch_app(&expand_env_path(&cfg.path).to_string_lossy(), &[]);
                    self.focus_moved_by_action = true;
                }
            }
            MenuAction::SetStackDisplay(style) => {
                if let Some(id) = target_item_id
                    && self.state.update_stack(id, |s| s.display_style = style)
                {
                    self.config_changed_from_dock(false);
                }
            }
            MenuAction::SetStackSort(sort) => {
                if let Some(id) = target_item_id
                    && self.state.update_stack(id, |s| s.sort_by = sort)
                {
                    self.config_changed_from_dock(false);
                }
            }
            MenuAction::RemoveStack => {
                if let Some(id) = target_item_id
                    && self.state.remove_stack(id)
                {
                    self.config_changed_from_dock(true);
                }
            }
            MenuAction::OpenTrash => {
                let _ = self.os.launch_app("shell:RecycleBinFolder", &[]);
                self.focus_moved_by_action = true;
            }
            MenuAction::EmptyTrash => {
                if let Err(err) = self.os.empty_recycle_bin() {
                    tracing::warn!("failed to empty the Recycle Bin: {err}");
                }
                if let Ok(rb) = self.os.query_recycle_bin() {
                    self.state.recycle_bin = rb;
                }
            }
            MenuAction::ToggleAutoHide => {
                self.state.config.auto_hide = !self.state.config.auto_hide;
                self.config_changed_from_dock(true);
            }
            MenuAction::ToggleMagnification => {
                self.state.config.magnification_enabled = !self.state.config.magnification_enabled;
                self.config_changed_from_dock(false);
            }
            MenuAction::SetPosition(position) => {
                if self.state.config.position != position {
                    let mut cfg = self.state.config.clone();
                    cfg.position = position;
                    self.state.apply_config(cfg);
                    self.config_changed_from_dock(true);
                }
            }
            MenuAction::HideSystemButton(button) => {
                self.state.set_system_button_visible(button, false);
                self.config_changed_from_dock(false);
            }
            MenuAction::OpenDockSettings => {
                self.open_settings_requested = true;
                self.focus_moved_by_action = true;
            }
            MenuAction::Shell(command) => {
                if let Err(err) = self.os.run_shell_command(command) {
                    tracing::warn!("shell command {command:?} failed: {err}");
                }
                self.focus_moved_by_action = true;
            }
            MenuAction::QuitDock => {
                self.flush_config_save();
                self.request_restore_taskbar();
                self.quit_requested = true;
            }
        }
    }

    /// Jump List entry: tasks/links run their command line, Recent documents open with the app
    /// the list belongs to (a VS Code recent folder must not open in Explorer).
    fn open_jump_entry(&mut self, item: Option<&DockItem>, entry: &JumpListEntry) {
        let is_command = !entry.args.is_empty() || is_executable(&entry.target);
        let app_exe = item
            .filter(|i| !i.is_packaged_app())
            .map(|i| self.item_exe_path(i))
            .filter(|exe| is_executable(exe));
        let result = match (is_command, app_exe) {
            (true, _) => self.os.launch_command(&entry.target, &entry.args, false),
            (false, Some(exe)) => self.os.open_with(&exe, std::slice::from_ref(&entry.target)),
            (false, None) => self.os.launch_command(&entry.target, "", false),
        };
        if let Err(err) = result {
            tracing::warn!("failed to open jump list entry {}: {err}", entry.title);
        }
        if let Some(item) = item {
            self.state.trigger_launch_bounce(&item.id);
        }
        self.focus_moved_by_action = true;
    }

    // ------------------------------------------------------------------------------------
    // Frame
    // ------------------------------------------------------------------------------------

    fn capture_and_queue_thumbnail(&mut self, hwnd: u64) {
        if let Ok(Some(img)) = self.os.capture_window_rgba(hwnd) {
            let scaled = img.downscale_to_fit(MAX_THUMBNAIL_WIDTH, MAX_THUMBNAIL_HEIGHT);
            self.pending_thumbnail_uploads.retain(|(h, _)| *h != hwnd);
            self.pending_thumbnail_uploads.push((hwnd, scaled));
            self.cached_thumbnail_hwnds.insert(hwnd);
        }
    }

    fn refresh_preview_thumbnails_if_needed(&mut self) {
        if self.state.preview_item_id == self.last_preview_item_id {
            return;
        }
        self.last_preview_item_id = self.state.preview_item_id.clone();
        let Some(ref item_id) = self.last_preview_item_id else {
            return;
        };
        let hwnds_to_capture: Vec<u64> = self
            .state
            .items
            .iter()
            .find(|it| &it.id == item_id)
            .map(|it| {
                it.windows
                    .iter()
                    .take(6)
                    .filter(|w| !w.is_minimized)
                    .map(|w| w.hwnd)
                    .collect()
            })
            .unwrap_or_default();
        for hwnd in hwnds_to_capture {
            self.capture_and_queue_thumbnail(hwnd);
        }
    }

    fn update_press(&mut self, dt: f32) -> bool {
        let Some(press) = self.press.as_mut() else {
            return false;
        };
        if press.moved || press.long_press_fired || self.state.drag.is_some() {
            return false;
        }
        press.elapsed += dt.max(0.0);
        if press.elapsed >= LONG_PRESS_SECS {
            press.long_press_fired = true;
            let (idx, anchor) = (press.item_index, press.start);
            let keep = *press;
            self.open_item_menu(idx, anchor, false);
            // open_menu_for clears the press; keep it so the release can pick a row.
            self.press = Some(keep);
            return true;
        }
        true
    }

    /// Advances physics & builds the GPU scene snapshot. Returns `true` when animation is active.
    pub fn tick_and_build_scene(&mut self, dt: f32) -> bool {
        let settings_changed = self.drain_settings_events();
        let pressing = self.update_press(dt);
        if let Some(remaining) = self.save_pending.as_mut() {
            *remaining -= dt.max(0.0);
            if *remaining <= 0.0 {
                self.save_pending = None;
                self.save_config();
            }
        }
        self.ensure_item_icons_loaded();
        let popover_anim = self.status_bar.tick(dt, Instant::now(), self.os.as_ref());
        self.state.status_popover_open = self.status_bar.is_popover_open();
        let animating = self.state.tick(dt);
        self.refresh_preview_thumbnails_if_needed();
        let layout = self.state.compute_layout();
        let now = Local::now();
        let status_bar = if self.state.config.show_status_pill {
            self.last_clock_minute = Some(now.timestamp().div_euclid(60));
            Some(self.status_bar.build_scene(
                self.state.screen_width,
                self.state.config.window_gap,
                now,
                self.state.config.clock_24h,
                &self.atlas,
                self.state.cursor_pos,
            ))
        } else {
            self.last_clock_minute = None;
            self.status_bar.close_popover();
            None
        };
        let status_popover_model = status_bar.as_ref().and_then(|bar| {
            self.status_bar.build_popover_model(
                bar,
                self.state.config.window_gap,
                now,
                self.state.config.clock_24h,
            )
        });
        let scene = build_dock_scene_full(
            &self.state,
            &layout,
            &mut self.atlas,
            status_bar.as_ref(),
            status_popover_model.as_ref(),
            Some(&self.cached_thumbnail_hwnds),
        );
        self.state.preview_hold_rect = scene
            .window_preview
            .as_ref()
            .map(|pv| pv.container_rect.union(&pv.hover_bridge_rect));
        self.last_scene = Some(scene);
        // Hidden tray icons and notifications anchor under the top icons.
        let anchor = status_bar
            .as_ref()
            .and_then(|bar| StatusBarController::flyout_anchor(bar, self.atlas.text_scale()));
        if anchor != self.flyout_anchor {
            self.os.set_status_flyout_anchor(anchor);
            self.flyout_anchor = anchor;
        }
        self.last_status_bar = status_bar;
        animating || popover_anim || settings_changed || pressing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dock_core::{JumpListCategory, Rect, WindowInfo};
    use dock_render::MenuRowLayout;
    use dock_win32::MockOsBridge;

    fn make_controller() -> (DockController, Arc<MockOsBridge>, PathBuf) {
        let mock = Arc::new(MockOsBridge::new());
        let dir = std::env::temp_dir().join(format!(
            "dock_ctrl_test_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let cfg_path = dir.join("config.toml");
        let ctrl = DockController::new(
            mock.clone(),
            DockConfig::default(),
            cfg_path.clone(),
            r"C:\Program Files\dock-win11\dock-win11.exe".into(),
        );
        (ctrl, mock, dir)
    }

    fn window(hwnd: u64, title: &str, exe: &str, focused: bool) -> WindowInfo {
        WindowInfo {
            hwnd,
            title: title.into(),
            app_id: exe.rsplit('\\').next().unwrap().to_ascii_lowercase(),
            aumid: None,
            exe_path: exe.into(),
            is_minimized: false,
            is_focused: focused,
            rect: Rect::new(100.0, 100.0, 1000.0, 700.0),
        }
    }

    fn item_center(ctrl: &DockController, id: &str) -> (f32, f32) {
        let layout = ctrl.state.compute_layout();
        let idx = ctrl.state.items.iter().position(|i| i.id == id).unwrap();
        let r = layout.items[idx].icon_rect;
        (r.center_x(), r.center_y())
    }

    fn click(ctrl: &mut DockController, (x, y): (f32, f32), mods: Modifiers) {
        ctrl.on_left_mouse_down(x, y, mods);
        ctrl.on_left_mouse_up(x, y, mods);
    }

    fn menu_rows(ctrl: &mut DockController) -> Vec<MenuRowLayout> {
        ctrl.tick_and_build_scene(0.016);
        ctrl.last_scene.as_ref().unwrap().context_menu.as_ref().unwrap().rows.clone()
    }

    fn row_labeled(ctrl: &mut DockController, label: &str) -> MenuRowLayout {
        let rows = menu_rows(ctrl);
        let menu = ctrl.state.context_menu.as_ref().unwrap();
        rows.into_iter()
            .find(|r| menu.entries[r.index].as_item().is_some_and(|i| i.label == label))
            .unwrap_or_else(|| panic!("menu row {label:?} not found"))
    }

    fn labels(ctrl: &DockController) -> Vec<String> {
        ctrl.state
            .context_menu
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .map(|e| match e {
                MenuEntry::Header(h) => format!("#{h}"),
                MenuEntry::Item(i) => i.label.clone(),
                MenuEntry::Separator => "---".into(),
            })
            .collect()
    }

    fn click_row(ctrl: &mut DockController, label: &str) {
        let row = row_labeled(ctrl, label);
        click(ctrl, (row.rect.center_x(), row.rect.center_y()), Modifiers::NONE);
    }

    #[test]
    fn lifecycle_hides_taskbar_launches_app_minimizes_and_restores_on_quit() {
        let (mut ctrl, mock, dir) = make_controller();
        assert!(mock.state.lock().taskbar_hidden);
        assert!(mock.state.lock().autostart_enabled);

        // Click unlaunched pinned app (edge) -> launches + starts bounce
        let edge = item_center(&ctrl, "edge");
        assert!(ctrl.is_point_interactive(edge.0, edge.1));
        assert!(!ctrl.is_point_interactive(50.0, 50.0));
        click(&mut ctrl, edge, Modifiers::NONE);
        assert_eq!(mock.state.lock().launched_apps.len(), 1);
        let edge_idx = ctrl.state.items.iter().position(|i| i.id == "edge").unwrap();
        assert!(ctrl.state.items[edge_idx].bounce.is_some());

        // Edge opens focused -> clicking minimizes it at once (Windows animates it)
        mock.state.lock().windows.push(window(501, "Edge", r"C:\msedge.exe", true));
        ctrl.poll_os_state();
        click(&mut ctrl, edge, Modifiers::NONE);
        assert_eq!(mock.state.lock().minimized_hwnds, vec![501]);
        assert!(ctrl.cached_thumbnail_hwnds.contains(&501), "snapshot kept for the preview");

        // Clicking again restores it at once
        ctrl.poll_os_state();
        click(&mut ctrl, edge, Modifiers::NONE);
        assert_eq!(mock.state.lock().focused_hwnds, vec![501]);

        // Right-click background -> "Sair do dock-win11" restores the taskbar
        let pill = ctrl.state.compute_layout().pill_rect;
        ctrl.on_right_click(pill.x + 2.0, pill.y + 2.0, Modifiers::NONE);
        click_row(&mut ctrl, "Sair do Win Dock Island");
        assert!(ctrl.quit_requested);
        assert!(!mock.state.lock().taskbar_hidden);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn app_menu_shows_windows11_jump_list_and_runs_its_entries() {
        let (mut ctrl, mock, dir) = make_controller();
        mock.state.lock().jump_lists.insert(
            "msedge.exe".into(),
            JumpList {
                categories: vec![JumpListCategory {
                    title: "Recente".into(),
                    entries: vec![JumpListEntry {
                        title: "relatorio.pdf".into(),
                        target: r"C:\Docs\relatorio.pdf".into(),
                        args: String::new(),
                        is_folder: false,
                    }],
                }],
                tasks: vec![JumpListEntry {
                    title: "Nova janela InPrivate".into(),
                    target: r"C:\msedge.exe".into(),
                    args: "--inprivate".into(),
                    is_folder: false,
                }],
            },
        );
        mock.state.lock().windows = vec![
            window(11, "GitHub", r"C:\msedge.exe", true),
            window(12, "Docs", r"C:\msedge.exe", false),
        ];
        ctrl.poll_os_state();
        let edge = item_center(&ctrl, "edge");
        ctrl.on_right_click(edge.0, edge.1, Modifiers::NONE);
        assert_eq!(
            labels(&ctrl),
            vec![
                "#Recente",
                "relatorio.pdf",
                "---",
                "#Tarefas",
                "Nova janela InPrivate",
                "---",
                "Microsoft Edge",
                "Desafixar do Dock",
                "Fechar todas as janelas",
            ]
        );
        // Menu sits above the icon, takes keyboard focus and catches outside clicks
        let menu_rect = ctrl.last_scene.as_ref().unwrap().context_menu.as_ref().map(|m| m.container_rect);
        ctrl.tick_and_build_scene(0.016);
        let menu_rect = menu_rect.unwrap_or(ctrl.last_scene.as_ref().unwrap().context_menu.as_ref().unwrap().container_rect);
        assert!(menu_rect.bottom() <= ctrl.state.compute_layout().pill_rect.y);
        assert_eq!(ctrl.take_focus_request(), FocusRequest::TakeForMenu);
        assert!(ctrl.is_point_interactive(10.0, 10.0));

        // Task runs its command line; the menu closes without restoring focus (app launched)
        click_row(&mut ctrl, "Nova janela InPrivate");
        assert!(ctrl.state.context_menu.is_none());
        assert_eq!(
            mock.state.lock().launched_commands.last().unwrap(),
            &(r"C:\msedge.exe".to_string(), "--inprivate".to_string(), false)
        );
        assert_eq!(ctrl.take_focus_request(), FocusRequest::None);

        // Recent document opens with the app the Jump List belongs to
        ctrl.on_right_click(edge.0, edge.1, Modifiers::NONE);
        click_row(&mut ctrl, "relatorio.pdf");
        assert_eq!(
            mock.state.lock().launched_commands.last().unwrap(),
            &(r"C:\msedge.exe".to_string(), r"C:\Docs\relatorio.pdf".to_string(), false)
        );

        // "Fechar todas as janelas" closes both
        ctrl.on_right_click(edge.0, edge.1, Modifiers::NONE);
        click_row(&mut ctrl, "Fechar todas as janelas");
        assert_eq!(mock.state.lock().closed_hwnds, vec![11, 12]);

        // Clicking outside the menu dismisses it and hands focus back
        ctrl.on_right_click(edge.0, edge.1, Modifiers::NONE);
        assert_eq!(ctrl.take_focus_request(), FocusRequest::TakeForMenu);
        ctrl.tick_and_build_scene(0.016);
        click(&mut ctrl, (5.0, 5.0), Modifiers::NONE);
        assert!(ctrl.state.context_menu.is_none());
        assert!(matches!(ctrl.take_focus_request(), FocusRequest::RestorePrevious(_)));
        assert!(mock.state.lock().launched_apps.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn submenus_shift_window_menu_start_win_x_and_keyboard_navigation() {
        let (mut ctrl, mock, dir) = make_controller();
        mock.state.lock().windows = vec![window(21, "Notas", r"C:\Windows\notepad.exe", false)];
        ctrl.poll_os_state();

        // Win11: right-click the app name row -> "Executar como administrador"
        let notepad = item_center(&ctrl, "notepad");
        ctrl.on_right_click(notepad.0, notepad.1, Modifiers::NONE);
        let name_label = ctrl.state.items.iter().find(|i| i.id == "notepad").unwrap().name.clone();
        let app_row = row_labeled(&mut ctrl, &name_label);
        ctrl.on_mouse_move(app_row.rect.center_x(), app_row.rect.center_y());
        ctrl.on_right_click(app_row.rect.center_x(), app_row.rect.center_y(), Modifiers::NONE);
        ctrl.tick_and_build_scene(0.016);
        let sub = ctrl.last_scene.as_ref().unwrap().context_menu.as_ref().unwrap().submenu.clone().unwrap();
        let sub_entries = ctrl.state.context_menu.as_ref().unwrap().submenu_entries().unwrap().to_vec();
        let admin = sub
            .rows
            .iter()
            .find(|r| sub_entries[r.index].as_item().unwrap().label == "Executar como administrador")
            .unwrap();
        click(&mut ctrl, (admin.rect.center_x(), admin.rect.center_y()), Modifiers::NONE);
        assert!(mock.state.lock().launched_commands.last().unwrap().2, "elevated launch");

        // Shift+right-click: Windows 11 window menu
        ctrl.on_right_click(notepad.0, notepad.1, Modifiers::SHIFT);
        assert_eq!(labels(&ctrl), vec!["Restaurar", "Minimizar", "Maximizar", "---", "Fechar janela"]);
        click_row(&mut ctrl, "Maximizar");
        assert_eq!(mock.state.lock().window_commands, vec![(21, WindowCommand::Maximize)]);

        // Start: click opens Start, right-click opens the Win+X menu
        let start = item_center(&ctrl, "system:start");
        click(&mut ctrl, start, Modifiers::NONE);
        assert_eq!(mock.state.lock().shell_commands, vec![ShellCommand::StartMenu]);
        ctrl.on_right_click(start.0, start.1, Modifiers::NONE);
        click_row(&mut ctrl, "Gerenciador de Dispositivos");
        assert_eq!(mock.state.lock().shell_commands.last(), Some(&ShellCommand::DeviceManager));

        // Task View click + "Ocultar do Dock"
        let task_view = item_center(&ctrl, "system:taskview");
        click(&mut ctrl, task_view, Modifiers::NONE);
        assert_eq!(mock.state.lock().shell_commands.last(), Some(&ShellCommand::TaskView));
        ctrl.on_right_click(task_view.0, task_view.1, Modifiers::NONE);
        click_row(&mut ctrl, "Ocultar do Dock");
        assert!(!ctrl.state.config.show_task_view_button);
        assert!(ctrl.settings_sync_requested);

        // Keyboard: background menu, Down + Enter toggles the first item ("Ocultar automaticamente")
        let pill = ctrl.state.compute_layout().pill_rect;
        ctrl.on_right_click(pill.x + 2.0, pill.y + 2.0, Modifiers::NONE);
        assert!(ctrl.on_key(MenuKey::Down));
        assert!(ctrl.on_key(MenuKey::Enter));
        assert!(ctrl.state.config.auto_hide);
        assert!(ctrl.state.context_menu.is_none());
        // Right arrow opens "Posição na tela", Enter picks "Esquerda"
        ctrl.on_right_click(pill.x + 2.0, pill.y + 2.0, Modifiers::NONE);
        for _ in 0..3 {
            ctrl.on_key(MenuKey::Down);
        }
        assert!(ctrl.on_key(MenuKey::Right));
        assert!(ctrl.on_key(MenuKey::Enter));
        assert_eq!(ctrl.state.config.position, dock_core::DockPosition::Left);
        // Esc closes; focus loss closes without asking to restore focus
        let pill = ctrl.state.compute_layout().pill_rect;
        ctrl.on_right_click(pill.x + 2.0, pill.y + 2.0, Modifiers::NONE);
        assert!(ctrl.on_key(MenuKey::Escape));
        assert!(ctrl.state.context_menu.is_none());
        ctrl.on_right_click(pill.x + 2.0, pill.y + 2.0, Modifiers::NONE);
        let _ = ctrl.take_focus_request();
        ctrl.on_focus_lost();
        assert!(ctrl.state.context_menu.is_none());
        assert_eq!(ctrl.take_focus_request(), FocusRequest::None);
        assert!(!ctrl.on_key(MenuKey::Down));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn long_press_opens_menu_and_release_over_a_row_activates_it() {
        let (mut ctrl, mock, dir) = make_controller();
        let edge = item_center(&ctrl, "edge");
        ctrl.on_left_mouse_down(edge.0, edge.1, Modifiers::NONE);
        assert!(ctrl.wants_mouse_capture());
        // Not yet: a short hold is still a click
        assert!(ctrl.tick_and_build_scene(LONG_PRESS_SECS * 0.5));
        assert!(ctrl.state.context_menu.is_none());
        ctrl.tick_and_build_scene(LONG_PRESS_SECS * 0.6);
        assert!(ctrl.state.context_menu.is_some(), "long press opens the menu");

        // Releasing on the icon keeps the menu open and does NOT launch the app
        ctrl.on_left_mouse_up(edge.0, edge.1, Modifiers::NONE);
        assert!(ctrl.state.context_menu.is_some());
        assert!(mock.state.lock().launched_apps.is_empty());

        // Press-drag-release onto a row (macOS) activates it
        ctrl.close_menu();
        ctrl.on_left_mouse_down(edge.0, edge.1, Modifiers::NONE);
        ctrl.tick_and_build_scene(LONG_PRESS_SECS + 0.05);
        let row = row_labeled(&mut ctrl, "Microsoft Edge");
        ctrl.on_mouse_move(row.rect.center_x(), row.rect.center_y());
        ctrl.on_left_mouse_up(row.rect.center_x(), row.rect.center_y(), Modifiers::NONE);
        assert!(ctrl.state.context_menu.is_none());
        assert_eq!(mock.state.lock().launched_apps.len(), 1);

        // Moving before the delay starts a drag instead (pinned apps only)
        ctrl.on_left_mouse_down(edge.0, edge.1, Modifiers::NONE);
        ctrl.on_mouse_move(edge.0 + 40.0, edge.1);
        assert!(ctrl.state.drag.is_some());
        ctrl.tick_and_build_scene(1.0);
        assert!(ctrl.state.context_menu.is_none());
        assert!(ctrl.on_key(MenuKey::Escape), "Esc cancels the drag");
        assert!(ctrl.state.drag.is_none());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn windows11_click_modifiers_and_multi_window_modes() {
        let (mut ctrl, mock, dir) = make_controller();
        let exe = r"C:\Windows\notepad.exe";
        mock.state.lock().windows = vec![
            window(31, "A", exe, false),
            window(32, "B", exe, false),
            window(33, "C", exe, false),
        ];
        mock.state.lock().foreground = Some(999);
        ctrl.poll_os_state();
        // Activation order: 33 most recent, then 32, then 31
        for h in [31, 32, 33] {
            ctrl.on_shell_event(ShellEvent::WindowActivated(h));
        }
        let notepad = item_center(&ctrl, "notepad");

        // Last-active mode: first click focuses the most recent window...
        click(&mut ctrl, notepad, Modifiers::NONE);
        assert_eq!(mock.state.lock().focused_hwnds.last(), Some(&33));
        // ...clicking again while it is in front cycles to the next one
        mock.state.lock().foreground = Some(33);
        click(&mut ctrl, notepad, Modifiers::NONE);
        assert_eq!(mock.state.lock().focused_hwnds.last(), Some(&32));

        // Ctrl+click cycles too; Shift+click and middle click open a new instance
        mock.state.lock().foreground = Some(32);
        click(&mut ctrl, notepad, Modifiers::CTRL);
        assert_eq!(mock.state.lock().focused_hwnds.last(), Some(&33));
        click(&mut ctrl, notepad, Modifiers::SHIFT);
        ctrl.on_middle_click(notepad.0, notepad.1);
        assert_eq!(mock.state.lock().launched_apps.len(), 2);
        click(&mut ctrl, notepad, Modifiers::CTRL_SHIFT);
        assert!(mock.state.lock().launched_commands.last().unwrap().2);

        // All-windows mode brings every window forward, most recent last (on top)
        ctrl.state.config.multi_window_click = MultiWindowClick::AllWindows;
        mock.state.lock().focused_hwnds.clear();
        mock.state.lock().foreground = Some(999);
        click(&mut ctrl, notepad, Modifiers::NONE);
        assert_eq!(mock.state.lock().focused_hwnds.len(), 3);
        assert_eq!(mock.state.lock().focused_hwnds.last(), ctrl.mru.first());

        // Preview mode toggles the thumbnails instead
        ctrl.state.config.multi_window_click = MultiWindowClick::ShowPreviews;
        mock.state.lock().focused_hwnds.clear();
        click(&mut ctrl, notepad, Modifiers::NONE);
        assert_eq!(ctrl.state.preview_item_id.as_deref(), Some("notepad"));
        assert!(mock.state.lock().focused_hwnds.is_empty());

        // Attention: a background flash bounces, activation stops it
        ctrl.on_shell_event(ShellEvent::Flash(31));
        let idx = ctrl.state.item_index_for_window(31).unwrap();
        assert!(ctrl.state.items[idx].bounce.is_some_and(|b| b.is_attention && !b.stopping));
        ctrl.on_shell_event(ShellEvent::WindowActivated(31));
        assert!(ctrl.state.items[idx].bounce.is_some_and(|b| b.stopping));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_merge_keeps_pins_saves_debounced_and_autostart_written_once() {
        let (mut ctrl, mock, dir) = make_controller();
        assert_eq!(mock.state.lock().set_autostart_calls, 1);

        // Settings window holds a stale draft; the Dock unpins notepad meanwhile
        let stale = ctrl.state.config.clone();
        let notepad = item_center(&ctrl, "notepad");
        ctrl.on_right_click(notepad.0, notepad.1, Modifiers::NONE);
        click_row(&mut ctrl, "Desafixar do Dock");
        assert!(!ctrl.state.config.pinned_apps.iter().any(|p| p.id == "notepad"));

        let mut changed = stale;
        changed.icon_size = 70.0;
        ctrl.settings_tx.send(SettingsEvent::ConfigChanged(changed)).unwrap();
        assert!(ctrl.tick_and_build_scene(0.016));
        assert_eq!(ctrl.state.config.icon_size, 70.0);
        assert!(!ctrl.state.config.pinned_apps.iter().any(|p| p.id == "notepad"), "pins kept");
        assert_eq!(mock.state.lock().set_autostart_calls, 1, "Run key untouched");

        // Nothing on disk until the debounce elapses
        assert!(ctrl.has_pending_save());
        assert!(!ctrl.config_path.exists());
        ctrl.tick_and_build_scene(SAVE_DEBOUNCE_SECS + 0.1);
        assert!(!ctrl.has_pending_save());
        let saved = DockConfig::from_toml(&std::fs::read_to_string(&ctrl.config_path).unwrap()).unwrap();
        assert_eq!(saved.icon_size, 70.0);

        // Toggling autostart writes the Run key once
        let mut no_autostart = ctrl.state.config.clone();
        no_autostart.start_with_windows = false;
        ctrl.settings_tx.send(SettingsEvent::ConfigChanged(no_autostart)).unwrap();
        ctrl.settings_tx.send(SettingsEvent::RestoreNativeTaskbarNow).unwrap();
        ctrl.settings_tx.send(SettingsEvent::CloseRequested).unwrap();
        ctrl.tick_and_build_scene(0.016);
        assert_eq!(mock.state.lock().set_autostart_calls, 2);
        assert!(!mock.state.lock().autostart_enabled);
        assert!(!mock.state.lock().taskbar_hidden);
        assert!(!ctrl.has_pending_save(), "closing settings flushes the save");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn external_drops_trash_open_with_app_stack_and_pin() {
        let (mut ctrl, mock, dir) = make_controller();
        std::fs::create_dir_all(&dir).unwrap();

        // Onto Trash -> Recycle Bin
        let trash = item_center(&ctrl, "system:trash");
        ctrl.on_external_file_drop(&[r"C:\Temp\old.log".into()], trash.0, trash.1);
        assert_eq!(mock.state.lock().trashed_paths.len(), 1);
        assert_eq!(ctrl.state.recycle_bin.item_count, 1);

        // Trash menu -> Esvaziar Lixeira
        ctrl.on_right_click(trash.0, trash.1, Modifiers::NONE);
        click_row(&mut ctrl, "Esvaziar Lixeira");
        assert!(ctrl.state.recycle_bin.is_empty());

        // Onto an app -> opened with it
        let notepad = item_center(&ctrl, "notepad");
        ctrl.on_external_file_drop(&[r"C:\Docs\notas de aula.txt".into()], notepad.0, notepad.1);
        let (target, args, _) = mock.state.lock().launched_commands.last().cloned().unwrap();
        assert!(target.to_ascii_lowercase().ends_with("notepad.exe"));
        assert_eq!(args, r#""C:\Docs\notas de aula.txt""#);

        // Onto a Stack -> ignored (no silent file moves)
        let pins_before = ctrl.state.config.pinned_apps.len();
        let stack = item_center(&ctrl, "stack:downloads");
        ctrl.on_external_file_drop(&[r"C:\x.txt".into()], stack.0, stack.1);
        assert_eq!(ctrl.state.config.pinned_apps.len(), pins_before);

        // Elsewhere -> folder becomes a Stack, exe gets pinned
        let folder_path = dir.join("Projects");
        std::fs::create_dir_all(&folder_path).unwrap();
        ctrl.on_external_file_drop(
            &[folder_path.to_string_lossy().to_string(), r"C:\Tools\app.exe".into()],
            100.0,
            100.0,
        );
        assert!(ctrl.state.config.stacks.iter().any(|s| s.name == "Projects"));
        assert!(ctrl.state.config.pinned_apps.iter().any(|p| p.name == "app"));

        // Unpinned running app -> "Fixar no Dock" keeps its AUMID
        let mut spotify = window(888, "Spotify", r"C:\Spotify\Spotify.exe", false);
        spotify.aumid = Some("Spotify.Desktop".into());
        mock.state.lock().windows.push(spotify);
        ctrl.poll_os_state();
        let run_id = ctrl
            .state
            .items
            .iter()
            .find(|i| i.kind == DockItemKind::RunningApp)
            .unwrap()
            .id
            .clone();
        let run = item_center(&ctrl, &run_id);
        ctrl.on_right_click(run.0, run.1, Modifiers::NONE);
        click_row(&mut ctrl, "Fixar no Dock");
        let pinned = ctrl.state.config.pinned_apps.iter().find(|p| p.exec_path.contains("Spotify")).unwrap();
        assert_eq!(pinned.app_user_model_id.as_deref(), Some("Spotify.Desktop"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stack_popup_click_menu_and_window_preview_click() {
        let (mut ctrl, mock, dir) = make_controller();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("doc.txt"), b"hello").unwrap();

        ctrl.state.config.stacks[0].path = dir.to_string_lossy().to_string();
        ctrl.state.apply_config(ctrl.state.config.clone());
        let stack = item_center(&ctrl, "stack:downloads");
        click(&mut ctrl, stack, Modifiers::NONE);
        assert!(ctrl.state.active_stack.is_some());

        // Advance stack popup animation & click entry
        for _ in 0..30 {
            ctrl.tick_and_build_scene(1.0 / 60.0);
        }
        let popup = ctrl.last_scene.as_ref().unwrap().stack_popup.clone().unwrap();
        let card = popup.cards[0].rect;
        assert!(ctrl.is_point_interactive(card.center_x(), card.center_y()));
        click(&mut ctrl, (card.center_x(), card.center_y()), Modifiers::NONE);
        assert!(ctrl.state.active_stack.is_none());
        assert_eq!(mock.state.lock().launched_apps.len(), 1);

        // "Abrir no Explorador" button, then a click elsewhere just dismisses
        click(&mut ctrl, stack, Modifiers::NONE);
        for _ in 0..30 {
            ctrl.tick_and_build_scene(1.0 / 60.0);
        }
        let open = ctrl.last_scene.as_ref().unwrap().stack_popup.clone().unwrap().open_folder_rect.unwrap();
        click(&mut ctrl, (open.center_x(), open.center_y()), Modifiers::NONE);
        assert_eq!(mock.state.lock().launched_apps.len(), 2);
        click(&mut ctrl, stack, Modifiers::NONE);
        ctrl.tick_and_build_scene(0.016);
        click(&mut ctrl, (10.0, 10.0), Modifiers::NONE);
        assert!(ctrl.state.active_stack.is_none());

        // Stack menu: sort by name, then remove from Dock
        ctrl.on_right_click(stack.0, stack.1, Modifiers::NONE);
        let sort = row_labeled(&mut ctrl, "Ordenar por");
        ctrl.on_mouse_move(sort.rect.center_x(), sort.rect.center_y());
        ctrl.tick_and_build_scene(0.016);
        let sub = ctrl.last_scene.as_ref().unwrap().context_menu.as_ref().unwrap().submenu.clone().unwrap();
        click(&mut ctrl, (sub.rows[0].rect.center_x(), sub.rows[0].rect.center_y()), Modifiers::NONE);
        assert_eq!(ctrl.state.config.stacks[0].sort_by, StackSortBy::Name);
        ctrl.on_right_click(stack.0, stack.1, Modifiers::NONE);
        click_row(&mut ctrl, "Remover do Dock");
        assert!(ctrl.state.config.stacks.is_empty());

        // Hover running app -> window preview close & focus
        mock.state.lock().windows.push(window(700, "WinA", r"C:\msedge.exe", false));
        ctrl.poll_os_state();
        let edge = item_center(&ctrl, "edge");
        ctrl.on_mouse_move(edge.0, edge.1);
        ctrl.tick_and_build_scene(0.016);
        let pv = ctrl.last_scene.as_ref().unwrap().window_preview.clone().unwrap();
        assert!(ctrl.is_point_interactive(pv.container_rect.center_x(), pv.container_rect.center_y()));
        assert!(ctrl.is_point_interactive(pv.hover_bridge_rect.center_x(), pv.hover_bridge_rect.center_y()));

        // Moving cursor up across the hover bridge into the preview card keeps the preview open
        ctrl.on_mouse_move(pv.hover_bridge_rect.center_x(), pv.hover_bridge_rect.center_y());
        ctrl.tick_and_build_scene(0.016);
        assert!(ctrl.last_scene.as_ref().unwrap().window_preview.is_some());
        ctrl.on_mouse_move(pv.cards[0].card_rect.center_x(), pv.cards[0].card_rect.center_y());
        ctrl.tick_and_build_scene(0.016);
        assert!(ctrl.last_scene.as_ref().unwrap().window_preview.is_some());

        let close = pv.cards[0].close_rect;
        ctrl.on_left_mouse_down(close.center_x(), close.center_y(), Modifiers::NONE);
        assert_eq!(mock.state.lock().closed_hwnds, vec![700]);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_hide_reveals_and_hides_via_global_cursor_sync_when_offscreen() {
        let (mut ctrl, _mock, dir) = make_controller();
        ctrl.state.config.auto_hide = true;
        ctrl.state.config.auto_hide_delay_ms = 100;

        // Move cursor away so dock slides completely off-screen
        ctrl.sync_global_cursor(500.0, 500.0);
        for _ in 0..90 {
            ctrl.tick_and_build_scene(1.0 / 60.0);
        }
        assert!(!ctrl.state.auto_hide.revealed);
        assert!(ctrl.state.auto_hide.factor() < 0.01);
        assert!(!ctrl.is_point_interactive(960.0, 1079.0));

        // Touch bottom screen edge -> sync_global_cursor wakes auto-hide even while off-screen
        assert!(ctrl.sync_global_cursor(960.0, 1079.0));
        for _ in 0..60 {
            ctrl.sync_global_cursor(960.0, 1079.0);
            ctrl.tick_and_build_scene(1.0 / 60.0);
        }
        assert!(ctrl.state.auto_hide.revealed);
        assert!(ctrl.state.auto_hide.factor() > 0.95);
        assert!(ctrl.is_point_interactive(960.0, 1040.0));

        // Move cursor back to middle of screen -> clears hover and re-hides dock smoothly
        assert!(ctrl.sync_global_cursor(960.0, 400.0));
        for _ in 0..90 {
            ctrl.sync_global_cursor(960.0, 400.0);
            ctrl.tick_and_build_scene(1.0 / 60.0);
        }
        assert!(!ctrl.state.auto_hide.revealed);
        assert!(ctrl.state.auto_hide.factor() < 0.01);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn island_top_bar_request_keeps_the_top_strip_without_the_status_pill() {
        let (mut ctrl, mock, dir) = make_controller();
        let mut cfg = ctrl.state.config.clone();
        cfg.show_status_pill = false;
        ctrl.state.apply_config(cfg);
        ctrl.apply_os_policies();

        let gap = ctrl.state.config.window_gap;
        assert_eq!(mock.state.lock().work_area_inset.1, gap);
        ctrl.set_top_bar_requested(true);
        assert!(ctrl.top_bar_requested());
        assert_eq!(mock.state.lock().work_area_inset.1, dock_core::top_bar_height(gap));
        // The Dock edge reservation is untouched.
        assert!(mock.state.lock().work_area_inset.3 > gap);

        ctrl.set_top_bar_requested(false);
        assert_eq!(mock.state.lock().work_area_inset.1, gap);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rounded_window_corners_follow_the_config_and_the_poll() {
        let (mut ctrl, mock, dir) = make_controller();
        // On by default, applied at startup, refreshed by every OS poll.
        assert_eq!(mock.state.lock().window_corner_rounding, Some(true));
        // Snapped windows are tiled `window_gap` apart.
        assert_eq!(mock.state.lock().window_tile_gap, Some(ctrl.state.config.window_gap));
        let refreshes = mock.state.lock().window_corner_refreshes;
        ctrl.poll_os_state();
        assert_eq!(mock.state.lock().window_corner_refreshes, refreshes + 1);
        // The poll also hides the native taskbar again if Explorer showed it.
        assert!(mock.state.lock().taskbar_enforcements >= 1);

        let mut cfg = ctrl.state.config.clone();
        cfg.round_window_corners = false;
        ctrl.settings_tx.send(SettingsEvent::ConfigChanged(cfg.clone())).unwrap();
        ctrl.drain_settings_events();
        assert_eq!(mock.state.lock().window_corner_rounding, Some(false));

        // Unrelated policy changes do not turn it on/off again.
        mock.state.lock().window_corner_rounding = None;
        ctrl.set_top_bar_requested(!ctrl.top_bar_requested());
        assert_eq!(mock.state.lock().window_corner_rounding, None);

        cfg.round_window_corners = true;
        cfg.window_gap = 12.0;
        ctrl.settings_tx.send(SettingsEvent::ConfigChanged(cfg)).unwrap();
        ctrl.drain_settings_events();
        assert_eq!(mock.state.lock().window_corner_rounding, Some(true));
        assert_eq!(mock.state.lock().window_tile_gap, Some(12.0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deferred_os_policies_wait_until_flush_os_policies() {
        let (mut ctrl, mock, dir) = make_controller();
        ctrl.defer_os_policies = true;
        assert!(mock.state.lock().taskbar_hidden);
        assert!(mock.state.lock().work_area_inset.3 > 0.0);

        // Toggle auto-hide while deferred: does not invoke OS policy until flushed
        ctrl.execute_menu_action(MenuAction::ToggleAutoHide, None);
        assert!(ctrl.state.config.auto_hide);
        assert!(ctrl.has_pending_os_policy());
        assert!(mock.state.lock().work_area_inset.3 > 0.0);

        ctrl.flush_os_policies();
        assert!(!ctrl.has_pending_os_policy());
        // Auto-hide: the bottom keeps only the macOS window gap.
        assert_eq!(mock.state.lock().work_area_inset.3, ctrl.state.config.window_gap);

        // QuitDock while deferred: restores taskbar only when flushed
        ctrl.execute_menu_action(MenuAction::QuitDock, None);
        assert!(ctrl.quit_requested);
        assert!(ctrl.has_pending_os_policy());
        assert!(mock.state.lock().taskbar_hidden);

        ctrl.flush_os_policies();
        assert!(!ctrl.has_pending_os_policy());
        assert!(!mock.state.lock().taskbar_hidden);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ms_until_next_minute_targets_minute_boundary() {
        use chrono::TimeZone;
        let t0 = Local.with_ymd_and_hms(2026, 12, 21, 10, 0, 0).unwrap();
        assert_eq!(DockController::ms_until_next_minute(t0), 60_050);
        let t59 = Local.with_ymd_and_hms(2026, 12, 21, 10, 0, 59).unwrap();
        assert_eq!(DockController::ms_until_next_minute(t59), 1_050);
    }

    #[test]
    fn scheduled_poll_separates_windows_corners_and_recycle_bin_cadences() {
        let (mut ctrl, mock, dir) = make_controller();
        ctrl.tick_and_build_scene(0.0);
        let base = Instant::now();

        // First scheduled poll runs all cadences; subsequent 1s ticks skip them until intervals elapse.
        let _ = ctrl.poll_os_state_scheduled(base, false);
        mock.state.lock().recycle_bin.item_count = 3;

        // After 3s: none of the 5s/20s cadences are due, so recycle_bin stays at previous value.
        let changed_3s = ctrl.poll_os_state_scheduled(base + Duration::from_secs(3), false);
        assert!(!changed_3s);
        assert_eq!(ctrl.state.recycle_bin.item_count, 0);

        // After 6s: 5s safety cadence runs, but 20s recycle bin cadence is still skipped.
        let _ = ctrl.poll_os_state_scheduled(base + Duration::from_secs(6), false);
        assert_eq!(ctrl.state.recycle_bin.item_count, 0);

        // After 21s: 20s recycle bin cadence fires and reports change.
        let changed_21s = ctrl.poll_os_state_scheduled(base + Duration::from_secs(21), false);
        assert!(changed_21s);
        assert_eq!(ctrl.state.recycle_bin.item_count, 3);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reapply_after_shell_event_re_hides_taskbar_and_re_registers_work_area() {
        let (mut ctrl, mock, dir) = make_controller();
        let calls_before = mock.state.lock().set_work_area_calls;
        mock.state.lock().taskbar_hidden = false;

        ctrl.reapply_after_shell_event();

        assert!(mock.state.lock().taskbar_hidden);
        assert_eq!(mock.state.lock().set_work_area_calls, calls_before + 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn new_with_options_defers_initial_autostart_until_user_toggles() {
        let mock = Arc::new(MockOsBridge::new());
        let dir = std::env::temp_dir().join(format!(
            "dock_ctrl_defer_auto_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let mut ctrl = DockController::new_with_options(
            mock.clone(),
            DockConfig::default(),
            dir.join("config.toml"),
            r"C:\Program Files\Win Dock Island\Win Dock Island.exe".into(),
            true,
            true,
        );
        assert_eq!(mock.state.lock().set_autostart_calls, 0);
        assert!(ctrl.top_bar_requested());

        // User toggling autostart later still applies immediately.
        ctrl.state.config.start_with_windows = !ctrl.state.config.start_with_windows;
        ctrl.apply_os_policies();
        assert_eq!(mock.state.lock().set_autostart_calls, 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn status_bar_popovers_control_sound_network_battery_and_switch_in_one_click() {
        use dock_render::{StatusItemKind, StatusPopoverAction, StatusPopoverKind};

        let (mut ctrl, mock, dir) = make_controller();
        let _ = ctrl.tick_and_build_scene(0.016);

        // 1. Click Volume icon -> Sound popover opens right at the top.
        let vol_rect = ctrl
            .last_status_bar
            .as_ref()
            .unwrap()
            .item(StatusItemKind::Volume)
            .unwrap()
            .rect;
        ctrl.on_left_mouse_down(vol_rect.center_x(), vol_rect.center_y(), Modifiers::NONE);
        assert_eq!(ctrl.status_bar.active_popover_kind(), Some(StatusPopoverKind::Sound));
        assert!(ctrl.is_point_interactive(10.0, 500.0)); // click-outside dismiss active
        let _ = ctrl.tick_and_build_scene(0.2);

        // Drag volume slider to 50%
        let slider = ctrl
            .last_scene
            .as_ref()
            .unwrap()
            .status_popover
            .as_ref()
            .unwrap()
            .volume_slider_rect
            .unwrap();
        ctrl.on_left_mouse_down(slider.center_x(), slider.center_y(), Modifiers::NONE);
        assert!(ctrl.wants_mouse_capture());
        assert_eq!(mock.state.lock().volume.unwrap().percent, 50);
        ctrl.on_mouse_move(slider.right(), slider.center_y());
        assert_eq!(mock.state.lock().volume.unwrap().percent, 100);
        ctrl.on_left_mouse_up(slider.right(), slider.center_y(), Modifiers::NONE);
        assert!(!ctrl.wants_mouse_capture());

        // Select second audio output device
        let headset_btn = ctrl
            .last_scene
            .as_ref()
            .unwrap()
            .status_popover
            .as_ref()
            .unwrap()
            .buttons
            .iter()
            .find(|b| b.action == StatusPopoverAction::SelectAudioOutput("out:headset".into()))
            .unwrap()
            .rect;
        ctrl.on_left_mouse_down(headset_btn.center_x(), headset_btn.center_y(), Modifiers::NONE);
        assert!(mock
            .state
            .lock()
            .audio_outputs
            .iter()
            .any(|d| d.id == "out:headset" && d.is_default));

        // 2. Click Network icon directly -> switches in 1 click to Network popover!
        let net_rect = ctrl
            .last_status_bar
            .as_ref()
            .unwrap()
            .item(StatusItemKind::Network)
            .unwrap()
            .rect;
        ctrl.on_left_mouse_down(net_rect.center_x(), net_rect.center_y(), Modifiers::NONE);
        assert_eq!(ctrl.status_bar.active_popover_kind(), Some(StatusPopoverKind::Network));
        let _ = ctrl.tick_and_build_scene(0.2);

        // Connect to saved Wi-Fi network
        let wifi_btn = ctrl
            .last_scene
            .as_ref()
            .unwrap()
            .status_popover
            .as_ref()
            .unwrap()
            .buttons
            .iter()
            .find(|b| b.action == StatusPopoverAction::ConnectWifi("Escritorio".into()))
            .unwrap()
            .rect;
        ctrl.on_left_mouse_down(wifi_btn.center_x(), wifi_btn.center_y(), Modifiers::NONE);
        assert_eq!(mock.state.lock().connected_wifi_ssids, vec!["Escritorio"]);

        // 3. Click Battery icon -> switches to Battery popover and changes power plan
        let bat_rect = ctrl
            .last_status_bar
            .as_ref()
            .unwrap()
            .item(StatusItemKind::Battery)
            .unwrap()
            .rect;
        ctrl.on_left_mouse_down(bat_rect.center_x(), bat_rect.center_y(), Modifiers::NONE);
        assert_eq!(ctrl.status_bar.active_popover_kind(), Some(StatusPopoverKind::Battery));
        let _ = ctrl.tick_and_build_scene(0.2);

        let saver_btn = ctrl
            .last_scene
            .as_ref()
            .unwrap()
            .status_popover
            .as_ref()
            .unwrap()
            .buttons
            .iter()
            .find(|b| b.action == StatusPopoverAction::SelectPowerPlan("plan:saver".into()))
            .unwrap()
            .rect;
        ctrl.on_left_mouse_down(saver_btn.center_x(), saver_btn.center_y(), Modifiers::NONE);
        assert!(mock
            .state
            .lock()
            .power_plans
            .iter()
            .any(|p| p.id == "plan:saver" && p.active));

        // 4. Escape dismisses the popover cleanly
        assert!(ctrl.on_key(MenuKey::Escape));
        assert!(!ctrl.status_bar.is_popover_open());
        assert!(mock.state.lock().opened_flyouts.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    fn status_icon(ctrl: &DockController, kind: dock_render::StatusItemKind) -> (f32, f32) {
        let r = ctrl.last_status_bar.as_ref().unwrap().item(kind).unwrap().rect;
        (r.center_x(), r.center_y())
    }

    #[test]
    fn open_network_popover_keeps_the_loop_ticking() {
        use dock_render::StatusItemKind;
        let (mut ctrl, _mock, dir) = make_controller();
        assert!(!ctrl.has_pending_tick_work());
        let network = status_icon(&ctrl, StatusItemKind::Network);
        click(&mut ctrl, network, Modifiers::NONE);
        assert!(ctrl.has_pending_tick_work());
        assert!(ctrl.on_key(MenuKey::Escape));
        ctrl.tick_and_build_scene(0.016);
        assert!(!ctrl.has_pending_tick_work());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_autostart_sync_is_retried_by_the_status_poll() {
        let (mut ctrl, mock, dir) = make_controller();
        mock.state.lock().autostart_failures = 1;
        ctrl.state.config.start_with_windows = false;
        ctrl.apply_os_policies();
        assert_eq!(mock.state.lock().set_autostart_calls, 2);
        assert!(mock.state.lock().autostart_enabled, "refused");
        ctrl.poll_os_state_scheduled(Instant::now() + Duration::from_secs(40), false);
        assert_eq!(mock.state.lock().set_autostart_calls, 3);
        assert!(!mock.state.lock().autostart_enabled);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn initial_status_check_repeats_until_the_indicators_are_ready() {
        let (mut ctrl, mock, dir) = make_controller();
        mock.state.lock().indicators_pending = true;
        ctrl.poll_os_state();
        let t0 = Instant::now();
        assert!(ctrl.poll_initial_status(t0).1, "not ready: check again");
        assert_eq!(ctrl.poll_initial_status(t0 + Duration::from_secs(4)), (false, true));
        mock.state.lock().indicators_pending = false;
        assert_eq!(ctrl.poll_initial_status(t0 + Duration::from_secs(5)), (true, false));
        // A reading that never comes does not keep the timer alive.
        mock.state.lock().indicators_pending = true;
        assert!(!ctrl.poll_initial_status(t0 + Duration::from_secs(61)).1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn window_preview_never_opens_under_a_status_popover() {
        use dock_render::StatusItemKind;
        let (mut ctrl, mock, dir) = make_controller();
        mock.state.lock().windows =
            vec![window(21, "Notas", r"C:\Windows\System32\notepad.exe", false)];
        ctrl.refresh_windows();
        let notepad = item_center(&ctrl, "notepad");
        ctrl.on_mouse_move(notepad.0, notepad.1);
        ctrl.tick_and_build_scene(0.016);
        assert!(ctrl.last_scene.as_ref().unwrap().window_preview.is_some(), "control");

        let volume = status_icon(&ctrl, StatusItemKind::Volume);
        click(&mut ctrl, volume, Modifiers::NONE);
        ctrl.on_mouse_move(notepad.0, notepad.1);
        for _ in 0..30 {
            ctrl.tick_and_build_scene(0.016);
        }
        let scene = ctrl.last_scene.as_ref().unwrap();
        assert!(scene.status_popover.is_some());
        assert!(scene.window_preview.is_none() && scene.thumbnail_sprites.is_empty());
        assert_eq!(ctrl.state.preview_item_id, None);

        ctrl.on_key(MenuKey::Escape);
        ctrl.tick_and_build_scene(0.016);
        assert!(ctrl.last_scene.as_ref().unwrap().window_preview.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn opening_the_tray_flyout_from_a_popover_keeps_its_focus() {
        use dock_render::StatusItemKind;
        let (mut ctrl, mock, dir) = make_controller();
        mock.state.lock().foreground = Some(77);
        let tray = status_icon(&ctrl, StatusItemKind::TrayOverflow);
        let volume = status_icon(&ctrl, StatusItemKind::Volume);

        click(&mut ctrl, volume, Modifiers::NONE);
        assert_eq!(ctrl.take_focus_request(), FocusRequest::TakeForMenu);
        click(&mut ctrl, tray, Modifiers::NONE);
        assert_eq!(mock.state.lock().opened_flyouts, vec![dock_win32::StatusFlyout::TrayOverflow]);
        assert_eq!(ctrl.take_focus_request(), FocusRequest::None);

        // Without a popover there was no focus to give back, and nothing is left over: closing
        // the next popover returns to the previous window as usual.
        click(&mut ctrl, tray, Modifiers::NONE);
        assert_eq!(ctrl.take_focus_request(), FocusRequest::None);
        click(&mut ctrl, volume, Modifiers::NONE);
        assert_eq!(ctrl.take_focus_request(), FocusRequest::TakeForMenu);
        click(&mut ctrl, volume, Modifiers::NONE);
        assert_eq!(ctrl.take_focus_request(), FocusRequest::RestorePrevious(Some(77)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
