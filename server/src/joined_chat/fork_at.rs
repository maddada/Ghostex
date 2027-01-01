//! A fork from a message that starts a fresh conversation of the agent: the same rows up to that
//! message as the new chat's saved history, above it. For a joined chat, whose rows no single
//! agent's own conversation holds, and for an agent that can't cut its own conversation at a
//! message (every one but Claude Code, agents/fork_handover.rs).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::record::{JoinedChat, LeadIn};
use super::{history, lead_in, leave};
use crate::domain::DomainStateError;
use crate::server::read_session_text;
use crate::session_chat::{SessionChatMessage, SessionChatRole};
use crate::session_chat_fork_stitch::FORK_BOUNDARY_MESSAGE_ID_PREFIX;

pub(crate) struct ForkSeed {
    pub(crate) joined: JoinedChat,
    /// The file the fork's agent reads first.
    pub(crate) handover: Option<PathBuf>,
}

/// The record of a chat forked from the joined chat `session` at `message_id`, or `None` for a chat
/// that never changed its agent.
pub(crate) fn seed(
    data_dir: &Path,
    session: &Value,
    message_id: &str,
    project_path: Option<&Path>,
) -> Result<Option<ForkSeed>, DomainStateError> {
    let Some(source) = JoinedChat::of_session(session) else {
        return Ok(None);
    };
    let before = history::read_all(Path::new(&source.history), source.history_bytes)
        .map_err(leave::internal)?;
    let mut joined = up_to_message(
        data_dir,
        session,
        message_id,
        before,
        source.since,
        source.last_agent_id,
    )?;
    let handover = leave::write_handover(data_dir, session, &mut joined, project_path, None)?;
    let title = read_session_text(session, "title").unwrap_or_default();
    joined.lead_in = handover.as_ref().map(|handover| LeadIn {
        text: lead_in::for_message_fork(&title, &handover.recent, handover.whole.as_deref()),
        sent_at: None,
    });
    Ok(Some(ForkSeed {
        joined,
        handover: handover.map(|handover| handover.recent),
    }))
}

/// The same for a chat that never changed its agent, whose conversation up to the message was
/// already written to `handover` (`turns` in all) for the fork's agent to read. The fork's first
/// message brings it along unless `in_box`: then a link to it waits in the fork's box, for a
/// terminal, where Ghostex doesn't see what the user sends.
pub(crate) fn seed_from_handover(
    data_dir: &Path,
    session: &Value,
    message_id: &str,
    handover: &Path,
    turns: usize,
    in_box: bool,
) -> Result<ForkSeed, DomainStateError> {
    let agent_id = read_session_text(session, "agentId").unwrap_or_default();
    let mut joined = up_to_message(data_dir, session, message_id, Vec::new(), 0, agent_id)?;
    joined.turns = turns;
    let title = read_session_text(session, "title").unwrap_or_default();
    joined.lead_in = (!in_box).then(|| LeadIn {
        text: lead_in::for_message_fork(&title, handover, None),
        sent_at: None,
    });
    Ok(ForkSeed {
        joined,
        handover: Some(handover.to_path_buf()),
    })
}

/// Saves `before` and what the current agent's part of `session` says up to `message_id` as a
/// history of its own.
fn up_to_message(
    data_dir: &Path,
    session: &Value,
    message_id: &str,
    before: Vec<SessionChatMessage>,
    since: i64,
    last_agent_id: String,
) -> Result<JoinedChat, DomainStateError> {
    let now = chrono::Utc::now().timestamp_millis();
    // Save inline pictures into `<data>/i/` before archiving the fork's history so tool
    // screenshots and pasted image references survive in both the fork history and handover file.
    let mut part =
        super::current_part_with_pictures(session, crate::session_chat::DecodePictures::Save)
            .map_err(leave::internal)?;
    // A chat that is itself a Codex fork: its divider stands under its own "Forked from" line, not
    // under the new chat's.
    part.retain(|row| !row.id.starts_with(FORK_BOUNDARY_MESSAGE_ID_PREFIX));
    let mut rows = before;
    rows.extend(history::settle(part, since, now));
    let at = rows
        .iter()
        .position(|row| row.id == message_id)
        .filter(|at| {
            matches!(
                rows[*at].role,
                SessionChatRole::User | SessionChatRole::Assistant
            )
        })
        .ok_or_else(|| {
            DomainStateError::bad_request("That message can't be forked from.".to_string())
        })?;
    rows.truncate(at + 1);
    let folder = history::folder(
        data_dir,
        &read_session_text(session, "projectId").unwrap_or_default(),
        &read_session_text(session, "sessionId").unwrap_or_default(),
    );
    let written = history::append(&folder, None, &rows).map_err(leave::internal)?;
    // No line of its own: every fork gets the chat's "Forked from" line.
    Ok(JoinedChat {
        history: written.path.to_string_lossy().into_owned(),
        history_bytes: written.bytes,
        since: now.max(rows[at].timestamp.unwrap_or(0)),
        last_agent_id,
        ..JoinedChat::default()
    })
}
