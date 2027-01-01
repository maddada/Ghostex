//! A coordinator's workers when it moves: they stay on their computers and report to it there.
//!
//! CDXC:Coordinators 2026-12-29 DECISION:
//! User, of the workers of a coordinator that moves: "they stay and we say this in the notice. but
//! all new workers should be launched on that machine we moved to by default unless user specifies
//! instructions how to start on another machine". So a worker here becomes a worker on another
//! computer for the coordinator there, and one that was there already becomes its own computer's.
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! The computer it goes to leads the workers from the moment it opens, so it makes its links from
//! the pack, in the same write. The old computer may hear of that days later and only lets its own
//! rows go then. What a worker said before the move was reported before it, so its last reply and
//! the time of it go along: else the new computer would report that reply again, or not report one
//! that came while the coordinator was on its way.

use std::collections::HashMap;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::ledger::Place;
use super::{internal, Key, Result};
use crate::coordinators::{
    self, now_iso, CoordinatorThreadsWriteGuard, RemoteThreadsWriteGuard,
    REMOTE_COORDINATOR_THREAD_KEY,
};
use crate::domain::DomainRepository;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Worker {
    pub(super) server_id: String,
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) title: String,
    pub(super) task: String,
    pub(super) resolved_at: Option<String>,
    observed_working: bool,
    reported_at: Option<String>,
    reported_prompt_key: Option<String>,
    last_report: Option<String>,
    last_state: Option<String>,
    reported_message_id: Option<String>,
    checked_activity_ms: Option<i64>,
    created_at: String,
    /// What it told the coordinator it waits for, and whether it knows how to tell
    /// (coordinators/worker_words.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    words: Option<Value>,
}

/// What a worker on this computer shows to one that watches it from elsewhere.
#[derive(Clone, Debug, Default)]
pub(crate) struct Shown {
    pub(crate) title: String,
    /// The id and words of its last reply.
    pub(crate) reply: Option<(Option<String>, String)>,
    /// When it last did something, by this computer's clock.
    pub(crate) activity_ms: Option<i64>,
}

impl Worker {
    pub(super) fn is_open(&self) -> bool {
        self.resolved_at.is_none()
    }

    /// Where a coordinator on the computer `server_id` keeps its words.
    fn words_key(&self, server_id: &str) -> Key {
        if self.server_id == server_id {
            return (self.project_id.clone(), self.session_id.clone());
        }
        coordinators::remote_words_key(&(
            self.server_id.clone(),
            self.project_id.clone(),
            self.session_id.clone(),
        ))
    }

    pub(super) fn began_after(&self, time: &str) -> bool {
        self.created_at.as_str() > time
    }
}

/// The coordinator's workers, here and elsewhere, as another computer keeps them.
pub(super) fn read(
    db: &Connection,
    server_id: &str,
    key: &Key,
    shown: &HashMap<Key, Shown>,
) -> Result<Vec<Worker>> {
    let mut statement = db
        .prepare(
            "SELECT projectId, sessionId, task, resolvedAt, observedWorking, reportedAt, \
             reportedPromptKey, lastReport, createdAt FROM coordinator_threads \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 ORDER BY rowid",
        )
        .map_err(internal)?;
    let here = statement
        .query_map(params![key.0, key.1], |row| {
            Ok(Worker {
                server_id: server_id.to_string(),
                project_id: row.get(0)?,
                session_id: row.get(1)?,
                task: row.get(2)?,
                resolved_at: row.get(3)?,
                observed_working: row.get(4)?,
                reported_at: row.get(5)?,
                reported_prompt_key: row.get(6)?,
                last_report: row.get(7)?,
                created_at: row.get(8)?,
                ..Worker::default()
            })
        })
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?;
    let mut workers: Vec<Worker> = here
        .into_iter()
        .map(|mut worker| {
            let its = (worker.project_id.clone(), worker.session_id.clone());
            let seen = shown.get(&its).cloned().unwrap_or_default();
            worker.title = seen.title;
            if worker.reported_at.is_none() || worker.observed_working {
                return worker;
            }
            match seen.reply {
                // A turn that ended since the last look here. Marked as working, it is one that
                // has to be reported there (server/coordinator_remote_runtime.rs `finished_reply`).
                Some((_, words)) if !said_already(worker.last_report.as_deref(), &words) => {
                    worker.observed_working = true;
                }
                reply => {
                    worker.reported_message_id = reply.and_then(|(id, _)| id);
                    worker.checked_activity_ms = seen.activity_ms;
                }
            }
            worker
        })
        .collect();
    let mut statement = db
        .prepare(
            "SELECT serverId, projectId, sessionId, title, task, resolvedAt, observedWorking, \
             reportedAt, reportedPromptKey, lastReport, lastState, reportedMessageId, \
             checkedActivityMs, createdAt FROM coordinator_remote_threads \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 ORDER BY rowid",
        )
        .map_err(internal)?;
    let elsewhere = statement
        .query_map(params![key.0, key.1], |row| {
            Ok(Worker {
                server_id: row.get(0)?,
                project_id: row.get(1)?,
                session_id: row.get(2)?,
                title: row.get(3)?,
                task: row.get(4)?,
                resolved_at: row.get(5)?,
                observed_working: row.get(6)?,
                reported_at: row.get(7)?,
                reported_prompt_key: row.get(8)?,
                last_report: row.get(9)?,
                last_state: row.get(10)?,
                reported_message_id: row.get(11)?,
                checked_activity_ms: row.get(12)?,
                created_at: row.get(13)?,
                words: None,
            })
        })
        .map_err(internal)?;
    for worker in elsewhere {
        workers.push(worker.map_err(internal)?);
    }
    let mut words = coordinators::words_to_take_along(db);
    for worker in &mut workers {
        worker.words = words.remove(&worker.words_key(server_id));
    }
    Ok(workers)
}

/// Whether the last report, of which only the start is kept, was this reply. A worker linked while
/// it had nothing to do was never reported, and its earlier words are no news.
fn said_already(last_report: Option<&str>, reply: &str) -> bool {
    const ENOUGH: usize = 200;
    let start = |text: &str| -> String {
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        words.chars().take(ENOUGH).collect()
    };
    last_report.is_none_or(|report| start(report) == start(reply))
}

/// Adds which workers there are, and which are done, to `seal`. How far one is changes all the
/// time and is read anew where the coordinator goes.
pub(super) fn seal(workers: &[Worker], seal: &mut sha2::Sha256) {
    for worker in workers {
        let kept = json!([
            worker.server_id,
            worker.project_id,
            worker.session_id,
            worker.task,
            worker.resolved_at,
        ]);
        sha2::Digest::update(seal, kept.to_string().as_bytes());
    }
}

/// Links them to the coordinator that opens here in the chat `key`, in that same transaction. One
/// that another coordinator here has already stays with it. Answers how many of them have one.
pub(super) fn link_here(
    db: &Connection,
    server_id: &str,
    key: &Key,
    workers: &[Worker],
) -> Result<usize> {
    let _threads = CoordinatorThreadsWriteGuard::new();
    let _remote_threads = RemoteThreadsWriteGuard::new();
    let repository = DomainRepository::new(db, server_id);
    let now = now_iso();
    for worker in workers {
        let its_words = worker.words_key(server_id);
        if worker.server_id == server_id {
            let linked = db
                .execute(
                    "INSERT INTO coordinator_threads (projectId, sessionId, coordinatorProjectId, \
                 coordinatorSessionId, task, resolvedAt, observedWorking, reportedAt, \
                 reportedPromptKey, lastReport, createdAt, updatedAt) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
                 ON CONFLICT(projectId, sessionId) DO NOTHING",
                    params![
                        worker.project_id,
                        worker.session_id,
                        key.0,
                        key.1,
                        worker.task,
                        worker.resolved_at,
                        worker.observed_working,
                        worker.reported_at,
                        worker.reported_prompt_key,
                        worker.last_report,
                        worker.created_at,
                        now,
                    ],
                )
                .map_err(internal)?;
            if linked == 1 && coordinators::put_words(db, &its_words, worker.words.as_ref())? {
                // This computer knows that by the rules it was given.
                coordinators::record_thread_rules(db, &its_words, key, true)?;
            }
            name_coordinator(
                &repository,
                &(worker.project_id.clone(), worker.session_id.clone()),
                None,
            )?;
            continue;
        }
        let linked = db
            .execute(
                "INSERT INTO coordinator_remote_threads (serverId, projectId, sessionId, \
             coordinatorProjectId, coordinatorSessionId, title, task, resolvedAt, observedWorking, \
             reportedAt, reportedPromptKey, lastReport, lastState, reportedMessageId, \
             checkedActivityMs, createdAt, updatedAt) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17) \
             ON CONFLICT(serverId, projectId, sessionId) DO NOTHING",
                params![
                    worker.server_id,
                    worker.project_id,
                    worker.session_id,
                    key.0,
                    key.1,
                    worker.title,
                    worker.task,
                    worker.resolved_at,
                    worker.observed_working,
                    worker.reported_at,
                    worker.reported_prompt_key,
                    worker.last_report,
                    worker.last_state,
                    worker.reported_message_id,
                    worker.checked_activity_ms,
                    worker.created_at,
                    now,
                ],
            )
            .map_err(internal)?;
        if linked == 1 {
            coordinators::put_words(db, &its_words, worker.words.as_ref())?;
        }
    }
    Ok(workers
        .iter()
        .filter(|worker| led(db, server_id, worker))
        .count())
}

/// Links the worker that came as `key` to the coordinator that led it from here as `thread`. Answers
/// its last words when they were never reported.
pub(super) fn link_arrived(
    db: &Connection,
    key: &Key,
    thread: &crate::coordinators::RemoteThreadRecord,
    reply: Option<&str>,
) -> Result<Option<String>> {
    let _threads = CoordinatorThreadsWriteGuard::new();
    let known = thread.last_report.as_deref().or(Some(""));
    let unreported = reply.filter(|reply| thread.observed_working && !said_already(known, reply));
    let last_report = unreported.or(thread.last_report.as_deref());
    db.execute(
        "INSERT INTO coordinator_threads (projectId, sessionId, coordinatorProjectId, \
         coordinatorSessionId, task, resolvedAt, observedWorking, reportedAt, lastReport, \
         createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9, ?9)",
        params![
            key.0,
            key.1,
            thread.coordinator_project_id,
            thread.coordinator_session_id,
            thread.task,
            thread.resolved_at,
            thread
                .reported_at
                .clone()
                .or_else(|| unreported.map(|_| now_iso())),
            last_report,
            now_iso(),
        ],
    )
    .map_err(internal)?;
    Ok(unreported.map(str::to_string))
}

/// The worker `key` is started with a message, whose end is one to report.
pub(super) fn is_at_work(db: &Connection, key: &Key) -> Result<()> {
    let _threads = CoordinatorThreadsWriteGuard::new();
    db.execute(
        "UPDATE coordinator_threads SET observedWorking = 1 WHERE projectId = ?1 AND sessionId = ?2",
        params![key.0, key.1],
    )
    .map(|_| ())
    .map_err(internal)
}

fn led(db: &Connection, server_id: &str, worker: &Worker) -> bool {
    let found: rusqlite::Result<bool> = if worker.server_id == server_id {
        db.query_row(
            "SELECT EXISTS (SELECT 1 FROM coordinator_threads WHERE projectId = ?1 AND sessionId = ?2)",
            params![worker.project_id, worker.session_id],
            |row| row.get(0),
        )
    } else {
        db.query_row(
            "SELECT EXISTS (SELECT 1 FROM coordinator_remote_threads \
             WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3)",
            params![worker.server_id, worker.project_id, worker.session_id],
            |row| row.get(0),
        )
    };
    found.unwrap_or(false)
}

/// The old computer lets its links go, once the coordinator is open at `to`: the workers here say
/// whose they are now.
pub(super) fn let_go(db: &Connection, server_id: &str, key: &Key, to: &Place) -> Result<()> {
    let _threads = CoordinatorThreadsWriteGuard::new();
    let _remote_threads = RemoteThreadsWriteGuard::new();
    let repository = DomainRepository::new(db, server_id);
    let coordinator =
        crate::ids::create_global_session_ref(&to.server_id, &to.project_id, &to.session_id);
    for worker in read(db, server_id, key, &HashMap::new())? {
        if worker.server_id == server_id {
            name_coordinator(
                &repository,
                &(worker.project_id, worker.session_id),
                Some(&coordinator),
            )?;
        }
    }
    for table in ["coordinator_threads", "coordinator_remote_threads"] {
        db.execute(
            &format!(
                "DELETE FROM {table} WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2"
            ),
            params![key.0, key.1],
        )
        .map_err(internal)?;
    }
    Ok(())
}

/// A worker on this computer whose coordinator went from `from` to `to`, two other computers: only
/// the user's app can tell it, since a computer may name no coordinator but its own.
pub(super) fn follow(
    db: &Connection,
    server_id: &str,
    worker: &Key,
    from: &str,
    to: &str,
) -> Result<bool> {
    let repository = DomainRepository::new(db, server_id);
    let Some(session) = repository.get_session(&worker.0, &worker.1)? else {
        return Ok(false);
    };
    if crate::coordinators::remote_coordinator_of_session(&session).as_deref() != Some(from) {
        return Ok(false);
    }
    name_coordinator(&repository, worker, Some(to))
}

/// Keeps on a worker's own row which coordinator on another computer it belongs to, or that it
/// belongs to none. A worker that is gone needs nothing.
fn name_coordinator(
    repository: &DomainRepository<'_>,
    worker: &Key,
    coordinator: Option<&str>,
) -> Result<bool> {
    let Some(session) = repository.get_session(&worker.0, &worker.1)? else {
        return Ok(false);
    };
    let mut runtime = crate::agents::object_field(&session, "runtimeSettings");
    let before = match coordinator {
        Some(coordinator) => runtime.insert(
            REMOTE_COORDINATOR_THREAD_KEY.to_string(),
            json!(coordinator),
        ),
        None => runtime.remove(REMOTE_COORDINATOR_THREAD_KEY),
    };
    if before.as_ref().and_then(Value::as_str) == coordinator {
        return Ok(false);
    }
    let update = json!({
        "projectId": worker.0,
        "sessionId": worker.1,
        "runtimeSettings": runtime,
    });
    repository.update_session(update.as_object().ok_or_else(|| internal("no update"))?)?;
    Ok(true)
}

#[cfg(test)]
#[path = "workers_tests.rs"]
mod tests;
