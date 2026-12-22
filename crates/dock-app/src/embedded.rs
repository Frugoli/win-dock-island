//! Runs the Dock inside a host process (the Tauri Dynamic Island) on its own Win32 thread.
//!
//! The Dock keeps its own message loop, window and GPU renderer (`win_runtime::run`); the host
//! only starts it, asks it to stop, opens its settings and tells it whether the Dynamic Island
//! needs the top strip. A Dock failure or panic ends the Dock thread only: the native taskbar is
//! restored (panic guard + `TaskbarGuard`) and the island keeps running.

use crate::controller::DockController;
use crate::launcher::load_dock_config;
use crossbeam_channel::{unbounded, Receiver, Sender};
use dock_settings::SettingsEvent;
use dock_win32::{
    create_platform_bridge, install_panic_guard, register_critical_thread,
    restore_taskbar_emergency, restore_window_corners, unregister_critical_thread,
};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn ready_signal() -> &'static (Mutex<bool>, Condvar) {
    static READY: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();
    READY.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

fn reset_ready() {
    let (lock, _) = ready_signal();
    *lock.lock().unwrap_or_else(|e| e.into_inner()) = false;
}

/// Signals that the Dock has rendered and shown its initial frame (or stopped trying).
pub(crate) fn signal_ready() {
    let (lock, cv) = ready_signal();
    let mut ready = lock.lock().unwrap_or_else(|e| e.into_inner());
    if !*ready {
        *ready = true;
        cv.notify_all();
    }
}

/// Waits up to `timeout` for the Dock to finish rendering its first frame (or fail/exit).
/// Used by the host so WebView2 cold startup does not compete with Dock boot on Windows logon.
pub fn wait_for_ready(timeout: Duration) -> bool {
    let (lock, cv) = ready_signal();
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if *guard {
        return true;
    }
    let (guard, _) = cv
        .wait_timeout_while(guard, timeout, |ready| !*ready)
        .unwrap_or_else(|e| e.into_inner());
    *guard
}

#[derive(Debug, Clone)]
pub struct DockOptions {
    pub config_path: PathBuf,
    /// `--no-hide-taskbar`: keep the native taskbar visible this session.
    pub no_hide_taskbar: bool,
    /// `--open-settings`: open "Ajustes do Dock" right away.
    pub open_settings: bool,
    /// Registered in `HKCU\...\Run` when "Abrir com o Windows" is on.
    pub exe_path: String,
}

/// Why the Dock thread ended on its own (never reported for [`DockHandle::stop`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockExit {
    /// "Sair do Win Dock Island" in the Dock's menu, or the session is ending.
    Quit,
    /// Startup error (GPU, window) or a panic on the Dock thread.
    Failed(String),
}

pub struct DockHandle {
    thread: Option<JoinHandle<()>>,
    stopping: Arc<AtomicBool>,
}

/// One settings channel for the whole process: the settings host (and its winit loop) outlive
/// a Dock that is stopped and started again, so the next controller must read the same channel.
fn settings_channel() -> (Sender<SettingsEvent>, Receiver<SettingsEvent>) {
    static CHANNEL: OnceLock<(Sender<SettingsEvent>, Receiver<SettingsEvent>)> = OnceLock::new();
    let (tx, rx) = CHANNEL.get_or_init(unbounded);
    while rx.try_recv().is_ok() {}
    (tx.clone(), rx.clone())
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string panic payload".to_string())
}

fn run_dock(options: DockOptions) -> Result<(), String> {
    // Same per-session mutex as the former standalone dock-win11.exe: never two Docks fighting
    // over the taskbar (e.g. an old dock-win11.exe still running or autostarted).
    #[cfg(windows)]
    let _single_instance = crate::win_runtime::acquire_single_instance(false).ok_or_else(|| {
        "outra Dock já está rodando (dock-win11.exe?). Feche-a e ligue a Dock de novo.".to_string()
    })?;
    let config = load_dock_config(&options.config_path, options.no_hide_taskbar);
    // Hide the native taskbar as early as possible on startup (before icon extraction or GPU
    // initialization). Only run crash-recovery restoration when the user chose to keep it visible.
    #[cfg(windows)]
    if config.hide_native_taskbar {
        dock_win32::appbar::hide_native_taskbar();
    } else {
        dock_win32::appbar::recover_after_crash();
    }
    let os = create_platform_bridge();
    #[cfg(windows)]
    let top_bar_requested = crate::win_runtime::top_bar_requested();
    #[cfg(not(windows))]
    let top_bar_requested = false;
    let mut controller = DockController::new_with_options(
        os,
        config,
        options.config_path,
        options.exe_path,
        top_bar_requested,
        cfg!(windows),
    );
    let (tx, rx) = settings_channel();
    controller.settings_tx = tx;
    controller.settings_rx = rx;

    #[cfg(windows)]
    {
        crate::win_runtime::run(controller, options.open_settings)
    }
    #[cfg(not(windows))]
    {
        let _ = options.open_settings;
        let _ = controller.tick_and_build_scene(1.0 / 60.0);
        signal_ready();
        tracing::info!(
            "Dock headless dry-run OK on non-Windows host ({} items rendered)",
            controller.state.items.len()
        );
        Ok(())
    }
}

/// Removes the WinEvent hooks of the current thread. Windows drops them with the thread anyway,
/// but the next Dock must know that they are gone to install its own.
fn release_thread_hooks() {
    #[cfg(windows)]
    {
        dock_win32::window_corners::uninstall_event_hook();
        dock_win32::appbar::uninstall_taskbar_watch();
    }
}

/// Starts the Dock thread. `on_exit` runs on that thread when the Dock ends by itself
/// (not after [`DockHandle::stop`]).
pub fn start(
    options: DockOptions,
    on_exit: impl FnOnce(DockExit) + Send + 'static,
) -> std::io::Result<DockHandle> {
    install_panic_guard();
    reset_ready();
    let stopping = Arc::new(AtomicBool::new(false));
    let thread_stopping = stopping.clone();
    let thread = std::thread::Builder::new()
        .name("dock".into())
        .spawn(move || {
            register_critical_thread();
            let result = catch_unwind(AssertUnwindSafe(|| run_dock(options)));
            unregister_critical_thread();
            // Always wake any waiter in case the Dock failed or panicked before showing.
            signal_ready();
            // Whatever the ending (startup error, panic): no hook left behind on this thread, no
            // window left zoomed. Both are no-ops after a clean stop.
            release_thread_hooks();
            restore_window_corners();
            // Quick Settings and the tray open where Windows puts them again.
            dock_win32::release_status_flyouts();
            #[cfg(windows)]
            crate::win_runtime::clear_overlay_hwnd();
            let exit = match result {
                Ok(Ok(())) => DockExit::Quit,
                Ok(Err(err)) => DockExit::Failed(err),
                Err(payload) => {
                    // The panic hook already restored the taskbar; make sure of it.
                    restore_taskbar_emergency();
                    DockExit::Failed(format!("panic: {}", panic_message(payload.as_ref())))
                }
            };
            match &exit {
                DockExit::Quit => tracing::info!("Dock thread finished"),
                DockExit::Failed(err) => tracing::error!("Dock thread failed: {err}"),
            }
            if !thread_stopping.load(Ordering::SeqCst) {
                on_exit(exit);
            }
        })?;
    Ok(DockHandle { thread: Some(thread), stopping })
}

impl DockHandle {
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    /// Asks the Dock to quit (it restores the taskbar and the work area) and waits up to
    /// `timeout`. Returns `false` on timeout, after restoring the taskbar itself.
    ///
    /// While waiting, messages *sent* to the calling thread are dispatched: the Dock's
    /// work-area change is broadcast synchronously to every top-level window, including the
    /// host's own windows on this thread, so a plain `join()` here could deadlock.
    pub fn stop(mut self, timeout: Duration) -> bool {
        self.stopping.store(true, Ordering::SeqCst);
        let Some(thread) = self.thread.take() else { return true };
        let deadline = Instant::now() + timeout;
        // The overlay may not exist yet (Dock still starting): keep trying until it does.
        let mut close_posted = false;
        while !thread.is_finished() {
            let now = Instant::now();
            if now >= deadline {
                tracing::error!("Dock did not stop within {timeout:?}; restoring the taskbar");
                restore_window_corners();
                restore_taskbar_emergency();
                return false;
            }
            let slice = (deadline - now).min(Duration::from_millis(50));
            if !close_posted {
                close_posted = post_close();
            }
            wait_dispatching_sent_messages(&thread, slice);
        }
        let _ = thread.join();
        true
    }
}

fn post_close() -> bool {
    #[cfg(windows)]
    {
        crate::win_runtime::post_close()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

#[cfg(not(windows))]
fn wait_dispatching_sent_messages(_thread: &JoinHandle<()>, wait: Duration) {
    std::thread::sleep(wait.min(Duration::from_millis(10)));
}

#[cfg(windows)]
fn wait_dispatching_sent_messages(thread: &JoinHandle<()>, wait: Duration) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::UI::WindowsAndMessaging::{
        MsgWaitForMultipleObjectsEx, PeekMessageW, MSG, MSG_WAIT_FOR_MULTIPLE_OBJECTS_EX_FLAGS,
        PEEK_MESSAGE_REMOVE_TYPE, PM_NOREMOVE, PM_QS_SENDMESSAGE, QS_SENDMESSAGE,
    };
    let handle = HANDLE(thread.as_raw_handle());
    unsafe {
        let _ = MsgWaitForMultipleObjectsEx(
            Some(&[handle]),
            wait.as_millis() as u32,
            QS_SENDMESSAGE,
            MSG_WAIT_FOR_MULTIPLE_OBJECTS_EX_FLAGS(0),
        );
        // Dispatches pending cross-thread SendMessage calls only; posted input stays queued.
        let mut msg = MSG::default();
        let _ = PeekMessageW(
            &mut msg,
            None,
            0,
            0,
            PEEK_MESSAGE_REMOVE_TYPE(PM_NOREMOVE.0 | PM_QS_SENDMESSAGE.0),
        );
    }
}

/// Opens "Ajustes do Dock" in the running Dock. `false` if the Dock is not running.
pub fn open_settings() -> bool {
    #[cfg(windows)]
    {
        crate::win_runtime::post_open_settings()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// `window_gap` of the running Dock (`f32` bits): the host places the Dynamic Island in the top
/// bar with it (island `gap` below the top edge) and takes it back off the work area for its
/// side panel. Defaults to [`dock_core::DEFAULT_WINDOW_GAP`] until the Dock applies its config.
static WINDOW_GAP_BITS: AtomicU32 = AtomicU32::new(dock_core::DEFAULT_WINDOW_GAP.to_bits());

fn sanitize_gap(gap: f32) -> f32 {
    if gap.is_finite() { gap.max(0.0) } else { dock_core::DEFAULT_WINDOW_GAP }
}

/// Called by the Dock right before it applies the work area.
pub(crate) fn publish_window_gap(gap: f32) {
    WINDOW_GAP_BITS.store(sanitize_gap(gap).to_bits(), Ordering::SeqCst);
}

/// The Dock's `window_gap` in logical pixels (see [`dock_core::top_bar_height`]).
pub fn window_gap() -> f32 {
    f32::from_bits(WINDOW_GAP_BITS.load(Ordering::SeqCst))
}

/// Whether the Dock should keep the top strip reserved for the Dynamic Island. Kept across
/// Dock restarts; may be called before the Dock starts.
pub fn set_top_bar_requested(requested: bool) {
    #[cfg(windows)]
    crate::win_runtime::set_top_bar_requested(requested);
    #[cfg(not(windows))]
    let _ = requested;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(dir: &std::path::Path) -> DockOptions {
        DockOptions {
            config_path: dir.join("config.toml"),
            no_hide_taskbar: true,
            open_settings: false,
            exe_path: "Win Dock Island.exe".into(),
        }
    }

    #[test]
    fn dock_thread_reports_its_own_exit_but_not_a_requested_stop() {
        let dir = std::env::temp_dir().join(format!("dock_embedded_{}", std::process::id()));

        let (tx, rx) = crossbeam_channel::bounded(1);
        let handle = start(options(&dir), move |exit| {
            let _ = tx.send(exit);
        })
        .unwrap();
        // Headless hosts run one frame and return: the Dock "quits" by itself.
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(DockExit::Quit));
        assert!(wait_for_ready(Duration::from_secs(1)));
        assert!(handle.stop(Duration::from_secs(1)));

        let (tx, rx) = crossbeam_channel::bounded(1);
        let handle = start(options(&dir), move |exit| {
            let _ = tx.send(exit);
        })
        .unwrap();
        // Stopping a Dock that already ended (or is ending) is immediate and never hangs.
        assert!(handle.stop(Duration::from_secs(10)));
        let _ = rx.try_recv();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    #[test]
    fn dock_that_failed_to_start_leaves_no_taskbar_watch_behind() {
        use dock_win32::appbar;
        // (Only watches: this process never hid the taskbar, so every event is ignored.)
        std::thread::spawn(|| {
            appbar::install_taskbar_watch();
            assert!(appbar::is_taskbar_watch_installed());
            release_thread_hooks(); // what `start` does after an `Err` or a panic
        })
        .join()
        .unwrap();
        assert!(!appbar::is_taskbar_watch_installed());
    }

    #[test]
    fn published_window_gap_is_always_usable() {
        // (The static itself is shared with the controller tests running in parallel.)
        assert_eq!(sanitize_gap(12.0), 12.0);
        assert_eq!(sanitize_gap(f32::NAN), dock_core::DEFAULT_WINDOW_GAP);
        assert_eq!(sanitize_gap(-3.0), 0.0);
        assert!(window_gap().is_finite() && window_gap() >= 0.0);
    }

    #[test]
    fn panic_message_handles_str_and_string_payloads() {
        assert_eq!(panic_message(&"boom"), "boom");
        assert_eq!(panic_message(&String::from("bang")), "bang");
        assert_eq!(panic_message(&42), "non-string panic payload");
    }
}
