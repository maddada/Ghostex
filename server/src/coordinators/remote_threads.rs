//! Threads that run on another computer this one is connected to (migration 0051): their link,
//! the supervisor's bookkeeping, the endpoints the CLI calls, and the coordinator field the
//! sidebar nests them by. The supervisor's clock is `server/coordinator_remote_runtime.rs`.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Map, Value};

use super::kept::KeptRemoteThreads;
use super::records::{kept_outside_a_write, now_iso, read_coordinator, sql_error, SessionKey};
use crate::domain::DomainStateError;
use crate::storage::kept_rows::kept;

static REMOTE_THREADS_WRITE_GEN: AtomicU64 = AtomicU64::new(1);
static REMOTE_THREADS_ACTIVE_WRITERS: AtomicUsize = AtomicUsize::new(0);

const REMOTE_THREADS_CACHE_MAX_DATABASES: usize = 4;
const REMOTE_THREADS_CACHE_REVERIFY_EVERY: Duration = Duration::from_secs(30);

pub(crate) fn note_remote_threads_write_started() {
    REMOTE_THREADS_ACTIVE_WRITERS.fetch_add(1, Ordering::AcqRel);
    REMOTE_THREADS_WRITE_GEN.fetch_add(1, Ordering::Release);
}

pub(crate) fn note_remote_threads_write_finished() {
    REMOTE_THREADS_WRITE_GEN.fetch_add(1, Ordering::Release);
    REMOTE_THREADS_ACTIVE_WRITERS.fetch_sub(1, Ordering::AcqRel);
}

pub(crate) fn note_remote_threads_written() {
    REMOTE_THREADS_WRITE_GEN.fetch_add(1, Ordering::AcqRel);
}

pub(crate) fn remote_threads_write_generation() -> u64 {
    REMOTE_THREADS_WRITE_GEN.load(Ordering::Acquire)
}

pub(crate) fn remote_threads_active_writers() -> usize {
    REMOTE_THREADS_ACTIVE_WRITERS.load(Ordering::Acquire)
}

/// RAII guard for multi-statement transactions that write `coordinator_remote_threads`: keeps
/// `REMOTE_THREADS_ACTIVE_WRITERS` non-zero until dropped strictly after `commit()` (or
/// rollback), guaranteeing no concurrent WAL reader caches pre-commit remote thread rows.
pub struct RemoteThreadsWriteGuard;

impl RemoteThreadsWriteGuard {
    pub fn new() -> Self {
        note_remote_threads_write_started();
        Self
    }
}

impl Default for RemoteThreadsWriteGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RemoteThreadsWriteGuard {
    fn drop(&mut self) {
        note_remote_threads_write_finished();
    }
}

struct CachedRemoteThreadPresentation {
    db_path: String,
    write_gen: u64,
    cached_at: Instant,
    by_coordinator: Arc<HashMap<SessionKey, Value>>,
}

fn remote_threads_presentation_cache() -> &'static Mutex<VecDeque<CachedRemoteThreadPresentation>> {
    static CACHE: OnceLock<Mutex<VecDeque<CachedRemoteThreadPresentation>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// A thread's computer, project and session.
pub type RemoteThreadKey = (String, String, String);

/// What a waiting thread on another computer waits on, as the supervisor's last pass saw it:
/// `"approval"` (only its own chat can answer it) or `"question"` (a question card or an open page
/// or form, which its coordinator answers). In memory: the next pass after a restart sets it again.
fn remote_waits(
) -> &'static std::sync::Mutex<std::collections::HashMap<RemoteThreadKey, &'static str>> {
    static WAITS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<RemoteThreadKey, &'static str>>,
    > = std::sync::OnceLock::new();
    WAITS.get_or_init(Default::default)
}

/// Records what the thread `key` waits on (`None`: it waits on nothing).
pub fn note_remote_thread_wait(key: &RemoteThreadKey, kind: Option<&'static str>) {
    if let Ok(mut waits) = remote_waits().lock() {
        let changed = match kind {
            Some(kind) => waits.insert(key.clone(), kind) != Some(kind),
            None => waits.remove(key).is_some(),
        };
        if changed {
            super::live::note_live_changed();
        }
    }
}

/// What the thread `key` waits on, when a pass saw it waiting.
pub fn remote_thread_wait(key: &RemoteThreadKey) -> Option<&'static str> {
    remote_waits().lock().ok()?.get(key).copied()
}

/// The threads on other computers that run a background process there, as the supervisor's last pass
/// saw them. In memory, like [`remote_waits`].
fn remote_background() -> &'static std::sync::Mutex<std::collections::HashSet<RemoteThreadKey>> {
    static BACKGROUND: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashSet<RemoteThreadKey>>,
    > = std::sync::OnceLock::new();
    BACKGROUND.get_or_init(Default::default)
}

/// Records whether the thread `key` runs a background process there. Returns whether that changed.
pub fn note_remote_thread_background(key: &RemoteThreadKey, runs: bool) -> bool {
    let changed = remote_background().lock().is_ok_and(|mut threads| {
        let changed = if runs {
            threads.insert(key.clone())
        } else {
            threads.remove(key)
        };
        if changed {
            // Bump under the `remote_background` lock so a concurrent presentation snapshot that
            // read the old set cannot race ahead and cache it under the pre-change generation.
            note_remote_threads_written();
        }
        changed
    });
    if changed {
        super::live::note_live_changed();
    }
    changed
}

fn remote_thread_runs_background(key: &RemoteThreadKey) -> bool {
    remote_background()
        .lock()
        .is_ok_and(|threads| threads.contains(key))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteThreadRecord {
    pub server_id: String,
    pub project_id: String,
    pub session_id: String,
    pub coordinator_project_id: String,
    pub coordinator_session_id: String,
    pub task: String,
    pub title: String,
    pub resolved_at: Option<String>,
    pub observed_working: bool,
    pub reported_at: Option<String>,
    pub reported_prompt_key: Option<String>,
    pub last_report: Option<String>,
    /// The state the supervisor last saw (`working`, `waiting`, `finished`, `sleeping`, `closed`,
    /// or `unreachable` while its computer is not connected).
    pub last_state: Option<String>,
    /// The assistant message the last finished report carried (migration 0052).
    pub reported_message_id: Option<String>,
    /// The other computer's own activity time (ms) the last finished check covered (migration
    /// 0053), compared only with that computer's later times, never with this computer's clock.
    pub checked_activity_ms: Option<i64>,
    /// When anything about the link last changed on this computer (its state, title or report),
    /// the activity time the coordinator's Workers list orders it by.
    pub updated_at: String,
}

impl RemoteThreadRecord {
    pub fn key(&self) -> RemoteThreadKey {
        (
            self.server_id.clone(),
            self.project_id.clone(),
            self.session_id.clone(),
        )
    }

    pub fn coordinator_key(&self) -> SessionKey {
        (
            self.coordinator_project_id.clone(),
            self.coordinator_session_id.clone(),
        )
    }

    pub fn global_ref(&self) -> String {
        crate::ids::create_global_session_ref(&self.server_id, &self.project_id, &self.session_id)
    }

    /// The state clients show: done once resolved, else what the supervisor last saw.
    pub fn state(&self) -> &str {
        if self.resolved_at.is_some() {
            return "done";
        }
        match self.last_state.as_deref() {
            Some(state) => state,
            None => "working",
        }
    }
}

const COLUMNS: &str = "serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, resolvedAt, observedWorking, reportedAt, reportedPromptKey, lastReport, lastState, reportedMessageId, checkedActivityMs, updatedAt";
/// The same, and `createdAt` after them.
pub(super) const KEPT_COLUMNS: &str = "serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, resolvedAt, observedWorking, reportedAt, reportedPromptKey, lastReport, lastState, reportedMessageId, checkedActivityMs, updatedAt, createdAt";

pub(super) fn from_row(row: &Row<'_>) -> rusqlite::Result<RemoteThreadRecord> {
    Ok(RemoteThreadRecord {
        server_id: row.get("serverId")?,
        project_id: row.get("projectId")?,
        session_id: row.get("sessionId")?,
        coordinator_project_id: row.get("coordinatorProjectId")?,
        coordinator_session_id: row.get("coordinatorSessionId")?,
        task: row.get("task")?,
        title: row.get("title")?,
        resolved_at: row.get("resolvedAt")?,
        observed_working: row.get::<_, i64>("observedWorking")? != 0,
        reported_at: row.get("reportedAt")?,
        reported_prompt_key: row.get("reportedPromptKey")?,
        last_report: row.get("lastReport")?,
        last_state: row.get("lastState")?,
        reported_message_id: row.get("reportedMessageId")?,
        checked_activity_ms: row.get("checkedActivityMs")?,
        updated_at: row.get("updatedAt")?,
    })
}

pub fn list_remote_threads(db: &Connection) -> Result<Vec<RemoteThreadRecord>, DomainStateError> {
    if let Some(kept) = kept::<KeptRemoteThreads>(db) {
        return Ok(kept.all.iter().map(|thread| (**thread).clone()).collect());
    }
    let mut statement = db
        .prepare(&format!(
            "SELECT {COLUMNS} FROM coordinator_remote_threads ORDER BY createdAt"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], from_row)
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

pub fn list_remote_threads_for(
    db: &Connection,
    coordinator: &SessionKey,
) -> Result<Vec<RemoteThreadRecord>, DomainStateError> {
    if let Some(kept) = kept::<KeptRemoteThreads>(db) {
        let threads = kept.by_coordinator.get(coordinator).into_iter().flatten();
        return Ok(threads.map(|thread| (**thread).clone()).collect());
    }
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM coordinator_remote_threads \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
             ORDER BY createdAt"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map(params![&coordinator.0, &coordinator.1], from_row)
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

fn remote_thread_presentation_row(
    server_id: &str,
    project_id: &str,
    session_id: &str,
    state: &str,
    background_work: bool,
) -> Value {
    let mut row = json!({
        "serverId": server_id,
        "projectId": project_id,
        "sessionId": session_id,
        // The sidebar knows no "away" state; a thread whose computer is not connected is
        // drawn asleep rather than as working, which it may no longer be.
        "threadState": match state {
            "unreachable" => "sleeping",
            state => state,
        },
    });
    if background_work {
        row["backgroundWork"] = json!(true);
    }
    row
}

/// Every coordinator's `coordinatorRemoteThreads` presentation array, cached across snapshots
/// while `coordinator_remote_threads` and in-memory background-work flags are unchanged.
pub(crate) fn cached_remote_threads_presentation_by_coordinator(
    db: &Connection,
) -> Arc<HashMap<SessionKey, Value>> {
    let db_path = db
        .path()
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    let active_before = remote_threads_active_writers();
    let write_gen = remote_threads_write_generation();
    if let (Some(path), true, 0) = (db_path.as_deref(), db.is_autocommit(), active_before) {
        if let Ok(cache) = remote_threads_presentation_cache().lock() {
            if let Some(entry) = cache.iter().find(|entry| {
                entry.db_path == path
                    && entry.write_gen == write_gen
                    && entry.cached_at.elapsed() < REMOTE_THREADS_CACHE_REVERIFY_EVERY
            }) {
                return Arc::clone(&entry.by_coordinator);
            }
        }
    }
    type PresentationRow = (
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
    );
    let rows_result: rusqlite::Result<Vec<PresentationRow>> = (|| {
        let mut statement = db.prepare_cached(
            "SELECT serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, \
                    resolvedAt, lastState \
             FROM coordinator_remote_threads ORDER BY createdAt",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?;
        rows.collect()
    })();
    let Ok(rows) = rows_result else {
        // Bail out without inserting into the cache so a transient SQLITE_BUSY or row error
        // never poisons `coordinatorRemoteThreads` across snapshots for 30s.
        return Arc::new(HashMap::new());
    };
    let background = remote_background()
        .lock()
        .ok()
        .map(|threads| threads.clone())
        .unwrap_or_default();
    let mut grouped: HashMap<SessionKey, Vec<Value>> = HashMap::new();
    for (
        server_id,
        project_id,
        session_id,
        coordinator_project_id,
        coordinator_session_id,
        resolved_at,
        last_state,
    ) in rows
    {
        let state = if resolved_at.is_some() {
            "done"
        } else {
            match last_state.as_deref() {
                Some(state) => state,
                None => "working",
            }
        };
        // Nobody looks at a thread any more once it is done.
        let background_work = resolved_at.is_none()
            && !background.is_empty()
            && background.contains(&(server_id.clone(), project_id.clone(), session_id.clone()));
        let row = remote_thread_presentation_row(
            &server_id,
            &project_id,
            &session_id,
            state,
            background_work,
        );
        grouped
            .entry((coordinator_project_id, coordinator_session_id))
            .or_default()
            .push(row);
    }
    let by_coordinator = Arc::new(
        grouped
            .into_iter()
            .filter(|(_, threads)| !threads.is_empty())
            .map(|(key, threads)| (key, Value::Array(threads)))
            .collect::<HashMap<SessionKey, Value>>(),
    );
    if let (Some(path), true, 0) = (db_path, db.is_autocommit(), active_before) {
        if remote_threads_active_writers() == 0 && remote_threads_write_generation() == write_gen {
            if let Ok(mut cache) = remote_threads_presentation_cache().lock() {
                cache.retain(|entry| entry.db_path != path);
                while cache.len() >= REMOTE_THREADS_CACHE_MAX_DATABASES {
                    cache.pop_front();
                }
                cache.push_back(CachedRemoteThreadPresentation {
                    db_path: path,
                    write_gen,
                    cached_at: Instant::now(),
                    by_coordinator: Arc::clone(&by_coordinator),
                });
            }
        }
    }
    by_coordinator
}

pub fn read_remote_thread(
    db: &Connection,
    key: &RemoteThreadKey,
) -> Result<Option<RemoteThreadRecord>, DomainStateError> {
    if let Some(kept) = kept_outside_a_write::<KeptRemoteThreads>(db) {
        return Ok(kept.by_key.get(key).map(|thread| (**thread).clone()));
    }
    db.query_row(
        &format!(
            "SELECT {COLUMNS} FROM coordinator_remote_threads WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3"
        ),
        params![key.0, key.1, key.2],
        from_row,
    )
    .optional()
    .map_err(sql_error)
}

/// Links a session on another computer to a coordinator here. A thread linked again keeps its
/// history; linking it to another coordinator moves and reopens it.
pub fn link_remote_thread(
    db: &Connection,
    key: &RemoteThreadKey,
    coordinator: &SessionKey,
    task: &str,
    title: &str,
) -> Result<(), DomainStateError> {
    let timestamp = now_iso();
    db.execute(
        r#"
        INSERT INTO coordinator_remote_threads (
          serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title,
          resolvedAt, observedWorking, reportedAt, reportedPromptKey, lastReport, lastState,
          createdAt, updatedAt
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 0, CASE WHEN ?6 = '' THEN ?8 ELSE NULL END, NULL, NULL, NULL, ?8, ?8)
        ON CONFLICT(serverId, projectId, sessionId) DO UPDATE SET
          task = CASE WHEN coordinator_remote_threads.task = '' THEN excluded.task ELSE coordinator_remote_threads.task END,
          title = CASE WHEN excluded.title = '' THEN coordinator_remote_threads.title ELSE excluded.title END,
          resolvedAt = CASE
            WHEN coordinator_remote_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_remote_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_remote_threads.resolvedAt ELSE NULL END,
          closedWithCoordinatorAt = CASE
            WHEN coordinator_remote_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_remote_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_remote_threads.closedWithCoordinatorAt ELSE NULL END,
          reportedPromptKey = CASE
            WHEN coordinator_remote_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_remote_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_remote_threads.reportedPromptKey ELSE NULL END,
          coordinatorProjectId = excluded.coordinatorProjectId,
          coordinatorSessionId = excluded.coordinatorSessionId,
          updatedAt = excluded.updatedAt
        "#,
        params![key.0, key.1, key.2, coordinator.0, coordinator.1, task, title, timestamp],
    )
    .map_err(sql_error)?;
    note_remote_threads_written();
    Ok(())
}

pub fn unlink_remote_thread(
    db: &Connection,
    key: &RemoteThreadKey,
) -> Result<bool, DomainStateError> {
    let changed = db
        .execute(
            "DELETE FROM coordinator_remote_threads WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
            params![key.0, key.1, key.2],
        )
        .map_err(sql_error)?
        > 0;
    if changed {
        note_remote_threads_written();
    }
    Ok(changed)
}

pub fn set_remote_thread_resolved(
    db: &Connection,
    key: &RemoteThreadKey,
    resolved: bool,
) -> Result<bool, DomainStateError> {
    let timestamp = now_iso();
    let changed = db
        .execute(
            "UPDATE coordinator_remote_threads SET resolvedAt = CASE WHEN ?4 THEN COALESCE(resolvedAt, ?5) ELSE NULL END, observedWorking = CASE WHEN ?4 THEN observedWorking ELSE 0 END, updatedAt = ?5 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
            params![key.0, key.1, key.2, resolved, timestamp],
        )
        .map_err(sql_error)?
        > 0;
    if changed {
        note_remote_threads_written();
    }
    Ok(changed)
}

/*
CDXC:Coordinators 2026-11-11 FIX:
GitHub #554 ("A done thread on another computer isn't reopened when it's messaged"): a message to a done thread on this computer reopens it (reopen.rs, PR #562), but one to a done thread on another computer, relayed from here, left it done, so the remote supervisor skipped it and its reply was never reported. The relay now reopens it after the other computer took the message, under #562's rules: only the thread's own coordinator or the user's own doors (owner session, paired phone, the token file) reopen, and a Mark Done given after the message was sent wins. A message typed on the thread's own computer still cannot reopen it: that computer has no record that the session is a thread, and this one cannot tell who sent it.
SEE-ALSO: server/src/connected_computers/relay.rs, server/src/coordinators/reopen.rs (`caller_may_reopen`).
*/
/// Reopens the done remote thread `key` that `caller` just messaged, when `caller` may (its
/// coordinator's session, or the user's own doors) and it was marked done no later than
/// `sent_at` (ISO, the time the send began). One conditional update, so a Mark Done landing
/// meanwhile wins. Returns whether it reopened the thread.
pub fn reopen_messaged_remote_thread(
    db: &Connection,
    key: &RemoteThreadKey,
    caller: &crate::security::Principal,
    sent_at: &str,
) -> Result<bool, DomainStateError> {
    use crate::security::Principal;
    let Some(thread) = read_remote_thread(db, key)? else {
        return Ok(false);
    };
    let may = match caller {
        Principal::Session {
            project_id,
            session_id,
            ..
        } => thread.coordinator_key() == (project_id.clone(), session_id.clone()),
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent => true,
        _ => false,
    };
    if !may || thread.resolved_at.is_none() {
        return Ok(false);
    }
    let changed = db
        .execute(
            "UPDATE coordinator_remote_threads SET resolvedAt = NULL, observedWorking = 0, updatedAt = ?5 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3 AND resolvedAt IS NOT NULL AND resolvedAt <= ?4",
            params![key.0, key.1, key.2, sent_at, now_iso()],
        )
        .map_err(sql_error)?
        > 0;
    if changed {
        note_remote_threads_written();
    }
    Ok(changed)
}

/// What the supervisor saw this pass. Returns whether the state clients show changed.
pub fn record_remote_thread_progress(
    db: &Connection,
    key: &RemoteThreadKey,
    observed_working: bool,
    last_state: &str,
) -> Result<bool, DomainStateError> {
    let previous = read_remote_thread(db, key)?;
    let changed = previous
        .as_ref()
        .is_some_and(|thread| thread.last_state.as_deref() != Some(last_state));
    if previous
        .as_ref()
        .is_some_and(|thread| thread.observed_working == observed_working && !changed)
    {
        return Ok(false);
    }
    db.execute(
        "UPDATE coordinator_remote_threads SET observedWorking = ?4, lastState = ?5, updatedAt = ?6 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![key.0, key.1, key.2, observed_working, last_state, now_iso()],
    )
    .map_err(sql_error)?;
    note_remote_threads_written();
    if let Some(thread) = previous.filter(|thread| observed_working && !thread.observed_working) {
        super::workers_run::owe_all_done(db, &thread.coordinator_key(), true);
    }
    Ok(changed)
}

/// Keeps the title the thread's own computer shows (a thread adopted with `link` has none, and the
/// agent's naming can change it). Returns whether it changed.
pub fn set_remote_thread_title(
    db: &Connection,
    key: &RemoteThreadKey,
    title: &str,
) -> Result<bool, DomainStateError> {
    let changed = db
        .execute(
            "UPDATE coordinator_remote_threads SET title = ?4, updatedAt = ?5 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3 AND title != ?4",
            params![key.0, key.1, key.2, title, now_iso()],
        )
        .map_err(sql_error)?
        > 0;
    if changed {
        note_remote_threads_written();
    }
    Ok(changed)
}

/// Keeps which agent the thread runs on, for its logo beside what it sent once it is closed.
pub fn set_remote_thread_agent(
    db: &Connection,
    key: &RemoteThreadKey,
    agent: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE coordinator_remote_threads SET agent = ?4 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3 AND agent != ?4",
        params![key.0, key.1, key.2, agent],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// The other computer's activity time a finished check covered (whether it reported or not), so
/// that time is never read again.
pub fn record_remote_thread_checked(
    db: &Connection,
    key: &RemoteThreadKey,
    activity_ms: i64,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE coordinator_remote_threads SET checkedActivityMs = MAX(COALESCE(checkedActivityMs, 0), ?4) WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![key.0, key.1, key.2, activity_ms],
    )
    .map_err(sql_error)?;
    note_remote_threads_written();
    Ok(())
}

/// A report that reached the coordinator. A finished turn clears the working mark; a question
/// remembers its prompt so it is reported once.
pub fn record_remote_thread_report(
    db: &Connection,
    key: &RemoteThreadKey,
    prompt_key: Option<&str>,
    message_id: Option<&str>,
    excerpt: &str,
) -> Result<(), DomainStateError> {
    let timestamp = now_iso();
    let excerpt: String = excerpt
        .chars()
        .take(super::records::COORDINATOR_THREAD_REPORT_EXCERPT_MAX_CHARS)
        .collect();
    match prompt_key {
        Some(prompt_key) => db.execute(
            "UPDATE coordinator_remote_threads SET reportedPromptKey = ?4, lastReport = ?5, updatedAt = ?6 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
            params![key.0, key.1, key.2, prompt_key, excerpt, timestamp],
        ),
        None => db.execute(
            "UPDATE coordinator_remote_threads SET observedWorking = 0, reportedAt = ?6, reportedPromptKey = NULL, lastReport = ?5, reportedMessageId = COALESCE(?4, reportedMessageId), updatedAt = ?6 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
            params![key.0, key.1, key.2, message_id, excerpt, timestamp],
        ),
    }
    .map_err(sql_error)?;
    note_remote_threads_written();
    Ok(())
}

/// The threads a coordinator has on other computers, for its presentation session: the sidebar
/// nests the rows of those computers under it by these.
///
/// CDXC:RemoteMachines 2026-11-03 WHY:
/// The coordinator's own computer is the only one that knows the link, and the other computer may run an older gxserver, so the coordinator row carries its threads elsewhere (`coordinatorRemoteThreads`) and the client nests each one under it from that computer's own rows, which are already in its store.
/// SEE-ALSO: packages/gx-protocol/src/presentation.rs (`coordinator_remote_threads`), packages/gx-core/src/sidebar_view/model.rs (the nesting), server/src/server/coordinator_remote_runtime.rs (the supervisor).
pub fn insert_coordinator_remote_threads(
    presentation_session: &mut Value,
    db: &Connection,
    coordinator: &SessionKey,
) {
    let Ok(threads) = list_remote_threads_for(db, coordinator) else {
        return;
    };
    let threads: Vec<Value> = threads
        .iter()
        .map(|thread| {
            // Nobody looks at a thread any more once it is done.
            let background_work =
                thread.resolved_at.is_none() && remote_thread_runs_background(&thread.key());
            remote_thread_presentation_row(
                &thread.server_id,
                &thread.project_id,
                &thread.session_id,
                thread.state(),
                background_work,
            )
        })
        .collect();
    if threads.is_empty() {
        return;
    }
    if let Some(object) = presentation_session.as_object_mut() {
        object.insert(
            "coordinatorRemoteThreads".to_string(),
            Value::Array(threads),
        );
    }
}

pub const REMOTE_THREAD_ENDPOINTS: &[&str] = &[
    "/api/linkRemoteCoordinatorThread",
    "/api/updateRemoteCoordinatorThread",
    "/api/listRemoteCoordinatorThreads",
];

fn text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn thread_key(params: &Map<String, Value>) -> Result<RemoteThreadKey, DomainStateError> {
    match (
        text(params, "serverId"),
        text(params, "projectId"),
        text(params, "sessionId"),
    ) {
        (Some(server_id), Some(project_id), Some(session_id)) => {
            Ok((server_id, project_id, session_id))
        }
        _ => Err(DomainStateError::bad_request(
            "A thread on another computer needs serverId, projectId and sessionId.",
        )),
    }
}

/// One thread on another computer, as `coordinator status` and the clients read it.
pub fn remote_thread_view(thread: &RemoteThreadRecord) -> Value {
    let computer = crate::connected_computers::find(&thread.server_id)
        .map(|computer| computer.name)
        .unwrap_or_else(|| thread.server_id.clone());
    let state = thread.state();
    json!({
        "globalRef": thread.global_ref(),
        "serverId": thread.server_id,
        "computer": computer,
        "projectId": thread.project_id,
        "sessionId": thread.session_id,
        "title": format!("{} (on {computer})", if thread.title.is_empty() { "(untitled)" } else { thread.title.as_str() }),
        "task": thread.task.chars().take(300).collect::<String>(),
        "state": state,
        "reachable": state != "unreachable",
        "lastReport": thread.last_report,
        "resolvedAt": thread.resolved_at,
    })
}

/// What an endpoint answered, plus the coordinator whose presentation changed.
/// A remote thread whose coordinator changed locally, so its peer computer's
/// `remoteCoordinatorThreadOf` runtime setting can be updated best-effort when reachable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MovedRemoteThread {
    pub key: RemoteThreadKey,
    pub previous_coordinator: SessionKey,
    pub coordinator: SessionKey,
}

pub struct RemoteThreadEndpointOutput {
    pub result: Value,
    pub changed_coordinator: Option<SessionKey>,
    pub previous_coordinator: Option<SessionKey>,
    pub moved_remote: Option<MovedRemoteThread>,
}

/*
CDXC:Coordinators 2026-12-01 FIX:
Security review of #996, finding 2: any session here could link a session on another computer to any coordinator here, take over another coordinator's thread there (the link replaced its coordinator), or mark any coordinator's thread there done, reopened or unlinked. A session's token now links only to its own coordinator session (server/security_gates.rs `coordinator_refusal`) and never takes a thread another coordinator already has, and it updates only its own threads; the user's own doors (`ManageAnyThreads`: the app, a paired phone, the token file) keep managing any coordinator's threads, as for threads on this computer.
*/
/// May `caller` manage the remote thread `thread` (resolve, reopen, unlink, relink)?
fn may_manage_remote_thread(
    caller: &crate::security::Principal,
    thread: &RemoteThreadRecord,
) -> bool {
    match caller {
        crate::security::Principal::Session {
            project_id,
            session_id,
            ..
        } => thread.coordinator_key() == (project_id.clone(), session_id.clone()),
        other => other.has(crate::security::Capability::ManageAnyThreads),
    }
}

pub fn handle_remote_thread_endpoint(
    endpoint_path: &str,
    db: &Connection,
    local_server_id: &str,
    caller: &crate::security::Principal,
    params: &Map<String, Value>,
) -> Result<RemoteThreadEndpointOutput, DomainStateError> {
    match endpoint_path {
        "/api/linkRemoteCoordinatorThread" => {
            let coordinator = match (
                text(params, "coordinatorProjectId"),
                text(params, "coordinatorSessionId"),
            ) {
                (Some(project_id), Some(session_id)) => (project_id, session_id),
                _ => {
                    return Err(DomainStateError::bad_request(
                        "Linking a thread needs coordinatorProjectId and coordinatorSessionId.",
                    ))
                }
            };
            let key = thread_key(params)?;
            if key.0 == local_server_id {
                return Err(DomainStateError::bad_request(
                    "That session is on this computer; link it with linkCoordinatorThread.",
                ));
            }
            if read_coordinator(db, &coordinator.0, &coordinator.1)?.is_none() {
                if params.get("onlyIfCoordinator").and_then(Value::as_bool) == Some(true) {
                    return Ok(RemoteThreadEndpointOutput {
                        result: json!({ "linked": false }),
                        changed_coordinator: None,
                        previous_coordinator: None,
                        moved_remote: None,
                    });
                }
                return Err(DomainStateError::not_found(
                    "That session is not a coordinator.",
                ));
            }
            // A thread another coordinator already has stays its thread.
            let mut previous_coordinator = None;
            if let Some(existing) = read_remote_thread(db, &key)? {
                let existing_coord = existing.coordinator_key();
                if existing_coord != coordinator {
                    if !caller.has(crate::security::Capability::ManageAnyThreads) {
                        return Err(DomainStateError {
                            code: "forbidden",
                            message: "That session is already a thread of another coordinator."
                                .to_string(),
                        });
                    }
                    previous_coordinator = Some(existing_coord);
                }
            }
            let task_text = text(params, "task").unwrap_or_default();
            let title_text = text(params, "title").unwrap_or_default();
            link_remote_thread(db, &key, &coordinator, &task_text, &title_text)?;
            if params.get("tells").and_then(Value::as_bool) == Some(true) {
                super::note_remote_tells(db, &key);
            }
            // A thread started for a Live page puts it on the user's Being built list
            // (coming_pages.rs), as a thread on this computer does.
            super::coming_pages::note_thread_page(
                db,
                &coordinator,
                Some(&key.0),
                &(key.1.clone(), key.2.clone()),
                &task_text,
                text(params, "page").as_deref(),
                text(params, "pageAsk").as_deref(),
                &title_text,
            );
            // CDXC:Coordinators 2026-12-13 DECISION (W181, Q1119 `remote-recovery-parity`):
            // Remote threads started by a v2 coordinator auto-attach or auto-create a work item
            // (reusing matching Later items and forwarding target/parent/doneWhen), matching local
            // `linkCoordinatorThread`.
            let started = params
                .get("startedByCoordinator")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let no_item = params.get("noItem").and_then(Value::as_bool) == Some(true);
            let auto_item_ref =
                if started && !no_item && super::v2_rollout::is_coordinator_v2(db, &coordinator) {
                    super::endpoint::auto_attach_thread_work_item(
                        db,
                        &coordinator,
                        Some(&key.0),
                        &(key.1.clone(), key.2.clone()),
                        &title_text,
                        &task_text,
                        params,
                    )
                } else {
                    None
                };
            let moved_remote = previous_coordinator.as_ref().map(|prev| MovedRemoteThread {
                key: key.clone(),
                previous_coordinator: prev.clone(),
                coordinator: coordinator.clone(),
            });
            let mut result = json!({
                "linked": true,
                "globalRef": crate::ids::create_global_session_ref(&key.0, &key.1, &key.2),
            });
            if let Some(item_ref) = auto_item_ref {
                result["itemRef"] = json!(item_ref);
            }
            if started && super::v2_rollout::is_coordinator_v2(db, &coordinator) {
                if let Some(hint) =
                    super::huge_prompt::start_split_hint(db, &coordinator, &result, params)
                {
                    result["splitHint"] = json!(hint);
                }
            }
            Ok(RemoteThreadEndpointOutput {
                result,
                changed_coordinator: Some(coordinator),
                previous_coordinator,
                moved_remote,
            })
        }
        "/api/updateRemoteCoordinatorThread" => {
            let key = thread_key(params)?;
            let Some(thread) = read_remote_thread(db, &key)? else {
                return Err(DomainStateError::not_found(
                    "That session is not a thread of a coordinator on this computer.",
                ));
            };
            if !may_manage_remote_thread(caller, &thread) {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "A session can only manage its own threads.".to_string(),
                });
            }
            let changed = match text(params, "action").as_deref() {
                Some("resolve") => {
                    let changed = set_remote_thread_resolved(db, &key, true)?;
                    if params.get("keepOpen").and_then(Value::as_bool) == Some(true) {
                        super::keep_finished_worker_open(db, &key)?;
                    }
                    changed
                }
                Some("reopen") => set_remote_thread_resolved(db, &key, false)?,
                Some("unlink") => unlink_remote_thread(db, &key)?,
                _ => {
                    return Err(DomainStateError::bad_request(
                        "action must be resolve, reopen or unlink.",
                    ))
                }
            };
            Ok(RemoteThreadEndpointOutput {
                result: json!({ "updated": changed, "globalRef": thread.global_ref() }),
                changed_coordinator: Some(thread.coordinator_key()),
                previous_coordinator: None,
                moved_remote: None,
            })
        }
        _ => {
            let threads = match (
                text(params, "coordinatorProjectId"),
                text(params, "coordinatorSessionId"),
            ) {
                (Some(project_id), Some(session_id)) => {
                    list_remote_threads_for(db, &(project_id, session_id))?
                }
                _ => list_remote_threads(db)?,
            };
            Ok(RemoteThreadEndpointOutput {
                result: json!({ "threads": threads.iter().map(remote_thread_view).collect::<Vec<_>>() }),
                changed_coordinator: None,
                previous_coordinator: None,
                moved_remote: None,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, createdAt, updatedAt) VALUES ('P1', 'G1', 'x', 'x')",
            [],
        )
        .unwrap();
        db
    }

    fn params(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn a_counted_question_form_in_a_waiting_thread_is_not_an_approval() {
        let session = json!({
            "lifecycleState": "running",
            "runtimeSettings": {
                "sessionChatOpenQuestions": { "count": 1 },
                "agentActivity": { "activity": "attention" },
            },
        });
        assert_eq!(
            crate::session_chat_async_questions::pending_question_count(&session),
            0
        );
        assert_eq!(
            crate::coordinators::classify_thread_session(
                Some(&session),
                crate::coordinators::ThreadProgress {
                    resolved: false,
                    has_run: true,
                },
                "2026-10-27T00:00:00.000Z",
                false,
            ),
            crate::coordinators::ThreadState::Waiting
        );
        assert!(!crate::coordinators::thread_needs_user_approval(&session));
    }

    #[test]
    fn a_thread_on_another_computer_is_linked_reported_and_resolved_by_its_computer_and_ids() {
        let db = db();
        let linked = handle_remote_thread_endpoint(
            "/api/linkRemoteCoordinatorThread",
            &db,
            "S9l",
            &crate::security::Principal::LocalAgent,
            &params(json!({
                "coordinatorProjectId": "P1", "coordinatorSessionId": "G1",
                "serverId": "S4k", "projectId": "P7", "sessionId": "G2",
                "task": "Build it", "title": "Build it there",
            })),
        )
        .unwrap();
        assert_eq!(linked.result["globalRef"], "S4k:P7:G2");
        assert_eq!(linked.changed_coordinator, Some(("P1".into(), "G1".into())));
        let key: RemoteThreadKey = ("S4k".into(), "P7".into(), "G2".into());
        // The same ids on this computer are another session.
        assert!(
            read_remote_thread(&db, &("S9l".into(), "P7".into(), "G2".into()))
                .unwrap()
                .is_none()
        );
        assert!(record_remote_thread_progress(&db, &key, true, "working").unwrap());
        assert!(!record_remote_thread_progress(&db, &key, true, "working").unwrap());
        record_remote_thread_report(&db, &key, None, Some("m1"), "Done.").unwrap();
        let thread = read_remote_thread(&db, &key).unwrap().unwrap();
        assert!(!thread.observed_working);
        assert_eq!(thread.last_report.as_deref(), Some("Done."));
        record_remote_thread_report(&db, &key, Some("prompt:abc"), None, "Which one?").unwrap();
        assert_eq!(
            read_remote_thread(&db, &key)
                .unwrap()
                .unwrap()
                .reported_prompt_key
                .as_deref(),
            Some("prompt:abc")
        );

        let mut session = json!({ "projectId": "P1", "sessionId": "G1" });
        insert_coordinator_remote_threads(&mut session, &db, &("P1".into(), "G1".into()));
        assert_eq!(session["coordinatorRemoteThreads"][0]["serverId"], "S4k");
        assert_eq!(
            session["coordinatorRemoteThreads"][0]["threadState"],
            "working"
        );

        handle_remote_thread_endpoint(
            "/api/updateRemoteCoordinatorThread",
            &db,
            "S9l",
            &crate::security::Principal::LocalAgent,
            &params(json!({ "serverId": "S4k", "projectId": "P7", "sessionId": "G2", "action": "resolve" })),
        )
        .unwrap();
        assert_eq!(
            read_remote_thread(&db, &key).unwrap().unwrap().state(),
            "done"
        );
        let listed = handle_remote_thread_endpoint(
            "/api/listRemoteCoordinatorThreads",
            &db,
            "S9l",
            &crate::security::Principal::LocalAgent,
            &params(json!({ "coordinatorProjectId": "P1", "coordinatorSessionId": "G1" })),
        )
        .unwrap();
        assert_eq!(listed.result["threads"][0]["state"], "done");
    }

    #[test]
    fn only_a_coordinator_takes_a_thread_and_a_local_session_is_refused() {
        let db = db();
        let not_coordinator = handle_remote_thread_endpoint(
            "/api/linkRemoteCoordinatorThread",
            &db,
            "S9l",
            &crate::security::Principal::LocalAgent,
            &params(json!({
                "coordinatorProjectId": "P1", "coordinatorSessionId": "G9",
                "serverId": "S4k", "projectId": "P7", "sessionId": "G2", "onlyIfCoordinator": true,
            })),
        )
        .unwrap();
        assert_eq!(not_coordinator.result["linked"], false);
        assert!(handle_remote_thread_endpoint(
            "/api/linkRemoteCoordinatorThread",
            &db,
            "S9l",
            &crate::security::Principal::LocalAgent,
            &params(json!({
                "coordinatorProjectId": "P1", "coordinatorSessionId": "G1",
                "serverId": "S9l", "projectId": "P7", "sessionId": "G2",
            })),
        )
        .is_err());
    }

    #[test]
    fn cached_remote_threads_preserves_background_work_and_invalidates_on_change() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("state.db");
        let mut db = Connection::open(&db_path).unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        let coord: SessionKey = ("P1".into(), "G1".into());
        let key: RemoteThreadKey = ("S4k".into(), "P7".into(), "BG1".into());
        link_remote_thread(&db, &key, &coord, "Watch logs", "Watch logs").unwrap();

        // Warm the file-backed cache without backgroundWork.
        let before = cached_remote_threads_presentation_by_coordinator(&db);
        assert!(before[&coord][0].get("backgroundWork").is_none());

        // Marking background work must invalidate the cache and emit backgroundWork: true.
        assert!(note_remote_thread_background(&key, true));
        let with_bg = cached_remote_threads_presentation_by_coordinator(&db);
        assert_eq!(with_bg[&coord][0]["backgroundWork"], json!(true));

        // Resolving the remote thread hides backgroundWork even while the in-memory flag is set.
        assert!(set_remote_thread_resolved(&db, &key, true).unwrap());
        let resolved = cached_remote_threads_presentation_by_coordinator(&db);
        assert_eq!(resolved[&coord][0]["threadState"], "done");
        assert!(resolved[&coord][0].get("backgroundWork").is_none());

        // Clean up global in-memory background state.
        note_remote_thread_background(&key, false);
    }

    #[test]
    fn cached_remote_threads_does_not_poison_cache_on_sql_error() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("state.db");
        let mut db = Connection::open(&db_path).unwrap();

        // Before migrations exist, prepare_cached fails (`no such table`): must not cache empty.
        let during_error = cached_remote_threads_presentation_by_coordinator(&db);
        assert!(during_error.is_empty());

        // Run migrations and insert a row directly (without bumping write_gen) on the same path:
        // if the error had poisoned the 30s cache, this call would still return empty.
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        db.execute(
            "INSERT INTO coordinator_remote_threads (serverId, projectId, sessionId, \
             coordinatorProjectId, coordinatorSessionId, task, title, resolvedAt, \
             observedWorking, createdAt, updatedAt) \
             VALUES ('S4k', 'P7', 'G2', 'P1', 'G1', 't', 'T', NULL, 0, 'x', 'x')",
            [],
        )
        .unwrap();
        let after_recovery = cached_remote_threads_presentation_by_coordinator(&db);
        assert_eq!(
            after_recovery
                .get(&("P1".into(), "G1".into()))
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn remote_threads_write_guard_and_restore_prevent_stale_cache() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("state.db");
        let mut writer = Connection::open(&db_path).unwrap();
        writer.pragma_update(None, "journal_mode", "WAL").unwrap();
        crate::storage::run_gxserver_migrations(&mut writer).unwrap();
        let reader = Connection::open(&db_path).unwrap();

        let from: SessionKey = ("P1".into(), "G1".into());
        let to: SessionKey = ("P1".into(), "G2".into());
        let key: RemoteThreadKey = ("S4k".into(), "P7".into(), "G9".into());
        link_remote_thread(&writer, &key, &from, "Build", "Build").unwrap();

        // Warm reader's cache under `from`.
        let warmed = cached_remote_threads_presentation_by_coordinator(&reader);
        assert!(warmed.contains_key(&from));

        // While a guarded write transaction is uncommitted, another WAL reader must bypass
        // cache admission so pre-commit rows are never cached under a post-write generation.
        {
            let guard = RemoteThreadsWriteGuard::new();
            let tx = rusqlite::Transaction::new_unchecked(
                &writer,
                rusqlite::TransactionBehavior::Immediate,
            )
            .unwrap();
            tx.execute(
                "UPDATE coordinator_remote_threads SET coordinatorSessionId = 'G2' \
                 WHERE serverId = 'S4k' AND projectId = 'P7' AND sessionId = 'G9'",
                [],
            )
            .unwrap();
            let mid = cached_remote_threads_presentation_by_coordinator(&reader);
            assert!(mid.contains_key(&from));
            tx.commit().unwrap();
            drop(guard);
        }
        let after_guard = cached_remote_threads_presentation_by_coordinator(&reader);
        assert!(!after_guard.contains_key(&from));
        assert!(after_guard.contains_key(&to));

        // Restoring `to` onto `G3` must invalidate the file-backed cache immediately.
        let restored: SessionKey = ("P1".into(), "G3".into());
        super::super::restore::carry_coordinator_to_restored_session(&writer, &to, &restored)
            .unwrap();
        let after_restore = cached_remote_threads_presentation_by_coordinator(&reader);
        assert!(!after_restore.contains_key(&to));
        assert!(after_restore.contains_key(&restored));
    }
}
