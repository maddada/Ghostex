//! The shared logs folder (log files nothing writes any more, crash reports) and dead zmx
//! daemon logs (`zmx-daemon-<pid>.log`).

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use super::files::{is_older, prune_files_in, prune_tree, remove_file, Since, Tally, DAY};

/// CDXC:ServerDaemon 2026-11-03 DECISION:
/// User chose: a log file nothing has written for 14 days is deleted, and crash reports are kept for 30 days. Logs still being written are capped by their writers (rotation in `support_logs.rs` and `logging/`), so this only removes files left behind by older builds and areas that were turned off.
const IDLE_LOG_MAX_AGE: Duration = Duration::from_secs(14 * DAY.as_secs());
const CRASH_REPORT_MAX_AGE: Duration = Duration::from_secs(30 * DAY.as_secs());
/// CDXC:ServerDaemon 2026-12-16 DECISION (Q1709):
/// Dead `zmx-daemon-<pid>.log` files whose PID is no longer running and whose mtime is older than
/// 3 days are pruned, always keeping the 20 newest dead logs for crash diagnosis.
#[cfg(unix)]
const ZMX_DEAD_LOG_MAX_AGE: Duration = Duration::from_secs(3 * DAY.as_secs());
#[cfg(unix)]
const ZMX_KEEP_NEWEST_DEAD_LOGS: usize = 20;

pub(crate) fn prune_logs(logs_dir: &Path, now: SystemTime) -> Tally {
    let mut tally = prune_files_in(logs_dir, IDLE_LOG_MAX_AGE, now);
    // Legacy crash directory (`logs/crashes/`) plus the active desktop crash-report store
    // (`logs/crash-reports/`, keeping `sent.json` and `state.json`).
    tally.add(prune_tree(
        &logs_dir.join("crashes"),
        Since::Modified,
        CRASH_REPORT_MAX_AGE,
        now,
    ));
    tally.add(prune_crash_reports(&logs_dir.join("crash-reports"), now));
    tally.add(prune_tree(
        &logs_dir.join("gxserver"),
        Since::Modified,
        IDLE_LOG_MAX_AGE,
        now,
    ));
    tally
}

/// Removes expired `pending-*.json` (and abandoned `*.tmp`) files in `logs/crash-reports/` while
/// preserving `sent.json` and `state.json`.
fn prune_crash_reports(dir: &Path, now: SystemTime) -> Tally {
    let mut tally = Tally::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return tally;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let prunable =
            (name.starts_with("pending-") && name.ends_with(".json")) || name.ends_with(".tmp");
        if !prunable {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_file() && is_older(&metadata, Since::Modified, CRASH_REPORT_MAX_AGE, now) {
            remove_file(&path, &metadata, &mut tally);
        }
    }
    tally
}

/// Resolves zmx's log directory matching `.dependencies/zmx/src/cfg.zig::logDir`.
#[cfg(unix)]
fn zmx_logs_directory() -> PathBuf {
    if let Some(zmx_dir) = std::env::var_os("ZMX_DIR").filter(|value| !value.is_empty()) {
        return PathBuf::from(zmx_dir).join("logs");
    }
    if let Some(xdg_state_home) =
        std::env::var_os("XDG_STATE_HOME").filter(|value| !value.is_empty())
    {
        return PathBuf::from(xdg_state_home).join("zmx").join("logs");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home)
            .join(".local")
            .join("state")
            .join("zmx")
            .join("logs");
    }
    let tmpdir = std::env::var("TMPDIR")
        .unwrap_or_else(|_| "/tmp".to_string())
        .trim_end_matches('/')
        .to_string();
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("{tmpdir}/zmx-{uid}"))
}

#[cfg(unix)]
fn parse_zmx_daemon_log_pid(file_name: &str) -> Option<u32> {
    let digits = file_name
        .strip_prefix("zmx-daemon-")?
        .strip_suffix(".log")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|pid| *pid > 0)
}

/// Returns `false` only when `kill(pid, 0)` proves the process no longer exists (`ESRCH`).
#[cfg(unix)]
fn pid_is_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    let rc = unsafe { libc::kill(pid, 0) };
    if rc == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Prunes dead `zmx-daemon-<pid>.log` files whose PID is no longer alive and whose mtime is older
/// than 3 days, keeping the 20 newest dead logs.
#[cfg(unix)]
pub(crate) fn prune_zmx_logs(now: SystemTime) -> Tally {
    prune_zmx_logs_in(&zmx_logs_directory(), now, pid_is_alive)
}

#[cfg(not(unix))]
pub(crate) fn prune_zmx_logs(_now: SystemTime) -> Tally {
    Tally::default()
}

#[cfg(unix)]
fn prune_zmx_logs_in(dir: &Path, now: SystemTime, is_alive: impl Fn(u32) -> bool) -> Tally {
    let mut tally = Tally::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return tally;
    };
    let mut dead: Vec<(PathBuf, fs::Metadata, SystemTime)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(pid) = parse_zmx_daemon_log_pid(&name) else {
            continue;
        };
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || is_alive(pid) {
            continue;
        }
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        dead.push((path, metadata, modified));
    }
    // Keep the newest dead logs even if older than 3 days, for recent crash inspection.
    dead.sort_by(|left, right| right.2.cmp(&left.2));
    for (path, metadata, _) in dead.into_iter().skip(ZMX_KEEP_NEWEST_DEAD_LOGS) {
        if is_older(&metadata, Since::Modified, ZMX_DEAD_LOG_MAX_AGE, now) {
            remove_file(&path, &metadata, &mut tally);
        }
    }
    tally
}
