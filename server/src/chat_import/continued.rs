//! An imported chat whose agent history is gone, continued when you send in it: Ghostex quietly
//! hands it over to a new conversation of the same agent, in the same chat.
//!
//! CDXC:ChatImport 2026-12-05 DECISION:
//! User (read-only handover page, "Build it": yes): "for read-only we need to solve that by doing
//! hand over to a new thread when user wants to chat we need to hide the fact that it's read only
//! from the user and he should be able to send chat there normally". Their picks: the same title,
//! the same place, the chat's own agent, the old chat folded in (one chat, its messages above
//! yours), the terminal only after a first message, and a quiet line whose words say plainly that
//! this is an imported chat now continuing in Ghostex ("different text please that's clearer").
//! So the first message you send writes the imported history as Ghostex's own handover (the
//! `prompts_and_answers` export, the file Handoff / Export writes) and starts the session's agent
//! on a fresh conversation in the same session, with the handover's lead-in and link before your
//! words. The chat reads as one: the imported history above a "fork-boundary" divider carrying
//! the quiet line, then the new conversation (session_chat_fork_stitch.rs), and the lead-in is
//! hidden from your message (`hide_lead_in`). Nothing is deleted: the history file stays where
//! the import wrote it.
//!
//! The new conversation names its history itself: its first message links the handover, and the
//! handover's folder holds `continued.json` naming the history file. Nothing else has to remember
//! which transcript continues which, so it survives restarts and works on every reader.
//! SEE-ALSO: server/src/session_chat_send/send_http.rs (calls `begin` on a send),
//! server/src/session_chat_fork_stitch.rs (`imported_lineage`, the stitched read),
//! packages/gx-core/src/session_handoff.rs (`handoff_draft`, the lead-in and link).

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Transaction, TransactionBehavior};
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::{read_runtime_text, read_session_text, AppState};
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};
use crate::session_chat_follower::session_chat_agent_for_session;
use crate::session_transcript_export::{
    export_session_transcript, SessionTranscriptExportRequest, SessionTranscriptExportSelection,
};
use crate::storage::open_gxserver_database;

/// `runtimeSettings` key naming the imported history a continued chat began from.
pub(crate) const HISTORY_PATH_KEY: &str = "importedHistoryPath";
/// `runtimeSettings` key naming the handover a continued chat's first message links.
const HANDOVER_PATH_KEY: &str = "importedHandoverPath";

/// The folder, under Ghostex's data folder, holding each continued chat's handover.
const CONTINUED_FOLDER: [&str; 2] = ["imported-chats", "continued"];
/// The file in a handover's folder naming the history it was written from.
const META_FILE: &str = "continued.json";
/// How every handover's first line starts (`handoff_lead_in`).
const LEAD_IN_START: &str = "You are continuing from ";

/// The app an imported chat came from, as the lead-in and the quiet line name it.
fn source_name(session: &Value) -> &'static str {
    match read_runtime_text(session, super::IMPORTED_FROM_KEY).as_deref() {
        Some("t3Code") => "T3 Code",
        Some("claudeDesktop") => "the Claude desktop app",
        _ => "Claude Code",
    }
}

/// The quiet line between the imported history and what was said in Ghostex.
pub(crate) fn quiet_line(source: &str) -> String {
    format!("Imported from {source}. Continuing it here in Ghostex.")
}

fn bad_request(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

/// For a send to an imported chat whose agent history is gone: writes its handover, turns the
/// session into a fresh conversation of its own agent (no agent session yet, so waking it starts
/// one), and answers the text to put before the message. `None` for every other chat.
///
/// A chat whose folder is gone can't continue anywhere, so the send is refused with the same
/// words any chat with a missing folder gets.
pub(crate) fn begin(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<Option<String>, DomainStateError> {
    let db =
        open_gxserver_database(&state.paths).map_err(|error| bad_request(error.to_string()))?;
    // Per-chat exclusion protects the handoff files. Export without a
    // SQLite write reservation, then verify the source again before saving.
    static HANDOFFS: std::sync::OnceLock<[std::sync::Mutex<()>; 32]> = std::sync::OnceLock::new();
    let slot = session_id
        .bytes()
        .fold(0usize, |v, c| v.wrapping_mul(31).wrapping_add(c as usize))
        % 32;
    let _guard = HANDOFFS.get_or_init(Default::default)[slot]
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Some(session) = repository.get_session(project_id, session_id)? else {
        return Ok(None);
    };
    if !super::is_read_only_import(&session) {
        return Ok(lead_in_again(&db, project_id, session_id, &session));
    }
    let cwd = read_session_text(&session, "cwd").or_else(|| {
        repository
            .get_project(project_id)
            .ok()
            .flatten()
            .and_then(|project| read_session_text(&project, "path"))
    });
    let Some(cwd) = cwd.filter(|cwd| Path::new(cwd).is_dir()) else {
        return Err(bad_request(match read_session_text(&session, "cwd") {
            Some(cwd) => format!("Its folder {cwd} no longer exists."),
            None => "Its folder no longer exists.".to_string(),
        }));
    };
    let history = read_runtime_text(&session, "agentSessionPath")
        .ok_or_else(|| bad_request("This chat has no history left to continue from."))?;
    let mut folder = state.paths.app_data_dir.clone();
    for part in CONTINUED_FOLDER {
        folder.push(part);
    }
    folder.push(format!("{project_id}-{session_id}"));
    fs::create_dir_all(&folder).map_err(|error| bad_request(error.to_string()))?;
    let title = read_session_text(&session, "title").unwrap_or_default();
    let agent = session_chat_agent_for_session(&session);
    let selection = SessionTranscriptExportSelection::prompts_and_answers();
    let exported = export_session_transcript(&SessionTranscriptExportRequest {
        agent: agent.as_deref(),
        agent_session_id: None,
        agent_session_path: Some(&history),
        session_id,
        session_title: Some(&title),
        exports_dir: &folder,
        selection: Some(&selection),
        data_dir: Some(&state.paths.app_data_dir),
        project_path: Some(Path::new(&cwd)),
    })
    .map_err(|error| {
        bad_request(format!(
            "Ghostex could not write this chat's history: {error}"
        ))
    })?;
    let source = source_name(&session);
    fs::write(
        folder.join(META_FILE),
        json!({ "historyPath": history, "source": source }).to_string(),
    )
    .map_err(|error| bad_request(error.to_string()))?;

    let transaction = Transaction::new_unchecked(&db, TransactionBehavior::Immediate)
        .map_err(|e| bad_request(e.to_string()))?;
    let Some(current) = repository.get_session(project_id, session_id)? else {
        return Ok(None);
    };
    if !super::is_read_only_import(&current)
        || read_runtime_text(&current, "agentSessionPath").as_deref() != Some(history.as_str())
    {
        return Err(bad_request(
            "The chat changed while preparing the handoff. Try again.".to_string(),
        ));
    }
    let mut runtime: Map<String, Value> = current
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime.remove(super::READ_ONLY_KEY);
    runtime.remove("agentSessionId");
    runtime.remove("agentSessionPath");
    runtime.insert(HISTORY_PATH_KEY.to_string(), json!(history));
    runtime.insert(
        HANDOVER_PATH_KEY.to_string(),
        json!(exported.path.to_string_lossy()),
    );
    let update = json!({
        "projectId": project_id,
        "sessionId": session_id,
        "runtimeSettings": runtime,
    });
    repository.update_session(update.as_object().expect("object"))?;
    drop(repository);
    transaction
        .commit()
        .map_err(|error| bad_request(error.to_string()))?;
    Ok(Some(ghostex_gx_core::session_handoff::handoff_draft(
        &exported.path.to_string_lossy(),
        &title,
        source,
    )))
}

/// Whether a send to this session may need `begin`: an imported chat whose history is gone, or a
/// continued one whose new conversation has not started. Read from the session the send already
/// holds, so every other send skips `begin`'s writer reservation.
pub(crate) fn may_begin(session: &Value) -> bool {
    super::is_read_only_import(session) || history_while_starting(session).is_some()
}

/// How long after the handover is written a send never repeats it: the first message may still
/// be on its way to the agent, which has not yet named its new conversation.
const HANDOVER_IN_FLIGHT: std::time::Duration = std::time::Duration::from_secs(60);

/// A continued chat whose new conversation never started (its agent failed to start, so the
/// first message was not sent): the next message carries the handover instead, or the agent
/// would start without the old chat. `None` while the first message may still be on its way (a
/// message waits in the queue, the agent is up, or the handover is under a minute old), so a
/// second quick send does not repeat it.
fn lead_in_again(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> Option<String> {
    history_while_starting(session)?;
    let handover =
        read_runtime_text(session, HANDOVER_PATH_KEY).filter(|path| Path::new(path).is_file())?;
    let written = fs::metadata(&handover)
        .and_then(|meta| meta.modified())
        .ok()?;
    if written
        .elapsed()
        .map_or(true, |age| age < HANDOVER_IN_FLIGHT)
    {
        return None;
    }
    if crate::acp::channel::live(project_id, session_id, "send").is_some() {
        return None;
    }
    let waiting = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        db, project_id, session_id,
    );
    if !waiting.queue.is_empty() {
        return None;
    }
    let title = read_session_text(session, "title").unwrap_or_default();
    Some(ghostex_gx_core::session_handoff::handoff_draft(
        &handover,
        &title,
        source_name(session),
    ))
}

/// The history a continued chat shows while its new conversation has not written anything yet,
/// so the chat never goes blank between your first message and the agent's first record.
pub(crate) fn history_while_starting(session: &Value) -> Option<PathBuf> {
    if read_runtime_text(session, "agentSessionId").is_some()
        || read_runtime_text(session, "agentSessionPath").is_some()
    {
        return None;
    }
    read_runtime_text(session, HISTORY_PATH_KEY)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

/// The handover's file a message's text opens with, when it is a continued import's lead-in:
/// `You are continuing from "<title>" in <app>.`, a blank line, then `[<title> Handoff](<path>)`
/// whose folder sits under `imported-chats/continued`. Answers the lines the lead-in takes.
fn lead_in(text: &str) -> Option<(PathBuf, usize)> {
    if !text.starts_with(LEAD_IN_START) {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let (index, link) = lines
        .iter()
        .enumerate()
        .take(4)
        .skip(1)
        .find(|(_, line)| line.trim_start().starts_with('['))?;
    let target = link_target(link.trim())?;
    let folder = target.parent()?;
    let mut parts = folder.components().rev().skip(1);
    let continued = parts.next()?.as_os_str() == CONTINUED_FOLDER[1];
    let imported = parts.next()?.as_os_str() == CONTINUED_FOLDER[0];
    (continued && imported).then_some((target, index + 1))
}

/// The destination of a Markdown link `[label](dest)`, undoing `handoff_draft`'s escapes.
fn link_target(link: &str) -> Option<PathBuf> {
    // The label's own `]` are escaped (a title like `fix [a](b)`), so its end is the first
    // unescaped `]`, which must be followed by `(`.
    let mut label_end = None;
    let mut chars = link.char_indices().skip(1);
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            ']' => {
                label_end = Some(index);
                break;
            }
            _ => {}
        }
    }
    let label_end = label_end?;
    let start = link
        .get(label_end..)?
        .strip_prefix("](")
        .map(|_| label_end + 2)?;
    let rest = link.get(start..)?.strip_suffix(')')?;
    let mut out = String::new();
    if let Some(inner) = rest.strip_prefix('<') {
        let inner = inner.strip_suffix('>')?;
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            out.push(if ch == '\\' { chars.next()? } else { ch });
        }
    } else {
        let mut chars = rest.chars();
        while let Some(ch) = chars.next() {
            out.push(if ch == '\\' { chars.next()? } else { ch });
        }
    }
    (!out.is_empty()).then(|| PathBuf::from(out))
}

/// The imported history a transcript continues, read from its first message's handover: the
/// history file and the quiet line. `None` for every other first message.
pub(crate) fn continued_history(first_user_text: &str) -> Option<(PathBuf, String)> {
    let (handover, _) = lead_in(first_user_text)?;
    let meta: Value =
        serde_json::from_str(&fs::read_to_string(handover.parent()?.join(META_FILE)).ok()?).ok()?;
    let history = PathBuf::from(meta.get("historyPath")?.as_str()?);
    let source = meta
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("another app");
    Some((history, quiet_line(source)))
}

/// The text of a message's first text block.
pub(crate) fn first_text(message: &SessionChatMessage) -> Option<&str> {
    message.blocks.iter().find_map(|block| match block {
        SessionChatBlock::Text { text } => Some(text.as_str()),
        _ => None,
    })
}

/// Your first message in a continued chat, without the handover's lead-in and link the agent got
/// before it: the chat shows only what you wrote.
pub(crate) fn hide_lead_in(mut message: SessionChatMessage) -> SessionChatMessage {
    if message.role != SessionChatRole::User {
        return message;
    }
    for block in message.blocks.iter_mut() {
        if let SessionChatBlock::Text { text } = block {
            if let Some(words) = without_lead_in(text) {
                *text = words;
            }
            break;
        }
    }
    message
}

/// The words of a message after the handover's lead-in and link, or None when it has none.
/// Every echo of that first message the chat shows (its queued bubble too) shows only these, so
/// the bubble matches the transcript row `hide_lead_in` shows and clears once it is delivered.
pub(crate) fn without_lead_in(text: &str) -> Option<String> {
    let (_, lines) = lead_in(text)?;
    let rest: Vec<&str> = text.split('\n').skip(lines).collect();
    Some(rest.join("\n").trim_start_matches('\n').to_string())
}
