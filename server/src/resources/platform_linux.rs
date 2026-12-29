//! Linux system memory, per-process PSS/SwapPss, CPU%, and RAM `/tmp` (`tmpfs`) inspection.
//!
//! CDXC:Resources 2026-12-17 WHY:
//! Linux `ps rss` / `/proc/<pid>/statm` double-counts shared executable and library pages across
//! every process that maps them (10.2x inflation across 41 `ghostex` CLI helpers and 2.2x across
//! 14 CEF helpers on m7-arch). `/proc/<pid>/smaps_rollup` gives exact kernel-computed `Pss` and
//! `SwapPss` so every row's RAM sums honestly toward physical memory. Reading `smaps_rollup` takes
//! ~600 ms across ~400 processes, so the full snapshot is cached in `resources/mod.rs` while
//! Memory Guard's 5-second tick uses `/proc/<pid>/status` (`RssAnon + RssShmem`, ~15 ms, within
//! 0.6% of `Pss_Anon`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::model::{CleanTmpResult, SampledProcess, SystemMemory, TmpfsBucket, TmpfsInfo};

const TMP_PATH: &str = "/tmp";
/// Per-entry walk limits when sizing `/tmp` buckets so a huge `.pnpm-store` never starves other buckets.
const TMP_WALK_ENTRY_CAP_PER_BUCKET: usize = 80_000;
const TMP_WALK_TIME_BUDGET_PER_BUCKET: Duration = Duration::from_millis(350);
const TMP_WALK_TOTAL_BUDGET: Duration = Duration::from_millis(1200);
/// Keep recent visual-check artifacts (last 10 minutes) untouched so active checks are never disturbed.
const VISUAL_CHECKS_KEEP_AGE: Duration = Duration::from_secs(10 * 60);

struct CpuSample {
    ticks: u64,
    at: Instant,
}

static PREV_CPU: LazyLock<Mutex<HashMap<(u32, u64), CpuSample>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn memory_metric_name() -> &'static str {
    "pss"
}

pub(crate) fn read_system_memory() -> SystemMemory {
    let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kib = |key: &str| -> u64 {
        meminfo
            .lines()
            .find(|line| line.starts_with(key))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    };
    let total_bytes = kib("MemTotal:").saturating_mul(1024);
    let available_bytes = kib("MemAvailable:").saturating_mul(1024);
    let used_bytes = total_bytes.saturating_sub(available_bytes);
    let swap_total_bytes = kib("SwapTotal:").saturating_mul(1024);
    let swap_free_bytes = kib("SwapFree:").saturating_mul(1024);
    let swap_used_bytes = swap_total_bytes.saturating_sub(swap_free_bytes);
    let (tmpfs_is_ram, tmpfs_used_bytes, tmpfs_total_bytes) = read_tmpfs_stats();
    SystemMemory {
        total_bytes,
        available_bytes,
        used_bytes,
        swap_total_bytes,
        swap_used_bytes,
        tmpfs_is_ram,
        tmpfs_used_bytes,
        tmpfs_total_bytes,
    }
}

/// Fast check: is `/tmp` mounted as `tmpfs`, and how much is used/total? (< 0.1 ms)
pub(crate) fn read_tmpfs_stats() -> (bool, u64, u64) {
    if !tmp_is_tmpfs() {
        return (false, 0, 0);
    }
    let Some((used, total)) = statvfs_usage(Path::new(TMP_PATH)) else {
        return (false, 0, 0);
    };
    (true, used, total)
}

fn tmp_is_tmpfs() -> bool {
    let Ok(mounts) = fs::read_to_string("/proc/mounts") else {
        return false;
    };
    mounts.lines().any(|line| {
        let mut fields = line.split_whitespace();
        let _dev = fields.next();
        let target = fields.next();
        let fstype = fields.next();
        target == Some(TMP_PATH) && fstype == Some("tmpfs")
    })
}

fn statvfs_usage(path: &Path) -> Option<(u64, u64)> {
    let cpath = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cpath.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    let frsize = stats.f_frsize as u64;
    let total = (stats.f_blocks as u64).saturating_mul(frsize);
    let avail = (stats.f_bfree as u64).saturating_mul(frsize);
    Some((total.saturating_sub(avail), total))
}

pub(crate) fn sample_processes() -> Vec<SampledProcess> {
    let uid = unsafe { libc::getuid() };
    let clk_tck = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    let now = Instant::now();
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };

    let mut raw_rows = Vec::with_capacity(256);
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if pid <= 1 {
            continue;
        }
        let proc_dir = entry.path();
        let Ok(meta) = fs::metadata(&proc_dir) else {
            continue;
        };
        if meta.uid() != uid {
            continue;
        }
        let Some((ppid, start, utime, stime, comm)) = read_stat(pid) else {
            continue;
        };
        let command = read_cmdline(pid).unwrap_or_else(|| comm.clone());
        let exe_name = exe_name_from(&command, &comm);
        let (memory_bytes, swap_bytes) = read_pss_and_swap(pid);
        let session_tag = (ppid == 1)
            .then(|| read_environ_value(pid, "ZMX_SESSION"))
            .flatten();
        raw_rows.push((
            pid,
            ppid,
            start,
            utime.saturating_add(stime),
            memory_bytes,
            swap_bytes,
            command,
            exe_name,
            session_tag,
        ));
    }

    {
        let table: Vec<_> = raw_rows
            .iter()
            .map(|row| (row.0, row.1, row.6.as_str()))
            .collect();
        let mut commands =
            crate::acp::shared_codex_processes::shared_codex_commands(&table, |pid| {
                read_environ_value(pid, "ZMX_SESSION")
            });
        for row in &mut raw_rows {
            if let Some(session) = commands.remove(&row.0) {
                row.8 = Some(session);
            }
        }
    }

    // Compute CPU% from previous tick sample; on cold start (no prior samples) seed from one fast `ps`.
    let mut prev = PREV_CPU.lock().unwrap_or_else(|e| e.into_inner());
    let cold_start = prev.is_empty();
    let ps_cpu = if cold_start {
        seed_ps_cpu_map()
    } else {
        HashMap::new()
    };

    let mut next_prev = HashMap::with_capacity(raw_rows.len());
    let mut result = Vec::with_capacity(raw_rows.len());
    for (pid, ppid, start, ticks, memory_bytes, swap_bytes, command, exe_name, session_tag) in
        raw_rows
    {
        let key = (pid, start);
        let cpu = if let Some(old) = prev.get(&key) {
            let dt = now.duration_since(old.at).as_secs_f64();
            if dt >= 0.05 {
                let d_ticks = ticks.saturating_sub(old.ticks) as f64;
                ((d_ticks / (dt * clk_tck)) * 100.0).clamp(0.0, 6400.0)
            } else {
                ps_cpu.get(&pid).copied().unwrap_or(0.0)
            }
        } else {
            ps_cpu.get(&pid).copied().unwrap_or(0.0)
        };
        next_prev.insert(key, CpuSample { ticks, at: now });
        result.push(SampledProcess {
            pid,
            ppid,
            start,
            cpu,
            memory_bytes,
            swap_bytes,
            command,
            exe_name,
            session_tag,
        });
    }
    *prev = next_prev;
    result
}

fn seed_ps_cpu_map() -> HashMap<u32, f64> {
    let Ok(output) = Command::new("/bin/ps")
        .args(["-axo", "pid=,pcpu="])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    else {
        return HashMap::new();
    };
    if !output.status.success() {
        return HashMap::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse::<u32>().ok()?;
            let cpu = fields.next()?.parse::<f64>().ok()?;
            Some((pid, cpu))
        })
        .collect()
}

/// Reads `(ppid, starttime, utime, stime, comm)` from `/proc/<pid>/stat`.
fn read_stat(pid: u32) -> Option<(u32, u64, u64, u64, String)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    if close <= open {
        return None;
    }
    let comm = stat[open + 1..close].to_string();
    let rest = stat.get(close + 2..)?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // rest[0] = state (field 3), rest[1] = ppid (4), rest[11] = utime (14), rest[12] = stime (15), rest[19] = starttime (22)
    let state = *fields.first()?;
    if matches!(state, "Z" | "X") {
        return None;
    }
    let ppid = fields.get(1)?.parse::<u32>().ok()?;
    let utime = fields.get(11)?.parse::<u64>().ok()?;
    let stime = fields.get(12)?.parse::<u64>().ok()?;
    let start = fields.get(19)?.parse::<u64>().ok()?;
    Some((ppid, start, utime, stime, comm))
}

fn read_cmdline(pid: u32) -> Option<String> {
    let bytes = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let parts: Vec<String> = bytes
        .split(|b| *b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn exe_name_from(command: &str, comm: &str) -> String {
    command
        .split_whitespace()
        .next()
        .and_then(|first| Path::new(first).file_name())
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(comm)
        .to_string()
}

/// Exact resident PSS and SwapPss from `/proc/<pid>/smaps_rollup`, falling back to
/// `RssAnon + RssShmem` and `VmSwap` from `/proc/<pid>/status` when `smaps_rollup` is unreadable.
fn read_pss_and_swap(pid: u32) -> (u64, u64) {
    if let Ok(rollup) = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")) {
        let mut pss_kb = None;
        let mut swap_pss_kb = 0_u64;
        for line in rollup.lines() {
            if let Some(rest) = line.strip_prefix("Pss:") {
                pss_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u64>().ok());
            } else if let Some(rest) = line.strip_prefix("SwapPss:") {
                swap_pss_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
            }
        }
        if let Some(pss_kb) = pss_kb {
            return (
                pss_kb.saturating_mul(1024),
                swap_pss_kb.saturating_mul(1024),
            );
        }
    }
    if let Ok(status) = fs::read_to_string(format!("/proc/{pid}/status")) {
        let mut rss_anon = 0_u64;
        let mut rss_shmem = 0_u64;
        let mut vm_rss = 0_u64;
        let mut vm_swap = 0_u64;
        let mut saw_split = false;
        for line in status.lines() {
            let parse_kb = |rest: &str| {
                rest.split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0)
            };
            if let Some(rest) = line.strip_prefix("RssAnon:") {
                rss_anon = parse_kb(rest);
                saw_split = true;
            } else if let Some(rest) = line.strip_prefix("RssShmem:") {
                rss_shmem = parse_kb(rest);
                saw_split = true;
            } else if let Some(rest) = line.strip_prefix("VmRSS:") {
                vm_rss = parse_kb(rest);
            } else if let Some(rest) = line.strip_prefix("VmSwap:") {
                vm_swap = parse_kb(rest);
            }
        }
        let kb = if saw_split {
            rss_anon.saturating_add(rss_shmem)
        } else {
            vm_rss
        };
        return (kb.saturating_mul(1024), vm_swap.saturating_mul(1024));
    }
    (0, 0)
}

fn read_environ_value(pid: u32, name: &str) -> Option<String> {
    let bytes = fs::read(format!("/proc/{pid}/environ")).ok()?;
    let prefix = format!("{name}=");
    bytes
        .split(|byte| *byte == 0)
        .find_map(|entry| entry.strip_prefix(prefix.as_bytes()))
        .map(|value| String::from_utf8_lossy(value).into_owned())
}

/// Top-level `/tmp/gxts-<uid>-*` folder names currently referenced by any live process of this user.
fn active_test_server_tmp_dirs(processes: &[SampledProcess], uid: u32) -> HashSet<String> {
    let prefix = format!("/tmp/gxts-{uid}-");
    let mut active = HashSet::new();
    for proc in processes {
        if let Some(idx) = proc.command.find(&prefix) {
            let rest = &proc.command[idx + "/tmp/".len()..];
            if let Some(dir) = rest.split(['/', ' ', '\t', '\'', '"']).next() {
                if !dir.is_empty() {
                    active.insert(dir.to_string());
                }
            }
        }
        if proc.exe_name == "gxserver" {
            if let Some(home) = read_environ_value(proc.pid, "GHOSTEX_HOME") {
                if let Some(rest) = home.strip_prefix("/tmp/") {
                    if let Some(dir) = rest.split('/').next() {
                        if dir.starts_with(&format!("gxts-{uid}-")) {
                            active.insert(dir.to_string());
                        }
                    }
                }
            }
        }
    }
    active
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TmpClass {
    SafePnpmCache,
    SafeBuildCache,
    SafeVisualChecks,
    SafeDeadTestServer,
    InUseAgentScratchpad,
    InUseActiveTestServer,
    InUseOther,
}

fn classify_tmp_entry(name: &str, uid: u32, active_gxts: &HashSet<String>) -> TmpClass {
    let gxts_prefix = format!("gxts-{uid}-");
    let claude_dir = format!("claude-{uid}");
    let tsx_dir = format!("tsx-{uid}");
    if name == ".pnpm-store" {
        TmpClass::SafePnpmCache
    } else if name == "ghostex-visuals" {
        TmpClass::SafeVisualChecks
    } else if name.starts_with(&gxts_prefix) {
        if active_gxts.contains(name) {
            TmpClass::InUseActiveTestServer
        } else {
            TmpClass::SafeDeadTestServer
        }
    } else if name == "node-compile-cache"
        || name == tsx_dir
        || name.starts_with("v8-compile-cache-")
        || name.starts_with("bun-cache")
        || name.starts_with("vite-")
    {
        TmpClass::SafeBuildCache
    } else if name == claude_dir {
        TmpClass::InUseAgentScratchpad
    } else {
        TmpClass::InUseOther
    }
}

pub(crate) fn inspect_tmpfs(processes: &[SampledProcess]) -> Option<TmpfsInfo> {
    let (is_ram, used_bytes, total_bytes) = read_tmpfs_stats();
    if !is_ram {
        return None;
    }
    let uid = unsafe { libc::getuid() };
    let active_gxts = active_test_server_tmp_dirs(processes, uid);
    let root_dev = fs::symlink_metadata(TMP_PATH).ok().map(|m| m.dev());
    let total_deadline = Instant::now() + TMP_WALK_TOTAL_BUDGET;

    let mut pnpm_bytes = 0_u64;
    let mut cache_bytes = 0_u64;
    let mut visual_bytes = 0_u64;
    let mut dead_ts_bytes = 0_u64;
    let mut scratch_bytes = 0_u64;
    let mut active_ts_bytes = 0_u64;

    // Collect named top-level entries first and skip walking `InUseOther` completely:
    // `used_bytes - accounted` gives the exact kernel-allocated total for other `/tmp` files in O(1),
    // and prioritizing small/named buckets before `.pnpm-store` guarantees huge caches never starve them.
    let mut named_entries: Vec<(u8, TmpClass, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(TMP_PATH) {
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.uid() != uid {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let class = classify_tmp_entry(&name, uid, &active_gxts);
            if class == TmpClass::InUseOther {
                continue;
            }
            let priority = match class {
                TmpClass::SafeVisualChecks => 0,
                TmpClass::SafeBuildCache => 1,
                TmpClass::SafeDeadTestServer => 2,
                TmpClass::InUseActiveTestServer => 3,
                TmpClass::InUseAgentScratchpad => 4,
                TmpClass::SafePnpmCache => 5,
                TmpClass::InUseOther => 6,
            };
            named_entries.push((priority, class, entry.path()));
        }
    }
    named_entries.sort_by_key(|(priority, _, _)| *priority);

    for (_priority, class, path) in named_entries {
        if Instant::now() >= total_deadline {
            break;
        }
        let min_age = if class == TmpClass::SafeVisualChecks {
            Some(VISUAL_CHECKS_KEEP_AGE)
        } else {
            None
        };
        let entry_deadline = (Instant::now() + TMP_WALK_TIME_BUDGET_PER_BUCKET).min(total_deadline);
        let mut visited = 0usize;
        let size = bounded_entry_bytes(&path, root_dev, min_age, &mut visited, entry_deadline);
        match class {
            TmpClass::SafePnpmCache => pnpm_bytes = pnpm_bytes.saturating_add(size),
            TmpClass::SafeBuildCache => cache_bytes = cache_bytes.saturating_add(size),
            TmpClass::SafeVisualChecks => visual_bytes = visual_bytes.saturating_add(size),
            TmpClass::SafeDeadTestServer => dead_ts_bytes = dead_ts_bytes.saturating_add(size),
            TmpClass::InUseAgentScratchpad => scratch_bytes = scratch_bytes.saturating_add(size),
            TmpClass::InUseActiveTestServer => {
                active_ts_bytes = active_ts_bytes.saturating_add(size)
            }
            TmpClass::InUseOther => {}
        }
    }

    let accounted = pnpm_bytes
        .saturating_add(cache_bytes)
        .saturating_add(visual_bytes)
        .saturating_add(dead_ts_bytes)
        .saturating_add(scratch_bytes)
        .saturating_add(active_ts_bytes);
    let other_bytes = used_bytes.saturating_sub(accounted);

    let safe_bytes = pnpm_bytes
        .saturating_add(cache_bytes)
        .saturating_add(visual_bytes)
        .saturating_add(dead_ts_bytes);

    let mut buckets = Vec::new();
    let mut push_bucket = |label: &str, bytes: u64, safe: bool| {
        if bytes >= 1024 * 1024 {
            buckets.push(TmpfsBucket {
                label: label.to_string(),
                bytes,
                safe,
            });
        }
    };
    push_bucket("Agent scratchpads", scratch_bytes, false);
    push_bucket("pnpm cache", pnpm_bytes, true);
    push_bucket("Old visual checks", visual_bytes, true);
    push_bucket("Dead test servers", dead_ts_bytes, true);
    push_bucket("Build & JS caches", cache_bytes, true);
    push_bucket("Active test servers", active_ts_bytes, false);
    drop(push_bucket);
    buckets.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    if other_bytes >= 1024 * 1024 {
        buckets.push(TmpfsBucket {
            label: "Other files".to_string(),
            bytes: other_bytes,
            safe: false,
        });
    }

    Some(TmpfsInfo {
        used_bytes,
        total_bytes,
        safe_bytes,
        buckets,
    })
}

fn bounded_entry_bytes(
    path: &Path,
    root_dev: Option<u64>,
    min_age: Option<Duration>,
    visited: &mut usize,
    deadline: Instant,
) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if root_dev.is_some_and(|dev| meta.dev() != dev) {
        return 0;
    }
    if meta.is_file() {
        if let Some(age) = min_age {
            if !entry_older_than(&meta, age) {
                return 0;
            }
        }
        return {
            let blocks = meta.blocks().saturating_mul(512);
            if blocks > 0 {
                blocks
            } else {
                meta.len()
            }
        };
    }
    if !meta.is_dir() {
        return 0;
    }
    let mut total = 0_u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if *visited >= TMP_WALK_ENTRY_CAP_PER_BUCKET || Instant::now() >= deadline {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            *visited += 1;
            if *visited >= TMP_WALK_ENTRY_CAP_PER_BUCKET || Instant::now() >= deadline {
                break;
            }
            let p = entry.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            if m.file_type().is_symlink() || root_dev.is_some_and(|dev| m.dev() != dev) {
                continue;
            }
            if m.is_dir() {
                stack.push(p);
            } else if m.is_file() {
                if let Some(age) = min_age {
                    if !entry_older_than(&m, age) {
                        continue;
                    }
                }
                let blocks = m.blocks().saturating_mul(512);
                total = total.saturating_add(if blocks > 0 { blocks } else { m.len() });
            }
        }
    }
    total
}

fn entry_older_than(meta: &fs::Metadata, min_age: Duration) -> bool {
    meta.modified()
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|elapsed| elapsed >= min_age)
}

/// Removes ONLY user-owned, safe-to-clean rebuildable/stale Ghostex and cache files from Linux RAM `/tmp`.
pub(crate) fn clean_safe_tmpfs(processes: &[SampledProcess]) -> Result<CleanTmpResult, String> {
    let (is_ram, before_used, _) = read_tmpfs_stats();
    if !is_ram {
        return Err("/tmp is not a RAM filesystem on this computer.".to_string());
    }
    let uid = unsafe { libc::getuid() };
    let active_gxts = active_test_server_tmp_dirs(processes, uid);
    let root_dev = fs::symlink_metadata(TMP_PATH).ok().map(|m| m.dev());
    let Ok(entries) = fs::read_dir(TMP_PATH) else {
        return Err("Couldn't read /tmp.".to_string());
    };

    let mut removed_count = 0usize;
    let mut estimated_removed_bytes = 0_u64;
    let mut removed_labels: Vec<String> = Vec::new();
    let mut note_label = |label: &str| {
        if !removed_labels.iter().any(|existing| existing == label) {
            removed_labels.push(label.to_string());
        }
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink()
            || meta.uid() != uid
            || root_dev.is_some_and(|dev| meta.dev() != dev)
        {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let class = classify_tmp_entry(&name, uid, &active_gxts);
        match class {
            TmpClass::SafeVisualChecks => {
                // Only remove entries inside `/tmp/ghostex-visuals` older than 10 minutes.
                let (count, bytes) =
                    remove_stale_children(&path, uid, root_dev, VISUAL_CHECKS_KEEP_AGE);
                if count > 0 {
                    removed_count += count;
                    estimated_removed_bytes = estimated_removed_bytes.saturating_add(bytes);
                    note_label("old visual checks");
                }
            }
            TmpClass::SafePnpmCache | TmpClass::SafeBuildCache | TmpClass::SafeDeadTestServer => {
                let mut visited = 0;
                let size = bounded_entry_bytes(
                    &path,
                    root_dev,
                    None,
                    &mut visited,
                    Instant::now() + Duration::from_millis(100),
                );
                let ok = if meta.is_dir() {
                    fs::remove_dir_all(&path).is_ok()
                } else {
                    fs::remove_file(&path).is_ok()
                };
                if ok {
                    removed_count += 1;
                    estimated_removed_bytes = estimated_removed_bytes.saturating_add(size);
                    match class {
                        TmpClass::SafePnpmCache => note_label("pnpm cache"),
                        TmpClass::SafeBuildCache => note_label("build caches"),
                        TmpClass::SafeDeadTestServer => note_label("dead test servers"),
                        _ => {}
                    }
                }
            }
            TmpClass::InUseAgentScratchpad
            | TmpClass::InUseActiveTestServer
            | TmpClass::InUseOther => {}
        }
    }

    let (_, after_used, _) = read_tmpfs_stats();
    let freed_bytes = before_used
        .saturating_sub(after_used)
        .max(estimated_removed_bytes);
    Ok(CleanTmpResult {
        freed_bytes,
        removed_count,
        removed_labels,
    })
}

fn remove_stale_children(
    dir: &Path,
    uid: u32,
    root_dev: Option<u64>,
    min_age: Duration,
) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut removed = 0usize;
    let mut freed = 0_u64;
    for entry in entries.flatten() {
        let p: PathBuf = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink()
            || meta.uid() != uid
            || root_dev.is_some_and(|dev| meta.dev() != dev)
        {
            continue;
        }
        if meta.is_dir() {
            // Walk file-by-file so fresh artifacts written inside an old directory are never removed;
            // only unlink the directory itself if it becomes empty afterward.
            let (child_removed, child_freed) = remove_stale_children(&p, uid, root_dev, min_age);
            removed += child_removed;
            freed = freed.saturating_add(child_freed);
            if entry_older_than(&meta, min_age) {
                let _ = fs::remove_dir(&p);
            }
            continue;
        }
        if !meta.is_file() || !entry_older_than(&meta, min_age) {
            continue;
        }
        let blocks = meta.blocks().saturating_mul(512);
        let size = if blocks > 0 { blocks } else { meta.len() };
        if fs::remove_file(&p).is_ok() {
            removed += 1;
            freed = freed.saturating_add(size);
        }
    }
    (removed, freed)
}
