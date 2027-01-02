//! The commands kept now: the rows of `session_kept_commands` and the same list in memory, which
//! is what every reader without a database asks.

use std::sync::{LazyLock, Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};

use super::now_ms;
use crate::domain::DomainStateError;
use crate::platform::process_start::start_identity;
use crate::session_chat_queue::{sql_error, with_write_tx};

/// How long an ended command's row and folder stay.
const KEEP_ENDED_MS: i64 = 7 * 24 * 3_600_000;

/// A process that is never mistaken for a later one with its pid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Process {
    pub(super) pid: u32,
    pub(super) birth: String,
}

impl Process {
    pub(super) fn of(pid: u32) -> Option<Self> {
        start_identity(pid).map(|birth| Self { pid, birth })
    }

    pub(super) fn is_there(&self) -> bool {
        start_identity(self.pid).as_ref() == Some(&self.birth)
    }

    fn from_columns(pid: Option<i64>, birth: Option<String>) -> Option<Self> {
        Some(Self {
            pid: u32::try_from(pid?).ok()?,
            birth: birth?,
        })
    }
}

/// Who ended a command before it was done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopBy {
    /// The agent that left it, with `ghostex wait cancel`.
    Agent,
    /// The stop in the chat.
    User,
    /// Its chat was closed.
    Closed,
    /// Its chat no longer exists, so nobody is left to tell.
    Gone,
    /// Its chat goes on on another computer or with another agent.
    Moved,
    /// Ghostex was quit with its background service.
    Quit,
}

impl StopBy {
    const ALL: [(Self, &'static str); 6] = [
        (Self::Agent, "agent"),
        (Self::User, "user"),
        (Self::Closed, "closed"),
        (Self::Gone, "gone"),
        (Self::Moved, "moved"),
        (Self::Quit, "quit"),
    ];

    fn word(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(by, _)| *by == self)
            .map_or("", |(_, word)| word)
    }

    fn from_word(word: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, known)| *known == word)
            .map(|(by, _)| *by)
    }
}

#[derive(Clone, Debug)]
pub(super) struct Kept {
    pub(super) id: String,
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) bot_id: Option<String>,
    pub(super) reason: String,
    /// Only once its runner is known; until then nothing runs.
    pub(super) runner: Option<Process>,
    pub(super) stop: Option<(StopBy, i64)>,
    pub(super) started_at_ms: i64,
    pub(super) until_ms: i64,
}

impl Kept {
    pub(super) fn is_of(&self, project_id: &str, session_id: &str) -> bool {
        self.project_id == project_id && self.session_id == session_id
    }

    /// The same words as an ordinary `ghostex wait` (coordinators/task_wait.rs).
    fn detail(&self) -> String {
        format!(
            "Waiting on: {} (until {})",
            self.reason,
            crate::network_status::local_clock(self.until_ms)
        )
    }
}

static KEPTS: LazyLock<Mutex<Vec<Kept>>> = LazyLock::new(Default::default);

/// Keep insertions and removals together with their changes to the list. A load between
/// them would duplicate a new row or bring back a removed one. Never take this lock
/// inside a write transaction.
static ROWS_AND_LIST: Mutex<()> = Mutex::new(());

fn rows_and_list() -> MutexGuard<'static, ()> {
    ROWS_AND_LIST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn kepts() -> MutexGuard<'static, Vec<Kept>> {
    KEPTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn active() -> Vec<Kept> {
    kepts().clone()
}

pub(super) fn of_session(project_id: &str, session_id: &str) -> Vec<Kept> {
    let mut of: Vec<Kept> = kepts()
        .iter()
        .filter(|kept| kept.is_of(project_id, session_id))
        .cloned()
        .collect();
    of.sort_by_key(|kept| kept.started_at_ms);
    of
}

/// Whether `id` names a kept command of this chat.
pub(crate) fn is_kept_id(project_id: &str, session_id: &str, id: &str) -> bool {
    kepts()
        .iter()
        .any(|kept| kept.id == id && kept.is_of(project_id, session_id))
}

/// Whether the chat has a command running that Ghostex keeps.
pub(crate) fn has_any(project_id: &str, session_id: &str) -> bool {
    kepts()
        .iter()
        .any(|kept| kept.runner.is_some() && kept.is_of(project_id, session_id))
}

/// A move must take every result the chat is owed, including a Stop no
/// longer visible in the list. Cancelled commands never send a message.
pub(super) fn owes_result(project_id: &str, session_id: &str) -> bool {
    kepts().iter().any(|kept| {
        kept.is_of(project_id, session_id)
            && !matches!(kept.stop, Some((StopBy::Agent | StopBy::Gone, _)))
    })
}

/// What the chat waits on, for the coordinator's panel and for everything that asks a quiet chat
/// how it is: of several the one that may take longest.
pub(crate) fn detail(project_id: &str, session_id: &str) -> Option<String> {
    kepts()
        .iter()
        .filter(|kept| kept.runner.is_some() && kept.is_of(project_id, session_id))
        .max_by_key(|kept| kept.until_ms)
        .map(Kept::detail)
}

/// GBots with a kept command, as `coordinators::task_wait::bots` lists them.
pub(crate) fn bots() -> Vec<Value> {
    kepts()
        .iter()
        .filter(|kept| kept.runner.is_some())
        .filter_map(|kept| {
            Some(json!({
                "botId": kept.bot_id.as_ref()?,
                "projectId": kept.project_id,
                "sessionId": kept.session_id,
                "detail": kept.detail(),
                "until": kept.until_ms,
            }))
        })
        .collect()
}

const COLUMNS: &str = "commandId, projectId, sessionId, botId, reason, runnerPid, runnerBirth, \
     stopBy, stopAtMs, startedAtMs, untilMs";

fn from_row(row: &Row<'_>) -> rusqlite::Result<Kept> {
    let stop_by: Option<String> = row.get(7)?;
    Ok(Kept {
        id: row.get(0)?,
        project_id: row.get(1)?,
        session_id: row.get(2)?,
        bot_id: row.get(3)?,
        reason: row.get(4)?,
        runner: Process::from_columns(row.get(5)?, row.get(6)?),
        stop: stop_by
            .as_deref()
            .and_then(StopBy::from_word)
            .zip(row.get(8)?),
        started_at_ms: row.get(9)?,
        until_ms: row.get(10)?,
    })
}

/// Takes the rows as the database has them into memory: at the start, what an earlier gxserver
/// left, and on every look again. Nothing here holds the list while it waits for the database,
/// which a writer that asks for the list would wait on for good.
pub(super) fn load(db: &Connection) -> Result<Vec<Kept>, DomainStateError> {
    let _both = rows_and_list();
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM session_kept_commands WHERE state != 'ended'"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], from_row)
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(sql_error)?;
    let mut kepts = kepts();
    for row in &rows {
        kepts.retain(|kept| kept.id != row.id);
        kepts.push(row.clone());
    }
    Ok(rows)
}

fn in_memory(id: &str, write: impl FnOnce(&mut Kept)) {
    if let Some(kept) = kepts().iter_mut().find(|kept| kept.id == id) {
        write(kept);
    }
}

/// Keeps a command that is about to start. Nothing runs yet.
pub(super) fn add(db: &Connection, kept: Kept, most: usize) -> Result<(), DomainStateError> {
    let _both = rows_and_list();
    let added = db
        .execute(
            "INSERT INTO session_kept_commands \
             (commandId, projectId, sessionId, botId, reason, state, startedAtMs, untilMs) \
             SELECT ?1, ?2, ?3, ?4, ?5, 'starting', ?6, ?7 \
             WHERE (SELECT COUNT(*) FROM session_kept_commands \
                    WHERE projectId = ?2 AND sessionId = ?3 AND state != 'ended') < ?8",
            params![
                kept.id,
                kept.project_id,
                kept.session_id,
                kept.bot_id,
                kept.reason,
                kept.started_at_ms,
                kept.until_ms,
                most as i64,
            ],
        )
        .map_err(sql_error)?;
    if added == 0 {
        return Err(DomainStateError::bad_request(format!(
            "This chat already has {most} commands running with --wake-me. Wait for one to end, or stop one: `ghostex wait list`."
        )));
    }
    kepts().push(kept);
    Ok(())
}

/// Whether the command was still waiting for its runner.
pub(super) fn set_runner(
    db: &Connection,
    id: &str,
    runner: Process,
) -> Result<bool, DomainStateError> {
    let _both = rows_and_list();
    if super::watch::is_quitting() {
        return Ok(false);
    }
    let changed = db
        .execute(
            "UPDATE session_kept_commands SET state = 'running', runnerPid = ?2, runnerBirth = ?3 \
             WHERE commandId = ?1 AND state = 'starting' AND stopBy IS NULL",
            params![id, runner.pid, runner.birth],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        // A concurrent Stop (including one inside a restore transaction) can have
        // recorded the request before the in-memory list had a runner to signal.
        let mut stopped = false;
        in_memory(id, |kept| {
            stopped = kept.stop.is_some();
            kept.runner = Some(runner.clone());
        });
        if stopped {
            super::watch::ask_to_end(&runner);
            return Ok(false);
        }
    }
    Ok(changed > 0)
}

/// Ignore a stale request to drop a reservation if a runner has since registered.
pub(super) fn forget(db: &Connection, id: &str) -> Result<bool, DomainStateError> {
    let _both = rows_and_list();
    let removed = db
        .execute(
            "DELETE FROM session_kept_commands WHERE commandId = ?1 AND state = 'starting'",
            [id],
        )
        .map_err(sql_error)?
        > 0;
    if removed {
        kepts().retain(|row| row.id != id);
    }
    Ok(removed)
}

/// The chat and stop reason may have changed during the watcher's pass. Read
/// both in the same transaction that ends the command and delivers its message.
pub(super) fn end<T>(
    db: &Connection,
    id: &str,
    deliver: impl FnOnce(&Connection, &Kept) -> Result<T, DomainStateError>,
) -> Result<Option<T>, DomainStateError> {
    let _both = rows_and_list();
    if super::watch::is_quitting() {
        return Ok(None);
    }
    let ended = with_write_tx(db, |db| {
        let row = db
            .query_row(
                &format!(
                    "UPDATE session_kept_commands SET state = 'ended', endedAtMs = ?2 \
                          WHERE commandId = ?1 AND state = 'running' RETURNING {COLUMNS}"
                ),
                params![id, now_ms()],
                from_row,
            )
            .optional()
            .map_err(sql_error)?;
        row.map(|current| deliver(db, &current)).transpose()
    })?;
    if ended.is_some() {
        kepts().retain(|other| other.id != id);
    }
    Ok(ended)
}

/// Asks one command to end. Its message, if it gets one, comes once it has ended (`watch.rs`).
/// Whether it is kept and nobody had asked before.
pub(crate) fn stop(db: &Connection, id: &str, by: StopBy) -> Result<bool, DomainStateError> {
    let at = now_ms();
    let first = db
        .execute(
            "UPDATE session_kept_commands SET stopBy = ?2, stopAtMs = ?3 \
             WHERE commandId = ?1 AND state != 'ended' AND stopBy IS NULL",
            params![id, by.word(), at],
        )
        .map_err(sql_error)?
        > 0;
    if first {
        let mut runner = None;
        in_memory(id, |kept| {
            kept.stop = Some((by, at));
            runner.clone_from(&kept.runner);
        });
        if let Some(runner) = runner {
            super::watch::ask_to_end(&runner);
        }
        super::watch::look_again();
    }
    Ok(first)
}

/// Asks every command of the chat to end; how many there are.
pub(crate) fn stop_all(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    by: StopBy,
) -> Result<usize, DomainStateError> {
    let mut stopped = 0;
    for kept in of_session(project_id, session_id) {
        if stop(db, &kept.id, by)? {
            stopped += 1;
        }
    }
    Ok(stopped)
}

/// Asks every command of this computer to end: Ghostex is quit with its background service. Their
/// chats are told at the next start.
pub(crate) fn stop_everything(db: &Connection) {
    // Finish any registration or delivery already in progress before taking the last list.
    let commands = {
        let _both = rows_and_list();
        super::watch::leave_to_next_start();
        active()
    };
    for kept in commands {
        if !matches!(stop(db, &kept.id, StopBy::Quit), Ok(true)) {
            if let Some(runner) = &kept.runner {
                super::watch::ask_to_end(runner);
            }
        }
    }
}

/// A closed chat came back as a new session: its commands and their results follow it.
pub(crate) fn follow_restored(
    db: &Connection,
    from: (&str, &str),
    to: (&str, &str),
) -> Result<(), DomainStateError> {
    // Closing and reopening can both happen between two passes of the watcher.
    stop_all(db, from.0, from.1, StopBy::Closed)?;
    db.execute(
        "UPDATE session_kept_commands SET projectId = ?3, sessionId = ?4 \
         WHERE projectId = ?1 AND sessionId = ?2 AND state != 'ended'",
        params![from.0, from.1, to.0, to.1],
    )
    .map_err(sql_error)?;
    for kept in of_session(from.0, from.1) {
        in_memory(&kept.id, |kept| {
            kept.project_id = to.0.to_string();
            kept.session_id = to.1.to_string();
        });
    }
    Ok(())
}

/// Removes the rows of commands that ended a week ago; their ids, for their folders.
pub(super) fn take_old(db: &Connection) -> Result<Vec<String>, DomainStateError> {
    let before = now_ms() - KEEP_ENDED_MS;
    let mut statement = db
        .prepare(
            "DELETE FROM session_kept_commands WHERE state = 'ended' AND endedAtMs < ?1 \
             RETURNING commandId",
        )
        .map_err(sql_error)?;
    let ids = statement
        .query_map([before], |row| row.get(0))
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(sql_error)?;
    Ok(ids)
}

/// Every command there is a row for.
pub(super) fn all_ids(db: &Connection) -> Result<Vec<String>, DomainStateError> {
    let mut statement = db
        .prepare("SELECT commandId FROM session_kept_commands")
        .map_err(sql_error)?;
    let ids = statement
        .query_map([], |row| row.get(0))
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(sql_error)?;
    Ok(ids)
}

/// As in a gxserver that has just started.
#[cfg(test)]
pub(super) fn forget_memory((project_id, session_id): &(String, String)) {
    kepts().retain(|kept| !kept.is_of(project_id, session_id));
}
