//! When an agent's finished turn holds a ```questions block the chat cannot read, gxserver asks
//! the agent to send those questions again in the one shape the form reads.
//!
//! CDXC:SessionChat 2026-10-17 DECISION:
//! User: "i think for 2nd one u can tell the agent the error faced when the question list isn't right instead of supporting 1 million variations ... u should tell it to reask the question only and not write any other task but with fixed format". The questions block keeps its one canonical shape (no near-miss spellings; superseded 2026-11-05 by the near-misses `parse_form` in packages/gx-visual/src/questions.rs now reads). Once the agent's turn has ended, gxserver queues it a message (`ghostex_gx_visual::questions::resend_message`) with the parser's exact error, a small example of the shape, and the instruction to re-ask only those questions with the same Q-numbers, checked with `ghostex visual check`, and nothing else. At most once per broken block and at most two in a row for a session: a third broken retry keeps its error card and nothing more is sent.
//! SEE-ALSO: packages/gx-visual/src/questions.rs (the parser, the message and its tag), packages/gx-chat-core/src/transcript/question_forms.rs (marks the broken form as asked again) and transcript/noise.rs (folds the message), apps/desktop/src/app/native_chat/question_form.rs and apps/mobile/app/src/chat/native/transcript/QuestionForm.tsx (the "asked again" line).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use ghostex_gx_chat_core::transcript::question_forms::{form_fences, parse_form, resend_form_id};
use ghostex_gx_visual::questions::{resend_message, QuestionForm};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::logging::{GxserverLogInput, LogLevel};
use crate::presentation::read_runtime_text;
use crate::server::AppState;
use crate::session_chat::{
    SessionChatBlock, SessionChatMessage, SessionChatRole, SessionChatTailPage,
};
use crate::session_chat_follower::session_chat_agent_for_session;

/// How many resend messages may follow one another before gxserver stops asking.
const MAX_IN_A_ROW: usize = 2;
/// Messages read from the transcript tail: the finished turn and the requests before it.
const SCAN_LIMIT: usize = 60;
/// How many of the latest turns are read for a broken block ([`form_to_resend`]).
const TURNS_READ: usize = 3;
/// The agent's last words reach its transcript a moment after the turn-end hook.
const SETTLE_DELAY: Duration = Duration::from_millis(1_500);

/// The form ids already asked about in this run, so a turn end seen twice sends once.
fn asked() -> &'static Mutex<HashSet<String>> {
    static ASKED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    ASKED.get_or_init(Default::default)
}

/// Called from every place an agent's activity changes (beside the notification feed): when the
/// change is a finished turn, checks it on a background thread.
pub(crate) fn observe_turn_end(state: &AppState, params: &Map<String, Value>, result: &Value) {
    if !crate::session_status::result_ended_turn(result) {
        return;
    }
    let Some(session) = result.get("session").cloned() else {
        return;
    };
    let id = |key: &str| {
        session
            .get(key)
            .and_then(Value::as_str)
            .or_else(|| params.get(key).and_then(Value::as_str))
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (id("projectId"), id("sessionId")) else {
        return;
    };
    let state = state.clone();
    std::thread::spawn(move || {
        std::thread::sleep(SETTLE_DELAY);
        check_turn(&state, &session, &project_id, &session_id);
    });
}

fn text_of(message: &SessionChatMessage) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(crate) fn transcript_tail(session: &Value) -> Option<Vec<SessionChatMessage>> {
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(
        session_chat_agent_for_session(session).as_deref(),
    )?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    let page =
        crate::session_chat::read_session_chat_tail_page(agent, &path, SCAN_LIMIT, None).ok()?;
    match &*page {
        SessionChatTailPage::Page { messages, .. } => Some(messages.clone()),
        _ => None,
    }
}

/// The broken ```questions block to ask the agent about, from its transcript's tail: the newest
/// one in its last few turns that gxserver has not asked about yet and that no readable form has
/// followed. `None` once [`MAX_IN_A_ROW`] resend messages started the latest turns, so an agent
/// that keeps failing is asked no more.
///
/// CDXC:SessionChat 2026-11-05 WHY:
/// It used to look only after the newest user message. A coordinator's queue hands it the next
/// thread report as soon as its turn ends, often inside the 1.5 s this waits for the transcript to
/// settle, so the broken block was already a turn back and was never asked about: the user saw
/// "These questions could not be shown" and had to paste the error back. The last few turns are
/// read instead, and a block the agent has since re-asked in a readable form is left alone.
pub(crate) fn form_to_resend(messages: &[SessionChatMessage]) -> Option<QuestionForm> {
    let user_turns: Vec<(usize, String)> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == SessionChatRole::User && !message.queued)
        .map(|(index, message)| (index, text_of(message)))
        .collect();
    // The requests that started the latest turns, newest first: resend after resend means the
    // agent keeps failing, and gxserver stops after MAX_IN_A_ROW.
    let in_a_row = user_turns
        .iter()
        .rev()
        .take_while(|(_, text)| resend_form_id(text).is_some())
        .count();
    if in_a_row >= MAX_IN_A_ROW {
        return None;
    }
    let already_asked: Vec<&str> = user_turns
        .iter()
        .filter_map(|(_, text)| resend_form_id(text))
        .collect();
    let from = user_turns
        .iter()
        .rev()
        .nth(TURNS_READ)
        .map_or(0, |(index, _)| index + 1);
    let forms: Vec<QuestionForm> = messages[from..]
        .iter()
        .filter(|message| message.role == SessionChatRole::Assistant && !message.queued)
        .flat_map(|message| form_fences(&text_of(message)))
        .map(|(_, body)| parse_form(&body))
        .collect();
    let last_readable = forms
        .iter()
        .rposition(|form| form.error.is_empty() && !form.questions.is_empty());
    forms
        .into_iter()
        .enumerate()
        .rev()
        .find(|(index, form)| {
            !form.error.is_empty()
                && last_readable.is_none_or(|readable| readable < *index)
                && !already_asked.contains(&form.id.as_str())
        })
        .map(|(_, form)| form)
}

/// Claims `form_id` for one resend in this run, so a turn end seen twice (or a block still in the
/// tail at the next turn end, before the queued resend reaches the transcript) asks once.
pub(crate) fn claim(form_id: &str) -> bool {
    asked()
        .lock()
        .map(|mut asked| asked.insert(form_id.to_string()))
        .unwrap_or(false)
}

/// How many non-nudge assistant turns pass before reminding again about pages that remain unpasted
/// (Q674, user note: "every few turns better i think").
const UNPASTED_NUDGE_EVERY_TURNS: u64 = 3;
/// Marker line inside Q674 nudges so we recognize our own nudge turn and never loop back-to-back.
const UNPASTED_NUDGE_MARKER: &str = "whose ```visual card block was not pasted in your reply";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct TurnNudgeState {
    /// Newest assistant reply already checked for unpasted pages (`<id>:<len>`).
    last_reply: String,
    /// Non-nudge assistant turns completed since the last unpasted-page nudge.
    turns_since_nudge: u64,
    /// Unpasted page IDs we have already nudged about at least once.
    nudged_ids: Vec<String>,
    /// Newest assistant reply already checked for phantom Q tags (Q675).
    last_phantom_reply: String,
}

fn nudge_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn nudge_metadata_key(project_id: &str, session_id: &str) -> String {
    format!("unpastedPageNudge:{project_id}:{session_id}")
}

fn read_nudge_state(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> TurnNudgeState {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [nudge_metadata_key(project_id, session_id)],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|text| serde_json::from_str::<TurnNudgeState>(&text).ok())
    .unwrap_or_default()
}

fn write_nudge_state(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    state: &TurnNudgeState,
) {
    if let Ok(text) = serde_json::to_string(state) {
        let _ = db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![
                nudge_metadata_key(project_id, session_id),
                text,
                chrono::Utc::now().to_rfc3339()
            ],
        );
    }
}

/// Newest non-empty assistant reply in `messages`, with `<id>:<len>` identity and timestamp.
fn newest_assistant_reply(
    messages: &[SessionChatMessage],
) -> Option<(String, String, Option<i64>)> {
    messages.iter().rev().find_map(|message| {
        if message.role != SessionChatRole::Assistant || message.queued {
            return None;
        }
        let text = text_of(message);
        if text.trim().is_empty() {
            return None;
        }
        Some((
            format!("{}:{}", message.id, text.len()),
            text,
            message.timestamp,
        ))
    })
}

/// Whether the user prompt that started the latest turn was already our own Q674 nudge.
fn last_turn_was_unpasted_nudge(messages: &[SessionChatMessage]) -> bool {
    messages
        .iter()
        .rev()
        .find(|message| message.role == SessionChatRole::User && !message.queued)
        .is_some_and(|message| text_of(message).contains(UNPASTED_NUDGE_MARKER))
}

/// Q674 + Q675: checks for unpasted published Live pages (nudging right away on first miss, then
/// every `UNPASTED_NUDGE_EVERY_TURNS` turns while still unpasted) and for phantom Q tags in a
/// coordinator's Needs you / Blocked section. Combines both into one `<ghostex-system>` message.
fn check_unpasted_and_phantom(
    state: &AppState,
    session: &Value,
    project_id: &str,
    session_id: &str,
    messages: &[SessionChatMessage],
) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let thread = crate::coordinators::read_thread(&db, project_id, session_id)
        .ok()
        .flatten();
    if thread.as_ref().is_some_and(|t| !t.is_resolved()) {
        return;
    }
    let Some((reply_id, reply_text, written_at)) = newest_assistant_reply(messages) else {
        return;
    };
    let key = (project_id.to_string(), session_id.to_string());
    let is_coordinator = crate::coordinators::read_coordinator(&db, project_id, session_id)
        .ok()
        .flatten()
        .is_some();
    let is_v2_coordinator = is_coordinator && crate::coordinators::is_coordinator_v2(&db, &key);
    let parent_is_v2 = thread
        .as_ref()
        .is_some_and(|t| crate::coordinators::is_coordinator_v2(&db, &t.coordinator_key()));
    // Serialize the read-decide-write step so two concurrent `observe_turn_end` threads for the
    // same finished turn cannot both see `last_reply != reply_id` and queue duplicate nudges.
    let notes = {
        let _guard = nudge_lock()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut nudge_state = read_nudge_state(&db, project_id, session_id);
        let mut state_changed = false;
        let mut notes: Vec<String> = Vec::new();

        // Q674: unpasted Live pages published via `ghostex show` (v1 coordinators and standalone
        // sessions only; Coordinators v2 surfaces pages straight into the Inbox and never asks
        // v2 coordinators or their threads to paste ```visual blocks).
        if is_v2_coordinator || parent_is_v2 {
            if !nudge_state.nudged_ids.is_empty() || nudge_state.turns_since_nudge > 0 {
                nudge_state.nudged_ids.clear();
                nudge_state.turns_since_nudge = 0;
                state_changed = true;
            }
        } else {
            let published_ids = crate::session_chat_open_questions::read_published_page_ids(
                &db, project_id, session_id,
            );
            if !published_ids.is_empty() {
                let mut pasted: HashSet<String> =
                    crate::session_chat_resources::read_entries(&db, project_id, session_id)
                        .into_iter()
                        .filter(|entry| entry.kind == "page" && entry.linked_from.is_none())
                        .map(|entry| entry.id.to_ascii_lowercase())
                        .collect();
                for message in messages
                    .iter()
                    .filter(|message| message.role == SessionChatRole::Assistant && !message.queued)
                {
                    for block in crate::visual_pages::page_blocks(&text_of(message)) {
                        pasted.insert(block.id.to_ascii_lowercase());
                    }
                }
                let removed: HashSet<String> =
                    crate::session_chat_open_questions::removed_ids(session)
                        .into_iter()
                        .map(|id| id.to_ascii_lowercase())
                        .collect();
                // The user took its answer back: the agent hears about the page when it is sent again.
                let taken_back = crate::visual_pages::taken_back_pages(&state.paths.root_dir);
                let mut unpasted_summaries = Vec::new();
                for id in &published_ids {
                    let lower = id.to_ascii_lowercase();
                    if pasted.contains(&lower)
                        || removed.contains(&lower)
                        || taken_back.contains(&lower)
                    {
                        continue;
                    }
                    let Some(summary) = crate::visual_pages::published_page_summary(
                        &state.paths.root_dir,
                        id,
                        project_id,
                        session_id,
                    ) else {
                        continue;
                    };
                    if summary.retired
                        || summary.answered
                        || summary.immediate_surface
                        || summary.from_thread.is_some()
                    {
                        continue;
                    }
                    unpasted_summaries.push(summary);
                }

                if unpasted_summaries.is_empty() {
                    if !nudge_state.nudged_ids.is_empty() || nudge_state.turns_since_nudge > 0 {
                        nudge_state.nudged_ids.clear();
                        nudge_state.turns_since_nudge = 0;
                        state_changed = true;
                    }
                } else if nudge_state.last_reply != reply_id {
                    nudge_state.last_reply = reply_id.clone();
                    state_changed = true;
                    // Prune IDs that are no longer unpasted.
                    let active_ids: HashSet<String> = unpasted_summaries
                        .iter()
                        .map(|s| s.id.to_ascii_lowercase())
                        .collect();
                    nudge_state
                        .nudged_ids
                        .retain(|id| active_ids.contains(&id.to_ascii_lowercase()));

                    let has_fresh_unpasted = unpasted_summaries.iter().any(|summary| {
                        !nudge_state
                            .nudged_ids
                            .iter()
                            .any(|known| known.eq_ignore_ascii_case(&summary.id))
                    });
                    let from_our_nudge = last_turn_was_unpasted_nudge(messages);
                    let due_repeat = if from_our_nudge {
                        nudge_state.turns_since_nudge = 0;
                        false
                    } else {
                        nudge_state.turns_since_nudge += 1;
                        nudge_state.turns_since_nudge >= UNPASTED_NUDGE_EVERY_TURNS
                    };
                    if (!from_our_nudge && has_fresh_unpasted) || due_repeat {
                        let port = state.metadata.port;
                        let blocks: Vec<String> = unpasted_summaries
                            .iter()
                            .map(|summary| {
                                crate::visual_pages::visual_block_for_published_page(port, summary)
                            })
                            .collect();
                        let count = unpasted_summaries.len();
                        let noun = if count == 1 {
                            "Live page"
                        } else {
                            "Live pages"
                        };
                        notes.push(format!(
                            "You published {count} {noun} with `ghostex show` {UNPASTED_NUDGE_MARKER} (Ghostex added it to Needs you automatically, but pasting the block puts the card in chat and lets older phones open it). Reply with the exact block{} below, or run `ghostex page retire <id>` if obsolete:\n\n{}",
                            if count == 1 { "" } else { "s" },
                            blocks.join("\n\n"),
                        ));
                        for summary in &unpasted_summaries {
                            if !nudge_state
                                .nudged_ids
                                .iter()
                                .any(|known| known.eq_ignore_ascii_case(&summary.id))
                            {
                                nudge_state.nudged_ids.push(summary.id.clone());
                            }
                        }
                        nudge_state.turns_since_nudge = 0;
                    }
                }
            }
        }

        // Q675: phantom Q-tag claims in a coordinator's Needs you / Blocked section, checked at turn end.
        // CDXC:Coordinators 2026-12-18 (Q1125 `stop-needs-you-loop`): on v2 coordinators, never
        // actively wake the coordinator with this reminder (which triggered chat apology loops);
        // drift.rs passively tells v2 coordinators to stop writing `Needs you:` footers altogether.
        if is_coordinator && !is_v2_coordinator && nudge_state.last_phantom_reply != reply_id {
            nudge_state.last_phantom_reply = reply_id;
            state_changed = true;
            let missing = crate::coordinators::phantom_question_tags(
                &reply_text,
                written_at,
                &state.paths.root_dir,
                &db,
                &key,
                session,
            );
            if let Some(note) =
                crate::coordinators::phantom_tags_note_for(&missing, is_v2_coordinator)
            {
                notes.push(note);
            }
        }

        if state_changed {
            write_nudge_state(&db, project_id, session_id, &nudge_state);
        }
        notes
    };
    if notes.is_empty() {
        return;
    }
    let refs: Vec<&str> = notes.iter().map(String::as_str).collect();
    let Some(message) = ghostex_gx_chat_core::session::appended_notes::system_message(&refs) else {
        return;
    };
    if let Err(error) =
        crate::server::queue_session_chat_prompt(state, project_id, session_id, &message, false)
    {
        let _ = state.logger.log(GxserverLogInput {
            level: LogLevel::Warn,
            event: "sessionChat.unpastedPageNudgeFailed".to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: Some(error.message),
            details: Some(json!({
                "projectId": project_id,
                "sessionId": session_id,
            })),
        });
    }
}

fn check_turn(state: &AppState, session: &Value, project_id: &str, session_id: &str) {
    let Some(messages) = transcript_tail(session) else {
        return;
    };
    let broken = form_to_resend(&messages);
    if let Some(form) = broken {
        if claim(&form.id) {
            // The queue sends it once the agent is idle and nothing waits on its screen, so it never
            // interrupts a turn, with or without a chat open.
            let outcome = crate::server::queue_session_chat_prompt(
                state,
                project_id,
                session_id,
                &resend_message(&form),
                false,
            );
            if let Err(error) = outcome {
                let _ = state.logger.log(GxserverLogInput {
                    level: LogLevel::Warn,
                    event: "sessionChat.questionsResendFailed".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: Some(error.message),
                    details: Some(json!({
                        "projectId": project_id,
                        "sessionId": session_id,
                        "formId": form.id,
                    })),
                });
            }
        }
    }
    check_unpasted_and_phantom(state, session, project_id, session_id, &messages);
}

#[cfg(test)]
#[path = "session_chat_question_resend_tests.rs"]
mod tests;
