//! Subworkers opened before Ghostex recorded who opened them.

use rusqlite::Connection;
use serde_json::Value;

use super::{add_subworker_link, opens_subworkers, top_opener};
use crate::coordinators::SessionKey;
use crate::domain::DomainRepository;

const DONE_KEY: &str = "subworkerLinks.backfilled";

/// Folds the subworkers already open under the sessions that opened them, once: an agent's first
/// message to a session it opened ends with its own address (`Reply to:`). One with no match, or
/// whose opener is on another computer or gone, stays an ordinary chat.
pub(crate) fn backfill_subworker_links(db: &Connection, repository: &DomainRepository<'_>) {
    let done = db
        .query_row("SELECT 1 FROM metadata WHERE key = ?1", [DONE_KEY], |_| {
            Ok(())
        })
        .is_ok();
    if done {
        return;
    }
    let Ok(sessions) = repository.list_sessions(None) else {
        return;
    };
    for session in &sessions {
        if !matches!(
            crate::presentation::effective_lifecycle_state(session).as_str(),
            "running" | "sleeping"
        ) {
            continue;
        }
        let text = |key: &str| {
            session
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let subworker: SessionKey = (text("projectId"), text("sessionId"));
        let Some(opener) = first_sender(session, repository.server_id.as_str()) else {
            continue;
        };
        let has_parent = crate::coordinators::read_thread(db, &subworker.0, &subworker.1)
            .ok()
            .flatten()
            .is_some()
            || crate::agents::lead_links::read_lead_link(db, &subworker.0, &subworker.1)
                .ok()
                .flatten()
                .is_some()
            || crate::coordinators::started_as_thread(session);
        if has_parent
            || !opens_subworkers(db, repository, &subworker)
            || !opens_subworkers(db, repository, &opener)
        {
            continue;
        }
        let _ = add_subworker_link(db, "", &subworker, &top_opener(db, opener), &text("title"));
    }
    let _ = db.execute(
        "INSERT OR REPLACE INTO metadata (key, value, updatedAt) VALUES (?1, '1', ?2)",
        [DONE_KEY, crate::coordinators::now_iso().as_str()],
    );
}

/// The session here whose agent wrote the session's first message.
fn first_sender(session: &Value, server_id: &str) -> Option<SessionKey> {
    let message = session
        .pointer("/runtimeSettings/firstUserMessage")?
        .as_str()?;
    if !message.contains("Message from another agent") {
        return None;
    }
    let reference = message
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("Reply to:"))?
        .trim();
    let mut parts = reference.split(':');
    let (server, project, session) = (parts.next()?, parts.next()?, parts.next()?);
    (server == server_id && parts.next().is_none())
        .then(|| (project.to_string(), session.to_string()))
}
