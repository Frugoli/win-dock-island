//! Emulates Electron's `setIgnoreMouseEvents(true, { forward: true })`.
//!
//! While the window ignores the mouse the webview gets no `mousemove`, so the shell's
//! `onMouseEnter` would never fire. Every ~16ms, while ignoring and visible, read the cursor and,
//! if it is inside the window, emit `island:cursor { x, y, inside: true }` in CSS pixels (only when
//! it moved). Leaving the window emits `{ inside: false }` once. The renderer hit-tests with
//! `elementFromPoint` and turns click-through off when the cursor is over `[data-island-hit]`.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Runtime};

#[derive(Serialize, Clone)]
struct CursorPayload {
    x: f64,
    y: f64,
    inside: bool,
}

const TICK: Duration = Duration::from_millis(16);
const IDLE_TICK: Duration = Duration::from_millis(50);
const FAR_TICK: Duration = Duration::from_millis(80);
const NEAR_MARGIN_DIP: i32 = 160;

#[cfg(windows)]
fn cursor_poll_delay(rx: i32, ry: i32, width: i32, height: i32, dpi: u32) -> Duration {
    let margin = if dpi == 0 {
        NEAR_MARGIN_DIP
    } else {
        ((NEAR_MARGIN_DIP as i64 * dpi as i64) / 96) as i32
    };
    let near_x = rx >= -margin && rx < width + margin;
    let near_y = ry >= -margin && ry < height + margin;
    if near_x && near_y {
        TICK
    } else {
        FAR_TICK
    }
}

#[cfg(windows)]
pub fn start_cursor_feed<R: Runtime>(app: AppHandle<R>, hwnd: isize, ignoring: Arc<AtomicBool>) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos, IsWindowVisible};

    std::thread::spawn(move || {
        let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
        let mut last: Option<(i32, i32)> = None;
        let mut was_inside = false;
        loop {
            let active = ignoring.load(Ordering::Relaxed) && unsafe { IsWindowVisible(hwnd) } != 0;
            if !active {
                // Real mouse events take over (or the window is hidden): forget the last position.
                was_inside = false;
                last = None;
                std::thread::sleep(IDLE_TICK);
                continue;
            }
            let (mut pt, mut origin): (POINT, POINT) = (POINT { x: 0, y: 0 }, POINT { x: 0, y: 0 });
            let mut rc: RECT = unsafe { std::mem::zeroed() };
            let ok = unsafe {
                GetCursorPos(&mut pt) != 0 && GetClientRect(hwnd, &mut rc) != 0 && ClientToScreen(hwnd, &mut origin) != 0
            };
            if !ok {
                std::thread::sleep(IDLE_TICK);
                continue;
            }
            let (rx, ry) = (pt.x - origin.x, pt.y - origin.y);
            let inside = rx >= 0 && ry >= 0 && rx < rc.right && ry < rc.bottom;
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            if inside {
                if last != Some((pt.x, pt.y)) {
                    let sf = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
                    let _ = app.emit_to("main", "island:cursor", CursorPayload { x: rx as f64 / sf, y: ry as f64 / sf, inside: true });
                    last = Some((pt.x, pt.y));
                }
                was_inside = true;
                std::thread::sleep(TICK);
            } else {
                if was_inside {
                    let _ = app.emit_to("main", "island:cursor", CursorPayload { x: 0.0, y: 0.0, inside: false });
                    was_inside = false;
                    last = None;
                }
                std::thread::sleep(cursor_poll_delay(rx, ry, rc.right, rc.bottom, dpi));
            }
        }
    });
}

#[cfg(not(windows))]
pub fn start_cursor_feed<R: Runtime>(_app: AppHandle<R>, _hwnd: isize, _ignoring: Arc<AtomicBool>) {}
