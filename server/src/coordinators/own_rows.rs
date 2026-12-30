//! The session counts gxserver sends beside a project (Quick Access and the phone's Recent
//! Projects), by the sidebar's rule: a coordinator with its workers is one.
//!
//! CDXC:Sidebar 2026-12-27 SEE-ALSO: the user's decision in packages/gx-core/src/sidebar_view/own_rows.rs, whose `own_rows_by_project` counts here too.

use std::collections::{HashMap, HashSet};

use ghostex_gx_core::{own_rows_by_project, ListedSession};

use super::left_workers::StandIns;
use super::read_all_threads;
use super::records::{sql_error, SessionKey};
use crate::domain::{DomainRepository, DomainStateError};

/// How many of `sessions` (project id, session id) stand on their own in each project. Every
/// session under another is read once from the link tables, which is cheaper than a join per
/// session: phones poll for these counts. The coordinators' threads come from memory, as each of
/// their rows holds the text of a task and a report (8 MB on a long-used computer).
pub(crate) fn own_session_counts(
    repository: &DomainRepository<'_>,
    sessions: &[SessionKey],
) -> Result<HashMap<String, usize>, DomainStateError> {
    let db = repository.connection();
    let links = |sql: &str| -> rusqlite::Result<HashMap<SessionKey, SessionKey>> {
        db.prepare_cached(sql)?
            .query_map([], |row| {
                Ok(((row.get(0)?, row.get(1)?), (row.get(2)?, row.get(3)?)))
            })?
            .collect()
    };
    let threads = read_all_threads(db)?;
    let mut coordinators: HashMap<_, _> = threads
        .ordered()
        .into_iter()
        .map(|thread| (thread.key(), thread.coordinator_key()))
        .collect();
    // A worker whose coordinator is closed goes under the one that stands in (left_workers.rs).
    let mut stand_ins = StandIns::new(db, repository);
    let listed: HashSet<&SessionKey> = sessions.iter().collect();
    for session in sessions {
        if let Some(own) = coordinators.get_mut(session) {
            if !listed.contains(&*own) {
                if let Some(main) = stand_ins.for_worker(session, own) {
                    *own = main;
                }
            }
        }
    }
    let openers = links("SELECT projectId, sessionId, openerProjectId, openerSessionId FROM subworker_links WHERE serverId = ''").map_err(sql_error)?;
    let leads = links("SELECT projectId, sessionId, leadProjectId, leadSessionId FROM lead_links")
        .map_err(sql_error)?;
    fn ids(key: &SessionKey) -> (&str, &str) {
        (&key.0, &key.1)
    }
    let listed: Vec<ListedSession<'_>> = sessions
        .iter()
        .map(|key| {
            ListedSession::new(
                ids(key),
                coordinators.get(key).or_else(|| openers.get(key)).map(ids),
                leads.get(key).map(ids),
            )
        })
        .collect();
    Ok(own_rows_by_project(&listed)
        .into_iter()
        .map(|(project, count)| (project.to_string(), count))
        .collect())
}
