//! A fork of a joined chat from one of its messages: the same rows up to that message as the new
//! chat's saved history, and a fresh conversation of the current agent under them. No single
//! agent's own conversation holds those rows, so none can be forked instead.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::record::{JoinedChat, LeadIn};
use super::{history, lead_in, leave};
use crate::domain::DomainStateError;
use crate::server::read_session_text;
use crate::session_chat::SessionChatRole;

pub(crate) struct ForkSeed {
    pub(crate) joined: JoinedChat,
    /// The file the fork's agent reads first.
    pub(crate) handover: Option<PathBuf>,
}

/// The record of a chat forked from `session` at `message_id`, or `None` for a chat that never
/// changed its agent.
pub(crate) fn seed(
    data_dir: &Path,
    session: &Value,
    message_id: &str,
    project_path: Option<&Path>,
) -> Result<Option<ForkSeed>, DomainStateError> {
    let Some(source) = JoinedChat::of_session(session) else {
        return Ok(None);
    };
    let now = chrono::Utc::now().timestamp_millis();
    let mut rows = history::read_all(Path::new(&source.history), source.history_bytes)
        .map_err(leave::internal)?;
    rows.extend(history::settle(
        super::current_part(session).map_err(leave::internal)?,
        source.since,
        now,
    ));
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
    let since = now.max(rows[at].timestamp.unwrap_or(0));
    // No line of its own: every fork gets the chat's "Forked from" line.
    let mut joined = JoinedChat {
        since,
        last_agent_id: source.last_agent_id,
        ..JoinedChat::default()
    };
    let folder = history::folder(
        data_dir,
        &read_session_text(session, "projectId").unwrap_or_default(),
        &read_session_text(session, "sessionId").unwrap_or_default(),
    );
    let written = history::append(&folder, None, &rows).map_err(leave::internal)?;
    joined.history = written.path.to_string_lossy().into_owned();
    joined.history_bytes = written.bytes;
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
