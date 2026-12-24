//! Threads Ghostex marked done by itself (their last work item finished, or their report settled
//! everything), remembered so their sessions close too, as the ones a coordinator marks done do
//! (server/finished_thread_close.rs).
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! GitHub #2135: only `coordinator resolve` and Mark Thread Done closed a session, so every thread that was marked done by itself stayed under its coordinator's "older threads" for good. The user's answers: such a thread closes after an hour of quiet, and for the done threads that had already piled up before this existed, "Close them too, under the same rules". So once per gxserver, at the first start that knows these marks, the threads that were done by then and still have an open session get the same mark (server/finished_thread_backlog.rs), and the same checks decide.
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! Closing works from this mark and never from "done and still open": a coordinator keeps a done thread open on purpose with `--keep-open`, which leaves no mark. A mark names the moment the thread was marked done, so one left behind while an older Ghostex ran says nothing about a thread that was reopened and marked done again there.

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::json;

use super::records::{set_thread_resolved, sql_error, SessionKey};
use crate::domain::DomainStateError;

const KEY_PREFIX: &str = "finishedByItself:";
/// The row that says the threads done before the first start with marks have theirs.
const OLD_THREADS_MARKED_KEY: &str = "finishedByItselfOldThreadsMarked";

/// A done thread whose session is still open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenDoneThread {
    pub key: SessionKey,
    pub coordinator: SessionKey,
    /// When it was last marked done.
    pub done_at: String,
}

fn metadata_key(project_id: &str, session_id: &str) -> String {
    format!("{KEY_PREFIX}{project_id}:{session_id}")
}

fn write_mark(db: &Connection, key: &SessionKey, done_at: &str) -> Result<(), DomainStateError> {
    super::playbook::write_metadata(
        db,
        &metadata_key(&key.0, &key.1),
        &json!({ "doneAt": done_at }),
    )
}

/// When the thread was last marked done; `None` when it is not done.
fn done_at(db: &Connection, key: &SessionKey) -> Result<Option<String>, DomainStateError> {
    db.query_row(
        "SELECT COALESCE(lastResolvedAt, resolvedAt) FROM coordinator_threads WHERE projectId = ?1 AND sessionId = ?2 AND resolvedAt IS NOT NULL",
        params![key.0, key.1],
        |row| row.get(0),
    )
    .optional()
    .map_err(sql_error)
}

/// Marks a thread done on Ghostex's own judgement, so its session closes once nothing is left in it.
/// One that was already done keeps what was decided then: a thread its coordinator left open stays.
pub fn set_thread_finished_by_itself(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<bool, DomainStateError> {
    let key = (project_id.to_string(), session_id.to_string());
    let closes = done_at(db, &key)?.is_none() || finished_by_itself_still_holds(db, &key)?;
    let changed = set_thread_resolved(db, project_id, session_id, true)?;
    if let Some(done_at) = done_at(db, &key)?.filter(|_| changed && closes) {
        write_mark(db, &key, &done_at)?;
    }
    Ok(changed)
}

/// Any other change of a thread's done state is someone's own decision, and ends the mark.
pub fn forget_finished_by_itself(db: &Connection, project_id: &str, session_id: &str) {
    let _ = db.execute(
        "DELETE FROM metadata WHERE key = ?1",
        [metadata_key(project_id, session_id)],
    );
}

/// Whether the thread's mark is about the last time it was marked done.
pub fn finished_by_itself_still_holds(
    db: &Connection,
    key: &SessionKey,
) -> Result<bool, DomainStateError> {
    let mark = super::playbook::read_metadata(db, &metadata_key(&key.0, &key.1))?;
    let done_at = done_at(db, key)?;
    Ok(done_at.is_some() && mark["doneAt"].as_str() == done_at.as_deref())
}

/// The marked threads whose session has not closed yet, in a steady order.
pub fn list_finished_by_itself(db: &Connection) -> Vec<SessionKey> {
    let Ok(mut statement) =
        db.prepare("SELECT key FROM metadata WHERE key >= ?1 AND key < ?2 ORDER BY key")
    else {
        return Vec::new();
    };
    let end = format!("{};", KEY_PREFIX.trim_end_matches(':'));
    let rows = statement
        .query_map([KEY_PREFIX, end.as_str()], |row| row.get::<_, String>(0))
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    rows.iter()
        .filter_map(|key| {
            let (project_id, session_id) = key.strip_prefix(KEY_PREFIX)?.split_once(':')?;
            Some((project_id.to_string(), session_id.to_string()))
        })
        .collect()
}

/// Whether the threads done before marks existed were given theirs, which happens once.
pub fn old_finished_threads_marked(db: &Connection) -> Result<bool, DomainStateError> {
    db.query_row(
        "SELECT 1 FROM metadata WHERE key = ?1",
        [OLD_THREADS_MARKED_KEY],
        |_| Ok(()),
    )
    .optional()
    .map(|found| found.is_some())
    .map_err(sql_error)
}

/// The threads marked done before `before` whose session is still open.
pub fn list_open_done_threads(
    db: &Connection,
    before: &str,
) -> Result<Vec<OpenDoneThread>, DomainStateError> {
    let mut statement = db
        .prepare(
            r#"
            SELECT threads.projectId, threads.sessionId, threads.coordinatorProjectId,
                   threads.coordinatorSessionId,
                   COALESCE(threads.lastResolvedAt, threads.resolvedAt) AS doneAt
            FROM coordinator_threads AS threads
            JOIN sessions USING (projectId, sessionId)
            WHERE threads.resolvedAt IS NOT NULL
              AND sessions.lifecycleState <> 'stopped'
              AND doneAt < ?1
            ORDER BY threads.projectId, threads.sessionId
            "#,
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([before], |row| {
            Ok(OpenDoneThread {
                key: (row.get(0)?, row.get(1)?),
                coordinator: (row.get(2)?, row.get(3)?),
                done_at: row.get(4)?,
            })
        })
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// Gives `threads` their marks and records that this was done, in one step, so a restart finds
/// either none of it or all of it. One that was reopened or marked done again since it was listed
/// gets none.
pub fn mark_old_finished_threads(
    db: &Connection,
    threads: &[OpenDoneThread],
) -> Result<(), DomainStateError> {
    let transaction =
        Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(sql_error)?;
    for thread in threads {
        if done_at(&transaction, &thread.key)?.as_deref() == Some(thread.done_at.as_str()) {
            write_mark(&transaction, &thread.key, &thread.done_at)?;
        }
    }
    super::playbook::write_metadata(&transaction, OLD_THREADS_MARKED_KEY, &json!({}))?;
    transaction.commit().map_err(sql_error)
}
