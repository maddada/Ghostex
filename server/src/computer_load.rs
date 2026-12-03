//! `/api/readComputerLoad`: whether this computer is short of memory or free disk, for the
//! warning the apps show before the agents slow down or a worktree fails to write.
//!
//! CDXC:Resources 2026-12-03 DECISION:
//! User (Q5399 "Warning when the computer slows the agents", Build now on 28 Nov and again on
//! 3 Dec: "The memory reading exists; many agents plus worktrees can fill a laptop"): the server
//! watches memory pressure and free disk, and the app shows a small warning that opens Resources.
//! Memory is low at the system's own warning level (macOS memory pressure yellow or red, Linux
//! PSI or under 10% available; `memory_guard/pressure.rs`). Disk is low under 10 GB free on the
//! volume of the home folder, where projects and their worktrees live (the options page's
//! recommended pick, Q5901; the user's answer may change it). Windows reads neither yet.
//! SEE-ALSO: apps/desktop/src/app/computer_load_warning.rs (the chip).

use serde_json::{json, Value};

/// Free disk under this is low.
pub(crate) const LOW_DISK_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// Free bytes on the volume holding `path`, for this user (`f_bavail`).
#[cfg(unix)]
fn free_bytes(path: &std::path::Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

#[cfg(not(unix))]
fn free_bytes(_path: &std::path::Path) -> Option<u64> {
    None
}

/// The free disk to judge: the home folder's volume.
///
/// A debug build (the throwaway `cargo xtask test-server`) reads the number from the file named by
/// `GHOSTEX_COMPUTER_LOAD_TEST_FREE_DISK_FILE` when it is set, so the warning can be shown and
/// taken away without filling the test computer's disk. Release builds never read it.
fn free_disk_bytes() -> Option<u64> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("GHOSTEX_COMPUTER_LOAD_TEST_FREE_DISK_FILE") {
        return std::fs::read_to_string(path)
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok());
    }
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .filter(|home| home.is_dir())?;
    free_bytes(&home)
}

/// The reading the apps show: `{memoryPressure, lowMemory, freeDiskBytes, lowDisk, lowDiskBytes}`.
pub(crate) fn read_endpoint_value() -> Value {
    let pressure = crate::memory_guard::read_pressure_level();
    let free_disk = free_disk_bytes();
    json!({
        "memoryPressure": pressure.map(|level| level.as_str()),
        "lowMemory": pressure
            .is_some_and(|level| level >= crate::memory_guard::PressureLevel::Warning),
        "freeDiskBytes": free_disk,
        "lowDisk": free_disk.is_some_and(|bytes| bytes < LOW_DISK_BYTES),
        "lowDiskBytes": LOW_DISK_BYTES,
    })
}
