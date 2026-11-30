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

/// The user pressed Start on the chat's first message: the startup send it queues goes out.
pub(crate) fn note_started(project_id: &str, session_id: &str) {
    if let Ok(mut started) = STARTED.lock() {
        started.retain(|_, at| at.elapsed() < STARTED_FOR);
        started.insert(key(project_id, session_id), Instant::now());
    }
}

fn take_started(project_id: &str, session_id: &str) -> bool {
    STARTED.lock().is_ok_and(|mut started| {
        started
            .remove(&key(project_id, session_id))
            .is_some_and(|at| at.elapsed() < STARTED_FOR)
    })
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
    let startup: bool = db
        .query_row(
            "SELECT startupSend FROM session_chat_queued_prompts WHERE promptId = ?1 AND projectId = ?2 AND sessionId = ?3 AND state = 'queued'",
            params![prompt_id, project_id, session_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(storage_error)?
        .is_some_and(|flag| flag != 0);
    if !startup || take_started(project_id, session_id) {
        return Ok(false);
    }
    hand_to_user(db, project_id, session_id, prompt_id)
}

/// After a delivery found the agent not running: the row, back in the queue, becomes the chat's
/// first message, so restarting the agent never sends it on its own. Answers whether it did.
pub(crate) fn hand_waiting_row_to_user(
    db: &Connection,
    session: &Value,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
) -> Result<bool, DomainStateError> {
    if !chat_waits_for_user_start(session) {
        return Ok(false);
    }
    hand_to_user(db, project_id, session_id, prompt_id)
}

/// Moves a queued row without pictures into the chat's first message, when it has none waiting.
fn hand_to_user(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    prompt_id: &str,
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
