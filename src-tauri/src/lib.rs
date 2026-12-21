//! Win Dock Island: Tauri 2 host of the Dynamic Island, which also runs the macOS-style Dock
//! (`crates/dock-*`) on its own Win32 thread in the same process. Both start by default.
//!
//! The island sits in the top bar the Dock reserves (centered, like the notch in the macOS
//! menu bar, with the Dock's status icons on the right). When WSL is not running the island hides
//! and waits for it, while the Dock keeps running.

mod click_through;
mod display;
mod dock;
mod fullscreen;
mod tray;
mod win;
mod wsl_wait;

use dock_app::cli::Cli;
use display::PhysRect;
use fullscreen::FullscreenWatcher;
use island_core::bridge::{BridgeEvent, BridgeOptions, HookResult, WslBridge};
use island_core::settings::IslandSettings;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};

pub struct AppState {
    settings: Mutex<IslandSettings>,
    settings_path: PathBuf,
    last_snapshot: Mutex<Option<Value>>,
    pub(crate) bridge: WslBridge,
    hidden_by_user: AtomicBool,
    /// A fullscreen app covers the island's monitor (`autoHideFullscreen`).
    hidden_by_fullscreen: AtomicBool,
    /// WSL is not running: the collector is stopped and the island hidden until WSL comes back.
    pub(crate) waiting_for_wsl: AtomicBool,
    /// Mirrors the window's click-through state (starts ignoring the mouse).
    ignoring: Arc<AtomicBool>,
    /// Bumped whenever hover/interaction changes to cancel pending Low-memory transitions.
    mem_idle_gen: AtomicU64,
    pub(crate) selected_monitor: Mutex<Option<PhysRect>>,
    watcher: FullscreenWatcher,
    pub(crate) tray: Mutex<Option<tray::TrayHandles>>,
    /// Command line of this launch (`--no-dock`, `--no-island`, `--no-hide-taskbar`, ...).
    pub(crate) cli: Cli,
    pub(crate) dock: dock::DockHost,
}

impl AppState {
    pub fn settings(&self) -> IslandSettings {
        self.settings.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn is_hidden_by_user(&self) -> bool {
        self.hidden_by_user.load(Ordering::SeqCst)
    }

    pub fn is_waiting_for_wsl(&self) -> bool {
        self.waiting_for_wsl.load(Ordering::SeqCst)
    }

    /// The island is turned on for this session (not `--no-island`).
    pub fn island_enabled(&self) -> bool {
        !self.cli.no_island
    }

    fn island_should_show(&self) -> bool {
        self.island_enabled()
            && !self.is_hidden_by_user()
            && !self.hidden_by_fullscreen.load(Ordering::SeqCst)
            && !self.is_waiting_for_wsl()
    }
}

fn main_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    app.get_webview_window("main")
}

/// Shows or hides the island from the combined state (user, fullscreen, WSL, `--no-island`).
pub(crate) fn refresh_island_visibility(app: &AppHandle) {
    let show = app.state::<AppState>().island_should_show();
    if let Some(w) = main_window(app) {
        if show {
            win::show_inactive(&w);
        } else {
            win::hide(&w);
        }
    }
}

/// Same rule as Electron: geometry changes reposition, a new distro restarts the collector,
/// a new poll interval is sent to it, the fullscreen watcher follows `autoHideFullscreen`,
/// `dockEnabled` starts/stops the Dock.
pub(crate) fn apply_settings(app: &AppHandle, partial: &Value, emit_change: bool) -> IslandSettings {
    let state = app.state::<AppState>();
    let (prev, next) = {
        let mut s = state.settings.lock().unwrap_or_else(|e| e.into_inner());
        let prev = s.clone();
        *s = prev.merged(partial);
        (prev, s.clone())
    };
    if let Err(err) = next.save(&state.settings_path) {
        eprintln!("[Win Dock Island] Falha ao salvar settings: {err}");
    }

    if prev.dock_enabled != next.dock_enabled {
        // Repositions the island too (the top strip depends on the Dock).
        dock::sync(app);
    } else if prev.display_index != next.display_index
        || prev.top_offset_px != next.top_offset_px
        || prev.display_mode != next.display_mode
        || prev.side_anchor != next.side_anchor
    {
        display::position_window(app);
        dock::sync_top_bar(app);
    }
    if prev.wsl_distro != next.wsl_distro {
        // While waiting for WSL the bridge is stopped: this only stores the new distro.
        state.bridge.restart(Some(next.wsl_distro.clone()), Some(next.poll_interval_secs()));
    } else if prev.poll_interval_secs() != next.poll_interval_secs() {
        state.bridge.set_poll_interval(next.poll_interval_secs());
    }
    if prev.auto_hide_fullscreen != next.auto_hide_fullscreen {
        sync_fullscreen_watcher(app);
    }
    tray::sync(app);
    if emit_change {
        let _ = app.emit_to("main", "island:settings-changed", &next);
    }
    next
}

pub(crate) fn toggle_hidden_by_user(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.hidden_by_user.fetch_xor(true, Ordering::SeqCst);
    refresh_island_visibility(app);
    tray::sync(app);
}

fn on_fullscreen_change(app: &AppHandle, is_fullscreen: bool) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let state = handle.state::<AppState>();
        state.hidden_by_fullscreen.store(is_fullscreen, Ordering::SeqCst);
        if state.is_hidden_by_user() {
            return;
        }
        refresh_island_visibility(&handle);
    });
}

fn sync_fullscreen_watcher(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.settings().auto_hide_fullscreen {
        let bounds_app = app.clone();
        let change_app = app.clone();
        state.watcher.start(
            move || *bounds_app.state::<AppState>().selected_monitor.lock().unwrap_or_else(|e| e.into_inner()),
            move |fs| on_fullscreen_change(&change_app, fs),
        );
    } else {
        state.watcher.stop(|fs| on_fullscreen_change(app, fs));
    }
}

fn on_bridge_event(app: &AppHandle, event: BridgeEvent) {
    match event {
        BridgeEvent::Snapshot(snapshot) => {
            let state = app.state::<AppState>();
            {
                let mut last = state.last_snapshot.lock().unwrap_or_else(|e| e.into_inner());
                let prev_usage = last.as_ref().and_then(|l| l.get("usage")).cloned();
                let mut stored = snapshot.clone();
                if let (Value::Object(map), Some(usage)) = (&mut stored, prev_usage) {
                    map.entry("usage").or_insert(usage);
                }
                *last = Some(stored);
            }
            // Forwarded as-is: an unchanged (absent) `usage` keeps referential stability in the renderer.
            let _ = app.emit_to("main", "island:telemetry", snapshot);
        }
        BridgeEvent::WslStopped => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                if handle.state::<AppState>().dock.is_running() {
                    // The Dock replaces the taskbar: it must not die with WSL. The island hides
                    // and comes back when WSL is running again.
                    eprintln!("[Win Dock Island] WSL2 encerrado — Dynamic Island aguardando o WSL.");
                    wsl_wait::enter(&handle);
                } else {
                    // Island only (Dock off): same as Win Dynamic Island, close with WSL.
                    eprintln!("[Win Dock Island] WSL2 encerrado — fechando (Dock desligada).");
                    handle.exit(0);
                }
            });
        }
    }
}

/// Debug builds are compiled inside WSL, so the repository's collector is reachable through its
/// Linux path; release builds use the bundled resource next to the executable.
fn collector_script_path(app: &AppHandle) -> String {
    if cfg!(debug_assertions) {
        return concat!(env!("CARGO_MANIFEST_DIR"), "/../collector/index.mjs").replace("/src-tauri/../", "/");
    }
    app.path()
        .resource_dir()
        .map(|d| d.join("collector").join("index.mjs").to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Settings of the previous apps: Win Dynamic Island (Tauri, `com.henri.windynamicisland`) and,
/// before it, Electron (userData folder named after package.json's `name`, `productName` as
/// fallback). The first one found is copied once; the old files are left untouched.
fn migrate_previous_settings(app: &AppHandle, target: &Path) {
    if target.exists() {
        return;
    }
    let mut candidates = Vec::new();
    if let Ok(data) = app.path().data_dir() {
        candidates.push(data.join("com.henri.windynamicisland").join("island-settings.json"));
    }
    if let Ok(config) = app.path().config_dir() {
        for dir in ["win-dynamic-island", "Win Dynamic Island"] {
            candidates.push(config.join(dir).join("island-settings.json"));
        }
    }
    if let Some(old) = candidates.into_iter().find(|p| p.is_file()) {
        if let Some(dir) = target.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::copy(&old, target);
    }
}

/// Maximum time WebView2 creation waits for the Dock to render its initial frame on startup
/// so `msedgewebview2.exe` cold boot does not contend with Dock initialization and taskbar hiding.
const DOCK_READY_WAIT: Duration = Duration::from_millis(2_500);

fn create_main_window(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    if main_window(app).is_some() {
        return Ok(());
    }
    let window = tauri::WebviewWindowBuilder::new(
        app,
        "main",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .title("Win Dock Island")
    .inner_size(620.0, 540.0)
    .transparent(true)
    .decorations(false)
    .shadow(false)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .closable(true)
    .skip_taskbar(true)
    .always_on_top(true)
    .visible(true)
    .focused(false)
    .disable_drag_drop_handler()
    .build()?;

    let state = app.state::<AppState>();
    // Start click-through on the transparent area; the renderer turns it off over the shell.
    win::set_click_through(&window, true);
    win::prepare_overlay(&window);
    display::position_window(app);
    if state.island_enabled() {
        // Hidden right away (no flash) when WSL is clearly down, e.g. at Windows login.
        wsl_wait::start_island(app);
    }
    refresh_island_visibility(app);

    #[cfg(windows)]
    if let Some(hwnd) = win::raw_hwnd(&window) {
        click_through::start_cursor_feed(app.clone(), hwnd, state.ignoring.clone());
    }
    #[cfg(not(windows))]
    click_through::start_cursor_feed(app.clone(), 0, state.ignoring.clone());

    schedule_webview_memory_target(app, true);

    #[cfg(debug_assertions)]
    if std::env::var_os("ISLAND_DEVTOOLS").is_some() {
        window.open_devtools();
    }
    Ok(())
}

fn setup(app: &AppHandle, cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let settings_path = app.path().app_data_dir()?.join("island-settings.json");
    migrate_previous_settings(app, &settings_path);
    let settings = IslandSettings::load(&settings_path);

    let event_app = app.clone();
    let bridge = WslBridge::new(
        BridgeOptions {
            collector_script_path: collector_script_path(app),
            wsl_distro: settings.wsl_distro.clone(),
            poll_interval_sec: settings.poll_interval_secs(),
        },
        move |ev| on_bridge_event(&event_app, ev),
    );

    app.manage(AppState {
        settings: Mutex::new(settings),
        settings_path,
        last_snapshot: Mutex::new(None),
        bridge,
        hidden_by_user: AtomicBool::new(false),
        hidden_by_fullscreen: AtomicBool::new(false),
        waiting_for_wsl: AtomicBool::new(false),
        ignoring: Arc::new(AtomicBool::new(true)),
        mem_idle_gen: AtomicU64::new(0),
        selected_monitor: Mutex::new(None),
        watcher: FullscreenWatcher::default(),
        tray: Mutex::new(None),
        cli,
        dock: dock::DockHost::default(),
    });
    let state = app.state::<AppState>();

    // Start the Dock thread BEFORE creating the WebView2 window so the native taskbar is hidden
    // and the Dock renders its first frame without waiting for msedgewebview2.exe cold startup.
    dock::sync(app);

    tray::create(app)?;
    sync_fullscreen_watcher(app);
    display::start_monitor_watch(app.clone());

    if state.island_enabled() {
        if state.dock.is_running() {
            let handle = app.clone();
            std::thread::spawn(move || {
                dock_app::embedded::wait_for_ready(DOCK_READY_WAIT);
                let main_handle = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    if let Err(err) = create_main_window(&main_handle) {
                        tracing::error!("falha ao criar janela da Dynamic Island: {err}");
                    }
                });
            });
        } else {
            create_main_window(app)?;
        }
    }
    Ok(())
}

/// A second launch: `--open-settings` opens the Dock settings, `--wsl-ready` (WSL launcher)
/// reconnects a waiting island now; a plain launch brings a user-hidden island back.
fn on_second_instance(app: &AppHandle, args: Vec<String>) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let cli = Cli::try_parse_from_args(&args);
    if cli.open_settings {
        if !dock::open_settings(app) {
            eprintln!("[Win Dock Island] --open-settings: a Dock não está rodando.");
        }
        return;
    }
    if state.is_waiting_for_wsl() {
        wsl_wait::check_now(app);
    }
    if !cli.wsl_ready && state.is_hidden_by_user() {
        toggle_hidden_by_user(app);
    }
}

// ---- Commands: the IslandBridgeAPI contract (src/types/telemetry.ts) ---------------------

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Option<Value> {
    state.last_snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[tauri::command]
fn refresh_now(state: State<'_, AppState>) {
    state.bridge.refresh_now();
}

fn schedule_webview_memory_target(app: &AppHandle, low: bool) {
    let state = app.state::<AppState>();
    let gen = state.mem_idle_gen.fetch_add(1, Ordering::SeqCst) + 1;
    if !low {
        if let Some(w) = main_window(app) {
            win::set_memory_usage_low(&w, false);
        }
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(10));
        let Some(state) = handle.try_state::<AppState>() else { return };
        if state.mem_idle_gen.load(Ordering::SeqCst) != gen || !state.ignoring.load(Ordering::SeqCst) {
            return;
        }
        let main_handle = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if let Some(w) = main_window(&main_handle) {
                win::set_memory_usage_low(&w, true);
            }
        });
    });
}

#[tauri::command]
fn set_ignore_mouse(app: AppHandle, state: State<'_, AppState>, ignore: bool) {
    if state.ignoring.swap(ignore, Ordering::SeqCst) == ignore {
        return;
    }
    if let Some(w) = main_window(&app) {
        win::set_click_through(&w, ignore);
    }
    schedule_webview_memory_target(&app, ignore);
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> IslandSettings {
    state.settings()
}

#[tauri::command]
fn update_settings(app: AppHandle, partial: Value) -> IslandSettings {
    apply_settings(&app, &partial, false)
}

#[tauri::command]
fn get_displays(app: AppHandle) -> Vec<display::DisplayInfo> {
    display::list_displays(&app)
}

#[tauri::command]
async fn install_hooks(state: State<'_, AppState>) -> Result<HookResult, String> {
    let bridge = state.bridge.clone();
    tauri::async_runtime::spawn_blocking(move || bridge.install_hooks(false))
        .await
        .map_err(|e| e.to_string())
}

/// Account commands for the collector (add, remove, rename, pin): it answers with `{ ok, message }`.
#[tauri::command]
async fn collector_command(state: State<'_, AppState>, payload: Value) -> Result<Value, String> {
    if payload.get("cmd").and_then(Value::as_str) != Some("accounts") {
        return Err("comando não permitido".into());
    }
    let bridge = state.bridge.clone();
    tauri::async_runtime::spawn_blocking(move || bridge.request(payload))
        .await
        .map_err(|e| e.to_string())
}

/// "Ajustes do Dock…" from the island's settings.
#[tauri::command]
fn open_dock_settings(app: AppHandle) -> bool {
    dock::open_settings(&app)
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Entry point of the single executable. Maintenance flags (`--restore-taskbar`,
/// `--install-autostart`, `--uninstall-autostart`) run and exit before anything else, even while
/// another instance is running, exactly like the former `dock-win11.exe`.
pub fn main_entry() {
    let cli = Cli::from_env_or_default();
    let log_path = dock_app::launcher::init_logging(&cli.resolve_config_path());
    tracing::info!("Win Dock Island starting (args: {:?})", cli);

    let exe_path = dock_app::launcher::current_exe_path();
    if let Some(result) = dock_app::launcher::run_maintenance(&cli, &exe_path) {
        if let Err(err) = result {
            tracing::error!("fatal error: {err}");
            #[cfg(windows)]
            dock_app::win_runtime::show_fatal_error_dialog(&format!(
                "{err}\n\nLog completo salvo em:\n{}",
                log_path.display()
            ));
            let _ = log_path;
            std::process::exit(1);
        }
        return;
    }
    run(cli);
}

pub fn run(cli: Cli) {
    // A panic on the main thread (or the Dock thread) gives the native taskbar back; panics on
    // other threads (collector bridge, settings window) leave the running Dock alone.
    dock_win32::install_panic_guard();
    dock_win32::register_critical_thread();

    let setup_cli = cli.clone();
    let app = tauri::Builder::default()
        // Must be the first plugin. A second launch can arrive before `setup` has managed
        // AppState (Ambiente.ps1 and the .bashrc launcher both start the app at once):
        // `on_second_instance` uses `try_state` so it never panics.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| on_second_instance(app, args)))
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            refresh_now,
            set_ignore_mouse,
            get_settings,
            update_settings,
            get_displays,
            install_hooks,
            collector_command,
            open_dock_settings,
            quit_app
        ])
        .on_window_event(|window, event| match event {
            // Alt+F4 must not kill the island: quitting is only via the tray or quitApp.
            WindowEvent::CloseRequested { api, .. } => api.prevent_close(),
            WindowEvent::ScaleFactorChanged { .. } => {
                // Deferred so it runs after tao applies the DPI-suggested size.
                let handle = window.app_handle().clone();
                let _ = window.app_handle().run_on_main_thread(move || display::position_window(&handle));
            }
            _ => {}
        })
        .setup(move |app| {
            setup(app.handle(), setup_cli)?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("erro ao iniciar o Win Dock Island");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            if let Some(state) = app.try_state::<AppState>() {
                // First the Dock: it gives the taskbar and the work area back.
                state.dock.stop();
                state.bridge.stop();
                state.watcher.stop(|_| {});
                state.waiting_for_wsl.store(false, Ordering::SeqCst);
            }
        }
    });
}
