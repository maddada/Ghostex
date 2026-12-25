use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

#[cfg(not(unix))]
use super::read_zmx_existing_session_names;
use super::{ZmxEndpointError, ZmxEndpointResult, ZmxProcessIdentity};

/*
CDXC:Zmx 2026-09-01:
`listSessions`, `readPresentationSnapshot`, and the presentation subscribe
boundary all run the same zmx existence and process
snapshot probes, and desktop/web clients poll them roughly every two seconds.
Each probe spawns a shell that runs `zmx list` plus `ps -axo`, so a single poll
tick paid for several identical subprocess round trips and delayed every other
RPC behind them.

These two reads only feed presentation freshness, so a result that is at most
one poll interval old is exactly what the pollers already observe. Cache them
for two seconds, keyed by the requested inputs. The authoritative lifecycle
paths (`probe_zmx_session`, provider start/kill, the launchd readiness poll)
deliberately do not go through this module and keep spawning their own probe.
*/
const ZMX_PROBE_CACHE_TTL: Duration = Duration::from_millis(2_000);

/// CDXC:Zmx 2026-11-18 WHY:
/// On Windows every process-identity miss starts `wmx process-snapshot` (a `wmx.exe`, its conhost and an antivirus scan of the image). The loops that only show what runs (the subagent status pass, the Codex rollout follower, the hook-free fallback watch, the memory guard's size attribution) tick every 2 to 5 seconds on their own clocks, so the two-second snapshot was almost always stale when the next one asked: 27 snapshots a minute with six idle agents, and 35 to 60 `wmx.exe` a minute in all with about 40 (GitHub #666). Those loops read through `read_display_zmx_session_process_identities`, which accepts a snapshot up to this old, so one probe serves all of them. Liveness decisions (self-heal, the send heal and start-failure check, the identity repair the session list runs) keep the two-second snapshot, or probe directly, exactly as before: a longer TTL there would read a just-restarted agent as gone. A longer TTL for everyone was rejected for that reason.
const ZMX_PROBE_DISPLAY_TTL: Duration = Duration::from_millis(6_000);

#[cfg(not(unix))]
struct CachedExistingSessionNames {
    fetched_at: Instant,
    names: HashSet<String>,
}

#[cfg(not(unix))]
#[derive(Default)]
struct ListedSessionNamesCache {
    generation: u64,
    entry: Option<CachedExistingSessionNames>,
    /// CDXC:Zmx 2026-11-18 WHY:
    /// A session host that accepts wmx's ping but never answers makes `list --short` run to its 5 second timeout. Misses are serialized behind `LISTED_SESSION_NAMES_PROBE` and a failed list is remembered for the TTL, so readers queued behind a hung list fail at once instead of each starting their own 5 second list (the identity probe's 2026-09-27 failure memory, for names).
    failed_at: Option<Instant>,
}

/// Whether data read at `read_at` is fresh for a reader that asked at `asked_at`.
///
/// CDXC:Zmx 2026-11-18 WHY:
/// Freshness is judged against when the reader asked, not when it got the lock: a reader that queued behind a slow probe (2 to 5 seconds) accepts that probe's result, as it would have if it had arrived just after, instead of starting another probe of its own.
fn fresh_for(read_at: Instant, asked_at: Instant, max_age: Duration) -> bool {
    asked_at.saturating_duration_since(read_at) < max_age
}

/*
CDXC:Zmx 2026-09-11 WHY:
This cache used to be keyed by the exact requested name set. The fleet-status
pass asks for one session at a time (`current_process`), the sync passes ask
for every running candidate at once, and an open chat asks for its own session,
so none of them ever shared an entry and each caller spawned its own
`zmx list` + `ps -axo` shell: with 85 running sessions that was one snapshot
per session every five seconds and a large share of gxserver's idle CPU.

The cache now remembers every name asked for within the last minute and, on a
miss, probes for that whole set, so any lookup inside the TTL is served from
the one snapshot no matter how the caller sliced its names. The reply is still
filtered to the names the caller asked for.
*/
const ZMX_PROBE_RECENT_NAMES_WINDOW: Duration = Duration::from_secs(60);

struct CachedProcessIdentities {
    fetched_at: Instant,
    home_dir: PathBuf,
    /// The names the snapshot was probed for; a lookup is a hit only when every
    /// requested name is in here.
    names: HashSet<String>,
    identities: HashMap<String, ZmxProcessIdentity>,
}

#[derive(Default)]
struct ProcessIdentitiesCache {
    generation: u64,
    /// Every name requested recently, with the time it was last requested.
    recent_names: HashMap<String, Instant>,
    snapshot: Option<CachedProcessIdentities>,
    /// CDXC:Zmx 2026-09-27 WHY:
    /// A failed probe is remembered for the same TTL as a snapshot. Callers queued on the probe mutex used to each start their own probe after a failure; on Windows the process scan took over 5s and timed out every time, so they ran back to back, and because the presentation passes call this from gxserver's async request threads, every request (chat sends included) stalled for 10s or more at a time.
    failed_at: Option<Instant>,
    shutdown: Option<tokio::sync::broadcast::Receiver<()>>,
}

#[cfg(not(unix))]
static EXISTING_SESSION_NAMES_CACHE: OnceLock<Mutex<ListedSessionNamesCache>> = OnceLock::new();
#[cfg(not(unix))]
static LISTED_SESSION_NAMES_PROBE: Mutex<()> = Mutex::new(());
static PROCESS_IDENTITIES_CACHE: OnceLock<Mutex<ProcessIdentitiesCache>> = OnceLock::new();
static PROCESS_IDENTITIES_PROBE: Mutex<()> = Mutex::new(());

/// CDXC:ServerDaemon 2026-09-23 WHY:
/// Blocking identity readers can already be queued on the probe mutex when their async owners are aborted. Windows shutdown then ran three consecutive five-second process snapshots. Retain the daemon's shutdown receiver here so queued readers stop at the shared probe boundary instead of starting another subprocess.
pub(crate) fn set_zmx_process_identity_shutdown(shutdown: tokio::sync::broadcast::Receiver<()>) {
    let cache =
        PROCESS_IDENTITIES_CACHE.get_or_init(|| Mutex::new(ProcessIdentitiesCache::default()));
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.shutdown = Some(shutdown);
}

fn ensure_process_identity_probe_active(cache: &ProcessIdentitiesCache) -> ZmxEndpointResult<()> {
    if cache
        .shutdown
        .as_ref()
        .is_some_and(|shutdown| shutdown.is_closed() || !shutdown.is_empty())
    {
        return Err(ZmxEndpointError::DependencyUnavailable(
            "gxserver is shutting down.".to_string(),
        ));
    }
    Ok(())
}

/// The shutdown check of `ensure_process_identity_probe_active` for a reader that does not hold
/// the identity cache.
fn ensure_probes_active() -> ZmxEndpointResult<()> {
    match PROCESS_IDENTITIES_CACHE.get() {
        Some(cache) => ensure_process_identity_probe_active(
            &cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        ),
        None => Ok(()),
    }
}

pub(crate) fn invalidate_zmx_process_identity_cache() {
    // The shared output first: an identity reader that misses right after the identity cache is
    // cleared must not rebuild it from the output this call is dropping.
    #[cfg(windows)]
    {
        let mut shared = SHARED_PROCESS_SNAPSHOT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        shared.output = None;
        shared.generation = shared.generation.wrapping_add(1);
    }
    #[cfg(not(unix))]
    if let Some(cache) = EXISTING_SESSION_NAMES_CACHE.get() {
        let mut guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.entry = None;
        guard.failed_at = None;
        guard.generation = guard.generation.wrapping_add(1);
    }
    #[cfg(unix)]
    {
        let mut shared = SHARED_UNIX_SESSION_PIDS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        shared.snapshot = None;
        shared.failed_at = None;
        shared.generation = shared.generation.wrapping_add(1);
    }
    #[cfg(target_os = "linux")]
    crate::proc_snapshot_linux::invalidate();
    if let Some(cache) = PROCESS_IDENTITIES_CACHE.get() {
        if let Ok(mut cache) = cache.lock() {
            cache.snapshot = None;
            cache.failed_at = None;
            cache.generation = cache.generation.wrapping_add(1);
        }
    }
}

/// Presentation-freshness read of the live zmx session names, served from a
/// two-second cache. Never use this where authoritative provider state is
/// required; call `read_zmx_existing_session_names` directly instead.
pub fn read_cached_zmx_existing_session_names() -> Result<HashSet<String>, ZmxEndpointError> {
    #[cfg(windows)]
    {
        windows_live_session_names()
    }
    #[cfg(unix)]
    {
        unix_live_session_names()
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        read_listed_session_names()
    }
}

/// The live session names from `zmx list --short`, cached for the two-second TTL.
#[cfg(not(unix))]
fn read_listed_session_names() -> Result<HashSet<String>, ZmxEndpointError> {
    let asked_at = Instant::now();
    let cache = EXISTING_SESSION_NAMES_CACHE.get_or_init(Mutex::default);
    let cached = || {
        let guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard
            .entry
            .as_ref()
            .filter(|entry| fresh_for(entry.fetched_at, asked_at, ZMX_PROBE_CACHE_TTL))
        {
            return Some(Ok(entry.names.clone()));
        }
        if guard
            .failed_at
            .is_some_and(|failed_at| failed_at.elapsed() < ZMX_PROBE_CACHE_TTL)
        {
            return Some(Err(ZmxEndpointError::DependencyUnavailable(
                "The session list failed moments ago.".to_string(),
            )));
        }
        None
    };
    if let Some(result) = cached() {
        return result;
    }
    let _probe = LISTED_SESSION_NAMES_PROBE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_probes_active()?;
    if let Some(result) = cached() {
        return result;
    }
    let generation = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .generation;
    let listed = read_zmx_existing_session_names();
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.generation == generation {
        match &listed {
            Ok(names) => {
                guard.entry = Some(CachedExistingSessionNames {
                    fetched_at: Instant::now(),
                    names: names.clone(),
                });
                guard.failed_at = None;
            }
            Err(_) => guard.failed_at = Some(Instant::now()),
        }
    }
    listed
}

/// Presentation-freshness read of the live zmx process identities, served from
/// a two-second cache shared by every caller: a miss probes for the union of
/// all recently requested names, and the result is filtered to `session_names`.
pub fn read_cached_zmx_session_process_identities(
    session_names: &[String],
    home_dir: &Path,
) -> ZmxEndpointResult<HashMap<String, ZmxProcessIdentity>> {
    read_process_identities_within(session_names, home_dir, ZMX_PROBE_CACHE_TTL)
}

/// The same shared snapshot for loops that only display what runs, accepting it up to
/// `ZMX_PROBE_DISPLAY_TTL` old. Never use it to decide whether an agent or daemon is alive.
pub fn read_display_zmx_session_process_identities(
    session_names: &[String],
    home_dir: &Path,
) -> ZmxEndpointResult<HashMap<String, ZmxProcessIdentity>> {
    read_process_identities_within(session_names, home_dir, ZMX_PROBE_DISPLAY_TTL)
}

fn read_process_identities_within(
    session_names: &[String],
    home_dir: &Path,
    max_age: Duration,
) -> ZmxEndpointResult<HashMap<String, ZmxProcessIdentity>> {
    if session_names.is_empty() {
        return Ok(HashMap::new());
    }
    let asked_at = Instant::now();
    let cache =
        PROCESS_IDENTITIES_CACHE.get_or_init(|| Mutex::new(ProcessIdentitiesCache::default()));
    {
        let mut guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure_process_identity_probe_active(&guard)?;
        let now = Instant::now();
        for name in session_names {
            guard.recent_names.insert(name.clone(), now);
        }
        guard
            .recent_names
            .retain(|_, at| now.duration_since(*at) < ZMX_PROBE_RECENT_NAMES_WINDOW);
        if let Some(snapshot) =
            fresh_process_snapshot(&guard, session_names, home_dir, max_age, asked_at)
        {
            return Ok(select_identities(&snapshot.identities, session_names));
        }
        ensure_no_recent_probe_failure(&guard)?;
    }
    // CDXC:Zmx 2026-09-13 WHY:
    // Concurrent misses used to spawn identical process scans. Serialize only misses and recheck after waiting, while fresh readers keep using the short-held cache mutex.
    let _probe = PROCESS_IDENTITIES_PROBE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (probe_names, generation) = {
        let guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure_process_identity_probe_active(&guard)?;
        if let Some(snapshot) =
            fresh_process_snapshot(&guard, session_names, home_dir, max_age, asked_at)
        {
            return Ok(select_identities(&snapshot.identities, session_names));
        }
        ensure_no_recent_probe_failure(&guard)?;
        let mut names = guard.recent_names.keys().cloned().collect::<Vec<_>>();
        // A request can outlive the recent-name window while waiting for a probe.
        names.extend(session_names.iter().cloned());
        names.sort();
        names.dedup();
        (names, guard.generation)
    };
    #[cfg(windows)]
    let probed = shared_process_snapshot_within(max_age, asked_at).and_then(|output| {
        if !output.whole {
            return Err(super::provider::process_snapshot_unreadable());
        }
        Ok((
            super::provider::zmx_session_process_identities_from_probe(
                &output.stdout,
                &probe_names,
                home_dir,
            ),
            output.read_at,
        ))
    });
    #[cfg(unix)]
    let probed = shared_unix_session_pids_within(max_age, asked_at).map(|snapshot| {
        (
            super::session_tree::with_cached_process_tree(|| {
                super::provider::zmx_session_process_identities_from_root_pids(
                    &snapshot.pids,
                    &probe_names,
                    home_dir,
                )
            }),
            snapshot.read_at,
        )
    });
    #[cfg(all(not(unix), not(windows)))]
    let probed = super::read_zmx_session_process_identities(&probe_names, home_dir)
        .map(|identities| (identities, Instant::now()));
    let (identities, fetched_at) = match probed {
        Ok(probed) => probed,
        Err(error) => {
            // On Unix, `SHARED_UNIX_SESSION_PIDS` owns the failure retry window for list errors;
            // re-stamping that error onto `PROCESS_IDENTITIES_CACHE` would keep identity readers
            // failing even after the shared PID cache has expired and recovered.
            #[cfg(not(unix))]
            {
                let mut guard = cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if guard.generation == generation {
                    guard.failed_at = Some(Instant::now());
                }
            }
            return Err(error);
        }
    };
    let selected = select_identities(&identities, session_names);
    {
        let mut guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure_process_identity_probe_active(&guard)?;
        if guard.generation == generation {
            guard.failed_at = None;
            guard.snapshot = Some(CachedProcessIdentities {
                fetched_at,
                home_dir: home_dir.to_path_buf(),
                names: probe_names.into_iter().collect(),
                identities,
            });
        }
    }
    Ok(selected)
}

/// One `wmx process-snapshot` output with the moment its probe started, shared by every reader on Windows.
///
/// CDXC:Zmx 2026-11-18 WHY:
/// `wmx process-snapshot` starts with wmx's `client::list`, the same list `wmx list --short` prints, then prints every process row whichever sessions were asked for. gxserver started one for the identity readers and a separate `wmx list --short` for the live-name readers (self-heal every 3 seconds, the existence repair): about 47 `wmx.exe` a minute with six idle agents (GitHub #666). Both readers now take this one output: a name reader while it is under the two-second TTL, an identity reader under its own TTL, and a miss on either side probes once for both. The probe start is earlier than wmx's own list read, so every reader sees data at least as fresh as the separate two-second caches gave. The process walk costs wmx about 14 ms over `list --short` (74 ms against 60 ms with 690 processes); starting the process is the expensive part. The output lists every process on the computer (310 KB with 700), so it can pass gxserver's 1 MiB cap where `list --short` would not: the list comes first, so name readers still read an output cut there and identity readers refuse it as before. `invalidate_zmx_process_identity_cache` drops it too.
/// SEE-ALSO: .dependencies/wmx/src/process_snapshot.rs `print` (the list section must stay first and stay `client::list`).
#[cfg(windows)]
struct SharedProcessSnapshot {
    generation: u64,
    output: Option<ProcessSnapshotOutput>,
}

#[cfg(windows)]
#[derive(Clone)]
struct ProcessSnapshotOutput {
    stdout: std::sync::Arc<str>,
    /// When the probe started, before wmx read its session list.
    read_at: Instant,
    /// `false` when the output was cut at the stdout cap: its session list can still be read,
    /// its process rows cannot, so identity readers refuse it as they did before.
    whole: bool,
}

#[cfg(windows)]
static SHARED_PROCESS_SNAPSHOT: Mutex<SharedProcessSnapshot> = Mutex::new(SharedProcessSnapshot {
    generation: 0,
    output: None,
});

#[cfg(windows)]
fn shared_process_snapshot_if_within(
    max_age: Duration,
    asked_at: Instant,
) -> Option<ProcessSnapshotOutput> {
    SHARED_PROCESS_SNAPSHOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .output
        .clone()
        .filter(|output| fresh_for(output.read_at, asked_at, max_age))
}

/// The shared output if it is fresh for a reader that asked at `asked_at`, otherwise a new probe
/// stored for every reader. The caller holds `PROCESS_IDENTITIES_PROBE`, so concurrent misses
/// start one probe.
#[cfg(windows)]
fn shared_process_snapshot_within(
    max_age: Duration,
    asked_at: Instant,
) -> ZmxEndpointResult<ProcessSnapshotOutput> {
    if let Some(output) = shared_process_snapshot_if_within(max_age, asked_at) {
        return Ok(output);
    }
    let generation = SHARED_PROCESS_SNAPSHOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .generation;
    let read_at = Instant::now();
    let (stdout, whole) = super::provider::run_zmx_process_snapshot_probe()?;
    let output = ProcessSnapshotOutput {
        stdout: stdout.into(),
        read_at,
        whole,
    };
    let mut shared = SHARED_PROCESS_SNAPSHOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if shared.generation == generation {
        shared.output = Some(output.clone());
    }
    Ok(output)
}

/// The live session names on Windows, two seconds old at most.
///
/// CDXC:Zmx 2026-12-14 WHY:
/// Both `wmx list` and `wmx process-snapshot` now run in-process (`wmx_client::list_live_endpoints`
/// and `wmx_client::windows_process_snapshot`) with zero `wmx.exe` / `conhost.exe` subprocesses.
/// Reuse an already-fresh shared process snapshot when an identity reader just populated it, and
/// otherwise read `read_listed_session_names()` directly (~1 ms, no OS process-table walk needed
/// when callers only ask for live session names).
#[cfg(windows)]
fn windows_live_session_names() -> Result<HashSet<String>, ZmxEndpointError> {
    let asked_at = Instant::now();
    if let Some(names) = shared_process_snapshot_if_within(ZMX_PROBE_CACHE_TTL, asked_at)
        .and_then(|output| super::provider::process_snapshot_live_names(&output.stdout))
    {
        return Ok(names);
    }
    ensure_probes_active()?;
    read_listed_session_names()
}

/// One `ZMX_DIR` Unix socket scan (`name -> pid`) with the moment its probe started, shared by
/// every live-name and process-identity reader on Linux and macOS (GitHub #1600).
///
/// CDXC:Zmx 2026-12-15 WHY:
/// Mirroring Windows `SHARED_PROCESS_SNAPSHOT`, live-name readers
/// (`read_cached_zmx_existing_session_names`, 2 s TTL) and process-identity readers
/// (`read_cached_zmx_session_process_identities` / `read_display_zmx_session_process_identities`,
/// 2 s / 6 s TTL) previously kept separate caches and each spawned its own `zmx list`. Sharing
/// one `HashMap<String, i64>` probed in-process via `unix_client::list_live_sessions` halves
/// socket scans and eliminates every periodic `bash`/`zmx list` subprocess.
#[cfg(unix)]
struct SharedUnixSessionPids {
    generation: u64,
    snapshot: Option<CachedUnixSessionPids>,
    failed_at: Option<Instant>,
}

#[cfg(unix)]
#[derive(Clone)]
struct CachedUnixSessionPids {
    /// When the probe started, before scanning `ZMX_DIR`.
    read_at: Instant,
    /// `name -> pid` for every daemon that answered `Tag::Info` (or CLI fallback).
    pids: std::sync::Arc<HashMap<String, i64>>,
}

#[cfg(unix)]
static SHARED_UNIX_SESSION_PIDS: Mutex<SharedUnixSessionPids> = Mutex::new(SharedUnixSessionPids {
    generation: 0,
    snapshot: None,
    failed_at: None,
});

#[cfg(unix)]
static SHARED_UNIX_SESSION_PIDS_PROBE: Mutex<()> = Mutex::new(());

#[cfg(unix)]
fn shared_unix_session_pids_cached(
    max_age: Duration,
    asked_at: Instant,
) -> Option<ZmxEndpointResult<CachedUnixSessionPids>> {
    let guard = SHARED_UNIX_SESSION_PIDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(snapshot) = guard
        .snapshot
        .as_ref()
        .filter(|snapshot| fresh_for(snapshot.read_at, asked_at, max_age))
    {
        return Some(Ok(snapshot.clone()));
    }
    if guard
        .failed_at
        .is_some_and(|failed_at| failed_at.elapsed() < ZMX_PROBE_CACHE_TTL)
    {
        return Some(Err(ZmxEndpointError::DependencyUnavailable(
            "The session list failed moments ago.".to_string(),
        )));
    }
    None
}

#[cfg(unix)]
fn shared_unix_session_pids_within(
    max_age: Duration,
    asked_at: Instant,
) -> ZmxEndpointResult<CachedUnixSessionPids> {
    if let Some(result) = shared_unix_session_pids_cached(max_age, asked_at) {
        return result;
    }
    let _probe = SHARED_UNIX_SESSION_PIDS_PROBE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_probes_active()?;
    if let Some(result) = shared_unix_session_pids_cached(max_age, asked_at) {
        return result;
    }
    let generation = SHARED_UNIX_SESSION_PIDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .generation;
    let read_at = Instant::now();
    let probed = super::provider::read_unix_zmx_session_pids();
    let mut guard = SHARED_UNIX_SESSION_PIDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match probed {
        Ok(pids) => {
            let snapshot = CachedUnixSessionPids {
                read_at,
                pids: std::sync::Arc::new(pids),
            };
            if guard.generation == generation {
                guard.snapshot = Some(snapshot.clone());
                guard.failed_at = None;
            }
            Ok(snapshot)
        }
        Err(error) => {
            if guard.generation == generation {
                guard.failed_at = Some(Instant::now());
            }
            Err(error)
        }
    }
}

#[cfg(unix)]
fn unix_live_session_names() -> Result<HashSet<String>, ZmxEndpointError> {
    let snapshot = shared_unix_session_pids_within(ZMX_PROBE_CACHE_TTL, Instant::now())?;
    Ok(snapshot.pids.keys().cloned().collect())
}

fn ensure_no_recent_probe_failure(cache: &ProcessIdentitiesCache) -> ZmxEndpointResult<()> {
    if cache
        .failed_at
        .is_some_and(|failed_at| failed_at.elapsed() < ZMX_PROBE_CACHE_TTL)
    {
        return Err(ZmxEndpointError::DependencyUnavailable(
            "The session process snapshot failed moments ago.".to_string(),
        ));
    }
    Ok(())
}

fn fresh_process_snapshot<'a>(
    cache: &'a ProcessIdentitiesCache,
    session_names: &[String],
    home_dir: &Path,
    max_age: Duration,
    asked_at: Instant,
) -> Option<&'a CachedProcessIdentities> {
    cache.snapshot.as_ref().filter(|snapshot| {
        fresh_for(snapshot.fetched_at, asked_at, max_age)
            && snapshot.home_dir == home_dir
            && session_names
                .iter()
                .all(|name| snapshot.names.contains(name))
    })
}

fn select_identities(
    identities: &HashMap<String, ZmxProcessIdentity>,
    session_names: &[String],
) -> HashMap<String, ZmxProcessIdentity> {
    session_names
        .iter()
        .filter_map(|name| {
            identities
                .get(name)
                .map(|identity| (name.clone(), identity.clone()))
        })
        .collect()
}
