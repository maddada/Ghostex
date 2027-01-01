//! One chat across agents, projects and computers: a chat that changes its agent or moves to
//! another computer stays the same chat, its earlier part above a line that says what changed.
//!
//! CDXC:SessionChat 2026-12-23 DECISION:
//! User: "i want switching between agents or handing over to be in the same chat, even handing over
//! between machines should stay in the same chat!!", and "to actually switch between machines or
//! switch agents it's all done from the machine picker pill or the model picker ui". Their picks on
//! the design page: ask first only while the agent is working (Q2392), the new agent gets the last
//! 20 turns plus a file with the rest (Q2394), the row moves to the other computer (Q2395), and the
//! five earlier decisions that started a second chat are replaced (Q2396). Supersedes the picker's
//! Handoff dialog (2026-09-21), the handover for chats with a conversation (2026-11-21) and the kept
//! copy on the old computer (Q548).
//!
//! How it works: when a chat leaves an agent, everything said so far is written, as the chat's own
//! rows, to one saved history file (`history.rs`), ending with the divider row. The chat's row
//! names it (`runtimeSettings.joinedChat`, `record.rs`), so the row stays the only source of truth:
//! no table, and a Ghostex that is older than this feature just shows the current agent's part.
//! Every reader of a chat reads its agent's own transcript and then continues into that one file
//! (session_chat_fork_stitch.rs, through `registry.rs`), however many agents came before.
//!
//! - [`record`]: what the chat's row keeps.
//! - [`history`]: the saved history file.
//! - [`registry`]: which transcript file belongs to which joined chat, for readers that only know
//!   the file.
//! - [`dividers`]: the rows that say what changed.
//! - [`lead_in`]: what the new agent is told, with the user's next message.
//! - [`role`]: what a coordinator, a thread, a GBot's chat and Ghostex AI hand to their new agent.
//! - [`leave`]: writes the current agent's part into the history when the chat leaves it.
//! - [`switch`]: `/api/switchChatAgent`, another agent on the same computer.
//! - [`handed_over`]: what an agent was handed right before a move stops it.
//! - [`fork_at`]: a fork from a message the current agent did not see or can't go back to.
//! - [`past_questions`]: what Codex asked before another agent got the chat, as text.
//! - [`place`]: another project on the same computer (no_project/move_chat.rs moves the row).
//! - [`computer`]: another computer, `/api/packChatMove` to `/api/finishChatMove`.
//! - [`open_asks`]: what waits for the user in a chat, which goes along to the other computer.
//! - [`outside_mark`]: repairs chats that kept an earlier agent's outside folder.
//! - [`moved_away`]: the closed row such a chat leaves, and what is still sent to it.

pub(crate) mod computer;
pub(crate) mod dividers;
pub(crate) mod fork_at;
pub(crate) mod handed_over;
pub(crate) mod history;
pub(crate) mod lead_in;
pub(crate) mod leave;
pub(crate) mod moved_away;
pub(crate) mod open_asks;
mod outside_mark;
pub(crate) mod past_questions;
pub(crate) mod place;
pub(crate) mod record;
pub(crate) mod registry;
pub(crate) mod role;
pub(crate) mod switch;

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::read_runtime_text;
use crate::session_chat::{
    resolve_session_chat_transcript_agent, resolve_session_chat_transcript_path, DecodePictures,
    SessionChatMessage, SessionChatTailPage, SessionChatTranscriptAgent,
};
use crate::session_chat_fork_stitch::{
    decode_stitched_cursor, read_session_chat_tail_page_stitched_with_pictures,
    ANCESTOR_CURSOR_BASE, JOINED_HISTORY_HOP,
};

/// The transcript a session's current agent writes, when it has one.
pub(crate) fn current_transcript(session: &Value) -> Option<(SessionChatTranscriptAgent, PathBuf)> {
    let agent = resolve_session_chat_transcript_agent(
        crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
    )?;
    let path = resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )
    .or_else(|| crate::chat_import::continued::history_while_starting(session))?;
    registry::note_session(session);
    if let (Some(project_id), Some(session_id)) = (
        session.get("projectId").and_then(Value::as_str),
        session.get("sessionId").and_then(Value::as_str),
    ) {
        registry::note_file(project_id, session_id, &path);
    }
    Some((agent, path))
}

/// The current agent's own rows, oldest first: the whole chat until it first changed agent, and
/// what was said since the last change after that.
pub(crate) fn current_part(session: &Value) -> std::io::Result<Vec<SessionChatMessage>> {
    current_part_with_pictures(session, DecodePictures::Skip)
}

/// [`current_part`] with explicit picture handling (`DecodePictures::Save` when archiving rows
/// for a chat switch or move so inline screenshots survive in the saved history).
pub(crate) fn current_part_with_pictures(
    session: &Value,
    pictures: DecodePictures,
) -> std::io::Result<Vec<SessionChatMessage>> {
    match current_transcript(session) {
        Some((agent, path)) => rows_with_pictures(agent, &path, false, pictures),
        None => Ok(Vec::new()),
    }
}

/// Whether `message_id` is from before the chat's agent, project or computer last changed. The
/// agent that has the chat now cannot go back to it.
pub(crate) fn from_before_the_change(session: &Value, message_id: &str) -> bool {
    if record::JoinedChat::of_session(session).is_none() {
        return false;
    }
    let Some((agent, path)) = current_transcript(session) else {
        return false;
    };
    rows_with_pictures(agent, &path, true, DecodePictures::Skip).is_ok_and(|rows| {
        rows.iter().any(|row| {
            row.id == message_id
                && row
                    .byte_offset
                    .is_some_and(|at| decode_stitched_cursor(at).0 == JOINED_HISTORY_HOP)
        })
    })
}

/// Whether the current agent's own conversation holds this message, so the agent can go back to it
/// itself. Always, for a chat that never changed its agent.
pub(crate) fn agent_has_message(session: &Value, message_id: &str) -> bool {
    record::JoinedChat::of_session(session).is_none()
        || current_part(session).is_ok_and(|rows| rows.iter().any(|row| row.id == message_id))
}

/// Every row of the chat `path` is the transcript of, oldest first; `whole` includes the saved
/// history of a joined chat.
pub(crate) fn rows_with_pictures(
    agent: SessionChatTranscriptAgent,
    path: &Path,
    whole: bool,
    pictures: DecodePictures,
) -> std::io::Result<Vec<SessionChatMessage>> {
    let mut before = None;
    let mut pages: Vec<Vec<SessionChatMessage>> = Vec::new();
    loop {
        let page =
            read_session_chat_tail_page_stitched_with_pictures(agent, path, 400, before, pictures)?;
        let SessionChatTailPage::Page {
            mut messages,
            has_more,
            before_offset,
            ..
        } = page.page
        else {
            break;
        };
        let in_history = decode_stitched_cursor(before_offset).0 == JOINED_HISTORY_HOP;
        if in_history && !whole {
            messages.retain(|row| row.byte_offset.is_none_or(|at| at < ANCESTOR_CURSOR_BASE));
        }
        pages.push(messages);
        if !has_more || before == Some(before_offset) || (in_history && !whole) {
            break;
        }
        before = Some(before_offset);
    }
    let mut rows: Vec<SessionChatMessage> = pages.into_iter().rev().flatten().collect();
    lead_in::hide(&mut rows);
    Ok(rows)
}

/// Rows the live stream read from `path`, given a time that keeps them below a joined chat's last
/// divider (`settle_after`).
pub(crate) fn settle_live(path: &Path, rows: &mut [SessionChatMessage]) {
    if let Some(joined) = registry::for_file(path) {
        crate::session_chat_fork_stitch::settle_after(rows, joined.since);
    }
}

/// Writes `joined` onto `session`'s row, nothing else.
pub(crate) fn write_record(
    repository: &DomainRepository<'_>,
    session: &Value,
    joined: &record::JoinedChat,
) -> Result<Value, DomainStateError> {
    let mut runtime = crate::agents::object_field(session, "runtimeSettings");
    joined.write_to(&mut runtime);
    let mut update = Map::new();
    update.insert("projectId".into(), json!(session.get("projectId")));
    update.insert("sessionId".into(), json!(session.get("sessionId")));
    update.insert("runtimeSettings".into(), Value::Object(runtime));
    repository.update_session(&update)
}

/// Fills the registry from every session row, at start, and repairs rows an older Ghostex wrote.
pub(crate) fn load(db: &rusqlite::Connection, server_id: &str) {
    if let Ok(sessions) = DomainRepository::new(db, server_id).list_sessions(None) {
        sessions.iter().for_each(registry::note_session);
        outside_mark::repair(db, server_id, &sessions);
    }
}
