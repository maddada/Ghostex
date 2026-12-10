//! Bringing coordinators on an older minor up to the newest release of their generation: the
//! "What changed in Coordinator 2.x" note sent at their next idle moment (versions.rs has the
//! user's decision and the notes).
//!
//! CDXC:Coordinators 2026-12-07 WHY:
//! Before versions, a coordinator only learned of new instructions from the "playbook changed" line added under the next message someone sent it (playbook.rs `playbook_update_note`), and v1 was frozen on purpose, so fixes reached old coordinators late or never. The note goes out from the supervisor tick (server/coordinator_runtime.rs) once the coordinator is running and idle, the same delivery a thread report uses; a sleeping coordinator is not woken for it and gets it once it is awake and idle.
//!
//! CDXC:Coordinators 2026-12-09 DECISION:
//! User (W187): "make sure that all of the updates that I'm telling you to implement in the
//! Coordinator V2 builder thread are all coming as updates to all currently running Coordinator V2
//! sessions ... Whenever, for example, the turn finishes, or however we do it ... we need to make
//! sure that these updates get to those currently running Coordinator V2 sessions in the older
//! versions ... This is very important for me that we don't forget to update the threads. I saw
//! before that the Coordinator V2 builder thread implemented something where only the changes that
//! got modified get sent to the agent as per every update (to inform them of what changed in the
//! Coordinator V2 playbook). We should do this, and also later, whenever the context compacts or
//! whatever, when they request the playbook, they should get the newer one."
//! Four gaps fixed here and in `playbook.rs` / `session_chat_queue_runtime/send.rs`:
//! 1. Never skip sending the version note just because `guide_read_is_current` is true: chapter-only
//!    releases (such as 2.13 and 2.15, which edited `playbook_chapters.md` without touching
//!    `playbook.md`) left the core guide digest unchanged and were previously silently skipped.
//! 2. Never record `coordinatorGuideReads` before `send_to_coordinator` succeeds: a transient send
//!    error previously marked the guide current so the next tick silently bumped the version without
//!    ever delivering the note. Retry after 30 seconds instead of 10 minutes on transient failure.
//! 3. Wait until no queued prompt is pending (`session_has_pending_session_chat_queue`) so the note
//!    lands at a clean turn boundary, and suppress the generic `playbook_update_note` footer on the
//!    version-upgrade message itself (`send.rs`). Once delivered, `record_shipped_guide_read` also
//!    advances `coordinatorGuideReads` when the user's overrides/reply-format suffix did not change.
//! 4. Reading the full current guide via `ghostex coordinator guide` (e.g. after compaction)
//!    immediately advances `coordinatorV2Rollout.releases` to the newest release (`playbook.rs`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{json, Value};

use super::records::{list_coordinators, now_iso, SessionKey};
use super::v2_rollout::{
    coordinator_release, coordinator_session_is_working, coordinator_version, is_converted_backup,
    is_regular_open_coordinator, set_coordinator_release,
};
use super::versions::{changes_between, latest_release, report_upgraded, upgrade_message, Release};
use crate::domain::DomainRepository;
use crate::logging::{GxserverLogInput, LogLevel};
use crate::presentation::effective_lifecycle_state;
use crate::server::AppState;

/// How long to wait before retrying a failed version-note delivery (covers startup reconnects).
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(30);

/// A coordinator due the note that brings it from `from` to `to`.
#[derive(Clone, Debug)]
pub struct VersionNote {
    pub key: SessionKey,
    pub from: Release,
    pub to: Release,
    pub message: String,
    session: Value,
}

/// Coordinators whose note is being sent, so the next tick does not send it twice.
fn in_flight() -> &'static Mutex<HashSet<SessionKey>> {
    static IN_FLIGHT: OnceLock<Mutex<HashSet<SessionKey>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
}

/// The notes due now: every open regular coordinator (not the Chief of Staff, a GBot's chat or a
/// converted v1 backup) on an older minor of its generation that is running, idle, has no pending
/// queued prompt, and is started (its First message sent). BLOCKING (SQLite reads).
pub fn due_version_notes(db: &Connection, repository: &DomainRepository<'_>) -> Vec<VersionNote> {
    let Ok(records) = list_coordinators(db) else {
        return Vec::new();
    };
    let chief = crate::chief::read_record(db).map(|record| record.key());
    let now = now_iso();
    let mut due = Vec::new();
    for record in records {
        let key = record.key();
        let generation = coordinator_version(db, &key);
        let from = coordinator_release(db, &key);
        let to = latest_release(generation);
        if from >= to
            || !is_regular_open_coordinator(db, repository, &key, chief.as_ref())
            || is_converted_backup(db, &key)
        {
            continue;
        }
        if in_flight()
            .lock()
            .map(|sending| sending.contains(&key))
            .unwrap_or(true)
        {
            continue;
        }
        let Ok(Some(session)) = repository.get_session(&key.0, &key.1) else {
            continue;
        };
        // One whose First message still waits for Start has not begun: a message would start it.
        // Wait for a clean idle turn boundary with no open approval/question and no pending queued
        // user prompt.
        if effective_lifecycle_state(&session) != "running"
            || coordinator_session_is_working(&session, &now)
            || crate::session_approval::session_awaits_approval(&session, &now)
            || crate::session_approval::session_awaits_answer(&session)
            || crate::session_chat_first_message::read(db, &key.0, &key.1).is_some()
            || crate::session_chat_queue::session_has_pending_session_chat_queue(db, &key.0, &key.1)
        {
            continue;
        }
        if changes_between(from, to).is_empty() {
            if set_coordinator_release(db, &key, to).is_ok() {
                report_upgraded(&session, from, to);
            }
            continue;
        }
        due.push(VersionNote {
            message: upgrade_message(from, to),
            key,
            from,
            to,
            session,
        });
    }
    if let Ok(mut sending) = in_flight().lock() {
        sending.extend(due.iter().map(|note| note.key.clone()));
    }
    due
}

/// Sends one note and, only once it is delivered, marks the coordinator on its new release and
/// advances its shipped guide read record.
pub(crate) async fn send_version_note(state: Arc<AppState>, note: VersionNote) {
    let send_request_id = format!(
        "coordinator-version-{}-{}-{}-{}",
        note.key.0, note.key.1, note.from, note.to
    );
    let sent =
        crate::server::send_to_coordinator(&state, &note.key, &note.message, &send_request_id)
            .await;
    match sent {
        Ok(()) => {
            let marking = (state.clone(), note.clone());
            let _ = tokio::task::spawn_blocking(move || {
                let (state, note) = marking;
                let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
                let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
                set_coordinator_release(&db, &note.key, note.to).ok()?;
                let _ = super::playbook::record_shipped_guide_read(&db, &repository, &note.key);
                report_upgraded(&note.session, note.from, note.to);
                Some(())
            })
            .await;
            let _ = state.logger.log_routine(
                crate::logging::DiagnosticLogScenario::AgentActivity,
                GxserverLogInput {
                    level: LogLevel::Info,
                    event: "coordinator.versionUpgradeSent".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: None,
                    details: Some(json!({
                        "projectId": note.key.0,
                        "sessionId": note.key.1,
                        "from": note.from.to_string(),
                        "to": note.to.to_string(),
                    })),
                },
            );
        }
        Err(error) => {
            let _ = state.logger.log_routine(
                crate::logging::DiagnosticLogScenario::AgentActivity,
                GxserverLogInput {
                    level: LogLevel::Warn,
                    event: "coordinator.versionUpgradeFailed".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: Some(error),
                    details: Some(json!({
                        "projectId": note.key.0,
                        "sessionId": note.key.1,
                        "from": note.from.to_string(),
                        "to": note.to.to_string(),
                    })),
                },
            );
            // A refused send (startup reconnect, chat busy, agent quit) retries after a short pause.
            tokio::time::sleep(RETRY_AFTER_FAILURE).await;
        }
    }
    if let Ok(mut sending) = in_flight().lock() {
        sending.remove(&note.key);
    }
}
