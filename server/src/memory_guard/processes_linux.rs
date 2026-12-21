//! This user's processes on Linux, read from `/proc`.

use super::processes::ProcessRow;

pub(super) fn user_processes() -> Vec<ProcessRow> {
    let uid = unsafe { libc::getuid() };
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let pid: u32 = entry.ok()?.file_name().to_str()?.parse().ok()?;
            if pid <= 1 || owner(pid)? != uid {
                return None;
            }
            let (ppid, start) = stat_fields(pid)?;
            let command = std::fs::read(format!("/proc/{pid}/cmdline"))
                .map(|bytes| {
                    bytes
                        .split(|byte| *byte == 0)
                        .filter(|part| !part.is_empty())
                        .map(|part| String::from_utf8_lossy(part).into_owned())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            // Only a process init (or a subreaper) adopted can have left its session's tree.
            let session_tag = (ppid == 1)
                .then(|| environment_value(pid, "ZMX_SESSION"))
                .flatten();
            Some(ProcessRow {
                pid,
                ppid,
                start,
                command,
                session_tag,
            })
        })
        .collect()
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

/// When `pid` started, in clock ticks since boot (field 22 of `/proc/<pid>/stat`).
pub(super) fn start_time(pid: u32) -> Option<u64> {
    stat_fields(pid).map(|(_, start)| start)
}

fn owner(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// (ppid, start time) from `/proc/<pid>/stat`, read after the command name, which may hold spaces
/// and parentheses.
fn stat_fields(pid: u32) -> Option<(u32, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 2..];
    let fields = rest.split_whitespace().collect::<Vec<_>>();
    // `rest` starts at field 3 (state): ppid is field 4, starttime field 22.
    Some((fields.get(1)?.parse().ok()?, fields.get(19)?.parse().ok()?))
}

fn environment_value(pid: u32, name: &str) -> Option<String> {
    let bytes = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let prefix = format!("{name}=");
    bytes
        .split(|byte| *byte == 0)
        .find_map(|entry| entry.strip_prefix(prefix.as_bytes()))
        .map(|value| String::from_utf8_lossy(value).into_owned())
}
