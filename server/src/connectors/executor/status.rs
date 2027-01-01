//! What Settings, the CLI and agents know about the Executor CLI: whether it is installed (and
//! Executor 2), its sign-in from `executor whoami` and the apps it reaches, read in the background
//! and kept for a minute; the Install job; and the change listener that tells clients.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::managed_tools::jobs;
use crate::managed_tools::probe_cache::{backoff_pause, INITIAL_RETRY_PAUSE, MAX_RETRY_PAUSE};
use crate::paths::GxserverPaths;
use crate::workspaces::DEFAULT_WORKSPACE_ID;

use super::cli::{self, App, Found, Whoami};

/// How long a read of the CLI is reused before the next read refreshes it in the background.
const FRESH_FOR: Duration = Duration::from_secs(60);
/// How long the first read of this gxserver waits for the CLI before answering anyway.
const FIRST_READ_WAIT: Duration = Duration::from_secs(8);
/// Automatic background retries after a transient CLI failure (2s, 4s, 8s, 16s, 32s, then 60s
/// up to ~11 minutes). After this cap, background timers stop and the next use still retries once
/// the pause passes.
const MAX_AUTO_RETRIES: u32 = 15;
/// The install job's key among Ghostex's tool installs.
pub(super) const INSTALL_JOB: &str = "executor-cli";

/// One read of the CLI.
#[derive(Clone, Default)]
pub(super) struct Snapshot {
    pub(super) found: Option<Found>,
    /// `Ok(None)`: not signed in.
    pub(super) whoami: Option<Result<Option<Whoami>, String>>,
    pub(super) apps: Option<Result<Vec<App>, String>>,
    /// The user picked This computer: a Local Executor, reached without a host or sign-in
    /// (local.rs).
    pub(super) local: bool,
    /// `executor.json` on disk was unreadable; not a transient CLI probe failure.
    choice_unreadable: bool,
}

impl Snapshot {
    pub(super) fn signed_in(&self) -> Option<&Whoami> {
        self.whoami.as_ref()?.as_ref().ok()?.as_ref()
    }

    /// Agents get Executor's tools: an Executor 2 CLI, signed in, with approvals in model mode
    /// (Ghostex answers each pause with its card, which only model mode hands to the client), with
    /// the host to name; or, when the user picked This computer, the CLI with no host named
    /// (CDXC:Connectors 2026-12-13 in local.rs). A pin never consults hosted sign-in.
    pub(super) fn usable(&self) -> Option<(&Found, Option<&str>)> {
        let found = self.found.as_ref().filter(|found| found.usable())?;
        if self.local {
            return matches!(self.apps, Some(Ok(_))).then_some((found, None));
        }
        if let Some(whoami) = self.signed_in().filter(|whoami| whoami.mode == "model") {
            return Some((found, Some(whoami.host.as_str())));
        }
        None
    }

    /// An app's slug and name, by its id.
    pub(super) fn app(&self, id: &str) -> Option<&App> {
        self.apps
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|app| app.id == id)
    }

    pub(super) fn app_by_slug(&self, slug: &str) -> Option<&App> {
        self.apps
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|app| app.slug == slug)
    }

    /// When a failed or timed-out CLI check in this snapshot should next retry (`None` when the
    /// CLI answered cleanly or is not installed).
    fn retry_at(&self, now: Instant, next_attempt: u32) -> Option<Instant> {
        if let Some(at) = self.found.as_ref().and_then(|found| found.retry_at) {
            return Some(at);
        }
        let transient_error = (!self.choice_unreadable && matches!(self.whoami, Some(Err(_))))
            || matches!(self.apps, Some(Err(_)));
        transient_error
            .then(|| now + backoff_pause(next_attempt, INITIAL_RETRY_PAUSE, MAX_RETRY_PAUSE))
    }
}

struct Cache {
    snapshot: Option<Snapshot>,
    read_at: Option<Instant>,
    retry_at: Option<Instant>,
    retry_attempts: u32,
    retry_scheduled_generation: Option<u64>,
    reading: bool,
    generation: u64,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    snapshot: None,
    read_at: None,
    retry_at: None,
    retry_attempts: 0,
    retry_scheduled_generation: None,
    reading: false,
    generation: 0,
});
static RETRY_WAKE: Condvar = Condvar::new();
/// The first read ended.
static SNAPSHOT_READ: Condvar = Condvar::new();

fn cache() -> std::sync::MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

type ChangeListener = Arc<dyn Fn(&str) + Send + Sync>;
static CHANGE_LISTENER: Mutex<Option<ChangeListener>> = Mutex::new(None);

/// Called when the CLI's state changed (installed, signed in or out), so clients read it again.
pub(crate) fn set_changed_listener(listener: ChangeListener) {
    *CHANGE_LISTENER
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(listener);
}

/// The Executor CLI belongs to the computer, not a workspace; clients read every workspace again
/// on any change, so the default workspace names it.
pub(super) fn notify_changed() {
    let listener = CHANGE_LISTENER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(listener) = listener {
        listener(DEFAULT_WORKSPACE_ID);
    }
}

fn read() -> Snapshot {
    let found = cli::find();
    let usable = found.as_ref().filter(|found| found.usable());
    use super::local::Choice;
    let choice = super::local::choice();
    let whoami = match choice {
        Choice::Pinned => None,
        Choice::Unreadable => Some(Err(
            "Cannot read the Executor choice. Check it on this computer.".to_string(),
        )),
        _ => usable.map(|found| cli::whoami(&found.executable)),
    };
    let local =
        choice == Choice::Pinned || (choice == Choice::Legacy && matches!(whoami, Some(Ok(None))));
    let apps = match (usable, whoami.as_ref()) {
        (Some(found), _) if local => Some(cli::apps(&found.executable, None)),
        (Some(found), Some(Ok(Some(whoami)))) => {
            Some(cli::apps(&found.executable, Some(&whoami.host)))
        }
        _ => None,
    };
    Snapshot {
        found,
        whoami,
        apps,
        local,
        choice_unreadable: choice == Choice::Unreadable,
    }
}

/// Schedules one background retry after a transient CLI failure so connectors come back by
/// themselves without a restart or manual refresh.
fn schedule_retry_at(generation: u64, at: Instant) {
    let spawned = std::thread::Builder::new()
        .name("executor-status-retry".into())
        .spawn(move || {
            let mut cache = cache();
            loop {
                if cache.generation != generation {
                    if cache.retry_scheduled_generation == Some(generation) {
                        cache.retry_scheduled_generation = None;
                    }
                    return;
                }
                let Some(wait) = at.checked_duration_since(Instant::now()) else {
                    break;
                };
                if wait.is_zero() {
                    break;
                }
                let (guard, _) = RETRY_WAKE
                    .wait_timeout(cache, wait)
                    .unwrap_or_else(PoisonError::into_inner);
                cache = guard;
            }
            if cache.retry_scheduled_generation == Some(generation) {
                cache.retry_scheduled_generation = None;
            }
            let should_refresh = cache.generation == generation
                && !cache.reading
                && cache.retry_at.is_some_and(|due| Instant::now() >= due);
            drop(cache);
            if should_refresh {
                let _ = refresh_in_background(true);
            }
        });
    if spawned.is_err() {
        let mut cache = cache();
        if cache.retry_scheduled_generation == Some(generation) {
            cache.retry_scheduled_generation = None;
        }
    }
}

/// Cancels any sleeping background retry thread on shutdown.
pub(crate) fn stop_retries() {
    let mut cache = cache();
    cache.generation = cache.generation.wrapping_add(1);
    cache.retry_at = None;
    cache.retry_attempts = 0;
    cache.retry_scheduled_generation = None;
    RETRY_WAKE.notify_all();
}

/// Reads the CLI on a background thread; `notify` tells clients when it finishes.
fn refresh_in_background(notify: bool) -> std::sync::mpsc::Receiver<()> {
    let (done, finished) = std::sync::mpsc::channel();
    let generation = {
        let mut cache = cache();
        if cache.reading {
            return finished;
        }
        cache.reading = true;
        cache.generation
    };
    std::thread::spawn(move || {
        let snapshot = read();
        let (changed, schedule_retry) = {
            let mut cache = cache();
            if cache.generation != generation {
                return;
            }
            let now = Instant::now();
            let next_attempt = cache.retry_attempts.saturating_add(1);
            let retry_at = snapshot.retry_at(now, next_attempt);
            let changed = cache.snapshot.as_ref().map(describe) != Some(describe(&snapshot));
            cache.snapshot = Some(snapshot);
            SNAPSHOT_READ.notify_all();
            cache.read_at = Some(now);
            cache.reading = false;
            let schedule_retry = if let Some(at) = retry_at {
                cache.retry_attempts = next_attempt;
                cache.retry_at = Some(at);
                if next_attempt <= MAX_AUTO_RETRIES
                    && cache.retry_scheduled_generation != Some(generation)
                {
                    cache.retry_scheduled_generation = Some(generation);
                    Some((generation, at))
                } else {
                    None
                }
            } else {
                cache.retry_attempts = 0;
                cache.retry_at = None;
                None
            };
            (changed, schedule_retry)
        };
        let _ = done.send(());
        if notify && changed {
            notify_changed();
        }
        if let Some((generation, at)) = schedule_retry {
            schedule_retry_at(generation, at);
        }
    });
    finished
}

/// Reads the CLI again now (after a sign-in, sign-out or install) and tells clients.
pub(super) fn refresh_now() {
    cli::forget_failed_versions();
    // Discard in-flight results for the old target before exposing the new choice.
    {
        let mut cache = cache();
        cache.generation = cache.generation.wrapping_add(1);
        cache.snapshot = None;
        cache.read_at = None;
        cache.retry_at = None;
        cache.retry_attempts = 0;
        cache.retry_scheduled_generation = None;
        cache.reading = false;
        RETRY_WAKE.notify_all();
    }
    let finished = refresh_in_background(false);
    let _ = finished.recv_timeout(Duration::from_secs(60));
    notify_changed();
}

/// The last read, refreshed in the background once it is a minute old (or after a failed probe's
/// retry pause). This gxserver's first read waits for the CLI up to a few seconds.
pub(super) fn snapshot() -> Snapshot {
    let (snapshot, stale) = {
        let cache = cache();
        let stale = match (cache.read_at, cache.retry_at) {
            (_, Some(retry_at)) => Instant::now() >= retry_at,
            (Some(read_at), None) => read_at.elapsed() >= FRESH_FOR,
            (None, None) => true,
        };
        (cache.snapshot.clone(), stale)
    };
    match snapshot {
        Some(snapshot) => {
            if stale {
                refresh_in_background(true);
            }
            snapshot
        }
        None => {
            // Another caller may have started the read: its receiver ends at once, so wait for the
            // snapshot itself. Agents got an empty tool list after a server start otherwise.
            let _ = refresh_in_background(true);
            let (cache, _) = SNAPSHOT_READ
                .wait_timeout_while(cache(), FIRST_READ_WAIT, |cache| cache.snapshot.is_none())
                .unwrap_or_else(PoisonError::into_inner);
            cache.snapshot.clone().unwrap_or_default()
        }
    }
}

/// The Executor status as Settings shows it.
fn describe(snapshot: &Snapshot) -> Value {
    let found = snapshot.found.as_ref();
    let usable_cli = found.filter(|found| found.usable());
    let problem = match found {
        Some(found) if !found.usable() => Some(match &found.version {
            Some(version) => format!(
                "This is Executor {version}. Ghostex needs Executor 2: install it again with Install."
            ),
            None => "The Executor CLI on this computer didn't report its version.".to_string(),
        }),
        _ => None,
    };
    let whoami = snapshot.signed_in();
    let error = match (&snapshot.whoami, whoami) {
        (Some(Err(error)), _) => Some(error.clone()),
        (_, Some(whoami)) if whoami.mode != "model" => Some(format!(
            "Hosted approvals use {} mode. Ghostex needs Model for hosted apps. For local apps ask for --local on the connectors computer. Keep your hosted sign-in.",
            whoami.mode
        )),
        _ => None,
    };
    let apps: Vec<Value> = match &snapshot.apps {
        Some(Ok(apps)) => apps
            .iter()
            .map(|app| json!({ "slug": app.slug, "name": app.name }))
            .collect(),
        _ => Vec::new(),
    };
    let local = snapshot.local;
    json!({
        "installed": usable_cli.is_some(),
        "local": local,
        "localChosen": snapshot.local,
        "version": found.and_then(|found| found.version.clone()),
        "problem": problem,
        "signedIn": whoami.is_some(),
        "host": if local {Some(super::local::LOCAL_DASHBOARD.to_string())} else {whoami.map(|whoami| whoami.host.clone())},
        "hostLabel": match whoami {
            Some(whoami) => Some(whoami.host_label()),
            None if local => Some("this computer".to_string()),
            None => None,
        },
        "organization": whoami.and_then(|whoami| whoami.organization.clone()),
        "access": whoami.map(|whoami| whoami.access.clone()),
        "mode": whoami.map(|whoami| whoami.mode.clone()),
        "usable": snapshot.usable().is_some(),
        "error": error,
        "apps": apps,
        "appsError": match &snapshot.apps {
            Some(Err(error)) => Some(error.clone()),
            _ => None,
        },
        "manageUrl": match whoami {
            Some(whoami) => Some(whoami.manage_url()),
            // A browser on the reviewing Mac would open its own localhost.
            None => None,
        },
    })
}

/// `executor` in `/api/readConnectors`: the computer's Executor CLI, its sign-in, apps, an
/// Install or sign-in under way, and the old built-in Executor's apps until they are cleaned up.
pub(crate) fn status(paths: &GxserverPaths) -> Value {
    let mut value = describe(&snapshot());
    value["install"] = jobs::get(INSTALL_JOB)
        .map(|job| job.view())
        .unwrap_or(Value::Null);
    value["signingIn"] = json!(super::signin::signing_in());
    value["oldApps"] = super::legacy::status(paths);
    value
}

/// Runs Executor's official installer as one of Ghostex's tool installs: `install.sh` on macOS
/// and Linux, `install.ps1` on Windows, which put Executor 2 in the user's own folders.
///
/// CDXC:Connectors 2026-11-27 DECISION:
/// User (Executor CLI page, PLACEHOLDER-3): use the user's own `executor`, never a copy Ghostex pins or downloads itself; Install runs Executor's own installer, and Executor updates itself with `executor upgrade`. The command it runs is shown first in the job's log.
pub(crate) fn install() -> Result<Value, String> {
    let Ok(job_id) = jobs::begin(INSTALL_JOB, "install") else {
        return Ok(json!({ "started": false }));
    };
    std::thread::spawn(|| {
        let _turn = jobs::INSTALL_LOCK.blocking_lock();
        jobs::set_status(INSTALL_JOB, "running");
        let log = jobs::log_for(INSTALL_JOB);
        let (program, args): (&str, Vec<&str>) = if cfg!(windows) {
            (
                "powershell",
                vec![
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    "irm https://executor.sh/docs/install.ps1 | iex",
                ],
            )
        } else {
            (
                "sh",
                vec!["-c", "curl -fsSL https://executor.sh/docs/install.sh | sh"],
            )
        };
        log.line(&format!(
            "Running: {}",
            args.last().copied().unwrap_or_default()
        ));
        let result = crate::managed_tools::run::run(
            program,
            &args,
            &[],
            &[],
            &log,
            Duration::from_secs(10 * 60),
        );
        jobs::finish(INSTALL_JOB, &result);
        crate::platform::live_path::clear_cache();
        refresh_now();
    });
    notify_changed();
    Ok(json!({ "started": true, "jobId": job_id }))
}
