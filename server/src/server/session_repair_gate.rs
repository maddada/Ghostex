//! When a read runs the three session repair passes, per session.
//!
//! CDXC:StateSync 2026-11-10 WHY:
//! The passes (sidecar state, zmx provider existence, live process identity) copy what agents and
//! zmx report outside gxserver into the session rows. They used to run on every listSessions, and
//! the snapshot ran them at most every 5 seconds behind one shared gate (CDXC:StateSync
//! 2026-09-18). A review found that a shared gate lets a narrow read use up the window for every
//! other session: the CLI's session lookup snapshots 1 to 3 rows, and the remote coordinator
//! runtime lists one project every 3 seconds, so under steady CLI traffic a session could list
//! later than 5 seconds. Each session now keeps its own time: a read repairs only those of its
//! rows whose last repair is 5 seconds old or more, and stamps only them. So every listed row is
//! at most 5 seconds behind what agents and zmx last reported, whichever read lists it, and a
//! read that repairs a few rows leaves every other session's window alone. Writes gxserver makes
//! itself are in the rows already and never wait for this.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::*;

const REPAIR_EVERY: Duration = Duration::from_secs(5);

/// How often a read of named sessions repairs all the others too.
const REPAIR_ALL_EVERY: Duration = Duration::from_secs(30);

type RepairedByDb = HashMap<String, HashMap<String, HashMap<String, Instant>>>;

fn repaired_at() -> &'static Mutex<RepairedByDb> {
    static REPAIRED: OnceLock<Mutex<RepairedByDb>> = OnceLock::new();
    REPAIRED.get_or_init(Default::default)
}

/// Maps `state.paths.state_db_file` to SQLite's resolved `db.path()` when they differ (e.g.
/// symlinked temp dirs like `/var` -> `/private/var` on macOS), so `all_session_keys_fresh` can
/// match `repaired_at()` on the async worker without calling blocking `fs::canonicalize`.
fn repaired_db_aliases() -> &'static Mutex<HashMap<PathBuf, String>> {
    static ALIASES: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    ALIASES.get_or_init(Default::default)
}

#[derive(Clone, Copy)]
struct FullRepairStamp {
    earliest: Instant,
    /// When set, the full presentation session set of `db` was read and repaired at this
    /// `(sessions_write_generation, presentationRevision)` with no concurrent session writers,
    /// guaranteeing no newly inserted session can be missing from `repaired_at()` while both match.
    clean_snapshot: Option<(u64, i64)>,
}

fn full_repaired_at() -> &'static Mutex<HashMap<String, FullRepairStamp>> {
    static FULL_REPAIRED: OnceLock<Mutex<HashMap<String, FullRepairStamp>>> = OnceLock::new();
    FULL_REPAIRED.get_or_init(Default::default)
}

/// Whether every presentation session of `db` is still within `REPAIR_EVERY` of its actual last
/// repair stamp (stored as the earliest per-session stamp seen during the last full repair pass).
pub(crate) fn has_fresh_full_repair(db: &rusqlite::Connection) -> bool {
    let Some(path) = db.path().filter(|path| !path.is_empty()) else {
        return false;
    };
    full_repaired_at()
        .lock()
        .ok()
        .and_then(|map| map.get(path).copied())
        .is_some_and(|stamp| stamp.earliest.elapsed() < REPAIR_EVERY)
}

/// Whether a full repair pass already covered every presentation session of `db` within
/// `REPAIR_EVERY` at `revision` and no session row has been written since. Used by the
/// `unlessRevision` fast path so a newly inserted session can never skip its first repair pass.
pub(crate) fn has_fresh_full_repair_at_revision(db: &rusqlite::Connection, revision: i64) -> bool {
    let Some(path) = db.path().filter(|path| !path.is_empty()) else {
        return false;
    };
    if !db.is_autocommit() || crate::domain::sessions_active_writers() != 0 {
        return false;
    }
    let current_gen = crate::domain::sessions_write_generation();
    full_repaired_at()
        .lock()
        .ok()
        .and_then(|map| map.get(path).copied())
        .is_some_and(|stamp| {
            stamp.earliest.elapsed() < REPAIR_EVERY
                && stamp.clean_snapshot == Some((current_gen, revision))
        })
}

/// Whether every requested `(projectId, sessionId)` for `state_db_file` currently has a fresh
/// per-session repair stamp (`< REPAIR_EVERY`).
pub(crate) fn all_session_keys_fresh(state_db_file: &Path, keys: &[(String, String)]) -> bool {
    if keys.is_empty() {
        return true;
    }
    let aliased = repaired_db_aliases()
        .lock()
        .ok()
        .and_then(|aliases| aliases.get(state_db_file).cloned());
    let Some(db_path) = aliased.as_deref().or_else(|| state_db_file.to_str()) else {
        return false;
    };
    if db_path.is_empty() {
        return false;
    }
    let Ok(repaired) = repaired_at().lock() else {
        return false;
    };
    let Some(by_project) = repaired.get(db_path) else {
        return false;
    };
    let now = Instant::now();
    keys.iter().all(|(project_id, session_id)| {
        by_project
            .get(project_id)
            .and_then(|by_session| by_session.get(session_id))
            .is_some_and(|at| now.duration_since(*at) < REPAIR_EVERY)
    })
}

/// Whether every session row present in `snapshot["sessions"]` for `db` currently has a fresh
/// per-session repair stamp (`< REPAIR_EVERY`). Prevents a `has_fresh_full_repair` marker from an
/// earlier session inventory from validating a WS-cached snapshot that contains a newly included
/// (unrepaired) session.
pub(crate) fn all_snapshot_sessions_fresh(db: &rusqlite::Connection, snapshot: &Value) -> bool {
    snapshot
        .get("sessions")
        .and_then(Value::as_array)
        .is_some_and(|sessions| all_rows_fresh(db, sessions))
}

/// Whether every one of these session rows of `db` was repaired within `REPAIR_EVERY`.
pub(crate) fn all_rows_fresh(db: &rusqlite::Connection, sessions: &[Value]) -> bool {
    let Some(db_path) = db.path().filter(|path| !path.is_empty()) else {
        return false;
    };
    if sessions.is_empty() {
        return true;
    }
    let Ok(repaired) = repaired_at().lock() else {
        return false;
    };
    let Some(by_project) = repaired.get(db_path) else {
        return false;
    };
    let now = Instant::now();
    sessions.iter().all(|session| {
        let (Some(project_id), Some(session_id)) = (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) else {
            return false;
        };
        by_project
            .get(project_id)
            .and_then(|by_session| by_session.get(session_id))
            .is_some_and(|at| now.duration_since(*at) < REPAIR_EVERY)
    })
}

/// Records the earliest actual per-session repair timestamp across all presentation sessions of
/// `db`, so a gated pass that skipped already-fresh sessions never extends their 5-second repair
/// deadline.
fn note_full_repair(
    db: &rusqlite::Connection,
    earliest_repaired_at: Option<Instant>,
    clean_snapshot: Option<(u64, i64)>,
) {
    let Some(path) = db.path().filter(|path| !path.is_empty()) else {
        return;
    };
    if let Ok(mut map) = full_repaired_at().lock() {
        let now = Instant::now();
        map.retain(|_, stamp| now.duration_since(stamp.earliest) < REPAIR_EVERY * 4);
        match earliest_repaired_at {
            Some(earliest) => {
                map.insert(
                    path.to_string(),
                    FullRepairStamp {
                        earliest,
                        clean_snapshot,
                    },
                );
            }
            None => {
                map.remove(path);
            }
        }
    }
}

/// The positions in `sessions` of the rows whose repair is due (each stamped `now`), plus the
/// earliest actual repair timestamp across every valid session in `sessions`.
fn take_due(
    state: &AppState,
    db: &rusqlite::Connection,
    sessions: &[Value],
) -> (Vec<usize>, Option<Instant>) {
    let Some(db_path) = db.path().filter(|path| !path.is_empty()) else {
        return ((0..sessions.len()).collect(), None);
    };
    let Ok(mut repaired) = repaired_at().lock() else {
        return ((0..sessions.len()).collect(), None);
    };
    let now = Instant::now();
    // A stamp older than the window means "due" either way, so dropping it changes nothing.
    repaired.retain(|_, by_project| {
        by_project.retain(|_, by_session| {
            by_session.retain(|_, at| now.duration_since(*at) < REPAIR_EVERY);
            !by_session.is_empty()
        });
        !by_project.is_empty()
    });
    let by_project = repaired.entry(db_path.to_string()).or_default();
    let mut due = Vec::new();
    let mut earliest: Option<Instant> = None;
    for (index, session) in sessions.iter().enumerate() {
        let text = |key: &str| session.get(key).and_then(Value::as_str);
        let Some(project_id) = text("projectId") else {
            continue;
        };
        let Some(session_id) = text("sessionId") else {
            continue;
        };
        let stamp = if let Some(existing) = by_project
            .get(project_id)
            .and_then(|by_session| by_session.get(session_id))
            .copied()
        {
            existing
        } else {
            by_project
                .entry(project_id.to_string())
                .or_default()
                .insert(session_id.to_string(), now);
            due.push(index);
            now
        };
        earliest = Some(match earliest {
            Some(current) => current.min(stamp),
            None => stamp,
        });
    }
    if state.paths.state_db_file.to_str() != Some(db_path) {
        if let Ok(mut aliases) = repaired_db_aliases().lock() {
            aliases.retain(|_, target| repaired.contains_key(target));
            aliases.insert(state.paths.state_db_file.clone(), db_path.to_string());
        }
    }
    (due, Some(earliest.unwrap_or(now)))
}

fn run_due_repair_passes_inner(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    sessions: &[Value],
    reason: &str,
) -> std::result::Result<(bool, Option<Instant>), DomainStateError> {
    let (due, earliest) = take_due(state, db, sessions);
    if due.is_empty() {
        return Ok((false, earliest));
    }
    let subset;
    let rows: &[Value] = if due.len() == sessions.len() {
        sessions
    } else {
        subset = due
            .iter()
            .map(|index| sessions[*index].clone())
            .collect::<Vec<_>>();
        &subset
    };
    let mut changed = sync_session_state_sidecars(state, db, repository, rows, reason)?;
    changed |= sync_zmx_provider_existence(state, db, repository, rows)?;
    changed |= sync_live_zmx_process_identities(state, db, repository, rows, None, reason)?;
    Ok((changed, earliest))
}

/// Runs the three repair passes over the rows of `sessions` that are due (see the module), and
/// says whether any row changed, so the caller reads its list again.
pub(crate) fn run_due_repair_passes(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    sessions: &[Value],
    reason: &str,
) -> std::result::Result<bool, DomainStateError> {
    let (changed, _) = run_due_repair_passes_inner(state, db, repository, sessions, reason)?;
    Ok(changed)
}

/// Repairs every open session, at most every `REPAIR_ALL_EVERY`, for a read that names its rows.
///
/// CDXC:StateSync 2026-12-29 WHY:
/// Only reads run the repairs. With no app or phone open, the `ghostex` commands of the agents were
/// the reads that listed every session; since they name their own row, a terminal whose process had
/// ended stayed "running" (seen on a test server until the next full list).
pub(crate) fn repair_all_sometimes(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    reason: &str,
) {
    static LAST: OnceLock<Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();
    let Ok(mut last) = LAST.get_or_init(Default::default).lock() else {
        return;
    };
    let now = Instant::now();
    last.retain(|_, at| now.duration_since(*at) < REPAIR_ALL_EVERY);
    if last.contains_key(&state.paths.state_db_file) {
        return;
    }
    last.insert(state.paths.state_db_file.clone(), now);
    drop(last);
    // The named read answers from its own rows, so a failure here is not its failure.
    if let Ok(sessions) = repository.list_sessions_excluding_stopped(None) {
        let _ = run_due_repair_passes(state, db, repository, &sessions, reason);
    }
}

/// Runs `run_due_repair_passes` over the full presentation session list of `db` and records the
/// earliest actual per-session repair timestamp so `has_fresh_full_repair` stays true only while
/// every session remains within its repair window. When `clean_before` is supplied as
/// `(sessions_write_generation, presentation_revision)` captured before reading `sessions` with no
/// active session writers, and nothing wrote during the pass, records that exact snapshot so
/// `has_fresh_full_repair_at_revision` can safely short-circuit unchanged `unlessRevision` polls.
pub(crate) fn run_due_full_repair_passes(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    sessions: &[Value],
    reason: &str,
    clean_before: Option<(u64, i64)>,
) -> std::result::Result<bool, DomainStateError> {
    let (changed, earliest) = run_due_repair_passes_inner(state, db, repository, sessions, reason)?;
    let clean_snapshot = clean_before.filter(|&(gen_before, rev_before)| {
        !changed
            && db.is_autocommit()
            && crate::domain::sessions_active_writers() == 0
            && crate::domain::sessions_write_generation() == gen_before
            && crate::presentation::read_presentation_revision(db).ok() == Some(rev_before)
    });
    note_full_repair(db, earliest, clean_snapshot);
    Ok(changed)
}

/// How long a list waits for the repairs of its rows. After that it goes out as the rows are, and
/// what the repairs change follows as any other change does.
pub(crate) const LIST_REPAIR_WAIT: Duration = Duration::from_millis(150);

/// One run of the repairs, which every list that needs it waits for together.
struct RepairRun {
    started: Instant,
    /// Whether it changed a row, once it ended.
    changed: Mutex<Option<bool>>,
    ended: Condvar,
}

fn repair_runs() -> &'static Mutex<HashMap<PathBuf, Arc<RepairRun>>> {
    static RUNS: OnceLock<Mutex<HashMap<PathBuf, Arc<RepairRun>>>> = OnceLock::new();
    RUNS.get_or_init(Default::default)
}

/// Ends the run however its thread ends, so a panic never leaves one that nobody repeats.
struct EndRun {
    db_file: PathBuf,
    run: Arc<RepairRun>,
    changed: bool,
}

impl Drop for EndRun {
    fn drop(&mut self) {
        repair_runs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.db_file);
        *self
            .run
            .changed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(self.changed);
        self.run.ended.notify_all();
    }
}

/// Repairs the rows a list shows on a thread of their own, one run at a time per database, and
/// waits for it until it is `wait` old. Says whether a row changed, or `None` when it still runs.
///
/// CDXC:StateSync 2026-12-31 WHY:
/// The repairs write. On a computer whose disk is full, or whose database another process holds,
/// every write waits. With the write lock held, a phone's pushed list sent nothing in 13 seconds
/// (0.65 s otherwise, 3,000 sessions), while a chat read still took 3 ms. The app's own socket
/// already repairs beside its snapshot (ws.rs `presentation-subscribe`).
pub(crate) fn repair_rows_beside(
    state: &Arc<AppState>,
    reason: &'static str,
    wait: Duration,
) -> Option<bool> {
    let db_file = state.paths.state_db_file.clone();
    let (run, is_new) = {
        let mut runs = repair_runs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match runs.get(&db_file) {
            Some(run) => (run.clone(), false),
            None => {
                let run = Arc::new(RepairRun {
                    started: Instant::now(),
                    changed: Mutex::new(None),
                    ended: Condvar::new(),
                });
                runs.insert(db_file.clone(), run.clone());
                (run, true)
            }
        }
    };
    if is_new {
        // A thread that can't start drops `end`, which ends the run.
        let end = EndRun {
            db_file,
            run: run.clone(),
            changed: false,
        };
        let state = state.clone();
        let _ = std::thread::Builder::new()
            .name("gx-list-repairs".to_string())
            .spawn(move || {
                // The whole guard: naming only `end.changed` would capture that field alone and
                // end the run here and now.
                let mut end = end;
                let _off_worker = super::http_dispatch::mark_off_worker();
                // After a failure some rows may have changed: the list is read again.
                end.changed = repair_listed_rows(&state, reason).unwrap_or(true);
            });
    }
    let left = wait.saturating_sub(run.started.elapsed());
    let changed = run
        .changed
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (changed, _) = run
        .ended
        .wait_timeout_while(changed, left, |changed| changed.is_none())
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *changed
}

/// Repairs what a phone's list shows: the sessions of the presentation, and the open ones of
/// projects that are not in it.
fn repair_listed_rows(state: &AppState, reason: &str) -> Option<bool> {
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let revision_before = crate::presentation::read_presentation_revision(&db).ok()?;
    let clean_before = (db.is_autocommit() && crate::domain::sessions_active_writers() == 0)
        .then_some((crate::domain::sessions_write_generation(), revision_before));
    let presented = repository.list_presentation_sessions().ok()?;
    let changed =
        run_due_full_repair_passes(state, &db, &repository, &presented, reason, clean_before)
            .ok()?;
    let open = repository.list_sessions_excluding_stopped(None).ok()?;
    Some(run_due_repair_passes(state, &db, &repository, &open, reason).ok()? || changed)
}
