//! A GBot chat on an agent whose input box Ghostex can't read: a message that would be typed into
//! an agent that may not be reading becomes the chat's unsent first message, which the user starts
//! from its card once the agent is ready (session_chat_first_message.rs).
//!
//! CDXC:GBots 2026-11-30 WHY: GBots on every agent (PR #918 review): on such an agent nothing on
//! screen says when it reads its input, so a message typed while it starts went to the shell when
//! the agent gave up (not signed in, a failed update, no network), and the shell ran the GBot's
//! task. The agent's own program being in front (CDXC:SessionChat 2026-11-30 in
//! zmx/foreground_job.rs) can't tell starting from reading. So in a GBot chat on such an agent,
//! the first message into a freshly started agent (a new chat's first message, a startup send
//! after a wake) and a message that finds the agent not running wait for the user's Start instead
//! of being typed; a message to an agent that took one already goes as before. The user's choice
//! to run GBots on every agent stays whole: no agent is left out.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::domain::DomainStateError;

/// How long a Start lets its message go out without waiting for another Start.
const STARTED_FOR: Duration = Duration::from_secs(30 * 60);

static STARTED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

/// The card's title for a message handed back to the user, which is not the chat's first.
const HANDED_TITLE: &str = "Message not sent";

/// A chat send the agent's terminal refused, with what held it, keyed by session: the send waits
/// in the queue as a startup send, and its card says why once it is handed back
/// (`note_refused_send`).
static REFUSED: LazyLock<Mutex<HashMap<String, (String, crate::zmx::AgentFront)>>> =
    LazyLock::new(Default::default);

/// Why each session's waiting message was handed back, with its text, for the card's words.
static HANDED: LazyLock<Mutex<HashMap<String, (String, &'static str)>>> =
    LazyLock::new(Default::default);

fn key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}|{session_id}")
}

/// Whether `session` is a GBot chat on an agent whose input box Ghostex can't read. Windows runs
/// GBots only on agents with a reader (session.rs `bot_agent_rows_from_projects`).
pub(crate) fn chat_waits_for_user_start(session: &Value) -> bool {
    if !cfg!(unix)
        || session
            .pointer(&format!("/runtimeSettings/{}", super::CHAT_KEY))
            .is_none()
    {
        return false;
    }
    let agent = crate::session_chat_composer::session_chat_composer_agent_id(session);
    !crate::session_chat_composer::has_session_chat_composer_signature(agent.as_deref())
}

/// The user pressed Start on the chat's first message: the startup send it queues goes out,
/// however often it waits for the agent to settle first.
pub(crate) fn note_started(project_id: &str, session_id: &str) {
    if let Ok(mut started) = STARTED.lock() {
        started.retain(|_, at| at.elapsed() < STARTED_FOR);
        started.insert(key(project_id, session_id), Instant::now());
    }
}

/// A message went out to the agent, or went back to the card: the next startup send needs
/// another Start.
pub(crate) fn forget_started(project_id: &str, session_id: &str) {
    if let Ok(mut started) = STARTED.lock() {
        started.remove(&key(project_id, session_id));
    }
}

fn started(project_id: &str, session_id: &str) -> bool {
    STARTED.lock().is_ok_and(|started| {
        started
            .get(&key(project_id, session_id))
            .is_some_and(|at| at.elapsed() < STARTED_FOR)
    })
}

/// The card's title and note for a waiting message that was handed back to the user, while
/// `text` is still the one waiting; `None` for the chat's own first message.
///
/// WHY: kept in memory, not in the first-message table, so this PR adds no migration; after a
/// gxserver restart the card shows the first message's words again, as it did before.
pub(crate) fn card_words(
    project_id: &str,
    session_id: &str,
    text: &str,
) -> Option<(&'static str, &'static str)> {
    let handed = HANDED.lock().ok()?;
    let (handed_text, note) = handed.get(&key(project_id, session_id))?;
    (handed_text == text).then_some((HANDED_TITLE, *note))
}

/// Before the queue delivers a row: a startup send in such a chat that no Start let through
/// becomes the chat's first message instead. Answers whether it did.
pub(crate) fn hand_startup_send_to_user(
    db: &Connection,
    session: &Value,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Result<bool, DomainStateError> {
    if !chat_waits_for_user_start(session) {
        return Ok(false);
    }
    let row: Option<(i64, String)> = db
        .query_row(
            "SELECT startupSend, text FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'queued'",
            params![prompt_id, project_id, session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(storage_error)?;
    let Some((_, text)) = row.filter(|(startup, _)| *startup != 0) else {
        return Ok(false);
    };
    if started(project_id, session_id) {
        return Ok(false);
    }
    // A send the terminal refused says what refused it; a startup send after a wake was not
    // refused, its agent has just started.
    let refused = REFUSED.lock().ok().and_then(|mut refused| {
        refused
            .remove(&key(project_id, session_id))
            .filter(|(refused_text, _)| *refused_text == text)
            .map(|(_, front)| front)
    });
    let note = refused.map_or("Agent just started", front_note);
    hand_to_user(db, project_id, session_id, prompt_id, note)
}

/// A chat send to a GBot chat found the agent not running, or another program in front of it,
/// and waits in the queue as a startup send: its card says so once it is handed back.
pub(crate) fn note_refused_send(
    project_id: &str,
    session_id: &str,
    text: &str,
    front: crate::zmx::AgentFront,
) {
    if let Ok(mut refused) = REFUSED.lock() {
        refused.insert(key(project_id, session_id), (text.to_string(), front));
    }
}

/// The line beside the card's title for a message the agent's terminal refused.
fn front_note(front: crate::zmx::AgentFront) -> &'static str {
    match front {
        crate::zmx::AgentFront::OtherProgram => "Another program is in front of the agent",
        _ => "Agent not running",
    }
}

/// After a delivery found the agent not running, or another program in front of it: the row,
/// back in the queue, becomes the chat's waiting message, so restarting the agent never sends it
/// on its own. Answers whether it did.
pub(crate) fn hand_waiting_row_to_user(
    db: &Connection,
    session: &Value,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    front: crate::zmx::AgentFront,
) -> Result<bool, DomainStateError> {
    if !chat_waits_for_user_start(session) {
        return Ok(false);
    }
    hand_to_user(db, project_id, session_id, prompt_id, front_note(front))
}

/// Moves a queued row without pictures into the chat's first message, when it has none waiting.
fn hand_to_user(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
    note: &'static str,
) -> Result<bool, DomainStateError> {
    if crate::session_chat_first_message::read(db, project_id, session_id).is_some() {
        return Ok(false);
    }
    let row: Option<(String, Option<String>)> = db
        .query_row(
            "SELECT text, imagePaths FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'queued'",
            params![prompt_id, project_id, session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(storage_error)?;
    let Some((text, images)) = row else {
        return Ok(false);
    };
    if images.is_some_and(|images| !matches!(images.trim(), "" | "[]")) {
        return Ok(false);
    }
    crate::session_chat_first_message::hold_in(db, project_id, session_id, &text)
        .map_err(storage_error)?;
    if let Ok(mut handed) = HANDED.lock() {
        handed.insert(key(project_id, session_id), (text, note));
    }
    forget_started(project_id, session_id);
    if crate::session_chat_queue_suggestions::is_entry(db, prompt_id) {
        let how = crate::session_needs_you::EntryLeaves::Sent;
        crate::session_needs_you::settle_queued_entry(
            db,
            (project_id, session_id),
            prompt_id,
            how,
        )?;
    }
    db.execute(
        "DELETE FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![prompt_id, project_id, session_id],
    )
    .map_err(storage_error)?;
    Ok(true)
}

fn storage_error(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    }
}
