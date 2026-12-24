//! The places of chats that were deleted for good are dropped, so the document doesn't grow for
//! ever. Only the computer a chat was on can tell deleted from away, so each looks after its own;
//! the others get it with the next sync. A closed chat is still there and keeps its place, which
//! goes to the row it is restored as.

use ghostex_gx_core::flow_lanes::flow_chat_ref;
use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::{sql_error, DomainRepository, DomainStateError};
use crate::server::{lock_presentation_event_sequence, AppState};
use crate::storage::open_gxserver_database;

use super::edit::tell_clients;
use super::feature::flow_on;
use super::store::{read_flow_document, write_flow_document};

/// Runs once with gxserver's start: a chat is deleted in many ways (with its project too), and a
/// place more until the next start costs nothing. The same goes for one that failed.
pub(crate) fn drop_gone_chats(state: &AppState) {
    if !flow_on(&state.paths) {
        return;
    }
    if drop_in(state).is_ok_and(|dropped| dropped) {
        crate::settings_sync::nudge_settings_sync();
    }
}

/// The chat moved to another computer (`joined_chat/computer.rs`), where it is `to`: it stays in the
/// lane it was put in by hand, on every computer.
pub(crate) fn follow_chat_to_computer(
    state: &AppState,
    db: &Connection,
    from: [&str; 2],
    to: [&str; 3],
) -> Result<(), DomainStateError> {
    if !flow_on(&state.paths) {
        return Ok(());
    }
    let from = flow_chat_ref(&state.metadata.server_id, from[0], from[1]);
    {
        let _event_sequence = lock_presentation_event_sequence(state)?;
        let mut document = read_flow_document(db)?;
        if !document.move_chat(&from, &flow_chat_ref(to[0], to[1], to[2])) {
            return Ok(());
        }
        write_flow_document(db, &document)?;
        tell_clients(state);
    }
    crate::settings_sync::nudge_settings_sync();
    Ok(())
}

/// `closed` came back as `restored`: its place, the lanes it coordinates and being the chat with
/// Flow go with it. Called before the clients hear of the new row, so it never shows anywhere else
/// first.
pub(crate) fn follow_restored_chat(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    closed: &str,
    restored: &str,
) -> Result<(), DomainStateError> {
    let server_id = &state.metadata.server_id;
    let session = DomainRepository::new(db, server_id).get_session(project_id, closed)?;
    // A fork names the chat it came from the same way, and that one is still open.
    if session.is_some_and(|session| crate::presentation::session_attributes::is_active(&session)) {
        return Ok(());
    }
    let [from, to] = [closed, restored].map(|id| flow_chat_ref(server_id, project_id, id));
    {
        let _event_sequence = lock_presentation_event_sequence(state)?;
        let mut document = read_flow_document(db)?;
        let is_flows = document.flow_chat(server_id) == Some(from.as_str());
        if is_flows {
            document.set_flow_chat(server_id, Some(&to));
        }
        if !document.move_chat(&from, &to) && !is_flows {
            return Ok(());
        }
        write_flow_document(db, &document)?;
        tell_clients(state);
    }
    crate::settings_sync::nudge_settings_sync();
    Ok(())
}

fn drop_in(state: &AppState) -> Result<bool, DomainStateError> {
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let _event_sequence = lock_presentation_event_sequence(state)?;
    let mut document = read_flow_document(&db)?;
    let dropped = document.drop_gone_chats(&state.metadata.server_id, |project, session| {
        // What can't be read is not gone.
        is_there(&db, project, session).unwrap_or(true)
    });
    if dropped {
        write_flow_document(&db, &document)?;
        tell_clients(state);
    }
    Ok(dropped)
}

fn is_there(db: &Connection, project_id: &str, session_id: &str) -> Result<bool, DomainStateError> {
    db.prepare_cached("SELECT 1 FROM sessions WHERE projectId = ?1 AND sessionId = ?2")
        .and_then(|mut found| {
            found
                .query_row(params![project_id, session_id], |_| Ok(()))
                .optional()
        })
        .map(|found| found.is_some())
        .map_err(sql_error)
}
