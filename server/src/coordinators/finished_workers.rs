//! Which finished workers may close by themselves, and what gxserver remembers about them. The pass
//! is `server/src/server/finished_worker_runtime.rs`.
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User: "i don't like having to clean up threads like this". Of the options (Q2599 to Q2601) they
//! picked: a finished worker closes two hours after it finishes; what it still needs from them goes to
//! its coordinator first, which asks it (since 2026-12-25, left_over_points.rs; the Inbox before
//! that), then it closes; chats with no coordinator are left alone. Never one with unmerged
//! or uncommitted work, a pinned one, one with an open question or a running job, or one that was
//! opened again. This replaces the hour of quiet of GitHub #2135, answered earlier the same day. Its
//! other answer stands, for the ones that had already piled up: "Close them too, under the same
//! rules". They go a few at a time, so a first run closes no pile at once and fills no Inbox.
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! A finish is named by `resolvedAt`, which stays while a worker is done, and not by
//! `lastResolvedAt`: Ghostex can mark a done worker done again (its last work item finishes), and
//! that must not undo a keep open or count one that was opened again as newly finished.
//! SEE-ALSO: server/src/server/session_keep_open.rs (the safety check, shared with subworkers),
//! server/src/coordinators/open_points.rs (what it still needs from the user).

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use super::records::{now_iso, sql_error, SessionKey};
use crate::domain::DomainStateError;

/// Settings > Coordinators > Close finished workers.
pub const CLOSE_FINISHED_WORKERS_SETTING: &str = "closeFinishedWorkers";
/// Reads and closes a finished worker for its coordinator on another computer: `{ projectId,
/// sessionId, close }` answers `{ state: "closed" | "notYet" | "kept" | "unmerged" | "ready", reason,
/// points }`. For a connected computer's gxserver only.
pub const FINISHED_WORKERS_ENDPOINT: &str = "/api/finishedWorkers";
/// How long a worker stays open after it was marked done, and after anything last happened in it.
pub const CLOSE_AFTER_MS: i64 = 2 * 60 * 60 * 1_000;
/// The `metadata` row with the time the pass first ran with the setting on.
const SINCE_KEY: &str = "finishedWorkersSince";

/// The `metadata` row that says the old finished workers were gone through.
const OLD_MARKED_KEY: &str = "finishedWorkersOldMarked";

/// A worker's computer ('' for this one), project and session.
pub type FinishedWorkerKey = (String, String, String);

/// A worker marked done, as the pass reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinishedWorker {
    pub key: FinishedWorkerKey,
    pub coordinator: SessionKey,
    pub title: String,
    /// When it was marked done.
    pub done_at: String,
    /// It finished before the pass first ran.
    pub is_old: bool,
    pub reported_at: Option<String>,
    pub asked_for: Option<String>,
    pub held_for: Option<String>,
}

impl FinishedWorker {
    pub fn is_remote(&self) -> bool {
        !self.key.0.is_empty()
    }

    pub fn session_key(&self) -> SessionKey {
        (self.key.1.clone(), self.key.2.clone())
    }

    /// Two hours since it was marked done and since `last_active_ms`.
    pub fn is_due(&self, last_active_ms: Option<i64>, now_ms: i64) -> bool {
        iso_ms(&self.done_at).is_some_and(|done| {
            now_ms.saturating_sub(done.max(last_active_ms.unwrap_or(done))) >= CLOSE_AFTER_MS
        })
    }
}

/// Which mark [`mark_finished_worker`] writes.
#[derive(Clone, Copy, Debug)]
pub enum FinishedMark {
    Closed,
    KeepOpen,
    Asked,
    Held,
    Old,
}

fn iso_ms(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|at| at.timestamp_millis())
}

/// Since when finished workers count. The first call sets it to now; what finished before goes
/// through [`mark_old_finished_workers`] once; [`forget_finished_since`] ends it while the setting is off, so switching it on
/// later starts afresh too.
pub fn finished_since(db: &Connection) -> Result<String, DomainStateError> {
    let now = now_iso();
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?2) ON CONFLICT(key) DO NOTHING",
        params![SINCE_KEY, now],
    )
    .map_err(sql_error)?;
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [SINCE_KEY],
        |row| row.get(0),
    )
    .map_err(sql_error)
}

/// The local workers marked done by `since` whose session is still open.
pub fn list_old_finished_workers(
    db: &Connection,
    since: &str,
) -> Result<Vec<FinishedWorker>, DomainStateError> {
    let mut statement = db
        .prepare(
            r#"
            SELECT t.projectId, t.sessionId, t.coordinatorProjectId, t.coordinatorSessionId,
                   t.resolvedAt, t.reportedAt
            FROM coordinator_threads t
            JOIN sessions s ON s.projectId = t.projectId AND s.sessionId = t.sessionId
            WHERE t.resolvedAt <= ?1 AND s.lifecycleState <> 'stopped'
            "#,
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([since], |row| {
            Ok(FinishedWorker {
                key: (String::new(), row.get(0)?, row.get(1)?),
                coordinator: (row.get(2)?, row.get(3)?),
                title: String::new(),
                done_at: row.get(4)?,
                is_old: true,
                reported_at: row.get(5)?,
                asked_for: None,
                held_for: None,
            })
        })
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// Whether [`mark_old_finished_workers`] ran, which happens once.
pub fn old_finished_workers_marked(db: &Connection) -> Result<bool, DomainStateError> {
    db.query_row(
        "SELECT 1 FROM metadata WHERE key = ?1",
        [OLD_MARKED_KEY],
        |_| Ok(()),
    )
    .optional()
    .map(|found| found.is_some())
    .map_err(sql_error)
}

/// Lets `workers` close too and remembers that this was done, all or nothing, so a restart never
/// marks again: one opened or kept open later is left alone.
pub fn mark_old_finished_workers(
    db: &Connection,
    workers: &[FinishedWorker],
) -> Result<(), DomainStateError> {
    let transaction =
        Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(sql_error)?;
    for worker in workers {
        mark_finished_worker(
            &transaction,
            &worker.key,
            FinishedMark::Old,
            &worker.done_at,
        )?;
    }
    transaction
        .execute(
            "INSERT OR REPLACE INTO metadata (key, value, updatedAt) VALUES (?1, '{}', ?2)",
            params![OLD_MARKED_KEY, now_iso()],
        )
        .map_err(sql_error)?;
    transaction.commit().map_err(sql_error)
}

/// Whether finished workers close by themselves: on unless Settings turned it off.
pub fn closes_finished_workers(paths: &crate::paths::GxserverPaths) -> bool {
    crate::shared_settings_file::read_shared_settings(paths)
        .and_then(|settings| {
            settings
                .get(CLOSE_FINISHED_WORKERS_SETTING)
                .and_then(serde_json::Value::as_bool)
        })
        .unwrap_or(true)
}

pub fn forget_finished_since(db: &Connection) -> Result<(), DomainStateError> {
    db.execute("DELETE FROM metadata WHERE key = ?1", [SINCE_KEY])
        .map(|_| ())
        .map_err(sql_error)
}

/// The workers marked done after `since`, on this computer and on others, oldest first, then the old
/// ones that may close too ([`mark_old_finished_workers`]). Without the ones that closed after this finish (one that is open again was opened by someone) and the ones
/// marked done with keep open.
pub fn list_finished_workers(
    db: &Connection,
    since: &str,
) -> Result<Vec<FinishedWorker>, DomainStateError> {
    let mut statement = db
        .prepare_cached(
            r#"
            SELECT d.*, f.askedFor, f.heldFor, d.doneAt <= ?1 AS isOld
            FROM (
              SELECT '' AS serverId, t.projectId, t.sessionId, t.coordinatorProjectId, t.coordinatorSessionId,
                     COALESCE(s.title, '') AS title, t.resolvedAt AS doneAt, t.reportedAt
              FROM coordinator_threads t
              LEFT JOIN sessions s ON s.projectId = t.projectId AND s.sessionId = t.sessionId
              WHERE t.resolvedAt IS NOT NULL
              UNION ALL
              SELECT serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId,
                     title, resolvedAt, reportedAt
              FROM coordinator_remote_threads WHERE resolvedAt IS NOT NULL
            ) d
            LEFT JOIN finished_workers f
              ON f.serverId = d.serverId AND f.projectId = d.projectId AND f.sessionId = d.sessionId
            WHERE (d.doneAt > ?1 OR f.oldFor IS d.doneAt)
              AND f.closedFor IS NOT d.doneAt AND f.keepOpenFor IS NOT d.doneAt
            ORDER BY isOld, d.doneAt
            "#,
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([since], |row| {
            Ok(FinishedWorker {
                key: (row.get(0)?, row.get(1)?, row.get(2)?),
                coordinator: (row.get(3)?, row.get(4)?),
                title: row.get(5)?,
                done_at: row.get(6)?,
                reported_at: row.get(7)?,
                asked_for: row.get(8)?,
                held_for: row.get(9)?,
                is_old: row.get(10)?,
            })
        })
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// The Mark Done a worker stands on now; `None` once it was reopened or unlinked.
pub fn done_at_now(
    db: &Connection,
    key: &FinishedWorkerKey,
) -> Result<Option<String>, DomainStateError> {
    let (sql, server) = if key.0.is_empty() {
        (
            "SELECT resolvedAt FROM coordinator_threads WHERE ?1 = '' AND projectId = ?2 AND sessionId = ?3 AND resolvedAt IS NOT NULL",
            "",
        )
    } else {
        (
            "SELECT resolvedAt FROM coordinator_remote_threads WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3 AND resolvedAt IS NOT NULL",
            key.0.as_str(),
        )
    };
    db.query_row(sql, params![server, key.1, key.2], |row| row.get(0))
        .optional()
        .map_err(sql_error)
}

pub fn mark_finished_worker(
    db: &Connection,
    key: &FinishedWorkerKey,
    mark: FinishedMark,
    done_at: &str,
) -> Result<(), DomainStateError> {
    let column = match mark {
        FinishedMark::Closed => "closedFor",
        FinishedMark::KeepOpen => "keepOpenFor",
        FinishedMark::Asked => "askedFor",
        FinishedMark::Held => "heldFor",
        FinishedMark::Old => "oldFor",
    };
    db.execute(
        &format!(
            "INSERT INTO finished_workers (serverId, projectId, sessionId, {column}, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(serverId, projectId, sessionId) DO UPDATE SET {column} = excluded.{column}, updatedAt = excluded.updatedAt"
        ),
        params![key.0, key.1, key.2, done_at, now_iso()],
    )
    .map(|_| ())
    .map_err(sql_error)
}

/// A worker just marked done with keep open: it stays until it finishes again.
pub fn keep_finished_worker_open(
    db: &Connection,
    key: &FinishedWorkerKey,
) -> Result<(), DomainStateError> {
    match done_at_now(db, key)? {
        Some(done_at) => mark_finished_worker(db, key, FinishedMark::KeepOpen, &done_at),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::records::{link_thread, set_thread_resolved};
    use super::super::remote_threads::{link_remote_thread, set_remote_thread_resolved};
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

    fn local(session: &str) -> FinishedWorkerKey {
        (String::new(), "P1".into(), session.into())
    }

    fn finish(db: &Connection, session: &str) {
        std::thread::sleep(std::time::Duration::from_millis(3));
        link_thread(db, "P1", session, "P1", "G1", "task").unwrap();
        set_thread_resolved(db, "P1", session, false).unwrap();
        set_thread_resolved(db, "P1", session, true).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
    }

    fn sessions(db: &Connection, since: &str) -> Vec<String> {
        list_finished_workers(db, since)
            .unwrap()
            .into_iter()
            .map(|worker| worker.key.2)
            .collect()
    }

    #[test]
    fn workers_finished_before_the_first_run_are_never_listed() {
        let db = db();
        for number in 0..300 {
            link_thread(&db, "P1", &format!("old{number}"), "P1", "G1", "task").unwrap();
            set_thread_resolved(&db, "P1", &format!("old{number}"), true).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(3));
        let since = finished_since(&db).unwrap();
        assert_eq!(sessions(&db, &since), Vec::<String>::new());
        finish(&db, "new");
        assert_eq!(finished_since(&db).unwrap(), since);
        assert_eq!(sessions(&db, &since), ["new"]);

        // Off and on again starts afresh.
        forget_finished_since(&db).unwrap();
        let again = finished_since(&db).unwrap();
        assert_eq!(sessions(&db, &again), Vec::<String>::new());
    }

    #[test]
    fn old_ones_that_were_gone_through_once_come_after_the_new_ones() {
        let db = db();
        finish(&db, "old");
        finish(&db, "kept");
        let since = finished_since(&db).unwrap();
        assert!(!old_finished_workers_marked(&db).unwrap());
        let mut old = list_finished_workers(&db, "").unwrap();
        old.retain(|worker| worker.key.2 == "old");
        mark_old_finished_workers(&db, &old).unwrap();
        assert!(old_finished_workers_marked(&db).unwrap());
        finish(&db, "new");
        let listed = list_finished_workers(&db, &since).unwrap();
        let found: Vec<_> = listed
            .iter()
            .map(|worker| (worker.key.2.as_str(), worker.is_old))
            .collect();
        assert_eq!(found, [("new", false), ("old", true)]);

        // Opened again and finished again, it is a new one.
        finish(&db, "old");
        assert!(list_finished_workers(&db, &since)
            .unwrap()
            .iter()
            .all(|worker| !worker.is_old));
    }

    #[test]
    fn a_worker_is_due_two_hours_after_its_finish_and_its_last_activity() {
        let db = db();
        let since = finished_since(&db).unwrap();
        finish(&db, "G2");
        let worker = list_finished_workers(&db, &since).unwrap().remove(0);
        let done = iso_ms(&worker.done_at).unwrap();
        assert!(!worker.is_due(None, done + CLOSE_AFTER_MS - 1));
        assert!(worker.is_due(None, done + CLOSE_AFTER_MS));
        assert!(worker.is_due(Some(done - 5_000), done + CLOSE_AFTER_MS));
        assert!(!worker.is_due(Some(done + 60_000), done + CLOSE_AFTER_MS));
    }

    #[test]
    fn one_opened_again_or_kept_open_stays_until_it_finishes_again() {
        let db = db();
        let since = finished_since(&db).unwrap();
        finish(&db, "G2");
        let done_at = done_at_now(&db, &local("G2")).unwrap().unwrap();
        mark_finished_worker(&db, &local("G2"), FinishedMark::Closed, &done_at).unwrap();
        assert_eq!(sessions(&db, &since), Vec::<String>::new());

        // Its coordinator picks it up: not finished until it is marked done again.
        set_thread_resolved(&db, "P1", "G2", false).unwrap();
        assert_eq!(sessions(&db, &since), Vec::<String>::new());
        assert_eq!(done_at_now(&db, &local("G2")).unwrap(), None);
        finish(&db, "G2");
        assert_eq!(sessions(&db, &since), ["G2"]);

        keep_finished_worker_open(&db, &local("G2")).unwrap();
        assert_eq!(sessions(&db, &since), Vec::<String>::new());
        // Marked done again while it is done, as Ghostex does when its last work item finishes.
        std::thread::sleep(std::time::Duration::from_millis(3));
        set_thread_resolved(&db, "P1", "G2", true).unwrap();
        assert_eq!(sessions(&db, &since), Vec::<String>::new());
        finish(&db, "G2");
        assert_eq!(sessions(&db, &since), ["G2"]);
    }

    #[test]
    fn a_worker_on_another_computer_is_listed_with_its_computer() {
        let db = db();
        let since = finished_since(&db).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        let key = ("S9l".to_string(), "P7".to_string(), "G7".to_string());
        link_remote_thread(&db, &key, &("P1".into(), "G1".into()), "task", "Fix it").unwrap();
        assert_eq!(sessions(&db, &since), Vec::<String>::new());
        set_remote_thread_resolved(&db, &key, true).unwrap();
        let worker = list_finished_workers(&db, &since).unwrap().remove(0);
        assert!(worker.is_remote());
        assert_eq!(
            (worker.key.clone(), worker.title.as_str()),
            (key.clone(), "Fix it")
        );
        assert_eq!(done_at_now(&db, &key).unwrap(), Some(worker.done_at));
    }
}
