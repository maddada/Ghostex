//! CDXC:SessionStatus 2026-09-12 DECISION:
//! User: always show attention for unanswered asynchronous questions, including while the agent keeps working.
//! Observe every running Codex session independently of chat subscriptions. Pending questions are separate from agentActivity so they cannot interrupt work or trigger completion handling.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::domain::DomainRepository;
use crate::server::{read_runtime_text, AppState};
use crate::session_chat::*;
use crate::storage::open_gxserver_database;

#[derive(Default)]
struct QuestionCursor {
    path: PathBuf,
    version: Option<TranscriptFileVersion>,
    started_at: Option<i64>,
    part_start: u64,
    boundary: String,
    incremental: SessionChatIncrementalState,
    seen: HashSet<String>,
    pending: Vec<(String, String)>,
}

pub(crate) fn answer_prefix(title: &str) -> String {
    let mut end = title.len().min(512);
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    format!("> {}\n\n", title[..end].replace(['\r', '\n'], " "))
}

fn observe_messages(
    seen: &mut HashSet<String>,
    pending: &mut Vec<(String, String)>,
    messages: Vec<SessionChatMessage>,
    started_at: Option<i64>,
    part_start: u64,
) {
    for message in messages {
        if message.byte_offset.is_some_and(|at| at < part_start) {
            continue;
        }
        if message.role == SessionChatRole::Assistant {
            if message
                .timestamp
                .zip(started_at)
                .is_some_and(|(at, start)| at < start)
            {
                continue;
            }
            for (index, question) in message
                .async_questions
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                let key = format!("{}:{index}", message.id);
                if seen.insert(key.clone()) {
                    pending.push((key, answer_prefix(&question.title)));
                }
            }
        } else if message.role == SessionChatRole::User {
            let text = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    SessionChatBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            let mut matching = pending
                .iter()
                .enumerate()
                .filter(|(_, (_, prefix))| text.starts_with(prefix));
            // CDXC:SessionChat 2026-10-04 WHY:
            // A framed reply loses its canonical question ID in the decoder. Equal prefixes cannot identify a card; the verified answer endpoint retires its exact ID separately. Keep dismissed entries in this ambiguity check so replay cannot retire a sibling.
            if let Some((index, _)) = matching.next() {
                if matching.next().is_none() {
                    pending.remove(index);
                }
            }
        }
    }
}

pub(crate) fn spawn_async_question_status_task(
    state: &Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut cursors = HashMap::new();
        loop {
            let state = state.clone();
            cursors = crate::server::blocking_background(move || {
                refresh(&state, &mut cursors);
                cursors
            })
            .await
            .unwrap_or_default();
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
        }
    })
}

fn refresh(state: &AppState, cursors: &mut HashMap<String, QuestionCursor>) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(sessions) = repository.running_sessions() else {
        return;
    };
    let mut active = HashSet::new();
    for session in sessions.iter() {
        if resolve_session_chat_transcript_agent(
            crate::session_chat_follower::session_chat_agent_for_session(&session).as_deref(),
        ) != Some(SessionChatTranscriptAgent::Codex)
        {
            continue;
        }
        let (Some(project_id), Some(session_id)) = (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) else {
            continue;
        };
        let key = crate::server::session_observer_key(project_id, session_id);
        active.insert(key.clone());
        let Some(path) = resolve_session_chat_transcript_path(
            SessionChatTranscriptAgent::Codex,
            read_runtime_text(&session, "agentSessionId").as_deref(),
            read_runtime_text(&session, "agentSessionPath").as_deref(),
        ) else {
            continue;
        };
        let Ok(version) = read_transcript_file_version(&path) else {
            continue;
        };
        let started_at = record_process_run_start(state, &session, project_id, session_id);
        let part_start = part_start(&session, &path);
        let cursor = cursors.entry(key).or_default();
        if cursor.path != path
            || cursor.started_at != started_at
            || cursor.part_start != part_start
            || cursor.version.as_ref().is_some_and(|old| {
                old.identity != version.identity
                    || version.size < cursor.incremental.offset
                    || (old != &version
                        && boundary_fingerprint(&path, cursor.incremental.offset)
                            .ok()
                            .as_deref()
                            != Some(&cursor.boundary))
            })
        {
            *cursor = QuestionCursor {
                path: path.clone(),
                started_at,
                part_start,
                ..Default::default()
            };
        }
        if cursor.version.as_ref() != Some(&version) {
            // Stream the initial history once, then only appended bytes. A bounded tail could lose a question during a long-running turn.
            let mut on_batch = |messages| {
                observe_messages(
                    &mut cursor.seen,
                    &mut cursor.pending,
                    messages,
                    started_at,
                    part_start,
                )
            };
            let Ok(messages) = read_incremental_transcript_messages(
                &path,
                &mut cursor.incremental,
                decode_codex_transcript_line,
                Some(&mut on_batch),
                None,
                None,
                None,
            ) else {
                continue;
            };
            on_batch(messages);
            cursor.boundary =
                boundary_fingerprint(&path, cursor.incremental.offset).unwrap_or_default();
            cursor.version = Some(version);
        }
        let dismissed = retired_question_ids(&session);
        let candidates: Vec<_> = cursor
            .pending
            .iter()
            .filter(|(id, _)| !dismissed.contains(id))
            .collect();
        if !candidates.is_empty() {
            if let Ok(capture) =
                crate::zmx::read_zmx_session_history_capture(&repository, project_id, session_id)
            {
                if !capture.truncated {
                    for preview in
                        crate::session_chat_notice::codex_queued_input_previews(&capture.text)
                    {
                        let matching: Vec<_> = cursor
                            .pending
                            .iter()
                            .filter(|(_, prefix)| {
                                let prefix =
                                    prefix.split_whitespace().collect::<Vec<_>>().join(" ");
                                preview
                                    .strip_prefix(&prefix)
                                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                                    || (preview.chars().count() >= 12
                                        && prefix.starts_with(&preview))
                            })
                            .collect();
                        // A clipped preview must identify exactly one question before retiring it.
                        if matching.len() == 1 && !dismissed.contains(&matching[0].0) {
                            let _ = dismiss(state, project_id, session_id, &matching[0].0);
                        }
                    }
                }
            }
        }
        let ids: Vec<&str> = cursor.pending.iter().map(|(id, _)| id.as_str()).collect();
        if session
            .pointer("/runtimeSettings/sessionChatAsyncQuestionIds")
            .cloned()
            .unwrap_or(json!([]))
            != json!(ids)
        {
            let _ = publish_pending(state, &session, project_id, session_id, &ids);
        }
    }
    cursors.retain(|key, _| active.contains(key));
}

fn broadcast(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> anyhow::Result<()> {
    let _sequence = state
        .presentation_event_sequence
        .lock()
        .map_err(|_| anyhow::anyhow!("Presentation lock unavailable"))?;
    let repository = DomainRepository::new(db, &state.metadata.server_id);
    let delta = crate::presentation::build_presentation_session_delta(
        db,
        &repository,
        project_id,
        session_id,
    )?;
    let revision = crate::presentation::increment_presentation_revision(db)?;
    state.event_hub.broadcast(json!({
        "delta": delta, "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
        "revision": revision, "serverId": state.metadata.server_id, "type": "presentationDelta",
    }));
    drop(_sequence);
    if let Some(session) = repository.get_session(project_id, session_id)? {
        crate::session_chat_interactive::emit_session_chat_prompt_state_frame(state, &session);
    }
    Ok(())
}

/// CDXC:SessionChat 2026-09-17 WHY:
/// Codex's unanswered async question UI belongs to its current process run. Replaying questions from before startup/resume resurrected a card that was no longer present in the CLI.
/// Turn completion and compaction do not start a new run, so questions still pending there remain answerable.
///
/// CDXC:SessionChat 2026-12-31 WHY:
/// That start belongs to Codex, so a chat that changed its agent set it aside, and with no boundary every question Codex ever asked in the chat came back as an open card nobody could answer or skip (GitHub #3598). Another agent never has a question of Codex's open, and when Codex gets the chat back, what is above the last divider is past. The rows keep their questions (joined_chat/past_questions.rs).
pub(crate) fn async_questions_since(session: &Value) -> Option<i64> {
    let started = codex_run_started_at(session);
    if another_agent_has_chat(session) {
        return Some(EVERY_QUESTION_IS_PAST);
    }
    started.max(codex_got_chat_back_at(session))
}

/// The first time a row can have since another agent had this chat of Codex's: its current agent's
/// rows are all given one after the divider (`settle_after`). A chat that only went to another
/// project or computer never left Codex.
fn codex_got_chat_back_at(session: &Value) -> Option<i64> {
    let joined = session.pointer("/runtimeSettings/joinedChat")?;
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let divider = text(joined, "divider");
    let last = text(joined, "lastAgentId");
    // No line at all: the agent between said nothing (or a move was taken back).
    let unmarked = divider.is_empty()
        && joined
            .get("parts")
            .and_then(Value::as_array)
            .is_some_and(|parts| !parts.is_empty());
    let left_codex = unmarked
        || crate::joined_chat::dividers::is_switch(&divider)
        || (!last.is_empty() && !last.eq_ignore_ascii_case(&text(session, "agentId")));
    let since = joined.get("since")?.as_i64()?;
    (left_codex && since > 0).then_some(since + 1)
}

/// The end of the year 9999: later than any question, and a whole number in every client.
const EVERY_QUESTION_IS_PAST: i64 = 253_402_300_799_000;

/// When the Codex that has the chat now started, for readers of its own transcript, whose times a
/// joined chat's divider can't be compared with (a clock set back, another computer's).
pub(crate) fn codex_run_started_at(session: &Value) -> Option<i64> {
    parse_started_at(read_runtime_text(session, "sessionChatCodexStartedAt"))
}

/// Whether an agent other than Codex has the chat now. A chat whose agent isn't known is not one.
pub(crate) fn another_agent_has_chat(session: &Value) -> bool {
    crate::session_chat_follower::session_chat_agent_for_session(session).is_some_and(|agent| {
        resolve_session_chat_transcript_agent(Some(&agent))
            != Some(SessionChatTranscriptAgent::Codex)
    })
}

/// Where the current part of a chat that went back to Codex starts in Codex's transcript.
pub(crate) fn part_start(session: &Value, path: &Path) -> u64 {
    session
        .pointer("/runtimeSettings/joinedChat/start")
        .filter(|start| {
            start
                .get("path")
                .and_then(Value::as_str)
                .is_some_and(|start| Path::new(start) == path)
        })
        .and_then(|start| start.get("offset")?.as_u64())
        .unwrap_or(0)
}

/// CDXC:SessionChat 2026-09-24 WHY:
/// The SessionStart hook is not a reliable run boundary: most running Codex sessions had never recorded one, and a thread resumed in another session kept none, so its old questions came back as cards and Skip failed with "Codex is not showing its pending questions". The live Codex process start is the run boundary; a later hook time (a /clear in the same process) still wins.
fn record_process_run_start(
    state: &AppState,
    session: &Value,
    project_id: &str,
    session_id: &str,
) -> Option<i64> {
    let stored = codex_run_started_at(session);
    let Ok((_, started)) = crate::session_chat_fleet_process::current_process(session, "codex")
    else {
        return stored;
    };
    if stored.is_some_and(|at| at >= started) {
        return stored;
    }
    let at = chrono::DateTime::from_timestamp_millis(started)?
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    if let Ok(db) = open_gxserver_database(&state.paths) {
        let changed = db.execute(
            r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.sessionChatCodexStartedAt', ?3)
            WHERE projectId = ?1 AND sessionId = ?2"#,
            rusqlite::params![project_id, session_id, at],
        );
        if changed.is_ok_and(|changed| changed > 0) {
            let _ = broadcast(state, &db, project_id, session_id);
        }
    }
    Some(started)
}

fn parse_started_at(value: Option<String>) -> Option<i64> {
    value
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok())
        .map(|value| value.timestamp_millis())
}

pub(crate) fn publish_pending(
    state: &AppState,
    session: &Value,
    project_id: &str,
    session_id: &str,
    ids: &[&str],
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    // Dismissals live in a separate member and are filtered during projection, so a concurrent Skip cannot be undone by this pass.
    // The chat may have changed its agent since `session` was read: only the conversation the questions are from gets them.
    let changed = db.execute(
        r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.sessionChatAsyncQuestionIds', json(?3))
        WHERE projectId = ?1 AND sessionId = ?2
        AND json_extract(runtimeSettingsJson, '$.agentSessionId') IS ?4
        AND coalesce(json_extract(runtimeSettingsJson, '$.sessionChatAsyncQuestionIds'), '[]') != ?3"#,
        rusqlite::params![
            project_id,
            session_id,
            serde_json::to_string(ids)?,
            session
                .pointer("/runtimeSettings/agentSessionId")
                .and_then(Value::as_str),
        ],
    )?;
    if changed > 0 {
        broadcast(state, &db, project_id, session_id)?;
    }
    Ok(())
}

pub(crate) fn dismiss(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    question_id: &str,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    let changed = db.execute(
        r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson,
            '$.sessionChatAsyncQuestionsDismissed', json_insert(coalesce(json_extract(runtimeSettingsJson, '$.sessionChatAsyncQuestionsDismissed'), '[]'), '$[#]', ?3))
        WHERE projectId = ?1 AND sessionId = ?2
        AND NOT EXISTS (SELECT 1 FROM json_each(json_extract(runtimeSettingsJson, '$.sessionChatAsyncQuestionsDismissed')) WHERE value = ?3)"#,
        rusqlite::params![project_id, session_id, question_id],
    )?;
    if changed > 0 {
        broadcast(state, &db, project_id, session_id)?;
    }
    Ok(())
}

pub(crate) fn retired_question_ids(session: &Value) -> Vec<String> {
    session
        .pointer("/runtimeSettings/sessionChatAsyncQuestionsDismissed")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn pending_question_count(session: &Value) -> usize {
    if crate::autopilot::never_asks(session) {
        return 0;
    }
    let dismissed = session
        .pointer("/runtimeSettings/sessionChatAsyncQuestionsDismissed")
        .and_then(Value::as_array);
    session
        .pointer("/runtimeSettings/sessionChatAsyncQuestionIds")
        .and_then(Value::as_array)
        // A row an older Ghostex left with Codex's ids when the chat changed its agent (GitHub #3598).
        .filter(|ids| {
            let joined = session.pointer("/runtimeSettings/joinedChat");
            !(joined.is_some_and(Value::is_object)
                && !ids.is_empty()
                && another_agent_has_chat(session))
        })
        .map(|ids| {
            ids.iter()
                .filter(|id| !dismissed.is_some_and(|dismissed| dismissed.contains(id)))
                .count()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(id: &str, at: i64, offset: u64) -> SessionChatMessage {
        serde_json::from_value(json!({
            "id": id, "role": "assistant", "source": "transcript", "timestamp": at,
            "blocks": [{ "type": "text", "text": "Meanwhile I go on." }],
            "asyncQuestions": [{ "title": id }], "byteOffset": offset,
        }))
        .expect("message")
    }

    /// Only the part of the transcript since Codex got the chat back counts, by its place in the
    /// file: a clock that was set back since must not hide a question that is open now.
    #[test]
    fn an_earlier_part_asks_nothing_and_a_later_one_does() {
        let (mut seen, mut pending) = Default::default();
        observe_messages(
            &mut seen,
            &mut pending,
            vec![asked("before", 5_000, 100), asked("now", 2_000, 900)],
            Some(1_000),
            900,
        );
        let ids: Vec<_> = pending.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["now:0"]);
    }
}
