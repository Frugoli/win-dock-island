use crate::error::{OsError, OsResult};
use crate::types::{
    AudioOutputDevice, NetworkDetails, NetworkStatus, PowerDetails, PowerPlan, PowerStatus,
    RgbaImage, ScreenMetrics, StatusFlyout, StatusFlyoutAnchor, TrayIconInfo, VolumeStatus,
    WifiListAccess, WifiNetwork, WindowsShortcut,
};
use dock_core::{
    JumpList, RecycleBinStatus, ShellCommand, StackEntry, StackSortBy, WindowCommand, WindowInfo,
};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// Platform abstraction for all Windows 11 OS operations.
/// Implemented by `Win11Bridge` on Windows and `MockOsBridge` in automated tests.
pub trait OsBridge: Send + Sync {
    fn screen_metrics(&self) -> ScreenMetrics;
    fn is_system_dark_mode(&self) -> bool;

    fn set_native_taskbar_hidden(&self, hidden: bool) -> OsResult<()>;
    /// Hides again a native taskbar Explorer showed while it is hidden (the 1 s poll).
    fn enforce_native_taskbar_hidden(&self) {}
    fn set_work_area_inset(&self, inset: (f32, f32, f32, f32)) -> OsResult<()>;
    fn restore_work_area(&self) -> OsResult<()>;

    /// macOS-style rounded corners on every app window: maximized windows are zoomed instead
    /// (see `window_corners`). Off undoes everything.
    fn set_window_corner_rounding(&self, _enabled: bool) {}
    /// Re-checks every window for [`Self::set_window_corner_rounding`] (the 1 s poll).
    fn refresh_window_corners(&self) {}
    /// Space between snapped windows tiled by [`Self::set_window_corner_rounding`]: the
    /// Dock's `window_gap`, logical pixels.
    fn set_window_tile_gap(&self, _gap: f32) {}

    fn enumerate_windows(&self) -> OsResult<Vec<WindowInfo>>;
    fn focus_or_restore_window(&self, hwnd: u64) -> OsResult<()>;
    fn minimize_window(&self, hwnd: u64) -> OsResult<()>;
    fn close_window(&self, hwnd: u64) -> OsResult<()>;
    fn capture_window_rgba(&self, hwnd: u64) -> OsResult<Option<RgbaImage>>;

    fn launch_app(&self, exec_path: &str, args: &[String]) -> OsResult<()>;
    fn show_in_explorer(&self, path: &str) -> OsResult<()>;
    /// Opens the Windows "Propriedades" sheet of a file or shortcut.
    fn show_properties(&self, _path: &str) -> OsResult<()> {
        Ok(())
    }
    fn extract_icon_rgba(&self, target_path: &str, size: u32) -> OsResult<Option<RgbaImage>>;
    fn resolve_shortcut_target(&self, _path: &str) -> Option<String> {
        None
    }

    fn query_recycle_bin(&self) -> OsResult<RecycleBinStatus>;
    fn empty_recycle_bin(&self) -> OsResult<()>;
    fn move_to_recycle_bin(&self, path: &str) -> OsResult<()>;

    fn set_autostart(&self, enabled: bool, executable_path: &str) -> OsResult<()>;
    fn is_autostart_enabled(&self) -> OsResult<bool>;

    fn trigger_shortcut(&self, shortcut: WindowsShortcut) -> OsResult<()>;
    /// Opens the Windows flyout of a status icon, or closes it when it is already open (a
    /// second click, like a macOS menu). Must not block.
    fn open_status_flyout(&self, flyout: StatusFlyout) -> OsResult<()> {
        self.trigger_shortcut(match flyout {
            StatusFlyout::QuickSettings | StatusFlyout::NetworkList => WindowsShortcut::QuickSettings,
            StatusFlyout::Notifications => WindowsShortcut::Notifications,
            StatusFlyout::TrayOverflow => WindowsShortcut::SystemTrayFocus,
        })
    }
    /// Where the status icons are on screen: Quick Settings and the hidden tray icons then
    /// open under them (the top bar), however they are opened. `None` (icons hidden, Dock
    /// stopping) leaves them where Windows puts them.
    fn set_status_flyout_anchor(&self, _anchor: Option<StatusFlyoutAnchor>) {}
    fn query_power_status(&self) -> PowerStatus;
    /// Primary network connection. Must not block: the Windows bridge answers from a snapshot
    /// refreshed on a background thread.
    fn query_network_status(&self) -> NetworkStatus {
        NetworkStatus::Disconnected
    }
    /// Default playback device volume (`None`: no audio output). Must not block, like
    /// [`Self::query_network_status`].
    fn query_volume_status(&self) -> Option<VolumeStatus> {
        None
    }
    /// Whether [`Self::query_network_status`] and [`Self::query_volume_status`] already answer
    /// with real values (they are first read on a background thread after startup).
    fn status_indicators_ready(&self) -> bool {
        true
    }

    // The status popover services below talk to Core Audio, WLAN and the power service and may
    // block for a while: the Dock only calls them on its `status_services` worker threads.

    /// Called once on each worker thread before its first service call.
    fn prepare_service_thread(&self) {}

    /// Sets master playback volume (`0..=100`) and unmutes when `percent > 0`.
    fn set_volume_percent(&self, _percent: u8) -> OsResult<()> {
        Ok(())
    }
    /// Sets master playback mute state.
    fn set_volume_muted(&self, _muted: bool) -> OsResult<()> {
        Ok(())
    }
    /// Active audio playback devices (speakers, headphones, HDMI, ...).
    fn list_audio_outputs(&self) -> Vec<AudioOutputDevice> {
        Vec::new()
    }
    /// Switches the Windows default audio output device. Once it returns,
    /// [`Self::query_volume_status`] answers for the new device.
    fn set_default_audio_output(&self, _device_id: &str) -> OsResult<()> {
        Ok(())
    }
    /// Detailed network state + visible Wi-Fi networks (optionally triggers a background scan).
    /// Reads the current state and updates [`Self::query_network_status`] with it.
    fn query_network_details(&self, _trigger_scan: bool) -> NetworkDetails {
        NetworkDetails {
            status: self.query_network_status(),
            ..NetworkDetails::default()
        }
    }
    /// Connects to a Wi-Fi network using its saved Windows profile (or opens Wi-Fi settings).
    fn connect_wifi(&self, _ssid: &str) -> OsResult<()> {
        Ok(())
    }
    /// Disconnects the active Wi-Fi interface.
    fn disconnect_wifi(&self) -> OsResult<()> {
        Ok(())
    }
    /// Battery status, estimated remaining time, and Windows power plans.
    fn query_power_details(&self) -> PowerDetails {
        PowerDetails {
            status: self.query_power_status(),
            ..PowerDetails::default()
        }
    }
    /// Switches the active Windows power plan.
    fn set_power_plan(&self, _plan_id: &str) -> OsResult<()> {
        Ok(())
    }
    /// Opens a Windows URI such as `ms-settings:sound` or `ms-settings:network-wifi`.
    fn open_uri(&self, uri: &str) -> OsResult<()> {
        self.launch_command(uri, "", false)
    }
    /// Opens the Windows 11 Project / Display projection overlay (`Win+P`).
    fn trigger_project_menu(&self) -> OsResult<()> {
        Ok(())
    }
    fn list_tray_icons(&self) -> Vec<TrayIconInfo>;
    fn invoke_tray_icon(&self, id: &str, secondary_click: bool) -> OsResult<()>;

    /// Current foreground window handle (`GetForegroundWindow`).
    fn foreground_window(&self) -> Option<u64> {
        None
    }

    /// Windows 11 Jump List (custom categories, Recent/Frequent, Tasks) of an application.
    fn query_jump_list(&self, _aumid: Option<&str>, _exe_path: &str, _max_items: usize) -> JumpList {
        JumpList::default()
    }

    /// Launches `target` with a raw, already-quoted command line (Jump List tasks) and an
    /// optional `runas` elevation.
    fn launch_command(&self, target: &str, raw_args: &str, elevated: bool) -> OsResult<()>;

    /// Launches a packaged (Store/UWP) app through `shell:AppsFolder\<AUMID>`.
    fn launch_aumid(&self, aumid: &str) -> OsResult<()> {
        self.launch_command(&format!("shell:AppsFolder\\{aumid}"), "", false)
    }

    /// Opens `files` with the application at `exe_path` (files dropped onto a Dock icon).
    fn open_with(&self, exe_path: &str, files: &[String]) -> OsResult<()> {
        let args = files.iter().map(|f| quote_arg(f)).collect::<Vec<_>>().join(" ");
        self.launch_command(exe_path, &args, false)
    }

    fn set_window_state(&self, hwnd: u64, command: WindowCommand) -> OsResult<()>;

    /// Runs a Windows shell command (Win+X menu entries, Task View, power options, ...).
    fn run_shell_command(&self, command: ShellCommand) -> OsResult<()>;
}

/// Quotes a single command-line argument following the MSVCRT/`CommandLineToArgvW` rules.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            c => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// What a [`ShellCommand`] launches on Windows: `(target, arguments, elevated)`,
/// or `None` for commands implemented with a keyboard shortcut / API call.
pub fn shell_command_target(command: ShellCommand) -> Option<(&'static str, &'static str, bool)> {
    use ShellCommand::*;
    Some(match command {
        InstalledApps => ("ms-settings:appsfeatures", "", false),
        PowerOptions => ("ms-settings:powersleep", "", false),
        EventViewer => ("eventvwr.msc", "", false),
        SystemSettings => ("ms-settings:about", "", false),
        DeviceManager => ("devmgmt.msc", "", false),
        NetworkConnections => ("ms-settings:network", "", false),
        DiskManagement => ("diskmgmt.msc", "", false),
        ComputerManagement => ("compmgmt.msc", "", false),
        Terminal => ("wt.exe", "", false),
        TerminalAdmin => ("wt.exe", "", true),
        TaskManager => ("taskmgr.exe", "", false),
        Settings => ("ms-settings:", "", false),
        TaskbarSettings => ("ms-settings:taskbar", "", false),
        FileExplorer => ("explorer.exe", "", false),
        Run => ("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}", "", false),
        Widgets => ("ms-widgets:", "", false),
        StartMenu | Search | TaskView | NewVirtualDesktop | ShowDesktop | Lock | SignOut | Sleep
        | Shutdown | Restart => return None,
    })
}

/// RAII safety guard guaranteeing that the native Windows 11 taskbar and desktop WorkArea
/// are ALWAYS restored when `dock-win11` shuts down or unwinds.
pub struct TaskbarGuard {
    bridge: Arc<dyn OsBridge>,
    taskbar_hidden: bool,
    work_area_applied: bool,
    last_inset: Option<(f32, f32, f32, f32)>,
}

impl TaskbarGuard {
    pub fn new(bridge: Arc<dyn OsBridge>) -> Self {
        Self {
            bridge,
            taskbar_hidden: false,
            work_area_applied: false,
            last_inset: None,
        }
    }

    pub fn apply(&mut self, hide_taskbar: bool, work_area_inset: (f32, f32, f32, f32)) -> OsResult<()> {
        if hide_taskbar != self.taskbar_hidden {
            self.bridge.set_native_taskbar_hidden(hide_taskbar)?;
            self.taskbar_hidden = hide_taskbar;
            self.last_inset = None;
        }
        let has_inset = work_area_inset.0 > 0.0
            || work_area_inset.1 > 0.0
            || work_area_inset.2 > 0.0
            || work_area_inset.3 > 0.0;
        if hide_taskbar || has_inset {
            let unchanged = self.last_inset.is_some_and(|prev| {
                (prev.0 - work_area_inset.0).abs() < 0.5
                    && (prev.1 - work_area_inset.1).abs() < 0.5
                    && (prev.2 - work_area_inset.2).abs() < 0.5
                    && (prev.3 - work_area_inset.3).abs() < 0.5
            });
            if !unchanged || !self.work_area_applied {
                self.bridge.set_work_area_inset(work_area_inset)?;
                self.work_area_applied = true;
                self.last_inset = Some(work_area_inset);
            }
        } else if self.work_area_applied {
            self.bridge.restore_work_area()?;
            self.work_area_applied = false;
            self.last_inset = None;
        }
        Ok(())
    }

    pub fn is_taskbar_hidden(&self) -> bool {
        self.taskbar_hidden
    }

    /// Drops the cached work-area inset so the next [`Self::apply`] re-registers AppBar
    /// reservations with Explorer (e.g. after `TaskbarCreated` or early-logon shell startup).
    pub fn invalidate_work_area_cache(&mut self) {
        self.work_area_applied = false;
        self.last_inset = None;
    }

    pub fn restore_now(&mut self) {
        if self.work_area_applied {
            if let Err(err) = self.bridge.restore_work_area() {
                tracing::warn!("failed to restore work area: {err}");
            }
            self.work_area_applied = false;
        }
        self.last_inset = None;
        if self.taskbar_hidden {
            if let Err(err) = self.bridge.set_native_taskbar_hidden(false) {
                tracing::warn!("failed to restore native taskbar: {err}");
            }
            self.taskbar_hidden = false;
        }
    }
}

impl Drop for TaskbarGuard {
    fn drop(&mut self) {
        self.restore_now();
    }
}

/// Expands common Windows/POSIX environment placeholders (`%USERPROFILE%`, `%APPDATA%`, `~`).
pub fn expand_env_path(raw: &str) -> PathBuf {
    let mut expanded = raw.to_string();
    for var in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "HOME"] {
        let token = format!("%{var}%");
        if expanded.contains(&token)
            && let Ok(val) = std::env::var(var).or_else(|_| std::env::var("HOME"))
        {
            expanded = expanded.replace(&token, &val);
        }
    }
    if let Some(rest) = expanded.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(expanded)
}

/// Resolves an icon target path before passing it to `IShellItemImageFactory`.
/// Preserves Shell URIs (`shell:...`, `::{...}`), expands environment placeholders,
/// and locates bare executable names (such as `wt.exe`) on `PATH` or WindowsApps.
pub fn resolve_icon_target_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed.starts_with("shell:") || trimmed.starts_with("::{") {
        return PathBuf::from(trimmed);
    }
    let expanded = expand_env_path(trimmed);
    if expanded.exists() || trimmed.contains('\\') || trimmed.contains('/') {
        return expanded;
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(trimmed);
            if candidate.exists() {
                return candidate;
            }
        }
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let win_apps = PathBuf::from(local_app_data)
            .join("Microsoft")
            .join("WindowsApps")
            .join(trimmed);
        if win_apps.exists() {
            return win_apps;
        }
    }
    expanded
}

/// Scans a Stack folder on disk and sorts entries according to macOS Stack settings.
pub fn scan_stack_folder(
    folder_path: &Path,
    sort_by: StackSortBy,
    max_items: usize,
) -> OsResult<Vec<StackEntry>> {
    let mut entries = Vec::new();
    for dir_entry in std::fs::read_dir(folder_path)? {
        let dir_entry = dir_entry?;
        let name = dir_entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let meta = dir_entry.metadata()?;
        let modified_epoch_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        entries.push(StackEntry {
            name,
            full_path: dir_entry.path().to_string_lossy().to_string(),
            is_dir: meta.is_dir(),
            modified_epoch_secs,
            size_bytes: meta.len(),
        });
    }

    match sort_by {
        StackSortBy::DateModified | StackSortBy::DateAdded => {
            entries.sort_by(|a, b| {
                b.modified_epoch_secs
                    .cmp(&a.modified_epoch_secs)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        StackSortBy::Name => {
            entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        }
        StackSortBy::Kind => {
            entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| {
                        let ext_a = Path::new(&a.name)
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let ext_b = Path::new(&b.name)
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        ext_a.cmp(&ext_b)
                    })
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
    }

    entries.truncate(max_items);
    Ok(entries)
}

/// Recorded calls and mutable fake OS state for deterministic Linux/CI unit & integration testing.
#[derive(Debug, Default)]
pub struct MockOsState {
    pub screen: ScreenMetrics,
    pub dark_mode: bool,
    pub taskbar_hidden: bool,
    pub work_area_inset: (f32, f32, f32, f32),
    pub set_work_area_calls: usize,
    pub restore_work_area_calls: usize,
    /// Last `set_window_corner_rounding` value, and how many `refresh_window_corners` calls.
    pub window_corner_rounding: Option<bool>,
    pub window_corner_refreshes: usize,
    /// Last `set_window_tile_gap` value.
    pub window_tile_gap: Option<f32>,
    /// How many `enforce_native_taskbar_hidden` calls.
    pub taskbar_enforcements: usize,
    pub windows: Vec<WindowInfo>,
    pub recycle_bin: RecycleBinStatus,
    pub autostart_enabled: bool,
    pub autostart_path: Option<String>,
    pub set_autostart_calls: usize,
    /// The next `set_autostart` calls fail (Task Scheduler refused).
    pub autostart_failures: usize,
    pub power: PowerStatus,
    pub network: NetworkStatus,
    pub volume: Option<VolumeStatus>,
    /// `status_indicators_ready` answers `false` while set (cold boot).
    pub indicators_pending: bool,
    /// Volume of each output device id, applied when it becomes the default one.
    pub device_volumes: std::collections::HashMap<String, VolumeStatus>,
    pub set_volume_calls: Vec<u8>,
    /// Every status popover service (and `set_autostart`) takes this long.
    pub service_delay: std::time::Duration,
    /// Threads those services were called on.
    pub service_threads: Vec<std::thread::ThreadId>,
    pub audio_outputs: Vec<AudioOutputDevice>,
    pub wifi_networks: Vec<WifiNetwork>,
    pub has_wifi_adapter: bool,
    pub wifi_access: WifiListAccess,
    /// `trigger_scan` of every `query_network_details`.
    pub network_queries: Vec<bool>,
    /// `connect_wifi`/`disconnect_wifi` are accepted but only change the state once
    /// `finish_wifi_change` runs, like the asynchronous WLAN service.
    pub wifi_changes_pending: bool,
    pub active_network_name: Option<String>,
    pub power_plans: Vec<PowerPlan>,
    pub battery_remaining_secs: Option<u32>,
    pub connected_wifi_ssids: Vec<String>,
    pub wifi_disconnects: usize,
    pub project_menu_triggers: usize,
    pub tray_icons: Vec<TrayIconInfo>,
    pub launched_apps: Vec<(String, Vec<String>)>,
    pub explorer_revealed: Vec<String>,
    pub focused_hwnds: Vec<u64>,
    pub minimized_hwnds: Vec<u64>,
    pub closed_hwnds: Vec<u64>,
    pub trashed_paths: Vec<String>,
    pub triggered_shortcuts: Vec<WindowsShortcut>,
    pub opened_flyouts: Vec<StatusFlyout>,
    pub flyout_anchor: Option<StatusFlyoutAnchor>,
    pub invoked_tray_icons: Vec<(String, bool)>,
    pub shortcut_targets: std::collections::HashMap<String, String>,
    pub foreground: Option<u64>,
    pub jump_lists: std::collections::HashMap<String, JumpList>,
    /// `(target, raw_args, elevated)` of every `launch_command`.
    pub launched_commands: Vec<(String, String, bool)>,
    pub window_commands: Vec<(u64, WindowCommand)>,
    pub shell_commands: Vec<ShellCommand>,
}

impl MockOsState {
    /// The connection to `ssid` (`None`: the disconnection) took effect.
    pub fn finish_wifi_change(&mut self, ssid: Option<&str>) {
        let mut signal_percent = 80;
        for net in &mut self.wifi_networks {
            net.connected = Some(net.ssid.as_str()) == ssid;
            if net.connected {
                signal_percent = net.signal_percent;
            }
        }
        self.active_network_name = ssid.map(str::to_string);
        self.network = match ssid {
            Some(_) => NetworkStatus::Wifi { signal_percent },
            None => NetworkStatus::Disconnected,
        };
    }
}

#[derive(Debug, Clone)]
pub struct MockOsBridge {
    pub state: Arc<Mutex<MockOsState>>,
}

impl Default for MockOsBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl MockOsBridge {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(MockOsState {
                screen: ScreenMetrics::default(),
                dark_mode: true,
                recycle_bin: RecycleBinStatus {
                    item_count: 0,
                    size_bytes: 0,
                },
                power: PowerStatus {
                    has_battery: true,
                    percent: Some(86),
                    charging: false,
                },
                network: NetworkStatus::Wifi { signal_percent: 80 },
                volume: Some(VolumeStatus {
                    percent: 72,
                    muted: false,
                }),
                audio_outputs: vec![
                    AudioOutputDevice {
                        id: "out:speakers".into(),
                        name: "Alto-falantes (Realtek)".into(),
                        is_default: true,
                    },
                    AudioOutputDevice {
                        id: "out:headset".into(),
                        name: "Headset USB".into(),
                        is_default: false,
                    },
                ],
                has_wifi_adapter: true,
                active_network_name: Some("Casa_5G".into()),
                wifi_networks: vec![
                    WifiNetwork {
                        ssid: "Casa_5G".into(),
                        signal_percent: 80,
                        secured: true,
                        connected: true,
                        has_profile: true,
                    },
                    WifiNetwork {
                        ssid: "Escritorio".into(),
                        signal_percent: 62,
                        secured: true,
                        connected: false,
                        has_profile: true,
                    },
                ],
                power_plans: vec![
                    PowerPlan {
                        id: "plan:balanced".into(),
                        name: "Equilibrado".into(),
                        active: true,
                    },
                    PowerPlan {
                        id: "plan:saver".into(),
                        name: "Economia de energia".into(),
                        active: false,
                    },
                    PowerPlan {
                        id: "plan:high".into(),
                        name: "Alto desempenho".into(),
                        active: false,
                    },
                ],
                battery_remaining_secs: Some(3 * 3600 + 25 * 60),
                tray_icons: vec![
                    TrayIconInfo {
                        id: "tray:wifi".into(),
                        tooltip: "Wi-Fi Conectado".into(),
                    },
                    TrayIconInfo {
                        id: "tray:sound".into(),
                        tooltip: "Alto-falantes: 72%".into(),
                    },
                ],
                ..MockOsState::default()
            })),
        }
    }
}

impl MockOsBridge {
    fn simulate_service(&self) {
        let delay = {
            let mut s = self.state.lock();
            s.service_threads.push(std::thread::current().id());
            s.service_delay
        };
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
}

impl OsBridge for MockOsBridge {
    fn screen_metrics(&self) -> ScreenMetrics {
        self.state.lock().screen
    }

    fn is_system_dark_mode(&self) -> bool {
        self.state.lock().dark_mode
    }

    fn set_native_taskbar_hidden(&self, hidden: bool) -> OsResult<()> {
        self.state.lock().taskbar_hidden = hidden;
        Ok(())
    }

    fn set_work_area_inset(&self, inset: (f32, f32, f32, f32)) -> OsResult<()> {
        let mut s = self.state.lock();
        s.work_area_inset = inset;
        s.set_work_area_calls += 1;
        Ok(())
    }

    fn restore_work_area(&self) -> OsResult<()> {
        let mut s = self.state.lock();
        s.work_area_inset = (0.0, 0.0, 0.0, 0.0);
        s.restore_work_area_calls += 1;
        Ok(())
    }

    fn set_window_corner_rounding(&self, enabled: bool) {
        self.state.lock().window_corner_rounding = Some(enabled);
    }

    fn refresh_window_corners(&self) {
        self.state.lock().window_corner_refreshes += 1;
    }

    fn set_window_tile_gap(&self, gap: f32) {
        self.state.lock().window_tile_gap = Some(gap);
    }

    fn enforce_native_taskbar_hidden(&self) {
        self.state.lock().taskbar_enforcements += 1;
    }

    fn enumerate_windows(&self) -> OsResult<Vec<WindowInfo>> {
        Ok(self.state.lock().windows.clone())
    }

    fn focus_or_restore_window(&self, hwnd: u64) -> OsResult<()> {
        let mut s = self.state.lock();
        s.focused_hwnds.push(hwnd);
        for w in &mut s.windows {
            w.is_focused = w.hwnd == hwnd;
            if w.hwnd == hwnd {
                w.is_minimized = false;
            }
        }
        Ok(())
    }

    fn minimize_window(&self, hwnd: u64) -> OsResult<()> {
        let mut s = self.state.lock();
        s.minimized_hwnds.push(hwnd);
        if let Some(w) = s.windows.iter_mut().find(|w| w.hwnd == hwnd) {
            w.is_minimized = true;
            w.is_focused = false;
        }
        Ok(())
    }

    fn close_window(&self, hwnd: u64) -> OsResult<()> {
        let mut s = self.state.lock();
        s.closed_hwnds.push(hwnd);
        s.windows.retain(|w| w.hwnd != hwnd);
        Ok(())
    }

    fn capture_window_rgba(&self, hwnd: u64) -> OsResult<Option<RgbaImage>> {
        let s = self.state.lock();
        if s.windows.iter().any(|w| w.hwnd == hwnd) {
            Ok(Some(RgbaImage::procedural_squircle(&format!("win:{hwnd}"), 64)))
        } else {
            Ok(None)
        }
    }

    fn launch_app(&self, exec_path: &str, args: &[String]) -> OsResult<()> {
        self.state
            .lock()
            .launched_apps
            .push((exec_path.to_string(), args.to_vec()));
        Ok(())
    }

    fn show_in_explorer(&self, path: &str) -> OsResult<()> {
        self.state.lock().explorer_revealed.push(path.to_string());
        Ok(())
    }

    fn extract_icon_rgba(&self, target_path: &str, size: u32) -> OsResult<Option<RgbaImage>> {
        Ok(Some(RgbaImage::procedural_squircle(target_path, size)))
    }

    fn resolve_shortcut_target(&self, path: &str) -> Option<String> {
        self.state.lock().shortcut_targets.get(path).cloned()
    }

    fn query_recycle_bin(&self) -> OsResult<RecycleBinStatus> {
        Ok(self.state.lock().recycle_bin.clone())
    }

    fn empty_recycle_bin(&self) -> OsResult<()> {
        let mut s = self.state.lock();
        s.recycle_bin.item_count = 0;
        s.recycle_bin.size_bytes = 0;
        Ok(())
    }

    fn move_to_recycle_bin(&self, path: &str) -> OsResult<()> {
        let mut s = self.state.lock();
        s.trashed_paths.push(path.to_string());
        s.recycle_bin.item_count += 1;
        s.recycle_bin.size_bytes += 512;
        Ok(())
    }

    fn set_autostart(&self, enabled: bool, executable_path: &str) -> OsResult<()> {
        self.simulate_service();
        let mut s = self.state.lock();
        s.set_autostart_calls += 1;
        if s.autostart_failures > 0 {
            s.autostart_failures -= 1;
            return Err(OsError::Api {
                context: "mock set_autostart",
                message: "access denied".into(),
            });
        }
        s.autostart_enabled = enabled;
        s.autostart_path = if enabled {
            Some(executable_path.to_string())
        } else {
            None
        };
        Ok(())
    }

    fn is_autostart_enabled(&self) -> OsResult<bool> {
        Ok(self.state.lock().autostart_enabled)
    }

    fn trigger_shortcut(&self, shortcut: WindowsShortcut) -> OsResult<()> {
        self.state.lock().triggered_shortcuts.push(shortcut);
        Ok(())
    }

    fn open_status_flyout(&self, flyout: StatusFlyout) -> OsResult<()> {
        self.state.lock().opened_flyouts.push(flyout);
        Ok(())
    }

    fn set_status_flyout_anchor(&self, anchor: Option<StatusFlyoutAnchor>) {
        self.state.lock().flyout_anchor = anchor;
    }

    fn query_power_status(&self) -> PowerStatus {
        self.state.lock().power
    }

    fn query_network_status(&self) -> NetworkStatus {
        self.state.lock().network
    }

    fn query_volume_status(&self) -> Option<VolumeStatus> {
        self.state.lock().volume
    }

    fn status_indicators_ready(&self) -> bool {
        !self.state.lock().indicators_pending
    }

    fn set_volume_percent(&self, percent: u8) -> OsResult<()> {
        self.simulate_service();
        let mut s = self.state.lock();
        s.set_volume_calls.push(percent);
        let pct = percent.min(100);
        s.volume = Some(VolumeStatus {
            percent: pct,
            muted: if pct > 0 { false } else { s.volume.is_some_and(|v| v.muted) },
        });
        Ok(())
    }

    fn set_volume_muted(&self, muted: bool) -> OsResult<()> {
        self.simulate_service();
        let mut s = self.state.lock();
        let pct = s.volume.map(|v| v.percent).unwrap_or(50);
        s.volume = Some(VolumeStatus { percent: pct, muted });
        Ok(())
    }

    fn list_audio_outputs(&self) -> Vec<AudioOutputDevice> {
        self.simulate_service();
        self.state.lock().audio_outputs.clone()
    }

    fn set_default_audio_output(&self, device_id: &str) -> OsResult<()> {
        self.simulate_service();
        let mut s = self.state.lock();
        for d in &mut s.audio_outputs {
            d.is_default = d.id == device_id;
        }
        if let Some(volume) = s.device_volumes.get(device_id).copied() {
            s.volume = Some(volume);
        }
        Ok(())
    }

    fn query_network_details(&self, trigger_scan: bool) -> NetworkDetails {
        self.simulate_service();
        let mut s = self.state.lock();
        s.network_queries.push(trigger_scan);
        NetworkDetails {
            status: s.network,
            active_name: s.active_network_name.clone(),
            has_wifi_adapter: s.has_wifi_adapter,
            wifi_networks: s.wifi_networks.clone(),
            wifi_access: s.wifi_access,
        }
    }

    fn connect_wifi(&self, ssid: &str) -> OsResult<()> {
        self.simulate_service();
        let mut s = self.state.lock();
        s.connected_wifi_ssids.push(ssid.to_string());
        if !s.wifi_changes_pending {
            s.finish_wifi_change(Some(ssid));
        }
        Ok(())
    }

    fn disconnect_wifi(&self) -> OsResult<()> {
        self.simulate_service();
        let mut s = self.state.lock();
        s.wifi_disconnects += 1;
        if !s.wifi_changes_pending {
            s.finish_wifi_change(None);
        }
        Ok(())
    }

    fn query_power_details(&self) -> PowerDetails {
        self.simulate_service();
        let s = self.state.lock();
        PowerDetails {
            status: s.power,
            remaining_secs: s.battery_remaining_secs,
            plans: s.power_plans.clone(),
        }
    }

    fn set_power_plan(&self, plan_id: &str) -> OsResult<()> {
        self.simulate_service();
        let mut s = self.state.lock();
        for p in &mut s.power_plans {
            p.active = p.id == plan_id;
        }
        Ok(())
    }

    fn trigger_project_menu(&self) -> OsResult<()> {
        self.state.lock().project_menu_triggers += 1;
        Ok(())
    }

    fn list_tray_icons(&self) -> Vec<TrayIconInfo> {
        self.state.lock().tray_icons.clone()
    }

    fn invoke_tray_icon(&self, id: &str, secondary_click: bool) -> OsResult<()> {
        self.state
            .lock()
            .invoked_tray_icons
            .push((id.to_string(), secondary_click));
        Ok(())
    }

    fn foreground_window(&self) -> Option<u64> {
        let s = self.state.lock();
        s.foreground
            .or_else(|| s.windows.iter().find(|w| w.is_focused).map(|w| w.hwnd))
    }

    fn query_jump_list(&self, aumid: Option<&str>, exe_path: &str, max_items: usize) -> JumpList {
        let s = self.state.lock();
        let key = aumid
            .map(|a| a.to_ascii_lowercase())
            .filter(|a| s.jump_lists.contains_key(a))
            .unwrap_or_else(|| dock_core::normalize_exe_filename(exe_path));
        let mut list = s.jump_lists.get(&key).cloned().unwrap_or_default();
        for c in &mut list.categories {
            c.entries.truncate(max_items);
        }
        list
    }

    fn launch_command(&self, target: &str, raw_args: &str, elevated: bool) -> OsResult<()> {
        self.state
            .lock()
            .launched_commands
            .push((target.to_string(), raw_args.to_string(), elevated));
        Ok(())
    }

    fn set_window_state(&self, hwnd: u64, command: WindowCommand) -> OsResult<()> {
        let mut s = self.state.lock();
        s.window_commands.push((hwnd, command));
        if let Some(w) = s.windows.iter_mut().find(|w| w.hwnd == hwnd) {
            w.is_minimized = command == WindowCommand::Minimize;
        }
        Ok(())
    }

    fn run_shell_command(&self, command: ShellCommand) -> OsResult<()> {
        self.state.lock().shell_commands.push(command);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dock_core::Rect;

    #[test]
    fn taskbar_guard_always_restores_on_drop() {
        let mock = Arc::new(MockOsBridge::new());
        {
            let mut guard = TaskbarGuard::new(mock.clone());
            guard.apply(true, (0.0, 0.0, 0.0, 74.0)).expect("apply");
            assert!(guard.is_taskbar_hidden());
            assert!(mock.state.lock().taskbar_hidden);
            assert_eq!(mock.state.lock().work_area_inset.3, 74.0);

            // Clearing inset while native taskbar stays hidden applies (0,0,0,0) full-monitor
            // work area instead of restoring the pre-dock work area (which had a ~48px taskbar strip).
            guard.apply(true, (0.0, 0.0, 0.0, 0.0)).expect("clear inset");
            assert_eq!(mock.state.lock().work_area_inset, (0.0, 0.0, 0.0, 0.0));
            assert!(mock.state.lock().taskbar_hidden);
            assert_eq!(mock.state.lock().set_work_area_calls, 2);
            assert_eq!(mock.state.lock().restore_work_area_calls, 0);

            // Re-applying an identical inset is cached and avoids redundant SPI_SETWORKAREA broadcasts.
            guard.apply(true, (0.0, 0.0, 0.0, 0.0)).expect("cached inset");
            assert_eq!(mock.state.lock().set_work_area_calls, 2);

            // Showing the native taskbar again with zero inset restores the original work area.
            guard.apply(false, (0.0, 0.0, 0.0, 0.0)).expect("show native taskbar");
            assert!(!mock.state.lock().taskbar_hidden);
            assert_eq!(mock.state.lock().restore_work_area_calls, 1);

            // Hide again to verify Drop restores both taskbar and original work area.
            guard.apply(true, (0.0, 50.0, 0.0, 0.0)).expect("re-hide");
            assert_eq!(mock.state.lock().work_area_inset, (0.0, 50.0, 0.0, 0.0));
        }
        // Guard dropped -> taskbar MUST be visible again and original work area restored!
        assert!(!mock.state.lock().taskbar_hidden);
        assert_eq!(mock.state.lock().work_area_inset, (0.0, 0.0, 0.0, 0.0));
        assert_eq!(mock.state.lock().restore_work_area_calls, 2);
    }

    #[test]
    fn stack_folder_scanner_sorts_and_ignores_hidden_files() {
        let dir = std::env::temp_dir().join(format!("dock_stack_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("SubFolder")).unwrap();
        std::fs::write(dir.join(".hidden"), b"x").unwrap();
        std::fs::write(dir.join("desktop.ini"), b"x").unwrap();
        std::fs::write(dir.join("zebra.txt"), b"hello").unwrap();
        std::fs::write(dir.join("alpha.pdf"), b"world").unwrap();

        let by_name = scan_stack_folder(&dir, StackSortBy::Name, 10).unwrap();
        let names: Vec<&str> = by_name.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["alpha.pdf", "SubFolder", "zebra.txt"]);

        let by_kind = scan_stack_folder(&dir, StackSortBy::Kind, 10).unwrap();
        assert!(by_kind[0].is_dir);
        assert_eq!(by_kind[1].name, "alpha.pdf");

        let by_mod = scan_stack_folder(&dir, StackSortBy::DateModified, 2).unwrap();
        assert_eq!(by_mod.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expand_env_path_expands_placeholders() {
        let expanded = expand_env_path("%USERPROFILE%/Downloads");
        assert!(!expanded.to_string_lossy().contains("%USERPROFILE%"));
        let tilde = expand_env_path("~/Documents");
        assert!(!tilde.to_string_lossy().starts_with("~/"));

        // Shell URIs are preserved verbatim for IShellItemImageFactory
        assert_eq!(
            resolve_icon_target_path("shell:RecycleBinFolder"),
            PathBuf::from("shell:RecycleBinFolder")
        );
        // Bare executable on PATH (e.g. `sh` on Linux) resolves to an existing absolute path
        let resolved = resolve_icon_target_path("sh");
        assert!(resolved.is_absolute() && resolved.exists());
    }

    #[test]
    fn mock_bridge_supports_all_os_operations() {
        let mock = MockOsBridge::new();
        assert_eq!(mock.screen_metrics().width, 1920.0);
        assert!(mock.is_system_dark_mode());

        mock.state.lock().windows.push(WindowInfo {
            hwnd: 10,
            title: "Test".into(),
            app_id: "test".into(),
            aumid: None,
            exe_path: "test.exe".into(),
            is_minimized: false,
            is_focused: false,
            rect: Rect::new(0.0, 0.0, 800.0, 600.0),
        });
        assert_eq!(mock.enumerate_windows().unwrap().len(), 1);
        assert!(mock.capture_window_rgba(10).unwrap().is_some());
        assert!(mock.capture_window_rgba(999).unwrap().is_none());

        mock.minimize_window(10).unwrap();
        assert!(mock.state.lock().windows[0].is_minimized);
        mock.focus_or_restore_window(10).unwrap();
        assert!(!mock.state.lock().windows[0].is_minimized);
        assert!(mock.state.lock().windows[0].is_focused);
        mock.close_window(10).unwrap();
        assert!(mock.enumerate_windows().unwrap().is_empty());

        mock.launch_app("wt.exe", &["-w".into()]).unwrap();
        mock.show_in_explorer("C:\\Downloads").unwrap();
        assert!(mock.extract_icon_rgba("wt.exe", 64).unwrap().is_some());

        mock.move_to_recycle_bin("C:\\tmp.txt").unwrap();
        assert_eq!(mock.query_recycle_bin().unwrap().item_count, 1);
        mock.empty_recycle_bin().unwrap();
        assert!(mock.query_recycle_bin().unwrap().is_empty());

        mock.set_autostart(true, "C:\\dock-win11.exe").unwrap();
        assert!(mock.is_autostart_enabled().unwrap());
        mock.set_autostart(false, "C:\\dock-win11.exe").unwrap();
        assert!(!mock.is_autostart_enabled().unwrap());

        mock.trigger_shortcut(WindowsShortcut::QuickSettings).unwrap();
        assert_eq!(mock.query_power_status().percent, Some(86));
        assert_eq!(mock.list_tray_icons().len(), 2);
        mock.invoke_tray_icon("tray:wifi", false).unwrap();
        assert_eq!(mock.state.lock().invoked_tray_icons.len(), 1);

        mock.launch_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").unwrap();
        mock.open_with(r"C:\Apps\editor.exe", &[r"C:\My Docs\a.txt".into(), "b.txt".into()]).unwrap();
        mock.run_shell_command(ShellCommand::TaskManager).unwrap();
        mock.set_window_state(10, WindowCommand::Maximize).unwrap();
        let s = mock.state.lock();
        assert_eq!(
            s.launched_commands[0].0,
            "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        );
        assert_eq!(s.launched_commands[1].1, r#""C:\My Docs\a.txt" b.txt"#);
        assert_eq!(s.shell_commands, vec![ShellCommand::TaskManager]);
        assert_eq!(s.window_commands, vec![(10, WindowCommand::Maximize)]);
    }

    #[test]
    fn quote_arg_follows_command_line_to_argv_rules() {
        assert_eq!(quote_arg("simple"), "simple");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg(r"C:\Program Files\x"), r#""C:\Program Files\x""#);
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_arg(r"C:\dir with space\"), r#""C:\dir with space\\""#);
        assert_eq!(shell_command_target(ShellCommand::TerminalAdmin), Some(("wt.exe", "", true)));
        assert_eq!(shell_command_target(ShellCommand::Lock), None);
    }
}
