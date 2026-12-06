//! Cross-platform host lock-screen detection so viewers see a clean locked state instead of a
//! black/frozen frame, and agent input is refused while the screen is locked.

/// Returns `true` when this computer's interactive session is currently locked (or, on Windows,
/// switched to the Winlogon/UAC secure desktop).
pub(crate) fn is_screen_locked() -> bool {
    #[cfg(target_os = "linux")]
    {
        linux_screen_locked()
    }
    #[cfg(target_os = "macos")]
    {
        macos_screen_locked()
    }
    #[cfg(windows)]
    {
        windows_screen_locked()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        false
    }
}

#[cfg(target_os = "linux")]
fn linux_screen_locked() -> bool {
    let Ok(session_id) = std::env::var("XDG_SESSION_ID") else {
        return false;
    };
    let session_id = session_id.trim();
    if session_id.is_empty() {
        return false;
    }
    let Ok(output) = std::process::Command::new("loginctl")
        .args(["show-session", session_id, "-p", "LockedHint", "--value"])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    String::from_utf8_lossy(&output.stdout).trim() == "yes"
}

#[cfg(target_os = "macos")]
fn macos_screen_locked() -> bool {
    let Ok(output) = std::process::Command::new("ioreg")
        .args(["-n", "Root", "-d1"])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.contains("\"CGSSessionScreenIsLocked\" = Yes")
}

#[cfg(windows)]
fn windows_screen_locked() -> bool {
    use std::ffi::c_void;
    const DESKTOP_READOBJECTS: u32 = 0x0001;
    const UOI_NAME: i32 = 2;

    unsafe extern "system" {
        fn OpenInputDesktop(dw_flags: u32, f_inherit: i32, dw_desired_access: u32) -> *mut c_void;
        fn CloseDesktop(h_desktop: *mut c_void) -> i32;
        fn GetUserObjectInformationW(
            h_obj: *mut c_void,
            n_index: i32,
            pv_info: *mut c_void,
            n_length: u32,
            lpn_length_needed: *mut u32,
        ) -> i32;
    }

    unsafe {
        let desk = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desk.is_null() {
            // Access denied on Winlogon / UAC Secure Desktop from a standard user process.
            return true;
        }
        let mut buf = [0u16; 128];
        let mut needed: u32 = 0;
        let ok = GetUserObjectInformationW(
            desk,
            UOI_NAME,
            buf.as_mut_ptr() as *mut c_void,
            (buf.len() * 2) as u32,
            &mut needed,
        );
        CloseDesktop(desk);
        if ok == 0 {
            return true;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let name = String::from_utf16_lossy(&buf[..len]);
        !name.eq_ignore_ascii_case("Default")
    }
}
