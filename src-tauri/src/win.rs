//! Window visibility, click-through and z-order.
//!
//! On Windows this is done with raw Win32 on purpose. tao re-applies its own styles and calls
//! `ShowWindow(SW_SHOW)` (which activates the window) whenever one of its flags changes, and
//! `show()` after a `hide()` would steal focus. The window is created visible with `focus: false`
//! (tao uses `SW_SHOWNOACTIVATE` only for that first show) and tao's flags are never touched again.

use tauri::{Runtime, WebviewWindow};

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_APPWINDOW,
        WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    fn update_ex_style(hwnd: HWND, f: impl FnOnce(isize) -> isize) {
        unsafe {
            let old = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let new = f(old);
            if new != old {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new);
            }
        }
    }

    pub fn set_click_through(hwnd: HWND, ignore: bool) {
        let bits = (WS_EX_TRANSPARENT | WS_EX_LAYERED) as isize;
        update_ex_style(hwnd, |s| if ignore { s | bits } else { s & !bits });
    }

    /// Tool window: not in the taskbar nor in Alt+Tab.
    pub fn make_tool_window(hwnd: HWND) {
        update_ex_style(hwnd, |s| (s | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize));
    }

    pub fn assert_topmost(hwnd: HWND) {
        unsafe {
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
        }
    }

    pub fn show_inactive(hwnd: HWND) {
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        assert_topmost(hwnd);
    }

    pub fn hide(hwnd: HWND) {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(windows)]
pub fn raw_hwnd<R: Runtime>(win: &WebviewWindow<R>) -> Option<isize> {
    win.hwnd().ok().map(|h| h.0 as isize)
}

#[cfg(windows)]
fn with_hwnd<R: Runtime>(win: &WebviewWindow<R>, f: fn(windows_sys::Win32::Foundation::HWND)) {
    if let Some(h) = raw_hwnd(win) {
        f(h as windows_sys::Win32::Foundation::HWND);
    }
}

pub fn set_click_through<R: Runtime>(win: &WebviewWindow<R>, ignore: bool) {
    #[cfg(windows)]
    {
        if let Some(h) = raw_hwnd(win) {
            imp::set_click_through(h as _, ignore);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = win.set_ignore_cursor_events(ignore);
    }
}

pub fn prepare_overlay<R: Runtime>(win: &WebviewWindow<R>) {
    #[cfg(windows)]
    {
        with_hwnd(win, imp::make_tool_window);
        with_hwnd(win, imp::assert_topmost);
    }
    #[cfg(not(windows))]
    {
        let _ = win.set_always_on_top(true);
    }
}

pub fn show_inactive<R: Runtime>(win: &WebviewWindow<R>) {
    #[cfg(windows)]
    with_hwnd(win, imp::show_inactive);
    #[cfg(not(windows))]
    {
        let _ = win.show();
    }
}

pub fn hide<R: Runtime>(win: &WebviewWindow<R>) {
    #[cfg(windows)]
    with_hwnd(win, imp::hide);
    #[cfg(not(windows))]
    {
        let _ = win.hide();
    }
}

/// Hints WebView2 to release idle memory while the island is collapsed (`Low`) and restore full
/// responsiveness immediately when the user interacts with it (`Normal`).
pub fn set_memory_usage_low<R: Runtime>(win: &WebviewWindow<R>, low: bool) {
    #[cfg(windows)]
    {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        };
        use windows_core::Interface;

        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        let _ = win.with_webview(move |wv| unsafe {
            if let Ok(core) = wv.controller().CoreWebView2() {
                if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                    let _ = core19.SetMemoryUsageTargetLevel(level);
                }
            }
        });
    }
    #[cfg(not(windows))]
    {
        let _ = (win, low);
    }
}
