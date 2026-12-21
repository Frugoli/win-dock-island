//! The macOS-style Dock (`crates/dock-app`) running on its own thread in this process.
//!
//! It runs when `dockEnabled` (default true) and not `--no-dock`. It keeps the top bar (where
//! its status icons live) reserved while the island is shown at the top of the primary monitor.
//! "Sair do Win Dock Island" in the Dock's menu quits the whole app; a Dock failure only stops
//! the Dock (the island keeps running).

use crate::AppState;
use dock_app::embedded::{self, DockExit, DockHandle, DockOptions};
use island_core::settings::DisplayMode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// The Dock restores the taskbar and the work area on stop; past this the host does it.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct DockHost {
    handle: Mutex<Option<DockHandle>>,
    /// `--open-settings` applies to the first start only, not to a Dock re-enabled later.
    started_once: AtomicBool,
}

impl DockHost {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<DockHandle>> {
        self.handle.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_running(&self) -> bool {
        self.lock().as_ref().is_some_and(|h| !h.is_finished())
    }

    /// Stops the Dock (if running) and waits for it to give the taskbar back.
    pub fn stop(&self) {
        let handle = self.lock().take();
        if let Some(handle) = handle {
            if !handle.stop(STOP_TIMEOUT) {
                eprintln!("[Win Dock Island] A Dock não parou a tempo; taskbar restaurada à força.");
            }
        }
    }
}

fn dock_wanted(state: &AppState) -> bool {
    !state.cli.no_dock && state.settings().dock_enabled
}

/// Starts or stops the Dock to match `dockEnabled` / `--no-dock`, then refreshes the top strip
/// request and the island's position (it sits in the Dock's top strip).
pub fn sync(app: &AppHandle) {
    let state = app.state::<AppState>();
    let want = dock_wanted(&state);
    let running = state.dock.is_running();
    // Before starting: the Dock reads the request while it initializes.
    sync_top_bar(app);
    if want && !running {
        // A Dock that ended by itself leaves a finished handle behind.
        state.dock.lock().take();
        start(app);
    } else if !want && running {
        state.dock.stop();
    }
    crate::display::position_window(app);
    crate::tray::sync(app);
}

fn start(app: &AppHandle) {
    let state = app.state::<AppState>();
    let options = DockOptions {
        config_path: state.cli.resolve_config_path(),
        no_hide_taskbar: state.cli.no_hide_taskbar,
        open_settings: state.cli.open_settings && !state.dock.started_once.swap(true, Ordering::SeqCst),
        exe_path: dock_app::launcher::current_exe_path(),
    };
    let exit_app = app.clone();
    let result = embedded::start(options, move |exit| {
        let handle = exit_app.clone();
        let _ = exit_app.run_on_main_thread(move || on_dock_exit(&handle, exit));
    });
    match result {
        Ok(handle) => *state.dock.lock() = Some(handle),
        Err(err) => eprintln!("[Win Dock Island] Falha ao iniciar a thread da Dock: {err}"),
    }
}

fn on_dock_exit(app: &AppHandle, exit: DockExit) {
    let state = app.state::<AppState>();
    state.dock.lock().take();
    match exit {
        // "Sair do Win Dock Island" (Dock menu) or the session is ending: quit everything.
        DockExit::Quit => app.exit(0),
        DockExit::Failed(err) => {
            eprintln!("[Win Dock Island] A Dock parou: {err}");
            report_dock_failure(err);
            // Without the Dock the island goes back to the plain work area.
            crate::display::position_window(app);
            crate::tray::sync(app);
        }
    }
}

/// Same dialog as the former `dock-win11.exe` fatal error, on its own thread (never blocks
/// the island's UI thread).
fn report_dock_failure(err: String) {
    #[cfg(windows)]
    std::thread::spawn(move || {
        let log = dock_app::cli::Cli::default().resolve_config_path().with_file_name("dock.log");
        dock_app::win_runtime::show_fatal_error_dialog(&format!(
            "A Dock parou: {err}\n\nA Dynamic Island continua aberta. Para tentar de novo, use \
             \"Dock\" no ícone da bandeja ou reabra o app.\n\nLog completo salvo em:\n{}",
            log.display()
        ));
    });
    #[cfg(not(windows))]
    let _ = err;
}

/// The island is shown at the top of the primary monitor: the Dock keeps the top strip
/// reserved for it even with the status icons turned off (like the macOS menu bar).
pub fn top_bar_wanted(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    state.island_enabled()
        && state.settings().display_mode == DisplayMode::TopIsland
        && crate::display::selected_is_primary(app)
}

pub fn sync_top_bar(app: &AppHandle) {
    embedded::set_top_bar_requested(top_bar_wanted(app));
}

/// Opens "Ajustes do Dock". `false` when the Dock is not running.
pub fn open_settings(app: &AppHandle) -> bool {
    app.state::<AppState>().dock.is_running() && embedded::open_settings()
}
