#![cfg(windows)]

use crate::controller::{DockController, FocusRequest, MenuKey, Modifiers, ShellEvent};
use dock_render::gpu::GpuDockRenderer;
use dock_settings::window::{SettingsCommand, SettingsHost};
use dock_win32::restore_taskbar_emergency;
use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent,
    UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, TME_LEAVE,
    TRACKMOUSEEVENT, VK_R,
};
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, DispatchMessageW,
    FindWindowW,
    GetCursorPos, GetSystemMetrics, IsWindow, KillTimer, MessageBoxW, MsgWaitForMultipleObjectsEx,
    PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterShellHookWindow,
    RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST, MA_NOACTIVATE,
    MB_ICONERROR, MB_OK, MSG, MWMO_INPUTAVAILABLE, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    PM_REMOVE, QS_ALLINPUT, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_SHOWNOACTIVATE, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DROPFILES, WM_ENDSESSION, WM_HOTKEY, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST,
    WM_NULL,
    WM_POWERBROADCAST, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SYSKEYDOWN, WM_TIMER,
    WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_EX_ACCEPTFILES, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WTS_SESSION_UNLOCK,
};

const EMERGENCY_RESTORE_HOTKEY_ID: i32 = 1;
const OS_POLL_TIMER_ID: usize = 1;
const ANIM_TIMER_ID: usize = 2;
const CLOCK_TIMER_ID: usize = 3;
/// One-shot timer shortly after startup to pull the non-blocking initial indicator snapshot.
const INITIAL_STATUS_TIMER_ID: usize = 4;
/// Short burst of re-checks after session unlock / resume from sleep so Explorer cannot leave
/// its native taskbar visible or push the Dock behind it.
const UNLOCK_REASSERT_TIMER_ID: usize = 5;
const UNLOCK_REASSERT_DELAYS_MS: [u32; 3] = [150, 400, 900];
const WM_APP_DEFERRED: u32 = WM_APP + 1;
/// Posted by a second `dock-win11` launch: open "Ajustes do Dock" in the running instance.
const WM_APP_OPEN_SETTINGS: u32 = WM_APP + 2;
const OVERLAY_CLASS: PCWSTR = w!("DockWin11OverlayWindow");
const SINGLE_INSTANCE_MUTEX: PCWSTR = w!("Local\\DockWin11.SingleInstance");

// RegisterShellHookWindow notification codes.
const HSHELL_WINDOWCREATED: usize = 1;
const HSHELL_WINDOWDESTROYED: usize = 2;
const HSHELL_WINDOWACTIVATED: usize = 4;
const HSHELL_REDRAW: usize = 6;
const HSHELL_RUDEAPPACTIVATED: usize = 0x8004;
const HSHELL_FLASH: usize = 0x8006;

const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;
const VK_MENU_CODE: i32 = 0x12;

/// Overlay window of the running Dock (0 = none): lets the host process (the Dynamic Island)
/// post messages to the Dock thread.
static OVERLAY_HWND: AtomicIsize = AtomicIsize::new(0);
/// The host wants the top strip reserved for the Dynamic Island (read by the Dock loop).
static TOP_BAR_REQUESTED: AtomicBool = AtomicBool::new(false);
/// winit allows a single event loop per process: when the Dock stops, its settings host is
/// parked here (window closed, loop idle) and reused if the Dock is started again.
static PARKED_SETTINGS_HOST: Mutex<Option<SettingsHost>> = Mutex::new(None);

fn overlay_hwnd() -> Option<HWND> {
    match OVERLAY_HWND.load(Ordering::SeqCst) {
        0 => None,
        raw => Some(HWND(raw as *mut std::ffi::c_void)),
    }
}

/// Forgets the overlay handle once the Dock thread has ended (also after a startup error).
pub(crate) fn clear_overlay_hwnd() {
    OVERLAY_HWND.store(0, Ordering::SeqCst);
}

/// Whether the Dock's overlay window exists (the Dock thread finished initializing).
pub fn is_overlay_ready() -> bool {
    overlay_hwnd().is_some()
}

/// Asks the running Dock to quit cleanly (restoring the taskbar and work area). Returns `false`
/// when there is no overlay window yet (or anymore).
pub fn post_close() -> bool {
    overlay_hwnd().is_some_and(|hwnd| unsafe {
        PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok()
    })
}

/// Opens "Ajustes do Dock" in the running Dock.
pub fn post_open_settings() -> bool {
    overlay_hwnd().is_some_and(|hwnd| unsafe {
        PostMessageW(Some(hwnd), WM_APP_OPEN_SETTINGS, WPARAM(0), LPARAM(0)).is_ok()
    })
}

/// Reserves (or releases) the top strip for the Dynamic Island. Safe from any thread: the
/// value is picked up by the Dock loop outside any `RefCell` borrow.
pub fn set_top_bar_requested(requested: bool) {
    TOP_BAR_REQUESTED.store(requested, Ordering::SeqCst);
    if let Some(hwnd) = overlay_hwnd() {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED, WPARAM(0), LPARAM(0));
        }
    }
}

pub(crate) fn top_bar_requested() -> bool {
    TOP_BAR_REQUESTED.load(Ordering::SeqCst)
}

thread_local! {
    static ACTIVE_RUNTIME: RefCell<Option<WinRuntimeState>> = const { RefCell::new(None) };
    static PENDING_SETTINGCHANGE: Cell<bool> = const { Cell::new(false) };
    static PENDING_EMERGENCY_RESTORE: Cell<bool> = const { Cell::new(false) };
    static PENDING_SHELL_RECOVERY: Cell<bool> = const { Cell::new(false) };
    static SHELLHOOK_MSG: Cell<u32> = const { Cell::new(0) };
    static TASKBAR_CREATED_MSG: Cell<u32> = const { Cell::new(0) };
    static UNLOCK_REASSERT_STAGE: Cell<usize> = const { Cell::new(0) };
}

struct WinRuntimeState {
    controller: DockController,
    renderer: GpuDockRenderer,
    dpi_scale: f32,
    last_frame: Instant,
    needs_render: bool,
    was_animating: bool,
    tracking_mouse: bool,
    shell_hook_active: bool,
    settings_host: Option<SettingsHost>,
}

fn signed_lo_word(v: usize) -> f32 {
    (v & 0xFFFF) as i16 as f32
}

fn signed_hi_word(v: usize) -> f32 {
    ((v >> 16) & 0xFFFF) as i16 as f32
}

fn mouse_modifiers(wparam: WPARAM) -> Modifiers {
    Modifiers {
        shift: wparam.0 & MK_SHIFT != 0,
        ctrl: wparam.0 & MK_CONTROL != 0,
        alt: unsafe { GetKeyState(VK_MENU_CODE) } < 0,
    }
}

fn menu_key(vk: usize) -> Option<MenuKey> {
    Some(match vk {
        0x26 => MenuKey::Up,
        0x28 => MenuKey::Down,
        0x25 => MenuKey::Left,
        0x27 => MenuKey::Right,
        0x0D | 0x20 => MenuKey::Enter,
        0x1B => MenuKey::Escape,
        0x24 => MenuKey::Home,
        0x23 => MenuKey::End,
        _ => return None,
    })
}

/// Runs `f` with the runtime state unless it is already borrowed (re-entrant message).
fn with_rt<R>(f: impl FnOnce(&mut WinRuntimeState) -> R) -> Option<R> {
    ACTIVE_RUNTIME.with(|slot| match slot.try_borrow_mut() {
        Ok(mut guard) => guard.as_mut().map(f),
        Err(_) => None,
    })
}

pub fn enable_per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn show_fatal_error_dialog(message: &str) {
    let title = HSTRING::from("Win Dock Island — Erro na Dock");
    let body = HSTRING::from(message);
    unsafe {
        MessageBoxW(None, &body, &title, MB_OK | MB_ICONERROR);
    }
}

/// Guard owning the single-instance mutex for the lifetime of the Dock. Dropping it closes the
/// handle, so a Dock stopped and started again in the same process can take the mutex again.
pub struct SingleInstance(HANDLE);

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Acquires the per-session single-instance mutex. When another Dock is already running,
/// asks it to open its settings window (if `open_settings`) and returns `None`.
pub fn acquire_single_instance(open_settings: bool) -> Option<SingleInstance> {
    unsafe {
        let handle = CreateMutexW(None, true, SINGLE_INSTANCE_MUTEX).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(existing) = FindWindowW(OVERLAY_CLASS, PCWSTR::null()) {
                let msg = if open_settings { WM_APP_OPEN_SETTINGS } else { WM_APP_DEFERRED };
                let _ = PostMessageW(Some(existing), msg, WPARAM(0), LPARAM(0));
            }
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            return None;
        }
        Some(SingleInstance(handle))
    }
}

unsafe fn apply_focus_request(hwnd: HWND, request: FocusRequest) {
    unsafe {
        match request {
            // Menus need keyboard focus for arrows/Enter/Esc. The user just clicked the Dock,
            // so the foreground lock lets us take it.
            FocusRequest::TakeForMenu => {
                let _ = SetForegroundWindow(hwnd);
            }
            FocusRequest::RestorePrevious(Some(prev)) => {
                let prev = HWND(prev as usize as *mut std::ffi::c_void);
                if IsWindow(Some(prev)).as_bool() {
                    let _ = SetForegroundWindow(prev);
                }
            }
            FocusRequest::RestorePrevious(None) | FocusRequest::None => {}
        }
    }
}

/// Post-processing shared by every input message: focus hand-off and deferred OS policies.
unsafe fn after_input(hwnd: HWND) {
    let result = with_rt(|rt| {
        rt.needs_render = true;
        (
            rt.controller.take_focus_request(),
            rt.controller.has_pending_os_policy(),
        )
    });
    if let Some((focus, pending_policy)) = result {
        unsafe {
            apply_focus_request(hwnd, focus);
            if pending_policy {
                let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn manage_settings_window(rt: &mut WinRuntimeState) {
    if rt.controller.open_settings_requested {
        rt.controller.open_settings_requested = false;
        if rt.settings_host.is_none() {
            rt.settings_host = PARKED_SETTINGS_HOST
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
        }
        let config = rt.controller.state.config.clone();
        let dark = rt.controller.state.system_is_dark;
        let sent = rt.settings_host.as_ref().is_some_and(|host| {
            host.send(SettingsCommand::Open {
                config: config.clone(),
                system_is_dark: dark,
            })
        });
        if !sent {
            tracing::info!("starting dock-settings host");
            match SettingsHost::spawn(config, dark, rt.controller.settings_tx.clone()) {
                Ok(host) => rt.settings_host = Some(host),
                Err(err) => tracing::error!("failed to start settings window: {err}"),
            }
        }
    }
    if rt.controller.settings_sync_requested {
        rt.controller.settings_sync_requested = false;
        if let Some(host) = rt.settings_host.as_ref() {
            host.send(SettingsCommand::Sync {
                config: rt.controller.state.config.clone(),
                system_is_dark: rt.controller.state.system_is_dark,
            });
        }
    }
}

pub fn run(mut controller: DockController, open_settings_immediately: bool) -> Result<(), String> {
    enable_per_monitor_dpi();
    unsafe {
        let hinstance = GetModuleHandleW(PCWSTR::null()).map_err(|e| e.to_string())?;

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: OVERLAY_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let phys_w = GetSystemMetrics(SM_CXSCREEN).max(640);
        let phys_h = GetSystemMetrics(SM_CYSCREEN).max(480);
        tracing::info!("creating layered overlay window {}x{}", phys_w, phys_h);

        // WS_EX_NOACTIVATE: clicking the Dock must never steal focus from the app in front
        // (otherwise "click the focused app to minimize it" can never work).
        // Created hidden so the first frame is rendered with per-pixel alpha before showing.
        let ex_style = WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_LAYERED
            | WS_EX_ACCEPTFILES
            | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex_style,
            OVERLAY_CLASS,
            w!("dock-win11"),
            WS_POPUP,
            0,
            0,
            phys_w,
            phys_h,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;
        OVERLAY_HWND.store(hwnd.0 as isize, Ordering::SeqCst);

        let _ = RegisterHotKey(
            Some(hwnd),
            EMERGENCY_RESTORE_HOTKEY_ID,
            HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0),
            VK_R.0 as u32,
        );
        // Watch for Explorer showing its taskbar right away, even while DX12 initializes.
        dock_win32::appbar::install_taskbar_watch();
        // Catch Explorer starting after an early logon launch (or restarting later).
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED_MSG.with(|m| m.set(taskbar_created));
        // Receive WTS_SESSION_UNLOCK immediately when the user unlocks Windows 11.
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);

        // Instant window created/destroyed/activated/flash notifications (no 300ms polling lag).
        let shell_msg = RegisterWindowMessageW(w!("SHELLHOOK"));
        let shell_hook_active = shell_msg != 0 && RegisterShellHookWindow(hwnd).as_bool();
        if shell_hook_active {
            SHELLHOOK_MSG.with(|m| m.set(shell_msg));
            let _ = SetTimer(Some(hwnd), OS_POLL_TIMER_ID, 5_000, None);
        } else {
            tracing::warn!("RegisterShellHookWindow failed; falling back to faster polling");
            let _ = SetTimer(Some(hwnd), OS_POLL_TIMER_ID, 300, None);
        }
        let next_min_ms = DockController::ms_until_next_minute(chrono::Local::now());
        let _ = SetTimer(Some(hwnd), CLOCK_TIMER_ID, next_min_ms, None);

        let dpi_scale = controller.os.screen_metrics().dpi_scale.max(1.0);
        controller.atlas.set_text_scale(dpi_scale);
        controller.overlay_hwnd = Some(hwnd.0 as usize as u64);
        let mut renderer =
            GpuDockRenderer::new(hwnd, phys_w as u32, phys_h as u32, &mut controller.atlas)
                .map_err(|e| format!("GpuDockRenderer::new failed: {e}"))?;

        // Render and commit the initial transparent frame BEFORE showing the window!
        let _ = controller.tick_and_build_scene(0.0);
        if let Some(ref scene) = controller.last_scene {
            renderer
                .render(scene, &mut controller.atlas)
                .map_err(|e| format!("initial GPU frame failed: {e}"))?;
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        // Let the host (Dynamic Island) create WebView2 now that the Dock is on screen.
        crate::embedded::signal_ready();
        tracing::info!("dock-win11 overlay visible (dpi_scale={:.2})", dpi_scale);

        // From here on Task Scheduler (autostart), audio, Wi-Fi and power calls never run on this
        // thread. The workers wake the loop when they have something to show.
        controller.start_background_services(std::sync::Arc::new(|| {
            if let Some(hwnd) = overlay_hwnd() {
                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            }
        }));

        // Pull the non-blocking background indicator snapshot shortly after boot without waiting
        // for the 5 s status cadence.
        let _ = SetTimer(Some(hwnd), INITIAL_STATUS_TIMER_ID, 500, None);

        if open_settings_immediately {
            controller.open_settings_requested = true;
        }
        // Maximize/restore of other apps' windows, as they happen (rounded window corners).
        dock_win32::window_corners::install_event_hook();
        // Applied before the runtime is installed: no wnd_proc borrow can be active yet.
        controller.set_top_bar_requested(TOP_BAR_REQUESTED.load(Ordering::SeqCst));
        controller.defer_os_policies = true;

        ACTIVE_RUNTIME.with(|slot| {
            *slot.borrow_mut() = Some(WinRuntimeState {
                controller,
                renderer,
                dpi_scale,
                last_frame: Instant::now(),
                needs_render: true,
                was_animating: false,
                tracking_mouse: false,
                shell_hook_active,
                settings_host: None,
            });
        });

        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_QUIT {
                    cleanup_and_exit(hwnd);
                    return Ok(());
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            process_deferred_events(hwnd);

            let mut cursor_pt = POINT::default();
            let has_cursor_pt = GetCursorPos(&mut cursor_pt).is_ok();

            let mut should_quit = false;
            let mut still_animating = false;
            let mut auto_hide_enabled = false;
            let mut fast_poll = false;
            let mut medium_poll = false;
            let mut revealed_now = false;
            let mut has_pending_policy = false;
            let mut focus = FocusRequest::None;

            with_rt(|rt| {
                // Host request (Dynamic Island in the top strip): deferred, flushed below.
                let prev_top_bar = rt.controller.top_bar_requested();
                rt.controller
                    .set_top_bar_requested(TOP_BAR_REQUESTED.load(Ordering::SeqCst));
                if rt.controller.top_bar_requested() != prev_top_bar {
                    rt.needs_render = true;
                }
                let was_revealed = rt.controller.state.auto_hide.revealed;
                auto_hide_enabled = rt.controller.state.config.auto_hide;

                // Poll global cursor coordinates when auto-hide is active (so touching the
                // screen edge reveals an off-screen HTTRANSPARENT Dock) or while hovering
                // (to reliably detect cursor exits even if WM_MOUSELEAVE is skipped).
                // Also while a window preview is open: the gap between icon and preview is
                // transparent, so no WM_MOUSEMOVE arrives there.
                let preview_open = rt.controller.state.preview_item_id.is_some();
                if (auto_hide_enabled || preview_open || rt.controller.state.cursor_pos.is_some())
                    && has_cursor_pt
                {
                    let px = cursor_pt.x as f32 / rt.dpi_scale;
                    let py = cursor_pt.y as f32 / rt.dpi_scale;
                    if rt.controller.sync_global_cursor(px, py) {
                        rt.needs_render = true;
                    }
                }

                let now = Instant::now();
                let dt = now.duration_since(rt.last_frame).as_secs_f32().min(0.05);
                rt.last_frame = now;

                let run_tick = rt.was_animating
                    || rt.needs_render
                    || rt.controller.has_pending_tick_work();
                let animating = if run_tick {
                    rt.controller.tick_and_build_scene(dt)
                } else {
                    false
                };
                revealed_now = !was_revealed && rt.controller.state.auto_hide.revealed;
                for (thumb_hwnd, img) in rt.controller.pending_thumbnail_uploads.drain(..) {
                    rt.renderer
                        .upload_thumbnail(thumb_hwnd, img.width, img.height, &img.pixels);
                    rt.needs_render = true;
                }
                if run_tick {
                    let evicted = rt
                        .renderer
                        .prune_thumbnails(&rt.controller.active_window_hwnds);
                    for evicted_hwnd in evicted {
                        rt.controller.cached_thumbnail_hwnds.remove(&evicted_hwnd);
                    }
                }
                if animating || rt.was_animating || rt.needs_render {
                    if let Some(ref scene) = rt.controller.last_scene
                        && let Err(err) = rt.renderer.render(scene, &mut rt.controller.atlas)
                    {
                        tracing::warn!("frame render error: {err}");
                    }
                    rt.needs_render = false;
                }
                rt.was_animating = animating;

                manage_settings_window(rt);

                // A long press can open a menu during the tick.
                focus = rt.controller.take_focus_request();
                still_animating = animating;
                auto_hide_enabled = rt.controller.state.config.auto_hide;
                fast_poll = auto_hide_enabled || rt.controller.state.preview_item_id.is_some();
                medium_poll = rt.settings_host.is_some() || rt.controller.has_pending_tick_work();
                should_quit = rt.controller.quit_requested;
                has_pending_policy = rt.controller.has_pending_os_policy();
            });

            apply_focus_request(hwnd, focus);

            if has_pending_policy {
                with_rt(|rt| rt.controller.flush_os_policies());
            }

            process_deferred_events(hwnd);

            if revealed_now {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }

            if should_quit {
                PostQuitMessage(0);
                continue;
            }

            if still_animating {
                let _ = SetTimer(Some(hwnd), ANIM_TIMER_ID, 8, None);
                let _ = MsgWaitForMultipleObjectsEx(None, 8, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            } else {
                let _ = KillTimer(Some(hwnd), ANIM_TIMER_ID);
                let idle_ms = if fast_poll {
                    40
                } else if medium_poll {
                    100
                } else {
                    5_000
                };
                let _ = MsgWaitForMultipleObjectsEx(None, idle_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
        }
    }
}

fn handle_display_change() -> bool {
    let phys_w = unsafe { GetSystemMetrics(SM_CXSCREEN).max(640) as u32 };
    let phys_h = unsafe { GetSystemMetrics(SM_CYSCREEN).max(480) as u32 };
    with_rt(|rt| {
        let _ = rt.controller.poll_os_state();
        rt.dpi_scale = rt.controller.os.screen_metrics().dpi_scale.max(1.0);
        rt.controller.atlas.set_text_scale(rt.dpi_scale);
        let _ = rt.renderer.resize(phys_w, phys_h);
        rt.renderer.invalidate_frame();
        rt.needs_render = true;
        rt.controller.apply_os_policies();
    })
    .is_some()
}

fn handle_emergency_restore() -> bool {
    with_rt(|rt| {
        rt.controller.state.config.hide_native_taskbar = false;
        rt.controller.state.config.auto_hide = false;
        rt.controller.request_restore_taskbar();
        rt.controller.save_config();
        rt.needs_render = true;
    })
    .is_some()
}

fn assert_overlay_topmost(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn handle_shell_recovery(hwnd: HWND) -> bool {
    dock_win32::appbar::on_explorer_restarted();
    assert_overlay_topmost(hwnd);
    with_rt(|rt| {
        rt.controller.reapply_after_shell_event();
        rt.renderer.invalidate_frame();
        rt.needs_render = true;
    })
    .is_some()
}

/// Immediately hides any taskbar Explorer showed on unlock/resume, re-asserts topmost z-order,
/// and starts a short burst of follow-up checks in case Explorer re-shows it mid-transition.
unsafe fn trigger_unlock_reassert(hwnd: HWND) {
    dock_win32::appbar::enforce_taskbar_hidden();
    assert_overlay_topmost(hwnd);
    with_rt(|rt| {
        if dock_win32::win11::needs_appbar_upgrade() {
            rt.controller.reapply_after_shell_event();
        }
        rt.renderer.invalidate_frame();
        rt.needs_render = true;
    });
    UNLOCK_REASSERT_STAGE.with(|s| s.set(0));
    unsafe {
        let _ = SetTimer(
            Some(hwnd),
            UNLOCK_REASSERT_TIMER_ID,
            UNLOCK_REASSERT_DELAYS_MS[0],
            None,
        );
    }
}

unsafe fn process_deferred_events(hwnd: HWND) {
    if PENDING_EMERGENCY_RESTORE.with(|p| p.replace(false)) {
        restore_taskbar_emergency();
        if !handle_emergency_restore() {
            PENDING_EMERGENCY_RESTORE.with(|p| p.set(true));
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED, WPARAM(0), LPARAM(0));
            }
        }
    }

    if PENDING_SHELL_RECOVERY.with(|p| p.replace(false)) && !handle_shell_recovery(hwnd) {
        PENDING_SHELL_RECOVERY.with(|p| p.set(true));
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED, WPARAM(0), LPARAM(0));
        }
    }

    if PENDING_SETTINGCHANGE.with(|p| p.replace(false)) && !handle_display_change() {
        PENDING_SETTINGCHANGE.with(|p| p.set(true));
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe fn cleanup_and_exit(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), EMERGENCY_RESTORE_HOTKEY_ID);
        let _ = WTSUnRegisterSessionNotification(hwnd);
        let _ = DeregisterShellHookWindow(hwnd);
        let _ = KillTimer(Some(hwnd), OS_POLL_TIMER_ID);
        let _ = KillTimer(Some(hwnd), ANIM_TIMER_ID);
        let _ = KillTimer(Some(hwnd), CLOCK_TIMER_ID);
        let _ = KillTimer(Some(hwnd), INITIAL_STATUS_TIMER_ID);
        let _ = KillTimer(Some(hwnd), UNLOCK_REASSERT_TIMER_ID);
    }
    // Zoomed windows maximized again while the Dock's work area is still there: Windows then
    // fits them to the restored one.
    dock_win32::window_corners::uninstall_event_hook();
    dock_win32::appbar::uninstall_taskbar_watch();
    dock_win32::restore_window_corners();
    dock_win32::release_status_flyouts();
    let runtime = ACTIVE_RUNTIME.with(|slot| slot.borrow_mut().take());
    if let Some(mut rt) = runtime {
        rt.controller.flush_config_save();
        rt.controller.taskbar_guard.restore_now();
        rt.controller.finish_background_services(std::time::Duration::from_secs(2));
        // Close the settings window but keep its event loop for a later restart (see
        // PARKED_SETTINGS_HOST); a dead host is simply dropped.
        if let Some(host) = rt.settings_host.take()
            && host.send(SettingsCommand::Close)
        {
            *PARKED_SETTINGS_HOST.lock().unwrap_or_else(|e| e.into_inner()) = Some(host);
        }
    }
    restore_taskbar_emergency();
    OVERLAY_HWND.store(0, Ordering::SeqCst);
    // The process may keep running (Dynamic Island host): do not leave the overlay behind.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(|| unsafe {
        wnd_proc_inner(hwnd, msg, wparam, lparam)
    })) {
        Ok(res) => res,
        Err(payload) => {
            let msg_text = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(|s| s.as_str()))
                .unwrap_or("non-string panic payload");
            tracing::error!("panic intercepted in wnd_proc (msg=0x{msg:x}): {msg_text}");
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn logical_point(rt: &WinRuntimeState, lparam: LPARAM) -> (f32, f32) {
    (
        signed_lo_word(lparam.0 as usize) / rt.dpi_scale,
        signed_hi_word(lparam.0 as usize) / rt.dpi_scale,
    )
}

unsafe fn wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED_MSG.with(|m| m.get());
    if taskbar_created != 0 && msg == taskbar_created {
        tracing::info!("TaskbarCreated received: re-applying taskbar hiding and AppBars");
        if !handle_shell_recovery(hwnd) {
            PENDING_SHELL_RECOVERY.with(|p| p.set(true));
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED, WPARAM(0), LPARAM(0));
            }
        }
        return LRESULT(0);
    }

    let shell_msg = SHELLHOOK_MSG.with(|m| m.get());
    if shell_msg != 0 && msg == shell_msg {
        let target = lparam.0 as usize as u64;
        let event = match wparam.0 {
            HSHELL_WINDOWCREATED => Some(ShellEvent::WindowCreated(target)),
            HSHELL_WINDOWDESTROYED => Some(ShellEvent::WindowDestroyed(target)),
            HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED => {
                Some(ShellEvent::WindowActivated(target))
            }
            HSHELL_FLASH => Some(ShellEvent::Flash(target)),
            HSHELL_REDRAW => Some(ShellEvent::Redraw(target)),
            _ => None,
        };
        if let Some(event) = event {
            with_rt(|rt| {
                rt.controller.on_shell_event(event);
                rt.needs_render = true;
            });
        }
        return LRESULT(0);
    }

    match msg {
        WM_NCHITTEST => {
            let mut interactive = false;
            ACTIVE_RUNTIME.with(|slot| {
                if let Ok(guard) = slot.try_borrow()
                    && let Some(ref rt) = *guard
                {
                    let (px, py) = logical_point(rt, lparam);
                    interactive = rt.controller.is_point_interactive(px, py);
                }
            });
            LRESULT(if interactive {
                HTCLIENT as isize
            } else {
                HTTRANSPARENT as isize
            })
        }
        // Never activate on click: the app in front keeps focus (menus take it explicitly).
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                with_rt(|rt| {
                    rt.controller.on_focus_lost();
                    rt.needs_render = true;
                });
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut need_track_mouse = false;
            with_rt(|rt| {
                if !rt.tracking_mouse {
                    rt.tracking_mouse = true;
                    need_track_mouse = true;
                }
                let (px, py) = logical_point(rt, lparam);
                rt.controller.on_mouse_move(px, py);
                rt.needs_render = true;
            });
            if need_track_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_rt(|rt| {
                rt.tracking_mouse = false;
                rt.controller.on_mouse_leave();
                rt.needs_render = true;
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let wants_capture = with_rt(|rt| {
                let (px, py) = logical_point(rt, lparam);
                rt.controller.on_left_mouse_down(px, py, mouse_modifiers(wparam));
                rt.controller.wants_mouse_capture()
            })
            .unwrap_or(false);
            unsafe {
                // Capture so drags and long presses keep receiving moves/button-up even when
                // the pointer leaves the icon or crosses click-through areas.
                if wants_capture {
                    SetCapture(hwnd);
                }
                after_input(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with_rt(|rt| {
                let (px, py) = logical_point(rt, lparam);
                rt.controller.on_left_mouse_up(px, py, mouse_modifiers(wparam));
            });
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
                after_input(hwnd);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            // Someone else took the mouse (not our own ReleaseCapture): abort the gesture.
            if lparam.0 as usize != hwnd.0 as usize {
                with_rt(|rt| {
                    if rt.controller.wants_mouse_capture() {
                        rt.controller.on_capture_lost();
                        rt.needs_render = true;
                    }
                });
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => LRESULT(0),
        WM_RBUTTONUP => {
            with_rt(|rt| {
                let (px, py) = logical_point(rt, lparam);
                rt.controller.on_right_click(px, py, mouse_modifiers(wparam));
            });
            unsafe { after_input(hwnd) };
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            with_rt(|rt| {
                let (px, py) = logical_point(rt, lparam);
                rt.controller.on_middle_click(px, py);
            });
            unsafe { after_input(hwnd) };
            LRESULT(0)
        }
        // Alt+F4 while a menu holds focus closes the menu, never the whole Dock.
        WM_SYSKEYDOWN if wparam.0 == 0x73 => {
            with_rt(|rt| rt.controller.on_key(MenuKey::Escape));
            unsafe { after_input(hwnd) };
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let handled = menu_key(wparam.0)
                .and_then(|key| with_rt(|rt| rt.controller.on_key(key)))
                .unwrap_or(false);
            if handled {
                unsafe { after_input(hwnd) };
                LRESULT(0)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut std::ffi::c_void);
            let mut dropped = Vec::new();
            let mut drop_pt = POINT::default();
            let has_point;
            unsafe {
                let count = DragQueryFileW(hdrop, u32::MAX, None);
                for idx in 0..count {
                    let len = DragQueryFileW(hdrop, idx, None);
                    if len > 0 {
                        let mut buf = vec![0u16; (len + 1) as usize];
                        DragQueryFileW(hdrop, idx, Some(&mut buf));
                        dropped.push(String::from_utf16_lossy(&buf[..len as usize]));
                    }
                }
                // The real drop position (client coords) — the last hover position is stale.
                has_point = DragQueryPoint(hdrop, &mut drop_pt).as_bool();
                DragFinish(hdrop);
            }
            with_rt(|rt| {
                let (px, py) = if has_point {
                    (drop_pt.x as f32 / rt.dpi_scale, drop_pt.y as f32 / rt.dpi_scale)
                } else {
                    rt.controller.state.cursor_pos.unwrap_or((-1.0, -1.0))
                };
                rt.controller.on_external_file_drop(&dropped, px, py);
                rt.needs_render = true;
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == OS_POLL_TIMER_ID {
                with_rt(|rt| {
                    if dock_win32::win11::needs_appbar_upgrade() {
                        rt.controller.reapply_after_shell_event();
                    }
                    if rt
                        .controller
                        .poll_os_state_scheduled(Instant::now(), !rt.shell_hook_active)
                    {
                        rt.needs_render = true;
                    }
                });
            } else if wparam.0 == CLOCK_TIMER_ID {
                let next_min_ms = DockController::ms_until_next_minute(chrono::Local::now());
                unsafe {
                    let _ = SetTimer(Some(hwnd), CLOCK_TIMER_ID, next_min_ms, None);
                }
                with_rt(|rt| {
                    if rt.controller.state.config.show_status_pill {
                        rt.needs_render = true;
                    }
                });
            } else if wparam.0 == INITIAL_STATUS_TIMER_ID {
                unsafe {
                    let _ = KillTimer(Some(hwnd), INITIAL_STATUS_TIMER_ID);
                }
                let again = with_rt(|rt| {
                    if dock_win32::win11::needs_appbar_upgrade() {
                        rt.controller.reapply_after_shell_event();
                    }
                    let (redraw, again) = rt.controller.poll_initial_status(Instant::now());
                    rt.needs_render |= redraw;
                    again
                });
                // (`None`: the runtime was busy, nothing was checked.)
                if again.unwrap_or(true) {
                    unsafe {
                        let _ = SetTimer(Some(hwnd), INITIAL_STATUS_TIMER_ID, 250, None);
                    }
                }
            } else if wparam.0 == UNLOCK_REASSERT_TIMER_ID {
                dock_win32::appbar::enforce_taskbar_hidden();
                assert_overlay_topmost(hwnd);
                with_rt(|rt| {
                    if dock_win32::win11::needs_appbar_upgrade() {
                        rt.controller.reapply_after_shell_event();
                    }
                });
                let next_stage = UNLOCK_REASSERT_STAGE.with(|s| {
                    let next = s.get() + 1;
                    s.set(next);
                    next
                });
                unsafe {
                    if let Some(&delay_ms) = UNLOCK_REASSERT_DELAYS_MS.get(next_stage) {
                        let _ = SetTimer(Some(hwnd), UNLOCK_REASSERT_TIMER_ID, delay_ms, None);
                    } else {
                        let _ = KillTimer(Some(hwnd), UNLOCK_REASSERT_TIMER_ID);
                    }
                }
            }
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            if wparam.0 as u32 == WTS_SESSION_UNLOCK {
                tracing::info!("WTS_SESSION_UNLOCK received: enforcing taskbar hidden and topmost");
                unsafe { trigger_unlock_reassert(hwnd) };
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            let code = wparam.0 as u32;
            if code == PBT_APMRESUMEAUTOMATIC || code == PBT_APMRESUMESUSPEND {
                tracing::info!("WM_POWERBROADCAST resume received: enforcing taskbar hidden and topmost");
                unsafe { trigger_unlock_reassert(hwnd) };
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            if !handle_display_change() {
                PENDING_SETTINGCHANGE.with(|p| p.set(true));
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }
        WM_APP_DEFERRED => {
            unsafe { process_deferred_events(hwnd) };
            LRESULT(0)
        }
        WM_APP_OPEN_SETTINGS => {
            with_rt(|rt| rt.controller.open_settings_requested = true);
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == EMERGENCY_RESTORE_HOTKEY_ID {
                restore_taskbar_emergency();
                if !handle_emergency_restore() {
                    PENDING_EMERGENCY_RESTORE.with(|p| p.set(true));
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED, WPARAM(0), LPARAM(0));
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE | WM_ENDSESSION | WM_DESTROY => {
            // Logoff/shutdown may terminate us right after this message: save now (and maximize
            // the zoomed windows again, so apps saving their placement keep "maximized").
            with_rt(|rt| rt.controller.flush_config_save());
            dock_win32::restore_window_corners();
            restore_taskbar_emergency();
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
