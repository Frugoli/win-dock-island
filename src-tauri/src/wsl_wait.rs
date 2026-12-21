//! The island follows WSL while the Dock runs all the time.
//!
//! Win Dynamic Island was started by the WSL launcher (`.bashrc`) and closed itself when the
//! distro was shut down. Now the app also starts with Windows (the Dock's autostart), so:
//! - at startup the collector only starts when WSL is running: `wsl.exe -d <distro>` would boot
//!   it at Windows login otherwise;
//! - when WSL stops (`WslStopped`) the island hides and waits instead of quitting;
//! - while waiting, a cheap check every 5s looks for the WSL VM process (no `wsl.exe` spawn) and
//!   only then confirms with `wsl.exe --list --running` (plus once a minute as a fallback);
//!   the WSL launcher (`--wsl-ready`) makes it reconnect immediately.

use crate::AppState;
use island_core::wsl;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager};

const TICK: Duration = Duration::from_secs(5);
/// Full `wsl.exe` probe every 12 ticks (~1 min) even when no VM process was seen.
const FULL_PROBE_EVERY: u32 = 12;

static WATCHING: AtomicBool = AtomicBool::new(false);

/// Starts the island's collector, unless WSL is clearly not running (then waits for it).
pub fn start_island(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !cfg!(windows) {
        state.bridge.start();
        return;
    }
    if wsl::wsl_vm_process_running() == Some(false) {
        // Typical at Windows login: wait without booting WSL, island hidden from the start.
        enter(app);
        return;
    }
    // The VM is up (or unknown): confirm the target distro off the UI thread. Unknown keeps the
    // former behaviour (start the collector, it reconnects by itself).
    let handle = app.clone();
    std::thread::spawn(move || {
        let distro = handle.state::<AppState>().settings().wsl_distro;
        let running = wsl::is_wsl_distro_running(&distro);
        let main = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if running == Some(false) {
                enter(&main);
            } else {
                main.state::<AppState>().bridge.start();
            }
        });
    });
}

/// WSL is not running: stop the collector, hide the island and watch for WSL.
pub fn enter(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.waiting_for_wsl.store(true, Ordering::SeqCst);
    state.bridge.stop();
    crate::refresh_island_visibility(app);
    crate::tray::sync(app);
    spawn_watch(app.clone());
}

/// WSL is back: reconnect the collector and show the island again (main thread).
pub fn resume(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !state.waiting_for_wsl.swap(false, Ordering::SeqCst) {
        return;
    }
    eprintln!("[Win Dock Island] WSL2 em execução — reconectando a Dynamic Island.");
    state.bridge.start();
    crate::refresh_island_visibility(app);
    crate::tray::sync(app);
}

fn resume_on_main(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || resume(&handle));
}

/// Immediate check (second launch from the WSL launcher, `--wsl-ready`).
pub fn check_now(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        if state.is_waiting_for_wsl() && wsl::is_wsl_distro_running(&state.settings().wsl_distro) == Some(true) {
            resume_on_main(&handle);
        }
    });
}

fn spawn_watch(app: AppHandle) {
    if WATCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let mut ticks_since_probe = 0u32;
        loop {
            std::thread::sleep(TICK);
            let state = app.state::<AppState>();
            if !state.is_waiting_for_wsl() {
                WATCHING.store(false, Ordering::SeqCst);
                // `enter` may have run again between the check and the store above.
                if state.is_waiting_for_wsl() && !WATCHING.swap(true, Ordering::SeqCst) {
                    continue;
                }
                return;
            }
            let vm = wsl::wsl_vm_process_running();
            if !wsl::should_probe_wsl(vm, ticks_since_probe, FULL_PROBE_EVERY) {
                ticks_since_probe += 1;
                continue;
            }
            ticks_since_probe = 0;
            if wsl::is_wsl_distro_running(&state.settings().wsl_distro) == Some(true) {
                // Picked up on the main thread; the next tick sees it and ends this loop.
                resume_on_main(&app);
            }
        }
    });
}
