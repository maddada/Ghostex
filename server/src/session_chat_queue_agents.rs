//! Messages from other agents in a session's queue: what one sender wrote goes in in the order it
//! was written, and the sender can read what still waits and why (`ghostex agents held`).
//!
//! CDXC:AgentMessaging 2027-01-02 WHY:
//! Five messages sent with `--queue` waited up to 42 minutes for the end of one long turn, while two
//! later ones sent without it went into that turn. The recipient read the answers in the wrong order
//! and the sender, told only "queued", took the five for lost and wrote them all again. `--queue`
//! still waits for the next stop (the 2026-09-26 and 2026-11-13 DECISIONs in
//! ghostex_cli/agents/delivery.rs and session_chat_queue_runtime/scheduler.rs); a sender that then
//! writes without it wants to be read now, so what it queued before goes in first, in order.
//! What others queued, and everything of the user's, stays where it is.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::domain::DomainStateError;
use crate::session_chat_queue::{
    bump_queue_version, read_session_chat_queue_snapshot_with, sql_error, SessionChatQueuedPrompt,
    SESSION_CHAT_QUEUE_STATE_QUEUED, SESSION_CHAT_QUEUE_STATE_SENDING,
};

/// A user can paste an entire message, including the sender block, into their own queue.
pub(crate) fn agent_message<'a>(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    text: &'a str,
) -> Option<(&'a str, &'a str)> {
    let parts = crate::coordinators::split_agent_message(text)?;
    (!crate::session_chat_send::sender_mark::is_user_send_in(db, project_id, session_id, text))
        .then_some((parts.reply_to, parts.body.trim()))
}

/// `queuedReason` of a message that goes in right behind its sender's earlier ones.
pub(crate) const BEHIND_EARLIER: &str = "behindEarlier";

/// Called inside the transaction appending a normal send. If that insert fails, the
/// sender's earlier messages keep waiting for the end of the turn.
pub(crate) fn release_earlier_from_sender(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    text: &str,
) -> Result<(), DomainStateError> {
    let Some((sender, _)) = agent_message(db, project_id, session_id, text) else {
        return Ok(());
    };
    let mut statement = db
        .prepare(
            "SELECT promptId, text FROM session_chat_queued_prompts
         WHERE projectId = ?1 AND sessionId = ?2
           AND state = 'queued' AND paused = 0 AND startupSend = 0",
        )
        .map_err(sql_error)?;
    let ids = statement
        .query_map(params![project_id, session_id], |row| {
            let text: String = row.get(1)?;
            if agent_message(db, project_id, session_id, &text)
                .is_some_and(|(from, _)| from == sender)
            {
                row.get::<_, String>(0).map(Some)
            } else {
                Ok(None)
            }
        })
        .map_err(sql_error)?
        .filter_map(Result::transpose)
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    for prompt_id in ids {
        let version = bump_queue_version(db, project_id, session_id)? as i64;
        db.execute(
            "UPDATE session_chat_queued_prompts
             SET startupSend = 1, updatedAt = ?4, version = ?5
             WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3",
            params![
                prompt_id,
                project_id,
                session_id,
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                version
            ],
        )
        .map_err(sql_error)?;
    }
    Ok(())
}

/// Why the scheduler held a row at its last look, from the first look on: the row itself shows
/// its reason only after a minute (`WAIT_REASON_SHOWN_AFTER_MS`), a sender asks at once.
#[derive(Clone, Debug)]
struct Hold {
    kind: &'static str,
    until: String,
}

fn holds() -> MutexGuard<'static, HashMap<String, Hold>> {
    static HOLDS: LazyLock<Mutex<HashMap<String, Hold>>> = LazyLock::new(Default::default);
    HOLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn note_hold(prompt_id: &str, kind: &'static str, until: String) {
    holds().insert(prompt_id.to_string(), Hold { kind, until });
}

pub(crate) fn forget_hold(prompt_id: &str) {
    holds().remove(prompt_id);
}

pub(crate) fn retain_holds(keep: impl Fn(&str) -> bool) {
    holds().retain(|prompt_id, _| keep(prompt_id));
}

/// The agents' messages that wait in this session's queue, oldest first; with `sender`, a session's
/// global reference, only that one's.
pub(crate) fn waiting_agent_messages(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    sender: Option<&str>,
) -> Vec<Value> {
    let snapshot = read_session_chat_queue_snapshot_with(db, project_id, session_id);
    // The scheduler can skip next-stop rows while the agent is working. Read its
    // selected row and reason together, then drop the lock before reading the database.
    let selected = {
        let reasons = holds();
        snapshot
            .queue
            .iter()
            .filter(|row| !row.paused && waits(row))
            .find_map(|row| reasons.get(&row.id).cloned().map(|hold| (row, hold)))
    };
    let mid_turn = selected.as_ref().is_some_and(|(row, _)| row.startup_send)
        && snapshot
            .deliverable_head()
            .is_some_and(|row| !row.startup_send);
    let mut order: Vec<_> = snapshot
        .queue
        .iter()
        .filter(|row| !row.paused && waits(row))
        .collect();
    if mid_turn {
        order.sort_by_key(|row| !row.startup_send);
    }
    snapshot
        .queue
        .iter()
        .filter(|row| waits(row))
        .filter_map(|row| {
            let (from, body) = agent_message(db, project_id, session_id, &row.text)?;
            if sender.is_some_and(|sender| sender != from) {
                return None;
            }
            let ahead = order
                .iter()
                .position(|other| other.id == row.id)
                .unwrap_or(order.len());
            let (kind, until) = held_until(
                row,
                ahead,
                mid_turn,
                selected.as_ref().map(|(_, hold)| hold),
            );
            Some(json!({
                "projectId": project_id,
                "sessionId": session_id,
                "promptId": row.id,
                "sendRequestId": row.send_request_id,
                "queuedAt": row.created_at,
                "from": { "globalRef": from },
                "forNextStop": !row.startup_send,
                "ahead": ahead,
                "heldBy": kind,
                "heldUntil": until,
                "message": body,
            }))
        })
        .collect()
}

/// The same over every session here, for a sender that names none.
pub(crate) fn waiting_agent_messages_anywhere(db: &Connection, sender: Option<&str>) -> Vec<Value> {
    let sessions = db
        .prepare(
            "SELECT DISTINCT projectId, sessionId FROM session_chat_queued_prompts
             WHERE state IN ('queued', 'sending') ORDER BY projectId, sessionId",
        )
        .and_then(|mut statement| {
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            rows.collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
    sessions
        .iter()
        .flat_map(|(project, session)| waiting_agent_messages(db, project, session, sender))
        .collect()
}

fn waits(row: &SessionChatQueuedPrompt) -> bool {
    row.state == SESSION_CHAT_QUEUE_STATE_QUEUED || row.state == SESSION_CHAT_QUEUE_STATE_SENDING
}

/// A short word for what holds `row`, for a program, and the sentence. `None` while the scheduler
/// has not looked at it yet.
fn held_until(
    row: &SessionChatQueuedPrompt,
    ahead: usize,
    mid_turn: bool,
    selected: Option<&Hold>,
) -> (Option<&'static str>, Option<String>) {
    if row.state == SESSION_CHAT_QUEUE_STATE_SENDING {
        return (Some("sending"), Some("It is going in now.".to_string()));
    }
    if row.paused {
        return (Some("paused"), row.wait_reason.clone());
    }
    if mid_turn && !row.startup_send {
        return (
            Some("working"),
            Some("Sends when the agent finishes replying.".to_string()),
        );
    }
    match selected {
        Some(hold) if ahead == 0 => (Some(hold.kind), Some(hold.until.clone())),
        Some(hold) => (
            Some(hold.kind),
            Some(format!("{} Messages ahead of yours: {ahead}.", hold.until)),
        ),
        None => (None, row.wait_reason.clone()),
    }
}
