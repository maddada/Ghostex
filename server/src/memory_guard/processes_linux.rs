//! This user's processes on Linux, read from `/proc` via the shared short-TTL process snapshot.

use super::processes::ProcessRow;

pub(super) fn user_processes() -> Vec<ProcessRow> {
    let uid = crate::proc_snapshot_linux::current_uid();
    let Some(snapshot) = crate::proc_snapshot_linux::snapshot_cached() else {
        return Vec::new();
    };
    collect_user_processes(&snapshot, uid)
}

/// Fresh `/proc` process walk bypassing the short-TTL cache, used before selecting a session for
/// critical-pressure intervention so a newly spawned memory-heavy child cannot be omitted.
pub(super) fn user_processes_fresh() -> Vec<ProcessRow> {
    let uid = crate::proc_snapshot_linux::current_uid();
    let Some(snapshot) = crate::proc_snapshot_linux::snapshot_fresh() else {
        return Vec::new();
    };
    collect_user_processes(&snapshot, uid)
}

fn collect_user_processes(
    snapshot: &crate::proc_snapshot_linux::ProcSnapshot,
    uid: u32,
) -> Vec<ProcessRow> {
    let mut rows: Vec<ProcessRow> = snapshot
        .entries()
        .values()
        .filter_map(|entry| {
            if entry.pid <= 1 || entry.uid != Some(uid) {
                return None;
            }
            let ppid = u32::try_from(entry.stat.ppid).ok()?;
            let start = entry.stat.start_ticks?;
            let command = snapshot.command_line_joined(entry.pid).unwrap_or_default();
            // Only a process init (or a subreaper) adopted can have left its session's tree.
            let session_tag = (ppid == 1)
                .then(|| environment_value(entry.pid, "ZMX_SESSION"))
                .flatten();
            Some(ProcessRow {
                pid: entry.pid,
                ppid,
                start,
                command,
                session_tag,
            })
        })
        .collect();
    super::processes::tag_shared_codex_commands(&mut rows, |pid| {
        environment_value(pid, "ZMX_SESSION")
    });
    rows
}

/// Private + shared-anonymous memory (`RssAnon + RssShmem` from `/proc/<pid>/status`), falling
/// back to `VmRSS` from `/proc/<pid>/statm` when the split fields are unavailable.
///
/// CDXC:MemoryGuard 2026-12-17 WHY:
/// `/proc/<pid>/statm` reports VmRSS, which double-counts shared executable and library pages
/// (`RssFile`) across every process that maps them (e.g. 10x across ghostex helpers). Reading
/// `RssAnon + RssShmem` from `/proc/<pid>/status` stays ~15 ms across ~400 processes while matching
/// `Pss_Anon` within 0.6%, so Memory Guard ranks sessions by real heap/tmpfs weight without the
/// ~600 ms `smaps_rollup` cost on every 5-second tick.
pub(super) fn resident_bytes(pid: u32) -> Option<u64> {
    if let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) {
        let mut rss_anon = 0_u64;
        let mut rss_shmem = 0_u64;
        let mut vm_rss = None;
        let mut saw_split = false;
        for line in status.lines() {
            let parse_kb = |rest: &str| {
                rest.split_whitespace()
                    .next()
                    .and_then(|value| value.parse::<u64>().ok())
            };
            if let Some(rest) = line.strip_prefix("RssAnon:") {
                if let Some(kb) = parse_kb(rest) {
                    rss_anon = kb;
                    saw_split = true;
                }
            } else if let Some(rest) = line.strip_prefix("RssShmem:") {
                if let Some(kb) = parse_kb(rest) {
                    rss_shmem = kb;
                    saw_split = true;
                }
            } else if let Some(rest) = line.strip_prefix("VmRSS:") {
                vm_rss = parse_kb(rest);
            }
        }
        if saw_split {
            return Some(rss_anon.saturating_add(rss_shmem).saturating_mul(1024));
        }
        if let Some(kb) = vm_rss {
            return Some(kb.saturating_mul(1024));
        }
    }
    let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some(pages * u64::try_from(page).ok()?)
}

/// When `pid` started, in clock ticks since boot (field 22 of `/proc/<pid>/stat`), always read
/// live from `/proc` so PID-reuse checks before signalling never trust a cached snapshot.
pub(super) fn start_time(pid: u32) -> Option<u64> {
    crate::proc_snapshot_linux::read_proc_stat(pid)?.start_ticks
}

fn environment_value(pid: u32, name: &str) -> Option<String> {
    let bytes = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let prefix = format!("{name}=");
    bytes
        .split(|byte| *byte == 0)
        .find_map(|entry| entry.strip_prefix(prefix.as_bytes()))
        .map(|value| String::from_utf8_lossy(value).into_owned())
}
