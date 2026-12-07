//! Bringing coordinators on an older minor up to the newest release of their generation: the
//! "What changed in Coordinator 2.x" note sent at their next idle moment (versions.rs has the
//! user's decision and the notes).
//!
//! CDXC:Coordinators 2026-12-07 WHY:
//! Before versions, a coordinator only learned of new instructions from the "playbook changed" line added under the next message someone sent it (playbook.rs `playbook_update_note`), and v1 was frozen on purpose, so fixes reached old coordinators late or never. The note goes out from the supervisor tick (server/coordinator_runtime.rs) once the coordinator is running and idle, the same delivery a thread report uses; a sleeping coordinator is not woken for it and gets it once it is awake and idle. A coordinator that already read the newest guide (after a compaction, say) is marked current without a message.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::Connection;
use serde_json::Value;

use super::records::{list_coordinators, now_iso, SessionKey};
use super::v2_rollout::{
    coordinator_release, coordinator_session_is_working, coordinator_version, is_converted_backup,
    is_regular_open_coordinator, set_coordinator_release,
};
use super::versions::{latest_release, report_upgraded, upgrade_message, Release};
use crate::domain::DomainRepository;
use crate::presentation::effective_lifecycle_state;
use crate::server::AppState;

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
/// converted v1 backup) on an older minor of its generation that is running, idle and started
/// (its First message sent). One that
/// already read the newest guide is marked current here instead. BLOCKING (SQLite reads).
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
        if effective_lifecycle_state(&session) != "running"
            || coordinator_session_is_working(&session, &now)
            || crate::session_chat_first_message::read(db, &key.0, &key.1).is_some()
        {
            continue;
        }
        if super::playbook::guide_read_is_current(db, repository, &key).unwrap_or(false) {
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

/// Sends one note and, once it is delivered, marks the coordinator on its new release.
pub(crate) async fn send_version_note(state: Arc<AppState>, note: VersionNote) {
    // Ghostex's own playbook with no overrides: the note lists everything that changed since the
    // coordinator's last read, so that read is brought up to date first and no "playbook changed"
    // line rides under the note (playbook.rs `record_shipped_guide_read`).
    let recording = (state.clone(), note.key.clone());
    let _ = tokio::task::spawn_blocking(move || {
        let (state, key) = recording;
        let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        super::playbook::record_shipped_guide_read(&db, &repository, &key).ok()
    })
    .await;
    let send_request_id = format!(
        "coordinator-version-{}-{}-{}-{}",
        note.key.0, note.key.1, note.from, note.to
    );
    let sent =
        crate::server::send_to_coordinator(&state, &note.key, &note.message, &send_request_id)
            .await;
    if sent.is_ok() {
        let marking = (state.clone(), note.clone());
        let _ = tokio::task::spawn_blocking(move || {
            let (state, note) = marking;
            let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
            set_coordinator_release(&db, &note.key, note.to).ok()?;
            report_upgraded(&note.session, note.from, note.to);
            Some(())
        })
        .await;
    }
    if sent.is_err() {
        // A refused send (the chat is gone, the agent quit) is tried again later, not every tick.
        tokio::time::sleep(std::time::Duration::from_secs(10 * 60)).await;
    }
    if let Ok(mut sending) = in_flight().lock() {
        sending.remove(&note.key);
    }
}
