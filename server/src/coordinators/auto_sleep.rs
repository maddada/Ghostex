//! Whether an orchestrator's threads keep it out of automatic sleep (CDXC:SessionSleep 2026-10-21,
//! whose decision text sits on `coordinator_thread_activity` in server/src/session_auto_sleep.rs).

use super::records::list_threads_for;
use super::remote_threads::list_remote_threads_for;
use super::state::{ThreadProgress, ThreadState};
use crate::domain::DomainRepository;

/// A working thread, or one waiting on a question or approval, is active; finished, sleeping,
/// closed and done threads are not. Takes `ThreadState::as_str`, the presentation's
/// `coordinatorThreadState`.
pub fn thread_state_keeps_coordinator_awake(state: &str) -> bool {
    state == ThreadState::Working.as_str() || state == ThreadState::Waiting.as_str()
}

/// The daemon's automatic-sleep decline: whether any thread (local or remote) linked to this
/// orchestrator is active now, classified the way the presentation classifies it.
///
/// CDXC:Coordinators 2026-12-13 DECISION (W181, Q1119 `remote-recovery-parity`):
/// Coordinators supervising active remote threads on another computer stay awake just like
/// coordinators supervising local threads.
pub fn coordinator_has_active_thread(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> bool {
    let db = repository.connection();
    let now = crate::presentation::now_iso();
    let local_active = list_threads_for(db, project_id, session_id).is_ok_and(|threads| {
        threads
            .iter()
            .filter(|thread| !thread.is_resolved())
            .filter(|thread| !(thread.project_id == project_id && thread.session_id == session_id))
            .any(|thread| {
                let session = repository
                    .get_session(&thread.project_id, &thread.session_id)
                    .ok()
                    .flatten();
                thread_state_keeps_coordinator_awake(
                    super::live::classify_thread_live(
                        session.as_ref(),
                        ThreadProgress::of(thread),
                        &now,
                    )
                    .as_str(),
                )
            })
    });
    if local_active {
        return true;
    }
    let coord_key = (project_id.to_string(), session_id.to_string());
    list_remote_threads_for(db, &coord_key).is_ok_and(|remote| {
        remote.iter().any(|thread| {
            thread.resolved_at.is_none()
                && thread
                    .last_state
                    .as_deref()
                    .is_some_and(thread_state_keeps_coordinator_awake)
        })
    })
}
