//! Processes that lose their parent below this one: a program that must know all it started takes
//! them in, as init would.

/// From now on a process below this one that loses its parent becomes a child of this one (Linux).
pub(crate) fn take_in() {
    #[cfg(target_os = "linux")]
    // SAFETY: sets one flag of this process.
    unsafe {
        let on: libc::c_ulong = 1;
        libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on);
    }
}

/// Forgets the ended ones among them, as init would. `own` is this process's own child, which
/// somebody here waits for (0 for none).
pub(crate) fn reap(own: u32) {
    #[cfg(target_os = "linux")]
    loop {
        // SAFETY: a plain C buffer the call fills in; `WNOWAIT` leaves the process as it is.
        let pid = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            if libc::waitid(libc::P_ALL, 0, &mut info, options) != 0 {
                return;
            }
            info.si_pid()
        };
        if pid <= 0 || u32::try_from(pid) == Ok(own) {
            return;
        }
        // SAFETY: an ended child of this process that nothing else here waits for.
        unsafe {
            libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = own;
}
