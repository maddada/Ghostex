//! Notes, from a thread of its own, when gxserver stops answering: the async runtime no longer
//! runs a trivial task, its blocking pool no longer does, or a request has been running for minutes.
//! Each such moment is one line in `<logs>/stall.log`, written with plain file appends so a stuck
//! logger or lock can't stop it.
//!
//! CDXC:ServerDaemon 2026-11-09 WHY:
//! GitHub #520 follow-up: a Windows gxserver stopped answering on both its ports for 50 minutes and
//! logged nothing in between, until the installer killed it; nothing said what it was stuck on,
//! and a dump would show no names (builds carry no debug info). This watch records what was
//! running when it stuck, so the next hang names its request and how long the runtime was stalled.

use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

/// How often the watch looks.
const CHECK_EVERY: Duration = Duration::from_secs(15);
/// The runtime counts as stalled when its heartbeat is older than this.
const RUNTIME_STALLED_AFTER: Duration = Duration::from_secs(30);
/// The blocking pool counts as full when a trivial job has waited this long for one of its threads.
const POOL_FULL_AFTER: Duration = Duration::from_secs(20);
/// A request running longer than this is named in the next line.
const REQUEST_SLOW_AFTER: Duration = Duration::from_secs(60);
/// While the same trouble lasts, it is written again at most this often.
const REPEAT_EVERY: Duration = Duration::from_secs(300);
/// Past this size the file moves to `stall.log.1` (replacing the one before) and starts again, so a
/// hang that lasts days can't fill the disk and a later one is still written.
const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;

/*
CDXC:ServerDaemon 2026-11-09 DECISION:
The coordinator, for the user: `slowRequests` names only real trouble. These routes run past a minute
by design, so they never count as slow (each with the client limit or wait that says so):
- the owner at another device or prompt: `/api/pairComputer` and `/api/computerPairingStatus` (the
  other computer's approval, 190 s), `/api/removePairedDevice` and `/api/enableSshAccess` (a
  Windows administrator prompt, 300 s), `/api/callConnectorAgentTool` and `/api/callGhostexTool` (an
  approval card, up to 30 min);
- long polls: `/api/waitConnectorAgentTools` (4 min);
- installs and downloads: `/api/installTailcat` (900 s), `/api/installExtension` and
  `/api/uninstallExtension` (600 s), `/api/updates` (90 s);
- other services doing the work: `/api/agentbox`, `/api/cloudBoxes`, `/api/claudeCloud`,
  `/api/startCloudWork`, `/api/startWorkOnTicket`, `/api/sendFeedback`, `/api/feedbackComment`, `/api/draftFeedback`,
  `/api/startFeedbackAgent`, `/api/transcribeDictation`, `/api/setVoiceAgentKey`,
  `/api/agentAccounts`, and the connectors' sign-ins and catalog (Composio, Executor, connector CLIs);
- a call relayed to another computer (`/api/computers/<id>/relay/...`), which lasts as long as that
  computer's route.
Event streams and websockets end their request when the stream starts, and `/api/waitSecretRequest`
(25 s) and `/api/agentChatChannel` (20 s) stay well under a minute, so they need no entry.
*/
/// Routes, by prefix, that run past a minute by design (the note above).
const LONG_BY_DESIGN: &[&str] = &[
    "/api/pairComputer",
    "/api/computerPairingStatus",
    "/api/removePairedDevice",
    "/api/enableSshAccess",
    "/api/callConnectorAgentTool",
    "/api/callGhostexTool",
    "/api/waitConnectorAgentTools",
    "/api/installTailcat",
    "/api/installExtension",
    "/api/uninstallExtension",
    "/api/updates",
    "/api/agentbox",
    "/api/cloudBoxes",
    "/api/claudeCloud",
    "/api/startCloudWork",
    "/api/startWorkOnTicket",
    "/api/sendFeedback",
    "/api/feedbackComment",
    "/api/draftFeedback",
    "/api/startFeedbackAgent",
    "/api/sendPageToClaude",
    "/api/transcribeDictation",
    "/api/setVoiceAgentKey",
    "/api/setMediaGenKey",
    "/api/generateMedia",
    "/api/mediaRemote",
    "/api/agentAccounts",
    "/api/connectComposioApp",
    "/api/disconnectComposioApp",
    "/api/signInComposio",
    "/api/refreshComposio",
    "/api/signInConnectorCli",
    "/api/signInExecutorCli",
    "/api/signOutExecutorCli",
    "/api/addConnectorServer",
    "/api/signInConnectorServer",
    "/api/refreshConnectorServer",
    "/api/signInClaudeSlack",
    "/api/signOutClaudeSlack",
    "/api/computers/",
];

/// Whether a request to `route` may run past a minute without anything being wrong.
fn long_by_design(route: &str) -> bool {
    LONG_BY_DESIGN
        .iter()
        .any(|prefix| route.starts_with(prefix))
}

struct InFlight {
    route: String,
    started: Instant,
}

fn in_flight() -> &'static Mutex<BTreeMap<u64, InFlight>> {
    static IN_FLIGHT: OnceLock<Mutex<BTreeMap<u64, InFlight>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(Default::default)
}

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(0);
/// Milliseconds since `EPOCH` at the runtime's last heartbeat.
static HEARTBEAT_MS: AtomicU64 = AtomicU64::new(0);

/// When the watch gave the blocking pool a trivial job it has not run yet, in milliseconds since
/// `EPOCH`; 0 when none waits.
static POOL_JOB_WAITING_SINCE_MS: AtomicU64 = AtomicU64::new(0);

/// How long the blocking pool has had no thread free, once that is long enough to be trouble.
///
/// CDXC:ServerDaemon 2026-12-31 WHY:
/// With every pool thread held, chats could be neither read nor sent, yet the runtime's own heartbeat was fine and `ghostex server status` called the server healthy (GitHub #3570). The health answer never touches that pool, so it can say so.
pub(crate) fn blocking_pool_full_for() -> Option<Duration> {
    let since = POOL_JOB_WAITING_SINCE_MS.load(Ordering::Acquire);
    (since != 0)
        .then(|| Duration::from_millis(now_ms().saturating_sub(since)))
        .filter(|waited| *waited >= POOL_FULL_AFTER)
}

/// Gives the pool its next trivial job, unless the last one still waits.
fn try_blocking_pool(runtime: &tokio::runtime::Handle) {
    if POOL_JOB_WAITING_SINCE_MS.load(Ordering::Acquire) != 0 {
        return;
    }
    POOL_JOB_WAITING_SINCE_MS.store(now_ms().max(1), Ordering::Release);
    runtime.spawn_blocking(|| POOL_JOB_WAITING_SINCE_MS.store(0, Ordering::Release));
}

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    epoch().elapsed().as_millis() as u64
}

/// Held for the life of one HTTP request; dropping it (answered, or the connection gone) ends it.
pub(crate) struct RequestGuard(u64);

impl Drop for RequestGuard {
    fn drop(&mut self) {
        if let Ok(mut requests) = in_flight().lock() {
            requests.remove(&self.0);
        }
    }
}

/// Notes a request to `path` (the URL path only: API routes, never a query or a body).
pub(crate) fn request_started(path: &str) -> RequestGuard {
    let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    let route: String = path.chars().take(120).collect();
    if let Ok(mut requests) = in_flight().lock() {
        requests.insert(
            id,
            InFlight {
                route,
                started: Instant::now(),
            },
        );
    }
    RequestGuard(id)
}

/// Starts the watch: a runtime task that beats every few seconds, and a thread that checks it.
pub(crate) fn start(logs_dir: PathBuf) {
    let _ = epoch();
    HEARTBEAT_MS.store(now_ms(), Ordering::Relaxed);
    tokio::spawn(async {
        loop {
            HEARTBEAT_MS.store(now_ms(), Ordering::Relaxed);
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    let runtime = tokio::runtime::Handle::current();
    let _ = thread::Builder::new()
        .name("gxserver-stall-watch".into())
        .spawn(move || watch(logs_dir.join("stall.log"), &runtime));
}

fn watch(log: PathBuf, runtime: &tokio::runtime::Handle) {
    let mut last_written: Option<(String, Instant)> = None;
    loop {
        try_blocking_pool(runtime);
        thread::sleep(CHECK_EVERY);
        let pool_full_ms = blocking_pool_full_for().map(|waited| waited.as_millis() as u64);
        let stalled_ms = now_ms().saturating_sub(HEARTBEAT_MS.load(Ordering::Relaxed));
        let runtime_stalled = stalled_ms >= RUNTIME_STALLED_AFTER.as_millis() as u64;
        let slow: Vec<(String, u64)> = match in_flight().try_lock() {
            Ok(requests) => requests
                .values()
                .filter(|request| request.started.elapsed() >= REQUEST_SLOW_AFTER)
                .filter(|request| !long_by_design(&request.route))
                .map(|request| (request.route.clone(), request.started.elapsed().as_secs()))
                .collect(),
            // The registry itself is held: say so rather than wait on it.
            Err(_) => vec![("(request list locked)".to_string(), 0)],
        };
        if !runtime_stalled && pool_full_ms.is_none() && slow.is_empty() {
            last_written = None;
            continue;
        }
        let mut routes: Vec<String> = slow
            .iter()
            .map(|(route, seconds)| format!("{route} {seconds}s"))
            .collect();
        routes.sort();
        let key = format!(
            "{runtime_stalled}|{}|{}",
            pool_full_ms.is_some(),
            slow.iter()
                .map(|(route, _)| route.as_str())
                .collect::<Vec<_>>()
                .join(",")
        );
        if last_written
            .as_ref()
            .is_some_and(|(written, at)| *written == key && at.elapsed() < REPEAT_EVERY)
        {
            continue;
        }
        let line = serde_json::json!({
            "ts": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "event": "gxserver.stall",
            "runtimeStalled": runtime_stalled,
            "runtimeHeartbeatAgeMs": stalled_ms,
            "blockingPoolFullMs": pool_full_ms,
            "slowRequests": routes,
        });
        if append(&log, &line.to_string()) {
            last_written = Some((key, Instant::now()));
        }
    }
}

fn append(log: &PathBuf, line: &str) -> bool {
    if std::fs::metadata(log).is_ok_and(|metadata| metadata.len() >= MAX_LOG_BYTES) {
        let _ = std::fs::rename(log, log.with_extension("log.1"));
    }
    if let Some(folder) = log.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .and_then(|mut file| writeln!(file, "{line}"))
        .is_ok()
}
