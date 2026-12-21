//! A process-wide Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: child processes
//! (wsl.exe) assigned to it die with the island, even on `Stop-Process -Force`.

use std::os::windows::io::AsRawHandle;
use std::process::Child;
use std::sync::OnceLock;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

struct JobHandle(isize);

static JOB: OnceLock<Option<JobHandle>> = OnceLock::new();

fn job() -> Option<isize> {
    JOB.get_or_init(|| unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if handle.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            return None;
        }
        // Never closed on purpose: the handle lives as long as the process.
        Some(JobHandle(handle as isize))
    })
    .as_ref()
    .map(|j| j.0)
}

/// Best effort: if it fails the child simply is not tied to the island's lifetime.
pub fn assign(child: &Child) -> bool {
    match job() {
        Some(h) => unsafe {
            AssignProcessToJobObject(h as *mut core::ffi::c_void, child.as_raw_handle() as *mut core::ffi::c_void) != 0
        },
        None => false,
    }
}
