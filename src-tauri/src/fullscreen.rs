//! Fullscreen watcher (formerly a PowerShell loop in the Electron host): every 1.5s checks whether the
//! foreground window (not the desktop, the taskbar or the island itself) covers the selected
//! monitor, in physical pixels with a 6px tolerance.

use crate::display::PhysRect;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(1500);
const TOLERANCE: i32 = 6;

#[derive(Default)]
pub struct FullscreenWatcher {
    running: AtomicBool,
    token: Arc<AtomicU64>,
    is_fullscreen: Arc<AtomicBool>,
}

impl FullscreenWatcher {
    pub fn start(
        &self,
        get_bounds: impl Fn() -> Option<PhysRect> + Send + 'static,
        on_change: impl Fn(bool) + Send + 'static,
    ) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let my_token = self.token.fetch_add(1, Ordering::SeqCst) + 1;
        let token = self.token.clone();
        let state = self.is_fullscreen.clone();
        std::thread::spawn(move || {
            while token.load(Ordering::SeqCst) == my_token {
                let next = get_bounds().map(|b| foreground_covers(&b)).unwrap_or(false);
                if state.swap(next, Ordering::SeqCst) != next && token.load(Ordering::SeqCst) == my_token {
                    on_change(next);
                }
                std::thread::sleep(TICK);
            }
        });
    }

    /// Stops the loop; if the island was hidden by a fullscreen window, reports `false` so it reappears.
    pub fn stop(&self, on_change: impl Fn(bool)) {
        if !self.running.swap(false, Ordering::SeqCst) {
            return;
        }
        self.token.fetch_add(1, Ordering::SeqCst);
        if self.is_fullscreen.swap(false, Ordering::SeqCst) {
            on_change(false);
        }
    }
}

#[cfg(windows)]
fn foreground_covers(b: &PhysRect) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
    };
    unsafe {
        let h = GetForegroundWindow();
        if h.is_null() {
            return false;
        }
        let mut buf = [0u16; 256];
        let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == std::process::id() {
            return false;
        }
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(h, &mut r) == 0 {
            return false;
        }
        r.left <= b.x + TOLERANCE
            && r.top <= b.y + TOLERANCE
            && r.right >= b.x + b.width - TOLERANCE
            && r.bottom >= b.y + b.height - TOLERANCE
    }
}

#[cfg(not(windows))]
fn foreground_covers(_b: &PhysRect) -> bool {
    false
}
