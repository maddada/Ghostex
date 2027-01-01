//! Shared short-TTL Linux `/proc` process-table snapshot and cached kernel constants.
//!
//! Multiple subsystems (`zmx::session_tree`, `memory_guard::processes_linux`,
//! `hookless_activity::attach`, `session_chat_fleet_process`) inspect Linux's `/proc` table on
//! independent 2–6s timers. Sharing one short-lived snapshot (with single-flight refresh)
//! collapses redundant `/proc` directory walks and `/proc/<pid>/stat` reads into a single pass,
//! and caching `/proc/stat` `btime` / `_SC_CLK_TCK` eliminates repeated `/proc/stat` parsing.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// How long a shared `/proc` process-table snapshot is reused across periodic callers.
const SNAPSHOT_TTL: Duration = Duration::from_millis(1_750);
/// How long `/proc/stat` `btime` is cached before refreshing (also refreshed immediately on any
/// wall-clock drift exceeding `BOOT_TIME_CLOCK_DRIFT_TOLERANCE`).
const BOOT_TIME_CACHE_TTL: Duration = Duration::from_secs(30);
/// Maximum tolerated difference between `SystemTime` and monotonic `Instant` elapsed time before
/// refreshing `btime` immediately (catches NTP steps, VM clock syncs, and suspend/resume).
const BOOT_TIME_CLOCK_DRIFT_TOLERANCE: Duration = Duration::from_secs(1);

/// Parsed fields from `/proc/<pid>/stat`.
#[derive(Clone, Debug)]
pub(crate) struct ProcStat {
    pub(crate) name: String,
    pub(crate) state: char,
    pub(crate) ppid: i64,
    pub(crate) group: i64,
    pub(crate) terminal_device: i64,
    pub(crate) foreground_group: i64,
    /// Process start time in clock ticks since boot (field 22). Optional so short synthetic test
    /// lines without field 22 still parse cleanly.
    pub(crate) start_ticks: Option<u64>,
}

/// One process entry from a `/proc` walk.
#[derive(Clone, Debug)]
pub(crate) struct ProcEntry {
    pub(crate) pid: u32,
    pub(crate) uid: Option<u32>,
    pub(crate) stat: ProcStat,
}

/// One point-in-time Linux `/proc` snapshot with a lazy per-PID `/proc/<pid>/cmdline` cache so
/// multiple subsystems inspecting the same process within `SNAPSHOT_TTL` read its cmdline once.
pub(crate) struct ProcSnapshot {
    entries: HashMap<u32, ProcEntry>,
    cmdlines: Mutex<HashMap<u32, Option<Arc<[u8]>>>>,
}

impl ProcSnapshot {
    pub(crate) fn entries(&self) -> &HashMap<u32, ProcEntry> {
        &self.entries
    }

    /// Raw NUL-delimited bytes from `/proc/<pid>/cmdline`, lazily read and memoized for this
    /// snapshot.
    pub(crate) fn cmdline_bytes(&self, pid: u32) -> Option<Arc<[u8]>> {
        if let Ok(cache) = self.cmdlines.lock() {
            if let Some(cached) = cache.get(&pid) {
                return cached.clone();
            }
        }
        let bytes: Option<Arc<[u8]>> = std::fs::read(format!("/proc/{pid}/cmdline"))
            .ok()
            .map(Arc::from);
        if let Ok(mut cache) = self.cmdlines.lock() {
            cache.insert(pid, bytes.clone());
        }
        bytes
    }

    /// argv joined by single spaces, returning `None` when the process has no cmdline (kernel
    /// thread or exited).
    pub(crate) fn command_line_joined(&self, pid: u32) -> Option<String> {
        let bytes = self.cmdline_bytes(pid)?;
        join_cmdline_bytes(&bytes, false)
    }

    /// argv joined by single spaces with control whitespace (`\n`, `\r`, `\t`) normalized to `' '`,
    /// matching `ps -o command`.
    pub(crate) fn command_line_sanitized(&self, pid: u32) -> Option<String> {
        let bytes = self.cmdline_bytes(pid)?;
        join_cmdline_bytes(&bytes, true)
    }
}

fn join_cmdline_bytes(bytes: &[u8], sanitize_whitespace: bool) -> Option<String> {
    let text = bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(String::from_utf8_lossy)
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        return None;
    }
    if sanitize_whitespace {
        Some(text.replace(['\n', '\r', '\t'], " "))
    } else {
        Some(text)
    }
}

struct CachedBootTime {
    btime: u64,
    cached_at_mono: Instant,
    cached_at_wall: SystemTime,
}

static BOOT_TIME_CACHE: Mutex<Option<CachedBootTime>> = Mutex::new(None);

fn boot_time_cache_valid(cached: &CachedBootTime, now_mono: Instant, now_wall: SystemTime) -> bool {
    let mono_elapsed = now_mono.saturating_duration_since(cached.cached_at_mono);
    if mono_elapsed >= BOOT_TIME_CACHE_TTL {
        return false;
    }
    let Some(expected_wall) = cached.cached_at_wall.checked_add(mono_elapsed) else {
        return false;
    };
    let drift = match now_wall.duration_since(expected_wall) {
        Ok(ahead) => ahead,
        Err(err) => err.duration(),
    };
    drift <= BOOT_TIME_CLOCK_DRIFT_TOLERANCE
}

/// Kernel boot time (`btime` in `/proc/stat`, seconds since UNIX epoch), cached briefly with
/// wall-clock drift detection because Linux adjusts `btime` whenever `CLOCK_REALTIME` steps
/// (NTP, VM sync, or suspend/resume). Never caches a transient read failure.
pub(crate) fn boot_time_secs() -> Option<u64> {
    let now_mono = Instant::now();
    let now_wall = SystemTime::now();
    let mut guard = BOOT_TIME_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(cached) = guard
        .as_ref()
        .filter(|cached| boot_time_cache_valid(cached, now_mono, now_wall))
    {
        return Some(cached.btime);
    }
    let read_mono = Instant::now();
    let read_wall = SystemTime::now();
    let Some(btime) = std::fs::read_to_string("/proc/stat").ok().and_then(|text| {
        text.lines().find_map(|line| {
            line.strip_prefix("btime ")
                .and_then(|value| value.trim().parse::<u64>().ok())
        })
    }) else {
        *guard = None;
        return None;
    };
    *guard = Some(CachedBootTime {
        btime,
        cached_at_mono: read_mono,
        cached_at_wall: read_wall,
    });
    Some(btime)
}

/// Kernel clock ticks per second (`_SC_CLK_TCK`), cached once for the process lifetime.
pub(crate) fn clock_ticks_per_sec() -> Option<u64> {
    static CLK_TCK: OnceLock<u64> = OnceLock::new();
    if let Some(&hz) = CLK_TCK.get() {
        return Some(hz);
    }
    let raw = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let hz = u64::try_from(raw).ok().filter(|hz| *hz > 0)?;
    let _ = CLK_TCK.set(hz);
    Some(hz)
}

/// This process's real UID, cached once for the process lifetime.
pub(crate) fn current_uid() -> u32 {
    static UID: OnceLock<u32> = OnceLock::new();
    *UID.get_or_init(|| unsafe { libc::getuid() })
}

/// Parses `/proc/<pid>/stat`: the command name in parentheses (which may hold spaces or
/// parentheses), then state(3), ppid(4), pgrp(5), session(6), tty_nr(7), tpgid(8), and
/// starttime(22).
pub(crate) fn parse_proc_stat(text: &str) -> Option<ProcStat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let name = text.get(open + 1..close)?.to_string();
    let mut fields = text.get(close + 1..)?.split_whitespace();
    let state = fields.next()?.chars().next()?;
    let ppid = fields.next()?.parse::<i64>().ok()?;
    let group = fields.next()?.parse::<i64>().ok()?;
    let _session = fields.next()?;
    let terminal_device = fields.next()?.parse::<i64>().ok()?;
    let foreground_group = fields.next()?.parse::<i64>().ok()?;
    // `fields` now points at field 9 (index 6 after `)`). Field 22 (index 19) is 13 steps ahead.
    let start_ticks = fields.nth(13).and_then(|value| value.parse::<u64>().ok());
    Some(ProcStat {
        name,
        state,
        ppid,
        group,
        terminal_device,
        foreground_group,
        start_ticks,
    })
}

/// Live direct read of `/proc/<pid>/stat` (bypasses snapshot cache; use for PID-reuse checks
/// immediately before sending signals).
pub(crate) fn read_proc_stat(pid: u32) -> Option<ProcStat> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_proc_stat(&text)
}

#[cfg(test)]
pub(crate) fn read_command_line_sanitized(pid: u32) -> Option<String> {
    let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    join_cmdline_bytes(&bytes, true)
}

struct CachedSnapshot {
    captured_at: Instant,
    snapshot: Arc<ProcSnapshot>,
}

static SNAPSHOT_CACHE: OnceLock<Mutex<Option<CachedSnapshot>>> = OnceLock::new();
static SNAPSHOT_REFRESH_LOCK: Mutex<()> = Mutex::new(());
static INVALIDATION_GEN: AtomicU64 = AtomicU64::new(0);

fn cache() -> &'static Mutex<Option<CachedSnapshot>> {
    SNAPSHOT_CACHE.get_or_init(|| Mutex::new(None))
}

fn fresh_enough(captured_at: Instant, asked_at: Instant) -> bool {
    asked_at.saturating_duration_since(captured_at) < SNAPSHOT_TTL
}

fn capture_and_publish() -> Option<Arc<ProcSnapshot>> {
    let generation = INVALIDATION_GEN.load(Ordering::Acquire);
    let captured_at = Instant::now();
    let snapshot = Arc::new(capture()?);
    let mut guard = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if INVALIDATION_GEN.load(Ordering::Acquire) == generation {
        *guard = Some(CachedSnapshot {
            captured_at,
            snapshot: Arc::clone(&snapshot),
        });
    }
    Some(snapshot)
}

fn capture() -> Option<ProcSnapshot> {
    let entries_iter = std::fs::read_dir("/proc").ok()?;
    let mut entries = HashMap::new();
    let mut stat_buf = String::with_capacity(512);
    let mut path_buf = String::with_capacity(32);
    for entry in entries_iter.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        path_buf.clear();
        let _ = write!(path_buf, "/proc/{pid}/stat");
        let Ok(mut file) = std::fs::File::open(&path_buf) else {
            continue;
        };
        let uid = file.metadata().ok().map(|meta| meta.uid());
        stat_buf.clear();
        if file.read_to_string(&mut stat_buf).is_err() {
            continue;
        }
        if let Some(stat) = parse_proc_stat(&stat_buf) {
            entries.insert(pid, ProcEntry { pid, uid, stat });
        }
    }
    Some(ProcSnapshot {
        entries,
        cmdlines: Mutex::new(HashMap::new()),
    })
}

/// Returns the shared Linux `/proc` process-table snapshot only if one is already cached within
/// `SNAPSHOT_TTL`, without triggering a fresh `/proc` walk when no other subsystem recently
/// scanned `/proc`.
pub(crate) fn snapshot_if_fresh() -> Option<Arc<ProcSnapshot>> {
    let asked_at = Instant::now();
    cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .filter(|cached| fresh_enough(cached.captured_at, asked_at))
        .map(|cached| Arc::clone(&cached.snapshot))
}

/// Returns the shared Linux `/proc` process-table snapshot if it is within `SNAPSHOT_TTL`, else
/// refreshes it under a single-flight mutex so concurrent callers reuse one scan.
pub(crate) fn snapshot_cached() -> Option<Arc<ProcSnapshot>> {
    let asked_at = Instant::now();
    if let Some(snapshot) = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .filter(|cached| fresh_enough(cached.captured_at, asked_at))
        .map(|cached| Arc::clone(&cached.snapshot))
    {
        return Some(snapshot);
    }

    let _refresh = SNAPSHOT_REFRESH_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(snapshot) = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .filter(|cached| fresh_enough(cached.captured_at, asked_at))
        .map(|cached| Arc::clone(&cached.snapshot))
    {
        return Some(snapshot);
    }

    capture_and_publish()
}

/// Captures a guaranteed-fresh `/proc` snapshot (for liveness/exit-wait loops that must observe a
/// just-exited process immediately) and updates the shared cache so concurrent periodic readers
/// can reuse it (unless `invalidate()` ran concurrently while `capture()` was in flight).
pub(crate) fn snapshot_fresh() -> Option<Arc<ProcSnapshot>> {
    let _refresh = SNAPSHOT_REFRESH_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    capture_and_publish()
}

/// Drops the shared `/proc` snapshot and bumps `INVALIDATION_GEN` under the cache lock so any
/// in-flight `capture()` cannot republish a pre-invalidation snapshot.
pub(crate) fn invalidate() {
    let mut guard = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    INVALIDATION_GEN.fetch_add(1, Ordering::AcqRel);
    *guard = None;
}
