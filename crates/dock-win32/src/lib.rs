#[cfg(windows)]
pub mod appbar;
pub mod autostart;
#[cfg(any(windows, test))]
pub mod flyouts;
#[cfg(any(windows, test))]
mod indicator_snapshot;
#[cfg(windows)]
pub mod indicators;
#[cfg(windows)]
pub mod status_actions;
pub mod bridge;
pub mod error;
pub mod jumplist;
pub mod types;
pub mod window_corners;

#[cfg(windows)]
pub mod win11;

pub use bridge::{
    expand_env_path, quote_arg, resolve_icon_target_path, scan_stack_folder, shell_command_target,
    MockOsBridge, MockOsState, OsBridge, TaskbarGuard,
};
pub use error::{OsError, OsResult};
pub use types::{
    AudioOutputDevice, IconCache, NetworkDetails, NetworkStatus, PowerDetails, PowerPlan,
    PowerStatus, RgbaImage, ScreenMetrics, StatusFlyout, StatusFlyoutAnchor, TrayIconInfo,
    VolumeStatus, WifiListAccess, WifiNetwork, WindowsShortcut, STANDARD_ICON_CONTENT_FILL,
    STANDARD_ICON_SIZE,
};

use std::sync::Arc;

/// Creates the native Windows 11 bridge on Windows or a mock bridge on non-Windows hosts.
pub fn create_platform_bridge() -> Arc<dyn OsBridge> {
    #[cfg(windows)]
    {
        Arc::new(win11::Win11Bridge::new())
    }
    #[cfg(not(windows))]
    {
        Arc::new(MockOsBridge::new())
    }
}

pub fn restore_taskbar_emergency() {
    #[cfg(windows)]
    win11::restore_native_taskbar_emergency();
}

/// Undoes the macOS-style window corners: zoomed windows are maximized again, DWM gets its
/// default corners back. Safe from any thread, idempotent.
pub fn restore_window_corners() {
    #[cfg(windows)]
    window_corners::restore_all();
}

/// Stops placing the Windows flyouts under the status icons (the Dock is stopping): they open
/// where Windows puts them again. Safe from any thread, idempotent.
pub fn release_status_flyouts() {
    #[cfg(windows)]
    flyouts::set_anchor(None);
}

pub fn install_panic_guard() {
    #[cfg(windows)]
    win11::install_taskbar_panic_hook();
}

/// Threads whose panic means the Dock is going down (its own UI thread and the host's main
/// thread). Empty = every thread counts (the original standalone Dock behaviour).
static CRITICAL_THREADS: parking_lot::Mutex<Vec<std::thread::ThreadId>> =
    parking_lot::Mutex::new(Vec::new());

/// Marks the calling thread as critical for the panic guard (see [`install_panic_guard`]).
pub fn register_critical_thread() {
    let id = std::thread::current().id();
    let mut list = CRITICAL_THREADS.lock();
    if !list.contains(&id) {
        list.push(id);
    }
}

/// Removes the calling thread from the critical set (e.g. the Dock thread on a clean stop).
pub fn unregister_critical_thread() {
    let id = std::thread::current().id();
    CRITICAL_THREADS.lock().retain(|t| *t != id);
}

/// Whether a panic on `thread` must restore the native taskbar. Never blocks: a panic raised
/// while the list is locked errs on the safe side and restores it.
pub fn panic_should_restore_taskbar(thread: std::thread::ThreadId) -> bool {
    match CRITICAL_THREADS.try_lock() {
        Some(list) => list.is_empty() || list.contains(&thread),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_helpers_are_callable_on_host() {
        let bridge = create_platform_bridge();
        assert!(bridge.screen_metrics().width > 0.0);
        restore_taskbar_emergency();
        install_panic_guard();
    }

    #[test]
    fn only_registered_threads_restore_the_taskbar_on_panic() {
        let other = std::thread::spawn(|| std::thread::current().id()).join().unwrap();
        // Nothing registered: every thread counts (standalone Dock behaviour).
        assert!(panic_should_restore_taskbar(other));

        let dock = std::thread::spawn(|| {
            register_critical_thread();
            register_critical_thread(); // idempotent
            std::thread::current().id()
        })
        .join()
        .unwrap();
        assert!(panic_should_restore_taskbar(dock));
        assert!(!panic_should_restore_taskbar(other));

        CRITICAL_THREADS.lock().retain(|t| *t != dock);
        assert!(panic_should_restore_taskbar(other));
    }
}
