//! Threads Ghostex marked done by itself (their last work item finished, or their report settled
//! everything), remembered so their sessions close too, as the ones a coordinator marks done do
//! (server/finished_thread_close.rs).
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! GitHub #2135: only `coordinator resolve` and Mark Thread Done closed a session, so every thread that was marked done by itself stayed under its coordinator's "older threads" for good. Closing works from this mark and never from "done and still open", because a coordinator may have kept a done thread open on purpose (`--keep-open`), and the threads that piled up before the mark existed belong to the user to close.

use rusqlite::Connection;
use serde_json::json;

use super::records::{set_thread_resolved, SessionKey};
use crate::domain::DomainStateError;

const KEY_PREFIX: &str = "finishedByItself:";

fn metadata_key(project_id: &str, session_id: &str) -> String {
    format!("{KEY_PREFIX}{project_id}:{session_id}")
}

/// Marks a thread done on Ghostex's own judgement, so its session closes once nothing is left in it.
pub fn set_thread_finished_by_itself(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<bool, DomainStateError> {
    let changed = set_thread_resolved(db, project_id, session_id, true)?;
    if changed {
        super::playbook::write_metadata(db, &metadata_key(project_id, session_id), &json!({}))?;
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

/// The marked threads whose session has not closed yet.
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
