//! Subworkers opened before Ghostex recorded who opened them.

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::{add_folded_subworker_link, coordinator_above, opens_subworkers, top_opener};
use crate::coordinators::{SessionKey, AGENT_MESSAGE_OPENER};
use crate::domain::DomainRepository;

/// The first pass, which missed every message stored as one line.
const FIRST_PASS_KEY: &str = "subworkerLinks.backfilled";
pub(super) const DONE_KEY: &str = "subworkerLinks.backfilledOneLine";

/// Folds the subworkers already open under the sessions that opened them, once: an agent's first
/// message to a session it opened ends with its own address (`Reply to:`). One with no match, whose
/// opener is on another computer or gone, or that the user opened, pinned, starred or parked, stays
/// an ordinary chat.
///
/// CDXC:SubworkerSessions 2026-12-24 WHY:
/// Who opened these is read from a message, not recorded, so they only fold and never close by themselves (`add_folded_subworker_link`). A chat the user opened and an agent wrote to first can look the same when it has no marker of who opened it: Keep as a Normal Session in its menu takes it out, and the pass never runs again. Where the first pass ran, later sessions have a record, and one without it was made with `--standalone`: only sessions from before that pass are looked at.
pub(crate) fn backfill_subworker_links(db: &Connection, repository: &DomainRepository<'_>) {
    let pass_at = |key: &str| {
        db.query_row(
            "SELECT updatedAt FROM metadata WHERE key = ?1",
            [key],
            |row| row.get::<_, String>(0),
        )
        .optional()
    };
    let (Ok(None), Ok(first_pass)) = (pass_at(DONE_KEY), pass_at(FIRST_PASS_KEY)) else {
        return;
    };
    let Ok(sessions) = repository.list_sessions(None) else {
        return;
    };
    for session in &sessions {
        let text = |key: &str| {
            session
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let kept = ["isPinned", "isFavorite", "isParked"]
            .iter()
            .any(|key| session.get(*key).and_then(Value::as_bool) == Some(true));
        if !is_open(session)
            || kept
            || crate::empty_session_cleanup::opened_by_the_user(session)
            || first_pass
                .as_ref()
                .is_some_and(|pass| text("createdAt") > *pass)
        {
            continue;
        }
        let subworker: SessionKey = (text("projectId"), text("sessionId"));
        let Some(opener) = first_sender(session, repository.server_id.as_str()) else {
            continue;
        };
        let has_no_parent = matches!(
            crate::coordinators::read_thread(db, &subworker.0, &subworker.1),
            Ok(None)
        ) && matches!(
            crate::agents::lead_links::read_lead_link(db, &subworker.0, &subworker.1),
            Ok(None)
        ) && !crate::coordinators::started_as_thread(session);
        if !has_no_parent
            || !opens_subworkers(db, repository, &subworker)
            || !opens_subworkers(db, repository, &opener)
        {
            continue;
        }
        let opener = top_opener(db, opener);
        let is_open_here = |key: &SessionKey| matches!(repository.get_session(&key.0, &key.1), Ok(Some(session)) if is_open(&session));
        // A closed worker's subworkers sit under its coordinator, as they do when it closes later.
        let Some(opener) = Some(opener.clone())
            .filter(is_open_here)
            .or_else(|| coordinator_above(db, &opener).filter(is_open_here))
        else {
            continue;
        };
        let _ = add_folded_subworker_link(db, &subworker, &opener, &text("title"));
    }
    let _ = db.execute(
        "INSERT OR REPLACE INTO metadata (key, value, updatedAt) VALUES (?1, '1', ?2)",
        [DONE_KEY, crate::coordinators::now_iso().as_str()],
    );
}

fn is_open(session: &Value) -> bool {
    matches!(
        crate::presentation::effective_lifecycle_state(session).as_str(),
        "running" | "sleeping"
    )
}

/// The session here whose agent wrote the session's first message.
fn first_sender(session: &Value, server_id: &str) -> Option<SessionKey> {
    let message = session
        .pointer("/runtimeSettings/firstUserMessage")?
        .as_str()?;
    let mut parts = sender_reference(message)?.split(':');
    let (server, project, session) = (parts.next()?, parts.next()?, parts.next()?);
    (server == server_id && parts.next().is_none())
        .then(|| (project.to_string(), session.to_string()))
}

/// The address in the sender block that ends `message`. The message is stored with its line breaks
/// or as one long line, and may sit whole in a paste tag. Words around that, or after the block,
/// mean somebody else wrote them: the user, passing an agent's message on.
pub(super) fn sender_reference(message: &str) -> Option<&str> {
    let block = &message[message.rfind(AGENT_MESSAGE_OPENER)? + AGENT_MESSAGE_OPENER.len()..];
    if !block.trim_start().starts_with("Agent: ") {
        return None;
    }
    let (_, after) = block.rsplit_once("Reply to: ")?;
    let (reference, rest) = after.split_once(char::is_whitespace).unwrap_or((after, ""));
    let rest = rest.trim();
    let pasted_whole =
        message.starts_with("<pasted_content") && rest.starts_with("</pasted_content");
    // `place_agent_message_block` puts the block first when the body opens with a command.
    let command_below = message.starts_with(AGENT_MESSAGE_OPENER) && rest.starts_with(['/', '!']);
    (rest.is_empty() || pasted_whole || command_below).then_some(reference)
}
