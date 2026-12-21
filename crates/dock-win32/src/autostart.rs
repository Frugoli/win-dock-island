//! Immediate Windows 11 logon autostart via Task Scheduler (`LogonTrigger`), with
//! `HKCU\...\Run` cleanup and fallback.
//!
//! Entries in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` are deliberately delayed by
//! Windows 11 Explorer (`StartupDelayInMSec`, typically 10–20 s after unlocking the login screen)
//! so the native taskbar stays visible and interactive long after sign-in. A per-user scheduled
//! task with `ILogonTrigger`, zero delay, normal priority (`Priority = 4`) and `TASK_RUNLEVEL_LUA`
//! starts immediately at user logon without requiring elevation or flashing a console window.

pub const TASK_NAME: &str = "WinDockIsland";
/// Task Scheduler priority 4 = `NORMAL_PRIORITY_CLASS` (default is 7 = Below Normal).
pub const NORMAL_TASK_PRIORITY: i32 = 4;

/// Formats a SAM-compatible `DOMAIN\User` identity from environment variables when `GetUserNameExW`
/// is unavailable.
pub fn format_sam_user(domain: Option<&str>, user: Option<&str>) -> Option<String> {
    let user = user.map(str::trim).filter(|s| !s.is_empty())?;
    if user.contains('\\') {
        return Some(user.to_string());
    }
    match domain.map(str::trim).filter(|s| !s.is_empty()) {
        Some(dom) => Some(format!(r"{dom}\{user}")),
        None => Some(user.to_string()),
    }
}

/// Compares two Windows executable paths ignoring surrounding quotes, outer whitespace, and ASCII
/// case differences.
pub fn same_exe_path(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> &str {
        s.trim().trim_matches('"').trim()
    }
    norm(a).eq_ignore_ascii_case(norm(b))
}

#[cfg(windows)]
mod imp {
    use super::{format_sam_user, same_exe_path, NORMAL_TASK_PRIORITY, TASK_NAME};
    use crate::error::{OsError, OsResult};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::{w, BSTR, Interface, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
    use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
    };
    use windows::Win32::System::TaskScheduler::{
        IExecAction, ILogonTrigger, ITaskFolder, ITaskService, TaskScheduler, TASK_ACTION_EXEC,
        TASK_CREATE_OR_UPDATE, TASK_INSTANCES_IGNORE_NEW, TASK_LOGON_INTERACTIVE_TOKEN,
        TASK_RUNLEVEL_LUA, TASK_TRIGGER_LOGON,
    };
    use windows::Win32::System::Variant::VARIANT;

    const RUN_SUBKEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    const LEGACY_RUN_VALUE: PCWSTR = w!("DockWin11");

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn current_sam_user() -> Option<String> {
        let mut size: u32 = 256;
        let mut buf = vec![0u16; size as usize];
        let ok = unsafe {
            GetUserNameExW(NameSamCompatible, Some(PWSTR(buf.as_mut_ptr())), &mut size)
        };
        if ok && size > 0 {
            let end = buf
                .iter()
                .take(size as usize)
                .position(|&c| c == 0)
                .unwrap_or(size as usize);
            let name = String::from_utf16_lossy(&buf[..end]);
            if !name.trim().is_empty() {
                return Some(name);
            }
        }
        format_sam_user(
            std::env::var("USERDOMAIN").ok().as_deref(),
            std::env::var("USERNAME").ok().as_deref(),
        )
    }

    fn connect_root_folder() -> Result<(ITaskService, ITaskFolder), windows::core::Error> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let empty = VARIANT::default();
            service.Connect(&empty, &empty, &empty, &empty)?;
            let folder = service.GetFolder(&BSTR::from(r"\"))?;
            Ok((service, folder))
        }
    }

    /// Checks whether the scheduled task already exists, is enabled, runs at normal priority
    /// without battery/time limits, and launches `executable_path`.
    fn task_already_matches(folder: &ITaskFolder, executable_path: &str) -> bool {
        unsafe {
            let Ok(task) = folder.GetTask(&BSTR::from(TASK_NAME)) else {
                return false;
            };
            if task.Enabled().ok() != Some(VARIANT_TRUE) {
                return false;
            }
            let Ok(def) = task.Definition() else {
                return false;
            };
            let Ok(settings) = def.Settings() else {
                return false;
            };
            let mut disallow_battery = VARIANT_TRUE;
            let mut stop_battery = VARIANT_TRUE;
            let mut priority: i32 = 7;
            let mut time_limit = BSTR::new();
            if settings.DisallowStartIfOnBatteries(&mut disallow_battery).is_err()
                || disallow_battery != VARIANT_FALSE
                || settings.StopIfGoingOnBatteries(&mut stop_battery).is_err()
                || stop_battery != VARIANT_FALSE
                || settings.Priority(&mut priority).is_err()
                || priority > NORMAL_TASK_PRIORITY
                || settings.ExecutionTimeLimit(&mut time_limit).is_err()
                || !time_limit.to_string().eq_ignore_ascii_case("PT0S")
            {
                return false;
            }
            let Ok(actions) = def.Actions() else {
                return false;
            };
            let Ok(action) = actions.get_Item(1) else {
                return false;
            };
            let Ok(exec) = action.cast::<IExecAction>() else {
                return false;
            };
            let mut path = BSTR::new();
            if exec.Path(&mut path).is_err() {
                return false;
            }
            same_exe_path(&path.to_string(), executable_path)
        }
    }

    fn register_logon_task(executable_path: &str) -> Result<(), windows::core::Error> {
        let (service, folder) = connect_root_folder()?;
        if task_already_matches(&folder, executable_path) {
            return Ok(());
        }
        let user = current_sam_user();
        unsafe {
            let task_def = service.NewTask(0)?;

            if let Ok(info) = task_def.RegistrationInfo() {
                let _ = info.SetAuthor(&BSTR::from("Win Dock Island"));
                let _ = info.SetDescription(&BSTR::from(
                    "Inicia o Win Dock Island imediatamente ao entrar no Windows 11",
                ));
            }

            let principal = task_def.Principal()?;
            principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
            principal.SetRunLevel(TASK_RUNLEVEL_LUA)?;
            if let Some(ref u) = user {
                principal.SetUserId(&BSTR::from(u.as_str()))?;
            }

            let settings = task_def.Settings()?;
            settings.SetEnabled(VARIANT_TRUE)?;
            settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE)?;
            settings.SetStopIfGoingOnBatteries(VARIANT_FALSE)?;
            settings.SetExecutionTimeLimit(&BSTR::from("PT0S"))?;
            settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW)?;
            settings.SetStartWhenAvailable(VARIANT_TRUE)?;
            settings.SetPriority(NORMAL_TASK_PRIORITY)?;

            let triggers = task_def.Triggers()?;
            let trigger = triggers.Create(TASK_TRIGGER_LOGON)?;
            let logon_trigger: ILogonTrigger = trigger.cast()?;
            logon_trigger.SetEnabled(VARIANT_TRUE)?;
            if let Some(ref u) = user {
                logon_trigger.SetUserId(&BSTR::from(u.as_str()))?;
            }

            let actions = task_def.Actions()?;
            let action = actions.Create(TASK_ACTION_EXEC)?;
            let exec: IExecAction = action.cast()?;
            exec.SetPath(&BSTR::from(executable_path))?;
            if let Some(parent) = Path::new(executable_path)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
            {
                let _ = exec.SetWorkingDirectory(&BSTR::from(parent.to_string_lossy().as_ref()));
            }

            let empty = VARIANT::default();
            folder.RegisterTaskDefinition(
                &BSTR::from(TASK_NAME),
                &task_def,
                TASK_CREATE_OR_UPDATE.0,
                &empty,
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )?;
        }
        tracing::info!("registered immediate logon scheduled task '{TASK_NAME}'");
        Ok(())
    }

    fn delete_logon_task() {
        if let Ok((_service, folder)) = connect_root_folder() {
            unsafe {
                let _ = folder.DeleteTask(&BSTR::from(TASK_NAME), 0);
            }
        }
    }

    fn is_logon_task_enabled() -> bool {
        let Ok((_service, folder)) = connect_root_folder() else {
            return false;
        };
        unsafe {
            folder
                .GetTask(&BSTR::from(TASK_NAME))
                .ok()
                .and_then(|t| t.Enabled().ok())
                == Some(VARIANT_TRUE)
        }
    }

    fn set_run_registry(enabled: bool, executable_path: &str) -> OsResult<()> {
        unsafe {
            let mut key = HKEY::default();
            RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_SET_VALUE, &mut key)
                .ok()
                .map_err(|e| OsError::Api {
                    context: "RegOpenKeyExW(Run)",
                    message: e.to_string(),
                })?;

            let res = if enabled {
                let quoted = format!("\"{executable_path}\"");
                let wide = to_wide_null(&quoted);
                let bytes = std::slice::from_raw_parts(
                    wide.as_ptr() as *const u8,
                    wide.len() * std::mem::size_of::<u16>(),
                );
                RegSetValueExW(key, LEGACY_RUN_VALUE, Some(0), REG_SZ, Some(bytes)).ok()
            } else {
                let _ = RegDeleteValueW(key, LEGACY_RUN_VALUE);
                Ok(())
            };
            let _ = RegCloseKey(key);
            res.map_err(|e| OsError::Api {
                context: "RegSetValueExW(DockWin11)",
                message: e.to_string(),
            })
        }
    }

    fn is_run_registry_enabled() -> bool {
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_READ, &mut key).is_err() {
                return false;
            }
            let exists = RegQueryValueExW(key, LEGACY_RUN_VALUE, None, None, None, None).is_ok();
            let _ = RegCloseKey(key);
            exists
        }
    }

    pub fn set_autostart(enabled: bool, executable_path: &str) -> OsResult<()> {
        if enabled {
            match register_logon_task(executable_path) {
                Ok(()) => {
                    // Remove the legacy HKCU\...\Run entry so Explorer does not launch a second
                    // instance after its StartupDelayInMSec window.
                    let _ = set_run_registry(false, executable_path);
                    Ok(())
                }
                Err(err) => {
                    tracing::warn!(
                        "Task Scheduler autostart unavailable ({err}); falling back to HKCU\\...\\Run"
                    );
                    set_run_registry(true, executable_path)
                }
            }
        } else {
            delete_logon_task();
            set_run_registry(false, executable_path)
        }
    }

    pub fn is_autostart_enabled() -> OsResult<bool> {
        Ok(is_logon_task_enabled() || is_run_registry_enabled())
    }
}

#[cfg(windows)]
pub use imp::{is_autostart_enabled, set_autostart};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sam_user_identity() {
        assert_eq!(
            format_sam_user(Some("DESKTOP-1"), Some("henri")).as_deref(),
            Some(r"DESKTOP-1\henri")
        );
        assert_eq!(
            format_sam_user(Some("IGNORED"), Some(r"CORP\henri")).as_deref(),
            Some(r"CORP\henri")
        );
        assert_eq!(format_sam_user(None, Some("henri")).as_deref(), Some("henri"));
        assert_eq!(format_sam_user(Some("DOM"), Some("   ")), None);
        assert_eq!(format_sam_user(Some("DOM"), None), None);
    }

    #[test]
    fn compares_exe_paths_case_insensitively_and_without_quotes() {
        assert!(same_exe_path(
            r#""C:\Users\Henri\AppData\Local\Win Dock Island\Win Dock Island.exe""#,
            r"c:\users\henri\appdata\local\win dock island\win dock island.exe"
        ));
        assert!(!same_exe_path(
            r"C:\old\dock-win11.exe",
            r"C:\new\Win Dock Island.exe"
        ));
    }
}
