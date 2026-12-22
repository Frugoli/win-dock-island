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

/// Whether a task's user (`UserId` of its principal or logon trigger) is the current user. Task
/// Scheduler reports it either as the string SID or as an account name, so the names are only
/// compared through `resolve_sid` when they do not match as text.
pub fn same_task_user(
    task_user: &str,
    current_sid: &str,
    current_sam: Option<&str>,
    resolve_sid: impl FnOnce(&str) -> Option<String>,
) -> bool {
    let task_user = task_user.trim();
    if task_user.is_empty() {
        return false;
    }
    if task_user.eq_ignore_ascii_case(current_sid)
        || current_sam.is_some_and(|sam| sam.contains('\\') && task_user.eq_ignore_ascii_case(sam))
    {
        return true;
    }
    // Another SID is another user: no account lookup needed.
    !task_user.to_ascii_uppercase().starts_with("S-1-")
        && resolve_sid(task_user).is_some_and(|sid| sid.eq_ignore_ascii_case(current_sid))
}

#[cfg(windows)]
mod imp {
    use super::{
        format_sam_user, same_exe_path, same_task_user, NORMAL_TASK_PRIORITY, TASK_NAME,
    };
    use crate::error::{OsError, OsResult};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::{w, BSTR, Interface, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, LocalFree, ERROR_FILE_NOT_FOUND, HANDLE, HLOCAL, VARIANT_FALSE, VARIANT_TRUE,
    };
    use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{
        GetTokenInformation, LookupAccountNameW, TokenUser, PSID, SID_NAME_USE, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
    };
    use windows::Win32::System::TaskScheduler::{
        IExecAction, ILogonTrigger, ITaskDefinition, ITaskFolder, ITaskService, TaskScheduler, TASK_ACTION_EXEC,
        TASK_CREATE_OR_UPDATE, TASK_INSTANCES_IGNORE_NEW, TASK_LOGON_INTERACTIVE_TOKEN,
        TASK_RUNLEVEL_LUA, TASK_TRIGGER_LOGON,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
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

    fn sid_to_string(sid: PSID) -> Option<String> {
        unsafe {
            let mut raw = PWSTR::null();
            ConvertSidToStringSidW(sid, &mut raw).ok()?;
            let text = raw.to_string().ok();
            let _ = LocalFree(Some(HLOCAL(raw.0.cast())));
            text
        }
    }

    /// String SID of the user this process runs as.
    fn current_user_sid() -> Option<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
            let mut size = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut size);
            // u64 storage keeps TOKEN_USER aligned.
            let mut buf = vec![0u64; (size as usize).div_ceil(8).max(1)];
            let read = GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                (buf.len() * 8) as u32,
                &mut size,
            );
            let _ = CloseHandle(token);
            read.ok()?;
            sid_to_string((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid)
        }
    }

    fn account_sid(account: &str) -> Option<String> {
        let account = BSTR::from(account);
        let name = PCWSTR(account.as_ptr());
        let (mut sid_len, mut domain_len) = (0u32, 0u32);
        let mut kind = SID_NAME_USE::default();
        unsafe {
            let _ = LookupAccountNameW(
                PCWSTR::null(),
                name,
                None,
                &mut sid_len,
                None,
                &mut domain_len,
                &mut kind,
            );
            if sid_len == 0 {
                return None;
            }
            let mut sid = vec![0u64; (sid_len as usize).div_ceil(8)];
            let mut domain = vec![0u16; domain_len.max(1) as usize];
            let psid = PSID(sid.as_mut_ptr().cast());
            LookupAccountNameW(
                PCWSTR::null(),
                name,
                Some(psid),
                &mut sid_len,
                Some(PWSTR(domain.as_mut_ptr())),
                &mut domain_len,
                &mut kind,
            )
            .ok()?;
            sid_to_string(psid)
        }
    }

    /// The task runs as the current user and at least one enabled logon trigger is theirs.
    fn starts_at_current_user_logon(def: &ITaskDefinition) -> bool {
        // Unknown current user: the registration below cannot be more specific either.
        let Some(sid) = current_user_sid() else {
            return true;
        };
        let sam = current_sam_user();
        let is_current = |user: &BSTR| {
            same_task_user(&user.to_string(), &sid, sam.as_deref(), account_sid)
        };
        unsafe {
            let mut user = BSTR::new();
            if def.Principal().and_then(|p| p.UserId(&mut user)).is_err() || !is_current(&user) {
                return false;
            }
            let Ok(triggers) = def.Triggers() else {
                return false;
            };
            let mut count = 0i32;
            if triggers.Count(&mut count).is_err() {
                return false;
            }
            (1..=count).any(|i| {
                let Ok(logon) = triggers.get_Item(i).and_then(|t| t.cast::<ILogonTrigger>()) else {
                    return false;
                };
                let mut enabled = VARIANT_FALSE;
                let mut user = BSTR::new();
                logon.Enabled(&mut enabled).is_ok()
                    && enabled == VARIANT_TRUE
                    && logon.UserId(&mut user).is_ok()
                    && is_current(&user)
            })
        }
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

    /// Checks whether the scheduled task already exists, is enabled, starts at the current user's
    /// logon, runs at normal priority without battery/time limits, and launches
    /// `executable_path`.
    fn task_already_matches(folder: &ITaskFolder, task_name: &str, executable_path: &str) -> bool {
        unsafe {
            let Ok(task) = folder.GetTask(&BSTR::from(task_name)) else {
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
            if !starts_at_current_user_logon(&def) {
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

    fn register_logon_task(
        task_name: &str,
        executable_path: &str,
    ) -> Result<(), windows::core::Error> {
        let (service, folder) = connect_root_folder()?;
        if task_already_matches(&folder, task_name, executable_path) {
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
                &BSTR::from(task_name),
                &task_def,
                TASK_CREATE_OR_UPDATE.0,
                &empty,
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )?;
        }
        tracing::info!("registered immediate logon scheduled task '{task_name}'");
        Ok(())
    }

    /// Succeeds only when the task is really gone (or never existed).
    fn delete_logon_task(task_name: &str) -> Result<(), windows::core::Error> {
        let (_service, folder) = connect_root_folder()?;
        ignore_missing(unsafe { folder.DeleteTask(&BSTR::from(task_name), 0) })
    }

    fn ignore_missing(deleted: Result<(), windows::core::Error>) -> Result<(), windows::core::Error> {
        match deleted {
            Err(err) if err.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
            other => other,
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
                match RegDeleteValueW(key, LEGACY_RUN_VALUE) {
                    ERROR_FILE_NOT_FOUND => Ok(()),
                    rc => rc.ok(),
                }
            };
            let _ = RegCloseKey(key);
            res.map_err(|e| OsError::Api {
                context: "HKCU Run value (DockWin11)",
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
            match register_logon_task(TASK_NAME, executable_path) {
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
            // Both are always attempted, and a leftover of either one is an error: the app would
            // still start at the next logon.
            let task = delete_logon_task(TASK_NAME).map_err(|e| OsError::Api {
                context: "ITaskFolder::DeleteTask(WinDockIsland)",
                message: e.to_string(),
            });
            let run_key = set_run_registry(false, executable_path);
            task.and(run_key)
        }
    }

    pub fn is_autostart_enabled() -> OsResult<bool> {
        Ok(is_logon_task_enabled() || is_run_registry_enabled())
    }

    /// Real Task Scheduler tests, under a throwaway task name (never the app's own task).
    /// `cargo xwin test ... -- --ignored autostart`
    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::Foundation::E_ACCESSDENIED;

        /// Does not exist: harmless even if a leftover task ever fired.
        const FAKE_EXE: &str = r"C:\win-dock-island-test\missing.exe";

        struct TestTask(String);

        impl TestTask {
            fn new(tag: &str) -> Self {
                let name = format!("WinDockIslandTest-{tag}-{}", std::process::id());
                delete_logon_task(&name).unwrap();
                Self(name)
            }

            fn exists(&self) -> bool {
                let (_s, folder) = connect_root_folder().unwrap();
                unsafe { folder.GetTask(&BSTR::from(self.0.as_str())) }.is_ok()
            }

            fn matches(&self) -> bool {
                let (_s, folder) = connect_root_folder().unwrap();
                task_already_matches(&folder, &self.0, FAKE_EXE)
            }

            /// Registers the task again after `change` edited its logon trigger.
            fn edit_trigger(&self, change: impl FnOnce(&ILogonTrigger)) {
                let (_s, folder) = connect_root_folder().unwrap();
                let empty = VARIANT::default();
                unsafe {
                    let task = folder.GetTask(&BSTR::from(self.0.as_str())).unwrap();
                    let def = task.Definition().unwrap();
                    let trigger = def.Triggers().unwrap().get_Item(1).unwrap();
                    change(&trigger.cast().unwrap());
                    folder
                        .RegisterTaskDefinition(
                            &BSTR::from(self.0.as_str()),
                            &def,
                            TASK_CREATE_OR_UPDATE.0,
                            &empty,
                            &empty,
                            TASK_LOGON_INTERACTIVE_TOKEN,
                            &empty,
                        )
                        .unwrap();
                }
            }
        }

        impl Drop for TestTask {
            fn drop(&mut self) {
                let _ = delete_logon_task(&self.0);
            }
        }

        #[test]
        fn current_user_is_resolved_to_the_same_sid_from_token_and_account() {
            let sid = current_user_sid().expect("token SID");
            assert!(sid.starts_with("S-1-5-"), "{sid}");
            let sam = current_sam_user().expect("SAM name");
            assert_eq!(account_sid(&sam).as_deref(), Some(sid.as_str()));
            assert_eq!(account_sid(r"NO-SUCH-DOMAIN\no-such-user"), None);
        }

        #[test]
        #[ignore = "writes a throwaway task to the real Task Scheduler"]
        fn autostart_task_with_a_broken_logon_trigger_is_registered_again() {
            let task = TestTask::new("trigger");
            register_logon_task(&task.0, FAKE_EXE).unwrap();
            assert!(task.matches(), "a fresh registration is recognized (no rewrite every start)");

            task.edit_trigger(|t| unsafe { t.SetEnabled(VARIANT_FALSE).unwrap() });
            assert!(!task.matches(), "disabled trigger");
            register_logon_task(&task.0, FAKE_EXE).unwrap();
            assert!(task.matches(), "repaired");

            let (_s, folder) = connect_root_folder().unwrap();
            unsafe {
                let def = folder
                    .GetTask(&BSTR::from(task.0.as_str()))
                    .unwrap()
                    .Definition()
                    .unwrap();
                let logon: ILogonTrigger =
                    def.Triggers().unwrap().get_Item(1).unwrap().cast().unwrap();
                logon.SetUserId(&BSTR::from("S-1-5-18")).unwrap();
                assert!(!starts_at_current_user_logon(&def), "another user's logon");
                def.Triggers().unwrap().Clear().unwrap();
                assert!(!starts_at_current_user_logon(&def), "no trigger at all");
            }
        }

        #[test]
        #[ignore = "writes a throwaway task to the real Task Scheduler"]
        fn autostart_task_deletion_reports_what_really_happened() {
            let task = TestTask::new("delete");
            register_logon_task(&task.0, FAKE_EXE).unwrap();
            assert!(task.exists());
            delete_logon_task(&task.0).expect("deleted");
            assert!(!task.exists());
            delete_logon_task(&task.0).expect("already gone is fine");

            // Any other failure is reported (never provoked here on a task that is not ours).
            let denied = windows::core::Error::from(E_ACCESSDENIED);
            assert_eq!(ignore_missing(Err(denied)).unwrap_err().code(), E_ACCESSDENIED);
        }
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
    fn task_user_is_matched_by_sid_or_account_name() {
        let sid = "S-1-5-21-1-2-3-1001";
        let sam = Some(r"DESKTOP-1\henri");
        let never = |_: &str| -> Option<String> { panic!("no lookup needed") };
        assert!(same_task_user(sid, sid, sam, never));
        assert!(same_task_user(r"desktop-1\HENRI", sid, sam, never));
        // Another SID, or no user at all, is not the current user.
        assert!(!same_task_user("S-1-5-21-1-2-3-1002", sid, sam, never));
        assert!(!same_task_user("  ", sid, sam, never));
        // Bare names are looked up: the same name may exist in another domain.
        assert!(same_task_user("henri", sid, sam, |_| Some(sid.to_string())));
        assert!(!same_task_user("henri", sid, sam, |_| Some("S-1-5-21-9-9-9-1001".into())));
        assert!(!same_task_user("ghost", sid, sam, |_| None));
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
