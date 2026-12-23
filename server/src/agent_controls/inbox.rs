//! Clearing what is finished from the bell and the Inbox. What still waits for the user stays:
//! questions, approvals, suggestions and Live pages (a page may hold an answer not sent yet).

use serde_json::{json, Value};

use super::Result;
use crate::domain::{sql_error, DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_needs_you::store::{self, NeedsYouRecord};
use crate::storage::open_gxserver_database;

/// The sessions whose Inbox holds reports.
fn reporting_sessions(db: &rusqlite::Connection) -> Result<Vec<(String, String)>> {
    let mut statement = db
        .prepare(&format!(
            "SELECT projectId, sessionId FROM sessions WHERE json_array_length(runtimeSettingsJson, '$.{}.statuses') > 0",
            store::RUNTIME_KEY
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// Clears finished notifications and reports from before `before_ms`; answers how many of each.
/// A report moves to Recent, as the user's own Seen does.
pub(super) fn clear(state: &AppState, before_ms: i64) -> Result<Value> {
    let before = chrono::DateTime::from_timestamp_millis(before_ms)
        .ok_or_else(|| DomainStateError::bad_request("That is not a time.".to_string()))?
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let notifications = crate::notification_feed::store::clear_finished_before(&db, &before)?;
    if notifications > 0 {
        crate::notification_feed::broadcast_notification_feed_changed(state);
    }
    let mut reports = 0;
    let _lock = store::write_lock();
    let now = crate::coordinators::now_iso();
    for (project_id, session_id) in &reporting_sessions(&db)? {
        let Some(session) = repository.get_session(project_id, session_id)? else {
            continue;
        };
        let mut record = NeedsYouRecord::of(&session);
        let mut cleared = 0;
        for note in &mut record.statuses {
            if note.seen_at.is_empty() && !note.is_suggestion() && note.sent_at < before {
                note.seen_at = now.clone();
                cleared += 1;
            }
        }
        if cleared > 0 {
            store::write(&db, project_id, session_id, &record)?;
            crate::session_needs_you::changed(
                state,
                &db,
                &repository,
                project_id,
                session_id,
                &record,
            );
            reports += cleared;
        }
    }
    Ok(json!({ "notifications": notifications, "reports": reports }))
}
