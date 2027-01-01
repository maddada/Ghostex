/// The full path of the executable `pid` runs, or `None` when it has exited or cannot be opened (another user's or an elevated process).
#[cfg(windows)]
pub(crate) fn process_image_path(pid: u32) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
    };
    if pid == 0 {
        return None;
    }
    let mut name = vec![0u16; 32_768];
    let mut length = name.len() as u32;
    let read = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let read =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut length);
        CloseHandle(process);
        read
    };
    (read != 0)
        .then(|| std::path::PathBuf::from(std::ffi::OsString::from_wide(&name[..length as usize])))
}

