#![cfg(windows)]
//! Screen-space reservation through the shell AppBar API (`SHAppBarMessage`).
//!
//! `SPI_SETWORKAREA` alone does not survive: Explorer recomputes the work area from its own
//! appbar table (where the hidden native taskbar still reserves its 48 px) on every settings
//! change, so maximized windows end up covering the Dock. Registering the reservation as a real
//! appbar makes Explorer itself keep maximized windows clear of the Dock, exactly like it does
//! for the native taskbar.
//!
//! While the Dock replaces the taskbar, the native taskbar is switched to auto-hide so it no
//! longer reserves space. Its original state is persisted in the registry, so even after a crash
//! the next launch (or `--restore-taskbar`) puts it back.
//!
//! Explorer shows its hidden taskbar again now and then (measured on Windows 11 build 26300:
//! visible again while the Dock was running, then slid up by its auto-hide whenever the cursor
//! touched the bottom edge outside the Dock). A truly hidden one is never revealed by the edge,
//! so while the Dock replaces it every taskbar shown again is hidden at once
//! ([`install_taskbar_watch`]), with the 1 s poll as a backstop ([`enforce_taskbar_hidden`]).

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETSTATE, ABM_NEW,
    ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, ABM_SETSTATE, ABN_POSCHANGED, ABN_STATECHANGE,
    ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, FindWindowW, GetClassNameW,
    IsWindowVisible, RegisterClassExW, RegisterWindowMessageW, ShowWindow, ShowWindowAsync,
    CHILDID_SELF, EVENT_OBJECT_SHOW, OBJID_WINDOW, SW_HIDE, SW_SHOW, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

const APPBAR_CLASS: PCWSTR = w!("DockWin11AppBarReservation");
const APPBAR_CALLBACK: u32 = WM_APP + 0x40;
const STATE_SUBKEY: PCWSTR = w!(r"Software\DockWin11");
const STATE_VALUE: PCWSTR = w!("NativeTaskbarOriginalState");

/// Screen edge of a reservation (values are the `ABE_*` constants, used as array index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

impl Edge {
    pub const ALL: [Edge; 4] = [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom];

    fn abe(self) -> u32 {
        match self {
            Edge::Left => ABE_LEFT,
            Edge::Top => ABE_TOP,
            Edge::Right => ABE_RIGHT,
            Edge::Bottom => ABE_BOTTOM,
        }
    }

    fn index(self) -> usize {
        self.abe() as usize
    }

    fn from_index(i: usize) -> Option<Edge> {
        Edge::ALL.iter().copied().find(|e| e.index() == i)
    }
}

/// One helper appbar window per edge (0 = none). Atomics so the panic hook can release them.
static HWNDS: [AtomicIsize; 4] = [const { AtomicIsize::new(0) }; 4];
/// Reserved thickness per edge, in physical pixels.
static THICKNESS: [AtomicI32; 4] = [const { AtomicI32::new(0) }; 4];
static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);
static TASKBAR_HIDDEN_BY_US: AtomicBool = AtomicBool::new(false);
/// Whether `ABS_AUTOHIDE` was actually applied to `Shell_TrayWnd` (may be `false` during an
/// early logon launch before Explorer creates the taskbar).
static TASKBAR_AUTOHIDE_APPLIED: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED_MSG: AtomicI32 = AtomicI32::new(0);
/// `EVENT_OBJECT_SHOW` hook of [`install_taskbar_watch`] (0 = none).
static TASKBAR_WATCH: AtomicIsize = AtomicIsize::new(0);
const EMPTY_RECT: RECT = RECT { left: 0, top: 0, right: 0, bottom: 0 };
/// Last rectangle sent with `ABM_SETPOS`, per edge: our own appbars notify each other with
/// `ABN_POSCHANGED`, so an unchanged rectangle must not be sent again (no ping-pong).
static LAST_RECT: parking_lot::Mutex<[RECT; 4]> = parking_lot::Mutex::new([EMPTY_RECT; 4]);

fn appbar_data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: APPBAR_CALLBACK,
        ..Default::default()
    }
}

fn primary_monitor_rect() -> RECT {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcMonitor
        } else {
            use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            }
        }
    }
}

fn clamp_to_edge(rc: &mut RECT, edge: Edge, thickness: i32) {
    match edge {
        Edge::Left => rc.right = rc.left + thickness,
        Edge::Top => rc.bottom = rc.top + thickness,
        Edge::Right => rc.left = rc.right - thickness,
        Edge::Bottom => rc.top = rc.bottom - thickness,
    }
}

/// Negotiates the edge rectangle with Explorer (`ABM_QUERYPOS` + `ABM_SETPOS`).
/// Without `force`, an unchanged rectangle is not sent again.
fn set_pos(edge: Edge, hwnd: HWND, force: bool) {
    let thickness = THICKNESS[edge.index()].load(Ordering::SeqCst);
    if thickness <= 0 {
        return;
    }
    let mut abd = appbar_data(hwnd);
    abd.uEdge = edge.abe();
    abd.rc = primary_monitor_rect();
    clamp_to_edge(&mut abd.rc, edge, thickness);
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        // QUERYPOS may shift the rectangle away from other appbars: keep our thickness.
        clamp_to_edge(&mut abd.rc, edge, thickness);
        {
            let mut last = LAST_RECT.lock();
            if !force && last[edge.index()] == abd.rc {
                return;
            }
            last[edge.index()] = abd.rc;
        }
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    }
}

unsafe extern "system" fn appbar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == APPBAR_CALLBACK {
        let code = wparam.0 as u32;
        if code == ABN_POSCHANGED || code == ABN_STATECHANGE {
            if let Some(edge) = HWNDS
                .iter()
                .position(|h| h.load(Ordering::SeqCst) == hwnd.0 as isize)
                .and_then(Edge::from_index)
            {
                set_pos(edge, hwnd, false);
            }
        }
        return LRESULT(0);
    }
    let created = TASKBAR_CREATED_MSG.load(Ordering::SeqCst);
    if created != 0 && msg == created as u32 {
        // Explorer restarted: it forgot every appbar and shows its taskbar again.
        on_explorer_restarted();
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

pub fn on_explorer_restarted() {
    for edge in Edge::ALL {
        let raw = HWNDS[edge.index()].load(Ordering::SeqCst);
        if raw != 0 {
            let hwnd = HWND(raw as *mut _);
            let mut abd = appbar_data(hwnd);
            unsafe {
                SHAppBarMessage(ABM_NEW, &mut abd);
            }
            set_pos(edge, hwnd, true);
        }
    }
    if TASKBAR_HIDDEN_BY_US.load(Ordering::SeqCst) {
        TASKBAR_AUTOHIDE_APPLIED.store(false, Ordering::SeqCst);
        hide_native_taskbar();
    }
}

/// Whether `Shell_TrayWnd` currently exists (Explorer's shell is up).
pub fn is_taskbar_present() -> bool {
    unsafe {
        FindWindowW(w!("Shell_TrayWnd"), None)
            .map(|h| !h.0.is_null())
            .unwrap_or(false)
    }
}

fn ensure_class() -> bool {
    if CLASS_REGISTERED.load(Ordering::SeqCst) {
        return true;
    }
    unsafe {
        let Ok(hinstance) = GetModuleHandleW(PCWSTR::null()) else {
            return false;
        };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(appbar_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: APPBAR_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED_MSG.store(msg as i32, Ordering::SeqCst);
    }
    CLASS_REGISTERED.store(true, Ordering::SeqCst);
    true
}

/// Reserves `thickness` physical pixels along `edge` of the primary monitor (0 releases it).
/// Must be called on a thread that pumps messages. Returns `false` when Explorer refused the
/// appbar (no shell running): the caller should fall back to `SPI_SETWORKAREA`.
pub fn reserve(edge: Edge, thickness: i32) -> bool {
    let idx = edge.index();
    if thickness <= 0 {
        release(edge);
        return true;
    }
    let previous = THICKNESS[idx].swap(thickness, Ordering::SeqCst);
    let raw = HWNDS[idx].load(Ordering::SeqCst);
    if raw != 0 {
        if previous != thickness {
            set_pos(edge, HWND(raw as *mut _), true);
        }
        return true;
    }
    if !ensure_class() {
        return false;
    }
    unsafe {
        let hinstance = GetModuleHandleW(PCWSTR::null()).ok();
        // Hidden tool window: never shown, never in Alt+Tab; it only owns the reservation.
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            APPBAR_CLASS,
            w!("dock-win11 appbar"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance.map(Into::into),
            None,
        ) else {
            THICKNESS[idx].store(0, Ordering::SeqCst);
            return false;
        };
        let mut abd = appbar_data(hwnd);
        if SHAppBarMessage(ABM_NEW, &mut abd) == 0 {
            let _ = DestroyWindow(hwnd);
            THICKNESS[idx].store(0, Ordering::SeqCst);
            return false;
        }
        HWNDS[idx].store(hwnd.0 as isize, Ordering::SeqCst);
        set_pos(edge, hwnd, true);
    }
    true
}

pub fn release(edge: Edge) {
    let idx = edge.index();
    THICKNESS[idx].store(0, Ordering::SeqCst);
    LAST_RECT.lock()[idx] = EMPTY_RECT;
    let raw = HWNDS[idx].swap(0, Ordering::SeqCst);
    if raw != 0 {
        let hwnd = HWND(raw as *mut _);
        let mut abd = appbar_data(hwnd);
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut abd);
            // Fails harmlessly when called from another thread (panic hook): the process exits.
            let _ = DestroyWindow(hwnd);
        }
    }
}

pub fn release_all() {
    for edge in Edge::ALL {
        release(edge);
    }
}

pub fn has_reservations() -> bool {
    HWNDS.iter().any(|h| h.load(Ordering::SeqCst) != 0)
}

// ----------------------------------------------------------------------------------------
// Native taskbar
// ----------------------------------------------------------------------------------------

fn for_each_taskbar(mut f: impl FnMut(HWND)) {
    unsafe {
        if let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), None)
            && !primary.0.is_null()
        {
            f(primary);
        }
        let mut prev = HWND::default();
        while let Ok(sec) = FindWindowExW(None, Some(prev), w!("Shell_SecondaryTrayWnd"), None) {
            if sec.0.is_null() {
                break;
            }
            f(sec);
            prev = sec;
        }
    }
}

fn taskbar_state() -> Option<u32> {
    unsafe {
        let tray = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        if tray.0.is_null() {
            return None;
        }
        let mut abd = appbar_data(tray);
        Some(SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32)
    }
}

fn set_taskbar_state(state: u32) {
    unsafe {
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None)
            && !tray.0.is_null()
        {
            let mut abd = appbar_data(tray);
            abd.lParam = LPARAM(state as isize);
            SHAppBarMessage(ABM_SETSTATE, &mut abd);
        }
    }
}

fn open_state_key(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<HKEY> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            STATE_SUBKEY,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            access,
            None,
            &mut key,
            None,
        )
        .is_ok()
        .then_some(key)
    }
}

fn saved_taskbar_state() -> Option<u32> {
    let key = open_state_key(KEY_READ)?;
    unsafe {
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let mut kind = REG_VALUE_TYPE(0);
        let ok = RegQueryValueExW(
            key,
            STATE_VALUE,
            None,
            Some(&mut kind),
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(key);
        (ok && kind == REG_DWORD).then_some(value)
    }
}

fn save_taskbar_state(state: u32) {
    if let Some(key) = open_state_key(KEY_WRITE) {
        unsafe {
            let _ = RegSetValueExW(key, STATE_VALUE, None, REG_DWORD, Some(&state.to_le_bytes()));
            let _ = RegCloseKey(key);
        }
    }
}

fn clear_saved_taskbar_state() {
    if let Some(key) = open_state_key(KEY_WRITE) {
        unsafe {
            let _ = RegDeleteValueW(key, STATE_VALUE);
            let _ = RegCloseKey(key);
        }
    }
}

/// Switches the native taskbar to auto-hide (so it stops reserving space) and hides it.
pub fn hide_native_taskbar() {
    // First of all: auto-hide gives the taskbar's strip back to the work area.
    let _ = crate::win11::capture_original_work_area();
    if let Some(current) = taskbar_state() {
        // A saved value means a previous run did not restore it (crash): keep the original.
        if saved_taskbar_state().is_none() {
            save_taskbar_state(current);
        }
        if current & ABS_AUTOHIDE == 0 {
            set_taskbar_state(current | ABS_AUTOHIDE);
        }
        TASKBAR_AUTOHIDE_APPLIED.store(true, Ordering::SeqCst);
    } else {
        TASKBAR_AUTOHIDE_APPLIED.store(false, Ordering::SeqCst);
    }
    for_each_taskbar(|h| unsafe {
        let _ = ShowWindow(h, SW_HIDE);
    });
    TASKBAR_HIDDEN_BY_US.store(true, Ordering::SeqCst);
}

/// Shows the native taskbar again and restores its original auto-hide setting.
pub fn show_native_taskbar() {
    TASKBAR_HIDDEN_BY_US.store(false, Ordering::SeqCst);
    TASKBAR_AUTOHIDE_APPLIED.store(false, Ordering::SeqCst);
    if let Some(original) = saved_taskbar_state() {
        set_taskbar_state(original);
        clear_saved_taskbar_state();
    }
    for_each_taskbar(|h| unsafe {
        let _ = ShowWindow(h, SW_SHOW);
    });
}

fn is_taskbar(hwnd: HWND) -> bool {
    let mut class = [0u16; 32];
    let len = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
    matches!(
        String::from_utf16_lossy(&class[..len]).as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

unsafe extern "system" fn on_window_shown(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0
        || id_child != CHILDID_SELF as i32
        || hwnd.0.is_null()
        || !TASKBAR_HIDDEN_BY_US.load(Ordering::SeqCst)
    {
        return;
    }
    // Never unwind into user32.
    let _ = std::panic::catch_unwind(|| {
        if is_taskbar(hwnd) {
            tracing::debug!("Explorer showed its taskbar again: hidden");
            // Asynchronous: a busy Explorer never blocks the Dock.
            unsafe {
                let _ = ShowWindowAsync(hwnd, SW_HIDE);
            }
        }
    });
}

/// Hides every native taskbar Explorer shows again while the Dock replaces it. Call on a
/// thread with a message loop (the Dock's UI thread); [`uninstall_taskbar_watch`] on the same
/// thread.
pub fn install_taskbar_watch() {
    if TASKBAR_WATCH.load(Ordering::SeqCst) != 0 {
        return;
    }
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(on_window_shown),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if hook.is_invalid() {
        tracing::warn!("SetWinEventHook(show) failed: the hidden taskbar is checked by the poll only");
    } else {
        TASKBAR_WATCH.store(hook.0 as isize, Ordering::SeqCst);
    }
}

pub fn is_taskbar_watch_installed() -> bool {
    TASKBAR_WATCH.load(Ordering::SeqCst) != 0
}

pub fn uninstall_taskbar_watch() {
    let raw = TASKBAR_WATCH.swap(0, Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(raw as *mut std::ffi::c_void));
        }
    }
}

/// The poll's backstop for [`install_taskbar_watch`]: hides again any native taskbar that is
/// visible while the Dock replaces it, and completes `ABS_AUTOHIDE` setup if `Shell_TrayWnd`
/// only appeared after an early logon launch. Returns whether a taskbar was caught.
pub fn enforce_taskbar_hidden() -> bool {
    if !TASKBAR_HIDDEN_BY_US.load(Ordering::SeqCst) {
        return false;
    }
    if !TASKBAR_AUTOHIDE_APPLIED.load(Ordering::SeqCst) && is_taskbar_present() {
        tracing::info!("Explorer taskbar appeared after early startup: hiding now");
        hide_native_taskbar();
        return true;
    }
    let mut found = false;
    for_each_taskbar(|h| unsafe {
        if IsWindowVisible(h).as_bool() {
            found = true;
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
    });
    if found {
        tracing::debug!("native taskbar visible again: hidden");
    }
    found
}

/// Restores the taskbar state a crashed run left behind (no-op after a clean exit).
pub fn recover_after_crash() {
    if saved_taskbar_state().is_some() {
        tracing::info!("restoring native taskbar state left by a previous run");
        show_native_taskbar();
    }
}
