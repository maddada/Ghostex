//! Writes the current agent's part of a chat into the saved history, for a chat that is about to
//! get another agent, folder or computer.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::record::JoinedChat;
use super::{dividers, history};
use crate::domain::DomainStateError;
use crate::server::{read_runtime_text, read_session_text, AppState};
use crate::session_chat::{resolve_session_chat_transcript_agent, SessionChatMessage};
use crate::session_transcript_export::{
    export_chat_rows, SessionTranscriptExportRequest, SessionTranscriptExportSelection,
};

/// What the divider says.
pub(crate) enum Change<'a> {
    Agent {
        from: &'a str,
        to: &'a str,
        to_id: &'a str,
        to_icon: &'a str,
        /// The line's own words, when Ghostex changed the agent itself.
        because: Option<&'a str>,
    },
    /// Another project (`folder`) or another computer.
    Place {
        from: &'a str,
        to: &'a str,
        folder: bool,
        /// Takes the last move back.
        undo: bool,
    },
}

pub(super) fn internal(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError::corrupt_state(format!("This chat's history could not be saved: {error}"))
}

/// Saves everything said so far and answers the chat's record as it is with `change` drawn under
/// it: no start, no lead-in, and the earlier agents as they were. `agent_id` is the agent that has
/// the chat now. Nothing about the chat changes until the caller writes the record onto its row.
pub(crate) fn save(
    state: &AppState,
    session: &Value,
    agent_id: &str,
    change: Change<'_>,
) -> Result<JoinedChat, DomainStateError> {
    let now = chrono::Utc::now().timestamp_millis();
    let before = JoinedChat::of_session(session);
    let rows = history::settle(
        super::current_part_with_pictures(session, crate::session_chat::DecodePictures::Save)
            .map_err(internal)?,
        before.as_ref().map_or(0, |joined| joined.since),
        now,
    );
    let nothing_said = rows.is_empty();
    let mut joined = before.clone().unwrap_or_default();
    let mut current = before
        .as_ref()
        .map(|joined| (PathBuf::from(&joined.history), joined.history_bytes));
    // An agent that never answered loses the line announcing it to the next agent's. A move stays:
    // the chat was there, whatever was said, unless its person takes it back.
    let replaces = nothing_said
        && match change {
            Change::Agent { .. } => dividers::is_switch(&joined.divider),
            Change::Place { undo, .. } => undo && dividers::is_folder_move(&joined.divider),
        };
    if let Some((path, kept)) = current.as_mut().filter(|_| replaces) {
        *kept = history::read_page(path, *kept, 1).map_err(internal)?.1;
    }
    if !nothing_said {
        joined.last_agent_id = agent_id.to_string();
    }
    let last_said = rows.last().and_then(|row| row.timestamp).unwrap_or(0);
    let at = now.max(last_said).max(joined.since);
    let divider: Option<SessionChatMessage> = match change {
        Change::Agent {
            from,
            to,
            to_id,
            to_icon,
            because,
        } => {
            let back = joined.part(to_id).is_some();
            let unchanged = replaces && joined.last_agent_id.eq_ignore_ascii_case(to_id);
            (!unchanged).then(|| dividers::switched(from, to, to_icon, back, because, at))
        }
        Change::Place {
            from, to, folder, ..
        } => (!replaces).then(|| dividers::moved(from, to, folder, at)),
    };
    joined.divider = divider
        .as_ref()
        .map(|row| row.id.clone())
        .unwrap_or_default();
    joined.since = at;
    joined.start = None;
    joined.lead_in = None;
    joined.notes_from = JoinedChat::notes_key(session);
    let folder = history::folder(
        &state.paths.app_data_dir,
        &read_session_text(session, "projectId").unwrap_or_default(),
        &read_session_text(session, "sessionId").unwrap_or_default(),
    );
    let mut rows = rows;
    rows.extend(divider);
    let written = history::append(
        &folder,
        current.as_ref().map(|(path, kept)| (path.as_path(), *kept)),
        &rows,
    )
    .map_err(internal)?;
    joined.history = written.path.to_string_lossy().into_owned();
    joined.history_bytes = written.bytes;
    Ok(joined)
}

/// The files the next agent reads.
pub(crate) struct Handover {
    /// The latest turns (or, for a returning agent, the ones it missed).
    pub(crate) recent: PathBuf,
    /// The whole conversation, when `recent` leaves something out.
    pub(crate) whole: Option<PathBuf>,
}

/// Writes the conversation in `joined` as Markdown into its folder and notes how many turns it
/// has: the last turns and, when there are more, all of it. With `known_turns` (an agent that had
/// the chat until then) only what came after, or `None` when that is nothing.
///
/// CDXC:SessionChat 2026-12-23 DECISION:
/// User (Q2394): "last 20 turns", plus a file with the rest the agent can open.
pub(crate) fn write_handover(
    data_dir: &Path,
    session: &Value,
    joined: &mut JoinedChat,
    project_path: Option<&Path>,
    known_turns: Option<usize>,
) -> Result<Option<Handover>, DomainStateError> {
    let path = PathBuf::from(&joined.history);
    let rows = history::read_all(&path, joined.history_bytes).map_err(internal)?;
    let agent_name = crate::session_chat_follower::session_chat_agent_for_session(session);
    let Some(agent) = resolve_session_chat_transcript_agent(agent_name.as_deref()) else {
        return Err(internal("this agent's messages can't be read"));
    };
    let title = read_session_text(session, "title");
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let export = |last_turns: Option<usize>, skip_turns: usize| {
        let selection = SessionTranscriptExportSelection::prompts_and_answers()
            .with_last_turns(last_turns)
            .with_skip_turns(skip_turns);
        export_chat_rows(
            &SessionTranscriptExportRequest {
                agent: agent_name.as_deref(),
                agent_session_id: read_runtime_text(session, "agentSessionId").as_deref(),
                agent_session_path: None,
                session_id: &read_session_text(session, "sessionId").unwrap_or_default(),
                session_title: title.as_deref(),
                exports_dir: &folder,
                selection: Some(&selection),
                data_dir: Some(data_dir),
                project_path,
            },
            agent,
            &path,
            rows.clone(),
        )
    };
    let limit = ghostex_gx_core::handoff_prefs::HANDOFF_HISTORY_DEFAULT_TURNS;
    let recent = match export(Some(limit), known_turns.unwrap_or(0)) {
        Ok(outcome) => outcome,
        // A chat of tool rows only has nothing to hand over.
        Err(crate::session_transcript_export::SessionTranscriptExportError::EmptyTranscript {
            ..
        }) => return Ok(None),
        Err(error) => return Err(internal(error)),
    };
    joined.turns = recent.turns;
    if recent.kept_turns == 0 && known_turns.is_some() {
        let _ = std::fs::remove_file(&recent.path);
        return Ok(None);
    }
    let left_out = recent.turns.saturating_sub(known_turns.unwrap_or(0)) > recent.kept_turns;
    let whole = if left_out {
        Some(export(None, 0).map_err(internal)?.path)
    } else {
        None
    };
    Ok(Some(Handover {
        recent: recent.path,
        whole,
    }))
}
