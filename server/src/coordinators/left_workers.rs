//! Workers whose coordinator is closed: the coordinator their row goes under instead.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::main_coordinator::main_coordinator_of;
use super::records::{read_thread, sql_error, SessionKey, ThreadRecord};
use super::remote_threads::cached_remote_threads_presentation_by_coordinator;
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::effective_lifecycle_state;

/// Which coordinators are closed or gone and which one stands in for them, asked once each while
/// one snapshot or delta is built.
///
/// CDXC:Coordinators 2026-12-30 DECISION:
/// User, of rows that messages had woken after their coordinator was closed, on a page asking "Where should a worker go when its coordinator is closed?": "Under the main coordinator" (they join the project's main coordinator and fold away with it). It supersedes, for these workers, being drawn loose with the ↳ mark. Without another coordinator in the project they stay loose.
///
/// Only what clients read moves (`coordinatorStandsIn` says so). The thread's own link stays: reopening its coordinator takes it back, its reports don't start going to the main coordinator, and closing the main one, or putting its inactive threads to sleep, leaves it alone.
/// SEE-ALSO: server/src/server/left_workers_refresh.rs (sends their rows again), packages/gx-core/src/sidebar_actions/bulk.rs (`is_thread_of`), packages/gx-core/src/sidebar_view/threads.rs (`thread_drawn_apart`).
pub(super) struct StandIns<'a> {
    db: &'a Connection,
    repository: &'a DomainRepository<'a>,
    closed: HashMap<SessionKey, bool>,
    mains: HashMap<String, Option<SessionKey>>,
}

impl<'a> StandIns<'a> {
    pub(super) fn new(db: &'a Connection, repository: &'a DomainRepository<'a>) -> Self {
        Self {
            db,
            repository,
            closed: HashMap::new(),
            mains: HashMap::new(),
        }
    }

    /// With the main coordinators a snapshot has read already.
    pub(super) fn knowing(mut self, mains: &BTreeMap<String, String>) -> Self {
        self.mains = mains
            .iter()
            .map(|(project, main)| (project.clone(), Some((project.clone(), main.clone()))))
            .collect();
        self
    }

    fn is_closed(&mut self, coordinator: &SessionKey) -> bool {
        if let Some(closed) = self.closed.get(coordinator) {
            return *closed;
        }
        let closed = match self
            .repository
            .get_shared_session(&coordinator.0, &coordinator.1)
        {
            // One the user deleted is in no list, also while an Undo can bring it back.
            Ok(Some(session)) => {
                effective_lifecycle_state(&session) == "stopped"
                    || crate::session_delete::is_deleted(&coordinator.0, &coordinator.1)
            }
            Ok(None) => true,
            // A failed read moves nobody.
            Err(_) => false,
        };
        self.closed.insert(coordinator.clone(), closed);
        closed
    }

    /// The coordinator `worker` is shown under while `own`, the one it belongs to, is closed.
    pub(super) fn for_worker(
        &mut self,
        worker: &SessionKey,
        own: &SessionKey,
    ) -> Option<SessionKey> {
        if !self.is_closed(own) {
            return None;
        }
        let (db, repository) = (self.db, self.repository);
        let main = self
            .mains
            .entry(own.0.clone())
            .or_insert_with(|| main_coordinator_of(db, repository, &own.0))
            .clone()?;
        (main != *own && !self.is_at_or_above(worker, &main)).then_some(main)
    }

    /// Whether `above` is `key` or a coordinator over it, so the two would hang from each other.
    fn is_at_or_above(&self, above: &SessionKey, key: &SessionKey) -> bool {
        let mut at = key.clone();
        for _ in 0..32 {
            if at == *above {
                return true;
            }
            match read_thread(self.db, &at.0, &at.1) {
                Ok(Some(thread)) if thread.coordinator_key() != at => at = thread.coordinator_key(),
                _ => return false,
            }
        }
        true
    }

    /// Puts a worker's presentation session under the stand-in, when its own coordinator is closed.
    pub(super) fn place(&mut self, session: &mut Value, thread: &ThreadRecord) {
        let Some(main) = self.for_worker(&thread.key(), &thread.coordinator_key()) else {
            return;
        };
        let Some(object) = session.as_object_mut() else {
            return;
        };
        object.insert("coordinatorProjectId".to_string(), json!(main.0));
        object.insert("coordinatorSessionId".to_string(), json!(main.1));
        object.insert("coordinatorStandsIn".to_string(), json!(true));
        // A coordinator's banner answers for its own threads only (server/work_cleanup_threads.rs),
        // so this worker's merged-PR offer stays on its row.
        if let Some(work) = object.get_mut("work").and_then(Value::as_object_mut) {
            work.remove("offerCleanupAll");
            work.remove("autoCleaned");
        }
    }

    /// Adds the unfinished workers that closed coordinators of the project have on other computers
    /// to the main coordinator's `coordinatorRemoteThreads`, each marked `coordinatorStandsIn`.
    pub(super) fn add_remote(&mut self, session: &mut Value, main: &SessionKey) {
        let by_coordinator = cached_remote_threads_presentation_by_coordinator(self.db);
        let mut left: Vec<(&SessionKey, Vec<Value>)> = by_coordinator
            .iter()
            .filter(|(coordinator, _)| coordinator.0 == main.0 && *coordinator != main)
            .map(|(coordinator, threads)| (coordinator, unfinished(threads)))
            .filter(|(_, threads)| !threads.is_empty())
            .collect();
        left.sort_by(|a, b| a.0.cmp(b.0));
        left.retain(|(coordinator, _)| self.is_closed(coordinator));
        if left.is_empty() {
            return;
        }
        let Some(object) = session.as_object_mut() else {
            return;
        };
        let listed = object
            .entry("coordinatorRemoteThreads")
            .or_insert_with(|| json!([]));
        if let Some(listed) = listed.as_array_mut() {
            for mut thread in left.into_iter().flat_map(|(_, threads)| threads) {
                thread["coordinatorStandsIn"] = json!(true);
                listed.push(thread);
            }
        }
    }
}

fn unfinished(threads: &Value) -> Vec<Value> {
    threads
        .as_array()
        .into_iter()
        .flatten()
        .filter(|thread| thread.get("threadState").and_then(Value::as_str) != Some("done"))
        .cloned()
        .collect()
}

/// The rows whose place can change when `coordinator` closes, comes back or becomes the main one of
/// its project: the open workers of every closed coordinator there, with `own_too` those of
/// `coordinator` itself, and the main coordinator when any of them has workers on other computers.
pub(crate) fn rows_placed_by(
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
    own_too: bool,
) -> Result<Vec<SessionKey>, DomainStateError> {
    let open: Vec<(SessionKey, SessionKey)> = db
        .prepare_cached(
            "SELECT t.projectId, t.sessionId, t.coordinatorProjectId, t.coordinatorSessionId
             FROM coordinator_threads t
             JOIN sessions s ON s.projectId = t.projectId AND s.sessionId = t.sessionId
             WHERE t.coordinatorProjectId = ?1 AND s.lifecycleState <> 'stopped'
             ORDER BY t.createdAt",
        )
        .and_then(|mut statement| {
            statement
                .query_map(params![coordinator.0], |row| {
                    Ok(((row.get(0)?, row.get(1)?), (row.get(2)?, row.get(3)?)))
                })?
                .collect()
        })
        .map_err(sql_error)?;
    let mut stand_ins = StandIns::new(db, repository);
    let mut rows: BTreeSet<SessionKey> = open
        .into_iter()
        .filter(|(worker, own)| {
            worker != coordinator && (own_too && own == coordinator || stand_ins.is_closed(own))
        })
        .map(|(worker, _)| worker)
        .collect();
    let has_remote = cached_remote_threads_presentation_by_coordinator(db)
        .iter()
        .any(|(own, threads)| {
            own.0 == coordinator.0
                && !unfinished(threads).is_empty()
                && (own_too && own == coordinator || stand_ins.is_closed(own))
        });
    if has_remote {
        rows.extend(
            main_coordinator_of(db, repository, &coordinator.0).filter(|main| main != coordinator),
        );
    }
    Ok(rows.into_iter().collect())
}
