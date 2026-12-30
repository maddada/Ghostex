//! A coordinator's turn that ends while its threads still work is stored as already seen: no
//! dot, no Notifications row, no sound, banner or push, on any client. Decided once, where the
//! turn end is stored, so a later thread finishing never raises it after the fact.
//!
//! CDXC:Notifications 2026-11-14 DECISION:
//! User: "please don't show the blue dot on any coordinator while it has workers still working. ur
//! spamming me with notifications this is annoying af. only 1 notification when u send me when all
//! done and no running workers. dont put blue dot on sidebar if not all workers done under the
//! coordinator". So:
//! - A coordinator's turn that ends while any of its threads (on this computer or another) is
//!   working stays quiet: it enters no attention (the acknowledged idle a sidebar click
//!   leaves), so no blue dot and no notification. When the last thread finishes later, nothing is
//!   raised then either: the thread's report wakes the coordinator, and its next turn end decides.
//! - A coordinator's turn that ends with no thread working gets the dot and one notification (the
//!   alert rule's `Coordinator` finished turn, packages/gx-core/src/alert_rule.rs, under Alert me
//!   for). Supersedes the part of the 2026-11-13 decision there that kept every plain finished
//!   coordinator turn quiet.
//! - What needs the user still alerts while threads work: a new `item ask --holds` from that turn
//!   (the turn keeps its dot and alert), a question form it asked (open questions raise it,
//!   session_chat_open_questions/), and any approval, question card or red dot, which are not
//!   finished turns.
//!
//! CDXC:Notifications 2026-11-14 DECISION:
//! User (Q3241 on the worker-notifications page): a thread's finished turn leaves nothing, no
//! Notifications row and no dot, while Settings > Notifications > Workers is Off (the default;
//! server/src/worker_alerts.rs). It is stored as already seen the same way; its report still
//! reaches the coordinator, which reads the thread's state, not its attention.
//!
//! CDXC:Notifications 2026-12-06 DECISION:
//! User (W282, showing a phone Notifications list full of Autopilot supervisor "Finished" rows):
//! "How can I get rid of the unnecessary notifications here please...". Ghostex's own background
//! sessions (the Autopilot supervisor and agent-started `ghostex help ask` helpers;
//! `worker_alerts::is_background_session`) settle finished turns as already seen on every computer,
//! regardless of `Alert me for` or `Workers`, leaving no blue dot, Notifications row, sound,
//! banner or phone push. Waits that need the user (asks/Needs input, approvals, stuck, blocked)
//! are left alone so they still notify.
//! SEE-ALSO: server/src/agents/activity.rs and server/src/agents/session_state_ingest.rs (where it
//! is applied), packages/gx-core/src/alert_rule.rs (the alert rule).

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::live::classify_thread_live;
use super::records::{list_threads_for, read_coordinator, SessionKey};
use super::remote_threads::list_remote_threads_for;
use super::state::{ThreadProgress, ThreadState};
use super::work::{list_work_items, WorkItem};
use crate::domain::DomainRepository;
use crate::session_status::{
    settle_entered_turn_end_as_seen, update_enters_turn_complete_attention, ActivityUpdate,
};

/// Stores a finished turn as already seen when nobody should hear of it: a Ghostex background
/// session's (`quiet_background_turn_end`), a coordinator's while its threads still work
/// (`quiet_coordinator_turn_end`), or a thread's while Workers is Off (`quiet_thread_turn_end`).
/// Returns whether it did (`quietTurnEnd` on the endpoint's result).
pub(crate) fn quiet_turn_end(
    repository: &DomainRepository<'_>,
    session: &Value,
    update: &mut ActivityUpdate,
) -> bool {
    quiet_background_turn_end(repository, session, update)
        || quiet_coordinator_turn_end(repository, session, update)
        || quiet_thread_turn_end(repository, session, update)
        || quiet_unseen_turn_end(session, update)
}

/// Stores the finished turn `update` enters as already seen, in any chat, when nothing of it shows
/// there: a message Ghostex sent by itself, answered with a bare `ok` (gx-chat-core
/// `transcript/internal_wake.rs`, the 2026-12-24 decision). A dot would lead to a chat with nothing
/// new in it.
pub(crate) fn quiet_unseen_turn_end(session: &Value, update: &mut ActivityUpdate) -> bool {
    if !update_enters_turn_complete_attention(update)
        || update.activity.get("sessionChatPrompt").is_some()
        || crate::agents::session_chat_prompt_setting(session).is_some()
        || crate::session_approval::session_has_question(session)
        || !turn_ended_with_an_ack_to(session, update, |prompt| {
            ghostex_gx_chat_core::transcript::internal_wake::shown_words(prompt).is_empty()
        })
    {
        return false;
    }
    settle_entered_turn_end_as_seen(update);
    true
}

/// Stores a Ghostex background session's finished turn `update` enters as already seen on every
/// computer (the Autopilot supervisor, agent-started `ghostex help ask` helpers), regardless of
/// `Alert me for` or `Workers`. A turn that ends on a question or approval is not a finished turn
/// and is left alone so it still notifies.
pub(crate) fn quiet_background_turn_end(
    repository: &DomainRepository<'_>,
    session: &Value,
    update: &mut ActivityUpdate,
) -> bool {
    if !update_enters_turn_complete_attention(update)
        || update.activity.get("sessionChatPrompt").is_some()
        || crate::agents::session_chat_prompt_setting(session).is_some()
        || crate::session_approval::session_has_question(session)
    {
        return false;
    }
    if !crate::worker_alerts::is_background_session(repository, session) {
        return false;
    }
    settle_entered_turn_end_as_seen(update);
    true
}

/// Stores a thread's finished turn `update` enters as already seen while Workers is Off (local
/// open or resolved threads, and threads started by a coordinator on another computer). A turn
/// that ends on a question or approval is not a finished turn and is left alone.
pub(crate) fn quiet_thread_turn_end(
    repository: &DomainRepository<'_>,
    session: &Value,
    update: &mut ActivityUpdate,
) -> bool {
    if !update_enters_turn_complete_attention(update)
        || update.activity.get("sessionChatPrompt").is_some()
        || crate::agents::session_chat_prompt_setting(session).is_some()
        || crate::session_approval::session_has_question(session)
        || crate::worker_alerts::worker_alerts().rows()
    {
        return false;
    }
    if !crate::worker_alerts::is_worker_session(repository.connection(), session) {
        return false;
    }
    settle_entered_turn_end_as_seen(update);
    true
}

/// Stores the coordinator's finished turn `update` enters as already seen while its threads still
/// work (and the turn put no holding ask on its board), OR when the coordinator ended an internal
/// wake/report turn with a bare quiet acknowledgement (`ok`/`noted`) and no open question or ask
/// (CDXC:Coordinators 2026-12-18 Q1125 `hide-internal-turns`). Returns whether it did, so the
/// caller can tell the turn-end observers (`quietTurnEnd` on the endpoint's result).
pub(crate) fn quiet_coordinator_turn_end(
    repository: &DomainRepository<'_>,
    session: &Value,
    update: &mut ActivityUpdate,
) -> bool {
    if !update_enters_turn_complete_attention(update)
        || update.activity.get("sessionChatPrompt").is_some()
        || crate::agents::session_chat_prompt_setting(session).is_some()
    {
        return false;
    }
    let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let key: SessionKey = (text("projectId").to_string(), text("sessionId").to_string());
    let db = repository.connection();
    if !read_coordinator(db, &key.0, &key.1).is_ok_and(|record| record.is_some()) {
        return false;
    }
    // CDXC:Coordinators 2026-12-23 DECISION (Q1129 `one-place-no-auto-mirror`):
    // An internal wake/report turn ending in bare `ok` / `noted` must always settle quietly even
    // while unrelated Live pages or Pings wait in Inbox; otherwise every internal wake with an
    // open page bypassed `is_quiet_internal_ack_turn` and wrote an `"ok"` Finished feed row.
    let quiet_ack = is_quiet_internal_ack_turn(session, update);
    if !quiet_ack && crate::session_approval::session_has_question(session) {
        return false;
    }
    let quiet_reason = quiet_ack || coordinator_threads_still_working(repository, &key);
    if !quiet_reason {
        return false;
    }
    let turn_started = update
        .activity
        .get("workingStartedAt")
        .and_then(Value::as_str)
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.with_timezone(&Utc));
    if let Some(since) = turn_started {
        if list_work_items(db, &key).is_ok_and(|items| raised_holding_ask_since(&items, since)) {
            return false;
        }
    }
    settle_entered_turn_end_as_seen(update);
    true
}

/// Shared classifier for a coordinator's bare quiet acknowledgement (`ok`, `ok.`, `okay`, `noted`,
/// `noted.`, `got it`).
pub(crate) fn is_quiet_ack_text(text: &str) -> bool {
    let trimmed = text
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_ascii_lowercase();
    matches!(trimmed.as_str(), "ok" | "okay" | "noted" | "got it")
}

/// Shared classifier for an internal wake/report prompt sent into a coordinator (not typed by the
/// user): the chat core's list of Ghostex-written notices, plus peer agent messages. A note can also
/// stand before the user's words (`with_leading_system_notes`): that message is the user's.
pub(crate) fn is_internal_coordinator_wake_text(text: &str) -> bool {
    use ghostex_gx_chat_core::transcript::internal_wake;
    let shown;
    let text = if text.trim_start().starts_with("<ghostex-system>") {
        shown = internal_wake::shown_words(text);
        if shown.trim().is_empty() {
            return true;
        }
        shown.as_str()
    } else {
        text
    };
    internal_wake::is_internal_coordinator_wake_text(text)
        || text
            .lines()
            .any(|line| line.trim() == super::AGENT_MESSAGE_OPENER)
}

/// Returns `true` when the session's newest completed turn was triggered by an internal wake or
/// thread report and the coordinator answered with a bare quiet acknowledgement (`ok`/`noted`).
fn is_quiet_internal_ack_turn(session: &Value, update: &ActivityUpdate) -> bool {
    turn_ended_with_an_ack_to(session, update, is_internal_coordinator_wake_text)
}

/// Whether the session's newest prompt is one `prompt_is` accepts and its turn ended with a bare
/// quiet acknowledgement, with nothing in that turn for the user: a prompt that reached the agent
/// while it worked on the user's message leaves the turn the user's.
fn turn_ended_with_an_ack_to(
    session: &Value,
    update: &ActivityUpdate,
    prompt_is: impl Fn(&str) -> bool,
) -> bool {
    use crate::session_chat::{SessionChatBlock, SessionChatRole};
    let Some(messages) = crate::notification_feed::body::tail_messages_within_local(session, 24)
    else {
        return false;
    };
    let join_text = |msg: &crate::session_chat::SessionChatMessage| {
        msg.blocks
            .iter()
            .filter_map(|block| match block {
                SessionChatBlock::Text { text } => Some(text.trim()),
                _ => None,
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    // The newest prompt decides whose turn this was: a user's turn that ended without text must
    // not borrow an older internal wake's `ok` and be marked seen.
    let Some(prompt_idx) = messages.iter().rposition(|msg| {
        msg.role == SessionChatRole::User && !msg.queued && !join_text(msg).is_empty()
    }) else {
        return false;
    };
    if !prompt_is(&join_text(&messages[prompt_idx])) {
        return false;
    }
    let Some(reply) = messages[prompt_idx + 1..].iter().rev().find(|msg| {
        msg.role == SessionChatRole::Assistant && !msg.queued && !join_text(msg).is_empty()
    }) else {
        return false;
    };
    if !is_quiet_ack_text(&join_text(reply)) {
        return false;
    }
    // The file can still end at the turn before (an OpenCode chat is read in the background): an
    // `ok` older than this turn says nothing about it, and the user's answer must keep its dot.
    let since = crate::session_status::working_started_ms(Some(&update.activity));
    if since
        .zip(reply.timestamp)
        .is_some_and(|(started, written)| written < started)
    {
        return false;
    }
    // The user's message can stand further back than the newest prompt.
    use crate::notification_feed::body::{tail_messages_and_more_local, EARLIER_TURNS_SCAN_LIMIT};
    let Some((rows, more_before)) = tail_messages_and_more_local(session, EARLIER_TURNS_SCAN_LIMIT)
    else {
        return false;
    };
    let Some(at) = rows.iter().rposition(|row| row.id == reply.id) else {
        return false;
    };
    !crate::session_chat_joined_report::turn_before_ack(&rows, at, since, more_before, prompt_is)
        .users
}

/// Whether any open thread of the coordinator is working: one here as the sidebar classifies it
/// (`coordinatorThreadState` `working`, a thread whose brief has not run yet included), or one on
/// another computer last seen working. A waiting thread does not count: one that waits on the user
/// alerts by itself, and one stuck waiting must not keep its coordinator quiet for good.
fn coordinator_threads_still_working(repository: &DomainRepository<'_>, key: &SessionKey) -> bool {
    let db = repository.connection();
    let now = crate::presentation::now_iso();
    let local = list_threads_for(db, &key.0, &key.1).is_ok_and(|threads| {
        threads
            .iter()
            .filter(|thread| !thread.is_resolved() && thread.key() != *key)
            .any(|thread| {
                let session = repository
                    .get_session(&thread.project_id, &thread.session_id)
                    .ok()
                    .flatten();
                classify_thread_live(session.as_ref(), ThreadProgress::of(thread), &now)
                    == ThreadState::Working
            })
    });
    local
        || list_remote_threads_for(db, key).is_ok_and(|threads| {
            threads.iter().any(|thread| {
                thread.resolved_at.is_none()
                    && thread.last_state.as_deref() == Some(ThreadState::Working.as_str())
            })
        })
}

/// Whether an open ask that holds the work up (`item ask --holds`) was opened since `since`, on an
/// item still open.
fn raised_holding_ask_since(items: &[WorkItem], since: DateTime<Utc>) -> bool {
    items
        .iter()
        .filter(|item| item.finished_at.is_none() && item.dropped_at.is_none())
        .flat_map(|item| item.asks.iter())
        .any(|ask| {
            ask.is_open()
                && ask.holds
                && !ask.withdrawn
                && DateTime::parse_from_rfc3339(&ask.asked_at)
                    .is_ok_and(|at| at.with_timezone(&Utc) >= since)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An OpenCode chat's file is read in the background (GitHub #3387), so at a turn's end it can
    /// still stop at the turn before.
    #[test]
    fn an_ok_older_than_the_turn_never_marks_the_users_answer_as_seen() {
        let folder = tempfile::tempdir().expect("folder");
        let transcript = folder.path().join("thread.jsonl");
        let rows = [
            json!({"type": "user", "uuid": "u1", "timestamp": "2026-12-24T11:40:00.000Z", "message": {"role": "user", "content": "<ghostex-system>\nA thread finished.\n</ghostex-system>"}}),
            json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-12-24T11:40:05.000Z", "message": {"id": "m1", "role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "ok"}]}}),
        ];
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        std::fs::write(&transcript, text).expect("transcript");
        let session = json!({
            "projectId": "p-ack", "sessionId": "s-ack", "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": {"agentName": "claude", "agentSessionPath": transcript},
        });
        let quiet = |started: &str| {
            let update = ActivityUpdate {
                activity: json!({"workingStartedAt": started}),
                entered_attention: true,
                last_active_at: None,
                previous_activity: "working".to_string(),
            };
            is_quiet_internal_ack_turn(&session, &update)
        };
        assert!(quiet("2026-12-24T11:40:00.000Z"));
        assert!(!quiet("2026-12-24T11:45:00.000Z"));
    }
}
