//! A process's start identity: together with its pid it names one process, so a pid the system
//! has since given to another program is never taken for the one recorded.

/// When `pid` started, as an opaque string compared only for equality; `None` once it is gone or
/// cannot be read. Linux: the boot id and the start time in clock ticks since that boot (field 22
/// of `/proc/<pid>/stat`). macOS: the kernel's start time in seconds and microseconds. Windows:
/// the creation time as a FILETIME.
pub(crate) fn start_identity(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let (seconds, micros) =
            crate::zmx::process_table_macos::process_start_time(i64::from(pid))?;
        Some(format!("{seconds}.{micros:06}"))
    }
    #[cfg(windows)]
    {
        crate::platform::process::process_creation_filetime(i64::from(pid))
            .map(|created| created.to_string())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The command name in field 2 may hold spaces and parentheses, so count from the last ')'.
        let ticks: u64 = stat
            .rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(19)?
            .parse()
            .ok()?;
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
        Some(format!("{}:{ticks}", boot.trim()))
    }
}

/// Whether the process with this start identity was started since the computer last started.
#[cfg(unix)]
pub(crate) fn is_of_this_boot(identity: &str) -> bool {
    let Some(boot) = crate::computer_startup::boot_mark::current() else {
        return false;
    };
    if let (Some(boot), Some((of, _))) = (&boot.boot_id, identity.split_once(':')) {
        return boot == of;
    }
    boot.booted_at
        .zip(identity.split('.').next().and_then(|at| at.parse().ok()))
        .is_some_and(|(booted, started): (i64, i64)| started >= booted)
}

/// This process's own start identity, read once.
pub(crate) fn own_start_identity() -> Option<String> {
    static OWN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    OWN.get_or_init(|| start_identity(std::process::id()))
        .clone()
}
