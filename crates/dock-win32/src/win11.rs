#![cfg(windows)]

use crate::bridge::{
    expand_env_path, quote_arg, resolve_icon_target_path, shell_command_target, OsBridge,
};
use crate::appbar;
use crate::error::{OsError, OsResult};
use crate::jumplist::{self, KnownCategory, ShellLinkData};
use crate::types::{
    AudioOutputDevice, NetworkDetails, NetworkStatus, PowerDetails, PowerStatus, RgbaImage,
    ScreenMetrics, StatusFlyout, StatusFlyoutAnchor, TrayIconInfo, VolumeStatus, WindowsShortcut,
};
use dock_core::{
    JumpList, JumpListEntry, Rect, RecycleBinStatus, ShellCommand, WindowCommand, WindowInfo,
};
use parking_lot::Mutex;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use windows::core::{w, BOOL, GUID, HSTRING, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, PROPERTYKEY, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDIBits, GetMonitorInfoW,
    GetObjectW, MonitorFromWindow, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::Foundation::{CloseHandle, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, IPersistStream,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SetSuspendState, SYSTEM_POWER_STATUS};
use windows::Win32::System::Shutdown::{ExitWindowsEx, LockWorkStation, EWX_LOGOFF, SHTDN_REASON_FLAG_PLANNED};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
    REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_A,
    VK_B, VK_D, VK_LCONTROL, VK_LWIN, VK_N, VK_P, VK_S, VK_TAB, VK_W,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    ApplicationDocumentLists, IApplicationDocumentLists, IShellItem, IShellItemImageFactory,
    IShellLinkW, SHCreateItemFromParsingName, SHCreateMemStream, SHEmptyRecycleBinW,
    SHFileOperationW, SHLoadIndirectString, SHQueryRecycleBinW, ShellExecuteW, ShellLink,
    ADLT_FREQUENT, ADLT_RECENT, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT,
    FOF_WANTNUKEWARNING, FO_DELETE, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
    SHFILEOPSTRUCTW, SHQUERYRBINFO, SIGDN, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH,
    SIGDN_NORMALDISPLAY, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, FindWindowExW, GetForegroundWindow,
    GetSystemMetrics, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
    GetWindowPlacement, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    PostMessageW, SetForegroundWindow, ShowWindow, SystemParametersInfoW, BringWindowToTop,
    GWL_EXSTYLE, GW_OWNER, HWND_BROADCAST, SM_CXSCREEN, SM_CYSCREEN, SPIF_SENDCHANGE,
    SPIF_UPDATEINIFILE, SPI_GETWORKAREA, SPI_SETWORKAREA, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, SW_SHOWNORMAL, WINDOWPLACEMENT,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_CLOSE, WM_SETTINGCHANGE, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW,
};

/// `PKEY_AppUserModel_ID` = `{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}`, pid `5`.
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C_2855_9F79_4B39_A8D0_E1D4_2DE1_D5F3),
    pid: 5,
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetApplicationUserModelId(
        hprocess: HANDLE,
        applicationusermodelidlength: *mut u32,
        applicationusermodelid: PWSTR,
    ) -> u32;
}

const PERSONALIZE_SUBKEY: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(0x0000_0002);

static ORIGINAL_WORK_AREA: OnceLock<RECT> = OnceLock::new();
/// The shell refused an appbar and the work area was set directly with `SPI_SETWORKAREA`.
static SPI_FALLBACK_USED: AtomicBool = AtomicBool::new(false);
static IN_EMERGENCY_RESTORE: AtomicBool = AtomicBool::new(false);

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn ensure_com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

/// Remembers the user's own work area, once per process, to put it back after the
/// `SPI_SETWORKAREA` fallback. Must run before the native taskbar is switched to auto-hide:
/// Explorer then gives its strip back and the original value is lost.
pub(crate) fn capture_original_work_area() -> Option<RECT> {
    if let Some(rect) = ORIGINAL_WORK_AREA.get() {
        return Some(*rect);
    }
    let mut rect = RECT::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut rect as *mut RECT).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    Some(*ORIGINAL_WORK_AREA.get_or_init(|| rect))
}

/// Immediately restores the native Windows 11 taskbar and work area.
/// Safe to invoke from panic hooks, shutdown handlers, and `--restore-taskbar`.
/// Guards against reentrancy and broadcasts `WM_SETTINGCHANGE` asynchronously so it
/// never synchronously re-enters `wnd_proc` (avoiding double-panic / `BorrowMutError`).
pub fn restore_native_taskbar_emergency() {
    if IN_EMERGENCY_RESTORE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    appbar::release_all();
    appbar::show_native_taskbar();
    unsafe {
        if SPI_FALLBACK_USED.swap(false, Ordering::SeqCst)
            && let Some(orig) = ORIGINAL_WORK_AREA.get()
        {
            let mut rect = *orig;
            let _ = SystemParametersInfoW(
                SPI_SETWORKAREA,
                0,
                Some((&mut rect as *mut RECT).cast()),
                SPIF_UPDATEINIFILE,
            );
            let _ = PostMessageW(
                Some(HWND_BROADCAST),
                WM_SETTINGCHANGE,
                WPARAM(SPI_SETWORKAREA.0 as usize),
                LPARAM(0),
            );
        }
    }

    IN_EMERGENCY_RESTORE.store(false, Ordering::SeqCst);
}

/// Installs (once per process) a global panic hook that logs the panic and restores the native
/// Windows taskbar before unwinding. When critical threads are registered
/// ([`crate::register_critical_thread`]), only a panic on one of them restores the taskbar: in the
/// combined Dock + Dynamic Island process a panic on an island/settings thread must not hand the
/// taskbar back while the Dock keeps running with it hidden.
pub fn install_taskbar_panic_hook() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if crate::panic_should_restore_taskbar(std::thread::current().id()) {
                tracing::error!("PANIC intercepted: {info}");
                restore_native_taskbar_emergency();
                crate::window_corners::restore_all();
            } else {
                tracing::error!("PANIC intercepted on a non-critical thread (taskbar kept): {info}");
            }
            default_hook(info);
        }));
    });
}

fn primary_monitor_rect() -> RECT {
    unsafe {
        let hmon = MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcMonitor
        } else {
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            }
        }
    }
}

pub struct Win11Bridge {
    work_area_lock: Mutex<()>,
    /// Network/volume reader for the status icons, started eagerly in the background.
    indicators: crate::indicators::IndicatorPoller,
}

impl Win11Bridge {
    pub fn new() -> Self {
        ensure_com_init();
        let _ = capture_original_work_area();
        Self {
            work_area_lock: Mutex::new(()),
            indicators: crate::indicators::IndicatorPoller::start(),
        }
    }
}

/// Whether `set_work_area_inset` fell back to `SPI_SETWORKAREA` because Explorer was not ready
/// yet, and Explorer's taskbar has now appeared so real AppBar reservations can be registered.
pub fn needs_appbar_upgrade() -> bool {
    SPI_FALLBACK_USED.load(Ordering::SeqCst) && appbar::is_taskbar_present()
}

impl Default for Win11Bridge {
    fn default() -> Self {
        Self::new()
    }
}

impl OsBridge for Win11Bridge {
    fn screen_metrics(&self) -> ScreenMetrics {
        unsafe {
            let width = GetSystemMetrics(SM_CXSCREEN).max(640) as f32;
            let height = GetSystemMetrics(SM_CYSCREEN).max(480) as f32;
            let dpi = GetDpiForSystem().max(96) as f32;
            let dpi_scale = dpi / 96.0;
            ScreenMetrics {
                width: width / dpi_scale,
                height: height / dpi_scale,
                dpi_scale,
            }
        }
    }

    fn is_system_dark_mode(&self) -> bool {
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, PERSONALIZE_SUBKEY, Some(0), KEY_READ, &mut key)
                .is_err()
            {
                return true;
            }
            let mut value: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            let mut kind = REG_VALUE_TYPE(0);
            let ok = RegQueryValueExW(
                key,
                w!("AppsUseLightTheme"),
                None,
                Some(&mut kind),
                Some((&mut value as *mut u32).cast()),
                Some(&mut size),
            )
            .is_ok();
            let _ = RegCloseKey(key);
            if ok && kind == REG_DWORD {
                value == 0
            } else {
                true
            }
        }
    }

    fn set_native_taskbar_hidden(&self, hidden: bool) -> OsResult<()> {
        if hidden {
            appbar::hide_native_taskbar();
        } else {
            appbar::show_native_taskbar();
        }
        Ok(())
    }

    fn set_work_area_inset(&self, inset: (f32, f32, f32, f32)) -> OsResult<()> {
        let _guard = self.work_area_lock.lock();
        let dpi = unsafe { GetDpiForSystem().max(96) as f32 / 96.0 };
        let px = |v: f32| (v * dpi).round().max(0.0) as i32;
        let edges = [
            (appbar::Edge::Left, px(inset.0)),
            (appbar::Edge::Top, px(inset.1)),
            (appbar::Edge::Right, px(inset.2)),
            (appbar::Edge::Bottom, px(inset.3)),
        ];
        // Appbars: Explorer keeps maximized windows clear of them through every work-area
        // recalculation (a bare SPI_SETWORKAREA is overwritten by the next one).
        let all_ok = edges
            .iter()
            .all(|&(edge, thickness)| appbar::reserve(edge, thickness));
        if all_ok {
            SPI_FALLBACK_USED.store(false, Ordering::SeqCst);
            return Ok(());
        }
        tracing::warn!("shell refused the appbar reservation: falling back to SPI_SETWORKAREA");
        appbar::release_all();
        unsafe {
            let mon_rect = primary_monitor_rect();
            let mut rect = RECT {
                left: mon_rect.left + edges[0].1,
                top: mon_rect.top + edges[1].1,
                right: mon_rect.right - edges[2].1,
                bottom: mon_rect.bottom - edges[3].1,
            };
            SystemParametersInfoW(
                SPI_SETWORKAREA,
                0,
                Some((&mut rect as *mut RECT).cast()),
                SPIF_SENDCHANGE,
            )
            .map_err(|e| OsError::Api {
                context: "SPI_SETWORKAREA",
                message: e.to_string(),
            })?;
        }
        SPI_FALLBACK_USED.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn restore_work_area(&self) -> OsResult<()> {
        let _guard = self.work_area_lock.lock();
        appbar::release_all();
        if !SPI_FALLBACK_USED.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        unsafe {
            let mut rect = ORIGINAL_WORK_AREA.get().copied().unwrap_or(RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            });
            SystemParametersInfoW(
                SPI_SETWORKAREA,
                0,
                Some((&mut rect as *mut RECT).cast()),
                SPIF_SENDCHANGE,
            )
            .map_err(|e| OsError::Api {
                context: "restore SPI_SETWORKAREA",
                message: e.to_string(),
            })?;
        }
        Ok(())
    }

    fn set_window_corner_rounding(&self, enabled: bool) {
        crate::window_corners::set_enabled(enabled);
    }

    fn refresh_window_corners(&self) {
        crate::window_corners::refresh_all();
    }

    fn set_window_tile_gap(&self, gap: f32) {
        crate::window_corners::set_tile_gap(gap);
    }

    fn enforce_native_taskbar_hidden(&self) {
        appbar::enforce_taskbar_hidden();
    }

    fn enumerate_windows(&self) -> OsResult<Vec<WindowInfo>> {
        let mut results: Vec<WindowInfo> = Vec::new();
        let foreground = unsafe { GetForegroundWindow() };
        let dpi = unsafe { GetDpiForSystem().max(96) as f32 / 96.0 };

        struct EnumCtx<'a> {
            out: &'a mut Vec<WindowInfo>,
            foreground: HWND,
            dpi: f32,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            unsafe {
                let ctx = &mut *(lparam.0 as *mut EnumCtx<'_>);
                if !IsWindowVisible(hwnd).as_bool() {
                    return BOOL(1);
                }
                let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
                    return BOOL(1);
                }
                if let Ok(owner) = GetWindow(hwnd, GW_OWNER)
                    && !owner.0.is_null()
                    && (ex_style & WS_EX_APPWINDOW.0) == 0
                {
                    return BOOL(1);
                }

                // Filter out Windows 11 cloaked UWP / inactive virtual desktop windows.
                let mut cloaked: u32 = 0;
                let _ = DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    (&mut cloaked as *mut u32).cast(),
                    std::mem::size_of::<u32>() as u32,
                );
                if cloaked != 0 {
                    return BOOL(1);
                }

                let title_len = GetWindowTextLengthW(hwnd);
                if title_len <= 0 {
                    return BOOL(1);
                }
                let mut title_buf = vec![0u16; (title_len + 1) as usize];
                let copied = GetWindowTextW(hwnd, &mut title_buf);
                let title = String::from_utf16_lossy(&title_buf[..copied as usize]);
                if title.is_empty() || title == "Program Manager" || title == "dock-win11" {
                    return BOOL(1);
                }

                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                let mut exe_path = query_process_exe_path(pid).unwrap_or_default();
                let mut target_hwnd = hwnd;

                // UWP apps hosted inside ApplicationFrameHost.exe own a child CoreWindow
                // belonging to the actual app process; inspect that child for real PID/exe/AUMID.
                if exe_path
                    .to_ascii_lowercase()
                    .ends_with("applicationframehost.exe")
                    && let Some((child_hwnd, child_pid)) = find_uwp_child_window(hwnd, pid)
                {
                    target_hwnd = child_hwnd;
                    pid = child_pid;
                    if let Some(child_exe) = query_process_exe_path(child_pid) {
                        exe_path = child_exe;
                    }
                }

                let aumid = query_window_aumid(target_hwnd)
                    .or_else(|| {
                        if target_hwnd != hwnd {
                            query_window_aumid(hwnd)
                        } else {
                            None
                        }
                    })
                    .or_else(|| query_process_aumid(pid))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());

                let mut rect = RECT::default();
                let got_frame = DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&mut rect as *mut RECT).cast(),
                    std::mem::size_of::<RECT>() as u32,
                )
                .is_ok();
                if !got_frame {
                    let _ = GetWindowRect(hwnd, &mut rect);
                }
                let minimized = IsIconic(hwnd).as_bool();
                if minimized {
                    let mut placement = WINDOWPLACEMENT {
                        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                        ..Default::default()
                    };
                    if GetWindowPlacement(hwnd, &mut placement).is_ok() {
                        rect = placement.rcNormalPosition;
                    }
                }

                let logical_rect = Rect::new(
                    rect.left as f32 / ctx.dpi,
                    rect.top as f32 / ctx.dpi,
                    (rect.right - rect.left).max(0) as f32 / ctx.dpi,
                    (rect.bottom - rect.top).max(0) as f32 / ctx.dpi,
                );

                let app_id = dock_core::normalize_app_key(None, &exe_path);
                ctx.out.push(WindowInfo {
                    hwnd: hwnd.0 as usize as u64,
                    title,
                    app_id,
                    aumid,
                    exe_path,
                    is_minimized: minimized,
                    is_focused: hwnd == ctx.foreground,
                    rect: logical_rect,
                });
                BOOL(1)
            }
        }

        let mut ctx = EnumCtx {
            out: &mut results,
            foreground,
            dpi,
        };
        unsafe {
            let _ = EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut EnumCtx<'_>) as isize));
        }
        Ok(results)
    }

    fn focus_or_restore_window(&self, hwnd: u64) -> OsResult<()> {
        unsafe {
            let handle = HWND(hwnd as usize as *mut std::ffi::c_void);
            if IsIconic(handle).as_bool() {
                let _ = ShowWindow(handle, SW_RESTORE);
            }
            force_foreground(handle);
        }
        Ok(())
    }

    fn minimize_window(&self, hwnd: u64) -> OsResult<()> {
        unsafe {
            let handle = HWND(hwnd as usize as *mut std::ffi::c_void);
            // Plain SW_MINIMIZE: Windows 11 plays its own minimize animation.
            let _ = ShowWindow(handle, SW_MINIMIZE);
        }
        Ok(())
    }

    fn close_window(&self, hwnd: u64) -> OsResult<()> {
        unsafe {
            let handle = HWND(hwnd as usize as *mut std::ffi::c_void);
            let _ = PostMessageW(Some(handle), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }

    fn capture_window_rgba(&self, hwnd: u64) -> OsResult<Option<RgbaImage>> {
        unsafe {
            let handle = HWND(hwnd as usize as *mut std::ffi::c_void);
            // Minimized windows cannot be captured cleanly by PrintWindow (produce black frames);
            // return None so callers retain the last pre-minimize capture or fall back to the icon.
            if IsIconic(handle).as_bool() {
                return Ok(None);
            }
            let mut rect = RECT::default();
            if GetWindowRect(handle, &mut rect).is_err() {
                return Ok(None);
            }
            let width = (rect.right - rect.left).clamp(0, 3840) as u32;
            let height = (rect.bottom - rect.top).clamp(0, 2160) as u32;
            if width == 0 || height == 0 {
                return Ok(None);
            }

            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return Ok(None);
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // Top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
            let Ok(hbitmap) = dib else {
                let _ = DeleteDC(mem_dc);
                return Ok(None);
            };
            let old = SelectObject(mem_dc, hbitmap.into());
            let captured = PrintWindow(handle, mem_dc, PW_RENDERFULLCONTENT).as_bool();
            let result = if captured && !bits.is_null() {
                let byte_len = (width as usize) * (height as usize) * 4;
                let src = std::slice::from_raw_parts(bits as *const u8, byte_len);
                let mut rgba = vec![0u8; byte_len];
                for (dst_px, src_px) in rgba.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    dst_px[0] = src_px[2];
                    dst_px[1] = src_px[1];
                    dst_px[2] = src_px[0];
                    dst_px[3] = 255;
                }
                RgbaImage::new(width, height, rgba)
            } else {
                None
            };
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(hbitmap.into());
            let _ = DeleteDC(mem_dc);
            Ok(result)
        }
    }

    fn launch_app(&self, exec_path: &str, args: &[String]) -> OsResult<()> {
        let expanded = expand_env_path(exec_path);
        let file = HSTRING::from(expanded.as_os_str());
        let params_str = args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ");
        let params = HSTRING::from(params_str);
        unsafe {
            let res = ShellExecuteW(
                None,
                w!("open"),
                &file,
                if params.is_empty() {
                    PCWSTR::null()
                } else {
                    PCWSTR(params.as_ptr())
                },
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
            if (res.0 as isize) <= 32 {
                return Err(OsError::Api {
                    context: "ShellExecuteW",
                    message: format!("failed to launch '{exec_path}' (code {})", res.0 as isize),
                });
            }
        }
        Ok(())
    }

    fn show_properties(&self, path: &str) -> OsResult<()> {
        ensure_com_init();
        let wide = HSTRING::from(expand_env_path(path).as_os_str());
        let ok = unsafe {
            windows::Win32::UI::Shell::SHObjectProperties(
                None,
                windows::Win32::UI::Shell::SHOP_FILEPATH,
                &wide,
                PCWSTR::null(),
            )
        };
        if ok.as_bool() {
            Ok(())
        } else {
            Err(OsError::Api {
                context: "SHObjectProperties",
                message: format!("no properties sheet for '{path}'"),
            })
        }
    }

    fn show_in_explorer(&self, path: &str) -> OsResult<()> {
        let expanded = expand_env_path(path);
        let arg = format!("/select,\"{}\"", expanded.display());
        self.launch_app("explorer.exe", &[arg])
    }

    fn extract_icon_rgba(&self, target_path: &str, size: u32) -> OsResult<Option<RgbaImage>> {
        ensure_com_init();
        let resolved = resolve_icon_target_path(target_path);
        let wide_path = HSTRING::from(resolved.as_os_str());
        unsafe {
            let factory: IShellItemImageFactory =
                match SHCreateItemFromParsingName(&wide_path, None) {
                    Ok(f) => f,
                    Err(_) => return Ok(None),
                };
            let hbmp = match factory.GetImage(
                SIZE {
                    cx: size as i32,
                    cy: size as i32,
                },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            ) {
                Ok(b) => b,
                Err(_) => return Ok(None),
            };
            let image = hbitmap_to_rgba(hbmp);
            let _ = DeleteObject(hbmp.into());
            Ok(image)
        }
    }

    fn resolve_shortcut_target(&self, path: &str) -> Option<String> {
        if !path.trim().to_ascii_lowercase().ends_with(".lnk") {
            return None;
        }
        ensure_com_init();
        let expanded = expand_env_path(path);
        let wide_path = HSTRING::from(expanded.as_os_str());
        unsafe {
            let shell_link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let persist_file: IPersistFile = shell_link.cast().ok()?;
            persist_file.Load(&wide_path, STGM_READ).ok()?;
            let mut target_buf = [0u16; 1024];
            let mut find_data = WIN32_FIND_DATAW::default();
            shell_link
                .GetPath(&mut target_buf, &mut find_data, 0)
                .ok()?;
            let end = target_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(target_buf.len());
            if end == 0 {
                None
            } else {
                Some(String::from_utf16_lossy(&target_buf[..end]))
            }
        }
    }

    fn query_recycle_bin(&self) -> OsResult<RecycleBinStatus> {
        unsafe {
            let mut info = SHQUERYRBINFO {
                cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                ..Default::default()
            };
            SHQueryRecycleBinW(PCWSTR::null(), &mut info).map_err(|e| OsError::Api {
                context: "SHQueryRecycleBinW",
                message: e.to_string(),
            })?;
            Ok(RecycleBinStatus {
                item_count: info.i64NumItems.max(0) as u64,
                size_bytes: info.i64Size.max(0) as u64,
            })
        }
    }

    fn empty_recycle_bin(&self) -> OsResult<()> {
        unsafe {
            SHEmptyRecycleBinW(
                None,
                PCWSTR::null(),
                SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
            )
            .map_err(|e| OsError::Api {
                context: "SHEmptyRecycleBinW",
                message: e.to_string(),
            })
        }
    }

    fn move_to_recycle_bin(&self, path: &str) -> OsResult<()> {
        let mut wide = to_wide_null(path);
        wide.push(0); // Double-null terminated for SHFILEOPSTRUCTW.
        unsafe {
            let mut op = SHFILEOPSTRUCTW {
                hwnd: HWND::default(),
                wFunc: FO_DELETE,
                pFrom: PCWSTR(wide.as_ptr()),
                pTo: PCWSTR::null(),
                // FOF_WANTNUKEWARNING: warn when the file is too big for the Recycle Bin and
                // would be deleted permanently (removable drives, network shares).
                fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
                ..Default::default()
            };
            let code = SHFileOperationW(&mut op);
            if code != 0 {
                return Err(OsError::Api {
                    context: "SHFileOperationW(FO_DELETE)",
                    message: format!("error code {code}"),
                });
            }
        }
        Ok(())
    }

    fn set_autostart(&self, enabled: bool, executable_path: &str) -> OsResult<()> {
        crate::autostart::set_autostart(enabled, executable_path)
    }

    fn is_autostart_enabled(&self) -> OsResult<bool> {
        crate::autostart::is_autostart_enabled()
    }

    fn trigger_shortcut(&self, shortcut: WindowsShortcut) -> OsResult<()> {
        let chord: &[VIRTUAL_KEY] = match shortcut {
            WindowsShortcut::StartMenu => &[VK_LWIN],
            WindowsShortcut::QuickSettings => &[VK_LWIN, VK_A],
            WindowsShortcut::Notifications => &[VK_LWIN, VK_N],
            WindowsShortcut::SystemTrayFocus => &[VK_LWIN, VK_B],
        };
        send_chord(chord);
        Ok(())
    }

    fn open_status_flyout(&self, flyout: StatusFlyout) -> OsResult<()> {
        crate::flyouts::open(flyout);
        Ok(())
    }

    fn set_status_flyout_anchor(&self, anchor: Option<StatusFlyoutAnchor>) {
        crate::flyouts::set_anchor(anchor);
    }

    fn query_power_status(&self) -> PowerStatus {
        unsafe {
            let mut sps = SYSTEM_POWER_STATUS::default();
            if GetSystemPowerStatus(&mut sps).is_err() {
                return PowerStatus::default();
            }
            let has_battery = (sps.BatteryFlag & 128) == 0 && sps.BatteryFlag != 255;
            let percent = if sps.BatteryLifePercent <= 100 {
                Some(sps.BatteryLifePercent)
            } else {
                None
            };
            let charging = sps.ACLineStatus == 1;
            PowerStatus {
                has_battery,
                percent,
                charging,
            }
        }
    }

    fn query_network_status(&self) -> NetworkStatus {
        self.indicators.network()
    }

    fn query_volume_status(&self) -> Option<VolumeStatus> {
        self.indicators.volume()
    }

    fn status_indicators_ready(&self) -> bool {
        self.indicators.is_ready()
    }

    fn prepare_service_thread(&self) {
        // These threads block between commands and never pump messages: no STA.
        unsafe {
            let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
    }

    fn set_volume_percent(&self, percent: u8) -> OsResult<()> {
        let pct = percent.min(100);
        crate::status_actions::set_master_volume(pct)?;
        let prev_muted = self.indicators.volume().is_some_and(|v| v.muted);
        self.indicators.set_volume_snapshot(VolumeStatus {
            percent: pct,
            muted: if pct > 0 { false } else { prev_muted },
        });
        Ok(())
    }

    fn set_volume_muted(&self, muted: bool) -> OsResult<()> {
        crate::status_actions::set_master_mute(muted)?;
        let pct = self.indicators.volume().map(|v| v.percent).unwrap_or(50);
        self.indicators
            .set_volume_snapshot(VolumeStatus { percent: pct, muted });
        Ok(())
    }

    fn list_audio_outputs(&self) -> Vec<AudioOutputDevice> {
        crate::status_actions::list_audio_outputs()
    }

    fn set_default_audio_output(&self, device_id: &str) -> OsResult<()> {
        let result = crate::status_actions::set_default_audio_output(device_id);
        // The new device has its own volume: the snapshot must not keep the old one's.
        self.indicators.refresh_volume();
        result
    }

    fn query_network_details(&self, trigger_scan: bool) -> NetworkDetails {
        let status = self.indicators.refresh_network();
        crate::status_actions::query_network_details(status, trigger_scan)
    }

    fn connect_wifi(&self, ssid: &str) -> OsResult<()> {
        if !crate::status_actions::connect_wifi_saved(ssid)? {
            let _ = self.open_uri("ms-settings:network-wifi");
        }
        Ok(())
    }

    fn disconnect_wifi(&self) -> OsResult<()> {
        crate::status_actions::disconnect_wifi()
    }

    fn query_power_details(&self) -> PowerDetails {
        crate::status_actions::query_power_details(self.query_power_status())
    }

    fn set_power_plan(&self, plan_id: &str) -> OsResult<()> {
        crate::status_actions::set_power_plan(plan_id)
    }

    fn trigger_project_menu(&self) -> OsResult<()> {
        send_chord(&[VK_LWIN, VK_P]);
        Ok(())
    }

    fn list_tray_icons(&self) -> Vec<TrayIconInfo> {
        vec![
            TrayIconInfo {
                id: "win11:quick_settings".into(),
                tooltip: "Ações Rápidas (Wi-Fi, Volume, Bateria)".into(),
            },
            TrayIconInfo {
                id: "win11:notifications".into(),
                tooltip: "Central de Notificações e Calendário".into(),
            },
            TrayIconInfo {
                id: "win11:tray_overflow".into(),
                tooltip: "Ícones Ocultos da Bandeja".into(),
            },
        ]
    }

    fn invoke_tray_icon(&self, id: &str, _secondary_click: bool) -> OsResult<()> {
        match id {
            "win11:quick_settings" => self.open_status_flyout(StatusFlyout::QuickSettings),
            "win11:notifications" => self.open_status_flyout(StatusFlyout::Notifications),
            "win11:tray_overflow" => self.open_status_flyout(StatusFlyout::TrayOverflow),
            _ => Ok(()),
        }
    }

    fn foreground_window(&self) -> Option<u64> {
        let hwnd = unsafe { GetForegroundWindow() };
        (!hwnd.0.is_null()).then_some(hwnd.0 as usize as u64)
    }

    fn query_jump_list(&self, aumid: Option<&str>, exe_path: &str, max_items: usize) -> JumpList {
        ensure_com_init();
        let custom = jumplist::custom_destinations_dir()
            .and_then(|dir| jumplist::find_custom_destinations(&dir, exe_path));
        let app_ids = candidate_app_ids(aumid, exe_path);
        let (categories, bytes) = match custom {
            Some((c, b)) => (Some(c), b),
            None => (None, Vec::new()),
        };
        jumplist::assemble_jump_list(
            categories.as_deref(),
            |link| resolve_link_com(&bytes, link).or_else(|| jumplist::link_to_entry(link)),
            |kind| query_known_category(&app_ids, kind, max_items),
            load_indirect_string,
        )
    }

    fn launch_command(&self, target: &str, raw_args: &str, elevated: bool) -> OsResult<()> {
        let expanded = expand_env_path(target);
        let file = HSTRING::from(expanded.as_os_str());
        let params = HSTRING::from(raw_args);
        unsafe {
            let res = ShellExecuteW(
                None,
                if elevated { w!("runas") } else { w!("open") },
                &file,
                if raw_args.is_empty() { PCWSTR::null() } else { PCWSTR(params.as_ptr()) },
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
            if (res.0 as isize) <= 32 {
                return Err(OsError::Api {
                    context: "ShellExecuteW",
                    message: format!("failed to launch '{target}' (code {})", res.0 as isize),
                });
            }
        }
        Ok(())
    }

    fn set_window_state(&self, hwnd: u64, command: WindowCommand) -> OsResult<()> {
        let handle = HWND(hwnd as usize as *mut std::ffi::c_void);
        match command {
            WindowCommand::Minimize => return self.minimize_window(hwnd),
            WindowCommand::Restore => unsafe {
                let _ = ShowWindow(handle, SW_RESTORE);
                force_foreground(handle);
            },
            WindowCommand::Maximize => unsafe {
                let _ = ShowWindow(handle, SW_MAXIMIZE);
                force_foreground(handle);
            },
        }
        Ok(())
    }

    fn run_shell_command(&self, command: ShellCommand) -> OsResult<()> {
        if let Some((target, args, elevated)) = shell_command_target(command) {
            return self.launch_command(target, args, elevated);
        }
        match command {
            ShellCommand::StartMenu => send_chord(&[VK_LWIN]),
            ShellCommand::Search => send_chord(&[VK_LWIN, VK_S]),
            ShellCommand::TaskView => send_chord(&[VK_LWIN, VK_TAB]),
            ShellCommand::NewVirtualDesktop => send_chord(&[VK_LWIN, VK_LCONTROL, VK_D]),
            ShellCommand::ShowDesktop => send_chord(&[VK_LWIN, VK_D]),
            ShellCommand::Widgets => send_chord(&[VK_LWIN, VK_W]),
            ShellCommand::Lock => unsafe {
                LockWorkStation().map_err(|e| OsError::Api {
                    context: "LockWorkStation",
                    message: e.to_string(),
                })?;
            },
            ShellCommand::SignOut => unsafe {
                ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_FLAG_PLANNED).map_err(|e| OsError::Api {
                    context: "ExitWindowsEx(EWX_LOGOFF)",
                    message: e.to_string(),
                })?;
            },
            ShellCommand::Sleep => unsafe {
                enable_shutdown_privilege();
                if !SetSuspendState(false, false, false) {
                    return Err(OsError::Api {
                        context: "SetSuspendState",
                        message: "suspend request was refused".into(),
                    });
                }
            },
            // shutdown.exe performs the same hybrid shutdown / restart as the Start menu.
            ShellCommand::Shutdown => launch_hidden("shutdown.exe", "/s /hybrid /t 0")?,
            ShellCommand::Restart => launch_hidden("shutdown.exe", "/r /t 0")?,
            _ => {}
        }
        Ok(())
    }
}

unsafe fn force_foreground(handle: HWND) {
    unsafe {
        if SetForegroundWindow(handle).as_bool() {
            return;
        }
        // The foreground lock may reject us; attaching to the foreground thread's input queue
        // is the documented way for a shell to hand focus over.
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let our_thread = windows::Win32::System::Threading::GetCurrentThreadId();
        if fg_thread != 0 && fg_thread != our_thread {
            let _ = windows::Win32::System::Threading::AttachThreadInput(our_thread, fg_thread, true);
            let _ = BringWindowToTop(handle);
            let _ = SetForegroundWindow(handle);
            let _ = windows::Win32::System::Threading::AttachThreadInput(our_thread, fg_thread, false);
        }
    }
}

fn launch_hidden(target: &str, args: &str) -> OsResult<()> {
    let file = HSTRING::from(target);
    let params = HSTRING::from(args);
    unsafe {
        let res = ShellExecuteW(None, w!("open"), &file, &params, PCWSTR::null(), SW_HIDE);
        if (res.0 as isize) <= 32 {
            return Err(OsError::Api {
                context: "ShellExecuteW",
                message: format!("failed to run '{target} {args}' (code {})", res.0 as isize),
            });
        }
    }
    Ok(())
}

unsafe fn enable_shutdown_privilege() {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token).is_err() {
            return;
        }
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut luid).is_ok() {
            let privileges = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            let _ = AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None);
        }
        let _ = CloseHandle(token);
    }
}

pub(crate) fn send_chord(chord: &[VIRTUAL_KEY]) {
    let mut inputs = Vec::with_capacity(chord.len() * 2);
        for &vk in chord {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        ..Default::default()
                    },
                },
            });
        }
        for &vk in chord.iter().rev() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: KEYEVENTF_KEYUP,
                        ..Default::default()
                    },
                },
            });
        }
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// AppIDs under which Windows may have recorded the app's Recent/Frequent items.
fn candidate_app_ids(aumid: Option<&str>, exe_path: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    if let Some(a) = aumid.map(str::trim).filter(|a| !a.is_empty()) {
        ids.push(a.to_string());
    }
    if let Some(implicit) = jumplist::implicit_app_id(exe_path, &jumplist::resolve_known_folders()) {
        ids.push(implicit);
    }
    if dock_core::normalize_exe_filename(exe_path) == "explorer.exe" {
        ids.push("Microsoft.Windows.Explorer".into());
    }
    ids.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    ids
}

fn load_indirect_string(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let source = HSTRING::from(s);
    let mut buf = [0u16; 512];
    unsafe {
        if SHLoadIndirectString(&source, &mut buf, None).is_ok() {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            return String::from_utf16_lossy(&buf[..end]);
        }
    }
    String::new()
}

unsafe fn shell_item_name(item: &IShellItem, sigdn: SIGDN) -> Option<String> {
    unsafe {
        let p = item.GetDisplayName(sigdn).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const std::ffi::c_void));
        s.filter(|s| !s.is_empty())
    }
}

unsafe fn read_link(link: &IShellLinkW) -> (String, String, String) {
    unsafe {
        let mut path = [0u16; 1024];
        let _ = link.GetPath(&mut path, std::ptr::null_mut(), 0);
        let mut args = [0u16; 2048];
        let _ = link.GetArguments(&mut args);
        let mut desc = [0u16; 512];
        let _ = link.GetDescription(&mut desc);
        let s = |b: &[u16]| {
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            String::from_utf16_lossy(&b[..end])
        };
        (s(&path), s(&args), s(&desc))
    }
}

/// Re-loads a parsed shell link through COM so IDList-only targets resolve to real paths.
fn resolve_link_com(file: &[u8], link: &ShellLinkData) -> Option<JumpListEntry> {
    let bytes = file.get(link.span.0..link.span.1)?;
    unsafe {
        let stream = SHCreateMemStream(Some(bytes))?;
        let shell_link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistStream = shell_link.cast().ok()?;
        persist.Load(&stream).ok()?;
        let (path, args, desc) = read_link(&shell_link);
        let target = if path.is_empty() { link.target.clone()? } else { path };
        let title = link
            .display_title()
            .or_else(|| Some(desc).filter(|d| !d.is_empty()))
            .unwrap_or_else(|| {
                std::path::Path::new(&target)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            });
        Some(JumpListEntry {
            title,
            is_folder: std::path::Path::new(&target).is_dir(),
            target,
            args: if args.is_empty() { link.arguments.clone() } else { args },
        })
    }
}

fn query_known_category(app_ids: &[String], kind: KnownCategory, max_items: usize) -> Vec<JumpListEntry> {
    let list_type = match kind {
        KnownCategory::Frequent => ADLT_FREQUENT,
        KnownCategory::Recent => ADLT_RECENT,
    };
    for app_id in app_ids {
        let entries = unsafe {
            let Ok(lists) =
                CoCreateInstance::<_, IApplicationDocumentLists>(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)
            else {
                return Vec::new();
            };
            if lists.SetAppID(&HSTRING::from(app_id.as_str())).is_err() {
                continue;
            }
            let Ok(array) = lists.GetList::<IObjectArray>(list_type, max_items as u32) else {
                continue;
            };
            let count = array.GetCount().unwrap_or(0).min(max_items as u32);
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                if let Ok(item) = array.GetAt::<IShellItem>(i) {
                    let Some(target) = shell_item_name(&item, SIGDN_FILESYSPATH)
                        .or_else(|| shell_item_name(&item, SIGDN_DESKTOPABSOLUTEPARSING))
                    else {
                        continue;
                    };
                    let title = shell_item_name(&item, SIGDN_NORMALDISPLAY).unwrap_or_else(|| target.clone());
                    out.push(JumpListEntry {
                        title,
                        is_folder: std::path::Path::new(&target).is_dir(),
                        target,
                        args: String::new(),
                    });
                } else if let Ok(link) = array.GetAt::<IShellLinkW>(i) {
                    let (path, args, desc) = read_link(&link);
                    if path.is_empty() {
                        continue;
                    }
                    let title = if desc.is_empty() {
                        std::path::Path::new(&path)
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| path.clone())
                    } else {
                        desc
                    };
                    out.push(JumpListEntry {
                        title,
                        is_folder: std::path::Path::new(&path).is_dir(),
                        target: path,
                        args,
                    });
                }
            }
            out
        };
        if !entries.is_empty() {
            return entries;
        }
    }
    Vec::new()
}

unsafe fn query_process_exe_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok()
    };
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(handle) };
    if ok && len > 0 {
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    } else {
        None
    }
}

unsafe fn find_uwp_child_window(host_hwnd: HWND, host_pid: u32) -> Option<(HWND, u32)> {
    // Fast path: direct CoreWindow child
    if let Ok(core) = unsafe {
        FindWindowExW(
            Some(host_hwnd),
            None,
            w!("Windows.UI.Core.CoreWindow"),
            None,
        )
    } && !core.0.is_null()
    {
        let mut child_pid: u32 = 0;
        unsafe { GetWindowThreadProcessId(core, Some(&mut child_pid)) };
        if child_pid != 0 && child_pid != host_pid {
            return Some((core, child_pid));
        }
    }

    // General path: find any child window belonging to a different process than ApplicationFrameHost
    struct ChildCtx {
        host_pid: u32,
        found: Option<(HWND, u32)>,
    }

    unsafe extern "system" fn child_proc(child: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let ctx = &mut *(lparam.0 as *mut ChildCtx);
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(child, Some(&mut pid));
            if pid != 0 && pid != ctx.host_pid {
                ctx.found = Some((child, pid));
                return BOOL(0); // stop enumeration
            }
            BOOL(1)
        }
    }

    let mut ctx = ChildCtx {
        host_pid,
        found: None,
    };
    unsafe {
        let _ = EnumChildWindows(
            Some(host_hwnd),
            Some(child_proc),
            LPARAM((&mut ctx as *mut ChildCtx) as isize),
        );
    }
    ctx.found
}

unsafe fn query_window_aumid(hwnd: HWND) -> Option<String> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd).ok()? };
    let prop = unsafe { store.GetValue(&PKEY_APP_USER_MODEL_ID).ok()? };
    let val = prop.to_string();
    let trimmed = val.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

unsafe fn query_process_aumid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut len: u32 = 0;
    // First call queries required buffer length (returns ERROR_INSUFFICIENT_BUFFER = 122).
    let status = unsafe { GetApplicationUserModelId(handle, &mut len, PWSTR::null()) };
    let result = if status == 122 && len > 1 && len <= 1024 {
        let mut buf = vec![0u16; len as usize];
        let ok = unsafe {
            GetApplicationUserModelId(handle, &mut len, PWSTR(buf.as_mut_ptr())) == 0
        };
        if ok && len > 1 {
            let text_len = (len as usize).saturating_sub(1);
            Some(String::from_utf16_lossy(&buf[..text_len]))
        } else {
            None
        }
    } else {
        None
    };
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(handle) };
    result
}

unsafe fn hbitmap_to_rgba(hbmp: HBITMAP) -> Option<RgbaImage> {
    let mut bmp = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            hbmp.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bmp as *mut BITMAP).cast()),
        )
    };
    if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
        return None;
    }
    let width = bmp.bmWidth as u32;
    let height = bmp.bmHeight as u32;
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return None;
    }
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
    let lines = unsafe {
        GetDIBits(
            dc,
            hbmp,
            0,
            height,
            Some(buf.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    let _ = unsafe { DeleteDC(dc) };
    if lines == 0 {
        return None;
    }
    // Convert BGRA -> RGBA.
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    RgbaImage::new(width, height, buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::{
        eCommunications, eConsole, eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::CLSCTX_ALL;

    fn live_work_area() -> RECT {
        let mut rect = RECT::default();
        unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut rect as *mut RECT).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .unwrap();
        rect
    }

    #[test]
    fn original_work_area_is_captured_once_before_the_bridge_exists() {
        // What `hide_native_taskbar` does first; the bridge created later must keep that value.
        let captured = capture_original_work_area().expect("work area");
        assert_eq!(captured, live_work_area());
        let _bridge = Win11Bridge::new();
        assert_eq!(ORIGINAL_WORK_AREA.get().copied(), Some(captured));
        assert_eq!(capture_original_work_area(), Some(captured));
    }

    #[test]
    fn taskbar_watch_can_be_installed_again_after_its_thread_failed() {
        // Only watches: this process never hid the taskbar, so the hook ignores every event.
        std::thread::spawn(|| {
            appbar::install_taskbar_watch();
            assert!(appbar::is_taskbar_watch_installed());
            appbar::uninstall_taskbar_watch(); // the exit cleanup of the Dock thread
        })
        .join()
        .unwrap();
        assert!(!appbar::is_taskbar_watch_installed());
        std::thread::spawn(|| {
            appbar::install_taskbar_watch();
            assert!(appbar::is_taskbar_watch_installed(), "second Dock start");
            appbar::uninstall_taskbar_watch();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn indicators_become_ready_with_real_values() {
        let bridge = Win11Bridge::new();
        let start = Instant::now();
        while !bridge.status_indicators_ready() {
            assert!(start.elapsed() < Duration::from_secs(20), "indicators never became ready");
            std::thread::sleep(Duration::from_millis(10));
        }
        println!("indicators ready after {:?}", start.elapsed());
        println!("{:?} {:?}", bridge.query_network_status(), bridge.query_volume_status());
        // The fresh read and the poller agree on the kind of connection.
        let details = bridge.query_network_details(false);
        assert_eq!(details.status, bridge.query_network_status());
        println!("wifi adapter: {} ({:?})", details.has_wifi_adapter, details.wifi_access);
    }

    #[test]
    #[ignore = "selects the audio output that already is the default one"]
    fn switching_the_audio_output_refreshes_the_volume_snapshot() {
        ensure_com_init();
        let default_ids = unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            [eConsole, eMultimedia, eCommunications].map(|role| {
                let id = devices.GetDefaultAudioEndpoint(eRender, role).ok()?.GetId().ok()?;
                let text = id.to_string().ok();
                CoTaskMemFree(Some(id.0 as *const std::ffi::c_void));
                text
            })
        };
        let Some(id) = default_ids[0].clone() else {
            println!("skipped: no audio output");
            return;
        };
        if default_ids.iter().any(|other| other.as_ref() != Some(&id)) {
            println!("skipped: the roles use different devices, selecting one would change them");
            return;
        }
        let bridge = Win11Bridge::new();
        let real = bridge.indicators.refresh_volume().expect("real volume");
        let stale = VolumeStatus { percent: (real.percent + 37) % 100, muted: !real.muted };
        bridge.indicators.set_volume_snapshot(stale);
        assert_eq!(bridge.query_volume_status(), Some(stale));
        bridge.set_default_audio_output(&id).unwrap();
        assert_eq!(bridge.query_volume_status(), Some(real));
    }
}
