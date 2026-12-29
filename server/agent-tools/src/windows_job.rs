//! A program that Windows ends, with all it started, when the process that started it is gone.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Child;

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

/// Puts `child` in a Job Object of its own with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: closing the
/// handle, or this process ending in any way, ends the child and everything it started.
pub fn ends_with_this_process(child: &Child) -> Option<OwnedHandle> {
    let raw_job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw_job.is_null() {
        return None;
    }
    // SAFETY: `raw_job` is a newly created kernel handle owned exclusively by this process.
    let job = unsafe { OwnedHandle::from_raw_handle(raw_job as _) };
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let limited = unsafe {
        SetInformationJobObject(
            job.as_raw_handle() as _,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if limited == 0 {
        return None;
    }
    let assigned =
        unsafe { AssignProcessToJobObject(job.as_raw_handle() as _, child.as_raw_handle() as _) };
    (assigned != 0).then_some(job)
}
