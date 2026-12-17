//! The system's memory pressure, read the way each system reports it.
//!
//! CDXC:MemoryGuard 2026-11-14 WHY:
//! macOS has no fixed "free memory" line worth acting on: it compresses and swaps long before it
//! runs out, so the guard follows the kernel's own level (`kern.memorystatus_vm_pressure_level`:
//! 1 normal, 2 warning, 4 critical, the green, yellow and red of Activity Monitor). Linux reports
//! stall time instead (PSI, `/proc/pressure/memory`): "full" means every task was stalled on
//! memory, the closest thing to the kernel saying it is critical; MemAvailable, swap exhaustion,
//! and RAM `/tmp` (`tmpfs`) pressure back it up so brief build spikes don't false-alarm while
//! impending OOM (swap/zram saturation) still trips Warning/Critical (2026-12-17, W582). Windows
//! reads `GlobalMemoryStatusEx` (88% warning, 95% critical).

/// How close the system is to running out of memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PressureLevel {
    Normal,
    Warning,
    Critical,
}

impl PressureLevel {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }

    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "normal" => Some(Self::Normal),
            "warning" | "warn" => Some(Self::Warning),
            "critical" => Some(Self::Critical),
            _ => None,
        }
    }
}

/// The current level, or `None` where the system's level cannot be read.
///
/// A debug build (the throwaway `cargo xtask test-server`) reads the level from the file named by
/// `GHOSTEX_MEMORY_GUARD_TEST_PRESSURE_FILE` when it is set, so the stages can be proven without
/// driving the test computer itself out of memory. Release builds never read it.
pub(crate) fn read_pressure_level() -> Option<PressureLevel> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("GHOSTEX_MEMORY_GUARD_TEST_PRESSURE_FILE") {
        return std::fs::read_to_string(path)
            .ok()
            .and_then(|text| PressureLevel::parse(&text));
    }
    system_level()
}

#[cfg(target_os = "macos")]
fn system_level() -> Option<PressureLevel> {
    let mut level: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    let name = c"kern.memorystatus_vm_pressure_level";
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&mut level as *mut libc::c_int).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return None;
    }
    // The kernel's DISPATCH_MEMORYPRESSURE_* bits: 1 normal, 2 warn, 4 critical.
    Some(match level {
        4 => PressureLevel::Critical,
        2 => PressureLevel::Warning,
        _ => PressureLevel::Normal,
    })
}

#[cfg(target_os = "linux")]
fn system_level() -> Option<PressureLevel> {
    let psi = std::fs::read_to_string("/proc/pressure/memory").ok();
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let (tmpfs_is_ram, tmpfs_used_bytes, _) = crate::resources::read_tmpfs_stats();
    Some(linux_level(
        psi.as_deref(),
        &meminfo,
        tmpfs_is_ram.then_some(tmpfs_used_bytes),
    ))
}

/// Linux pressure thresholds:
/// - Critical: PSI `full avg10 >= 10%`, OR `MemAvailable < 5%` and `< 1 GiB`, OR swap `>= 85%`
///   full while `MemAvailable < 10%` (prevents zram/swap-saturation OOM stalls).
/// - Warning: PSI `some avg60 >= 10%` (60s sustained stall, filtering short compile blips), OR
///   `MemAvailable < 10%`, OR swap `>= 70%` while `MemAvailable < 15%`, OR RAM `/tmp` `>= 6 GiB`
///   while `MemAvailable < 15%`.
#[cfg(target_os = "linux")]
fn linux_level(
    psi: Option<&str>,
    meminfo: &str,
    tmpfs_ram_used_bytes: Option<u64>,
) -> PressureLevel {
    let psi_field = |kind: &str, field_prefix: &str| -> Option<f64> {
        psi?.lines()
            .find(|line| line.starts_with(kind))?
            .split_whitespace()
            .find_map(|field| field.strip_prefix(field_prefix))?
            .parse()
            .ok()
    };
    let kib = |key: &str| -> Option<u64> {
        meminfo
            .lines()
            .find(|line| line.starts_with(key))?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()
    };
    let (total, available) = (kib("MemTotal:"), kib("MemAvailable:"));
    let available_share = match (total, available) {
        (Some(total), Some(available)) if total > 0 => Some(available as f64 / total as f64),
        _ => None,
    };
    let available_bytes = available.map(|kib| kib * 1024);
    let swap_used_share = match (kib("SwapTotal:"), kib("SwapFree:")) {
        (Some(swap_total), Some(swap_free)) if swap_total > 0 => {
            Some(swap_total.saturating_sub(swap_free) as f64 / swap_total as f64)
        }
        _ => None,
    };

    if psi_field("full", "avg10=").is_some_and(|value| value >= 10.0)
        || (available_share.is_some_and(|share| share < 0.05)
            && available_bytes.is_some_and(|bytes| bytes < 1 << 30))
        || (swap_used_share.is_some_and(|share| share >= 0.85)
            && available_share.is_some_and(|share| share < 0.10))
    {
        return PressureLevel::Critical;
    }

    const TMPFS_PRESSURE_BYTES: u64 = 6 * 1024 * 1024 * 1024;
    if psi_field("some", "avg60=").is_some_and(|value| value >= 10.0)
        || available_share.is_some_and(|share| share < 0.10)
        || (swap_used_share.is_some_and(|share| share >= 0.70)
            && available_share.is_some_and(|share| share < 0.15))
        || (tmpfs_ram_used_bytes.is_some_and(|bytes| bytes >= TMPFS_PRESSURE_BYTES)
            && available_share.is_some_and(|share| share < 0.15))
    {
        return PressureLevel::Warning;
    }
    PressureLevel::Normal
}

#[cfg(target_os = "windows")]
fn system_level() -> Option<PressureLevel> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 || status.ullTotalPhys == 0 {
        return None;
    }
    let avail_share = status.ullAvailPhys as f64 / status.ullTotalPhys as f64;
    if status.dwMemoryLoad >= 95 || (avail_share < 0.05 && status.ullAvailPhys < (1 << 30)) {
        return Some(PressureLevel::Critical);
    }
    if status.dwMemoryLoad >= 88 {
        return Some(PressureLevel::Warning);
    }
    Some(PressureLevel::Normal)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn system_level() -> Option<PressureLevel> {
    None
}
