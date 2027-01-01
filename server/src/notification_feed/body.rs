use serde_json::Value;

use crate::presentation::read_runtime_text;
use crate::session_chat::{SessionChatBlock, SessionChatRole, SessionChatTailPage};
use crate::session_chat_follower::session_chat_agent_for_session;

/// Messages scanned from the transcript tail when looking for the newest assistant text.
const NOTIFICATION_BODY_SCAN_LIMIT: usize = 60;

/// The text of the agent's newest assistant message, so a feed row says what the agent said instead of only that it stopped.
/// Reads the provider transcript tail the same way the chat prompt scanner does; every miss (no agent, no transcript, no assistant text in the window) returns None and the caller falls back to a kind label.
pub(crate) fn last_assistant_message_text(session: &Value) -> Option<String> {
    // A Claude cloud session has no transcript here; its latest status line stands in.
    if let Some(text) = crate::claude_cloud::notification_text(session) {
        return Some(text);
    }
    last_assistant_message(session).map(|(text, _)| text)
}

/// The newest reply as a notification row shows it: plain words on one line. Its Markdown and the
/// blocks only Ghostex reads (`visual`, `questions`) are taken out by the cleaner the desktop
/// notifications use, so the row and the notification say the same.
pub(crate) fn last_assistant_message_words(session: &Value) -> Option<String> {
    if let Some(text) = crate::claude_cloud::notification_text(session) {
        return Some(text);
    }
    if let Some(answer) = answer_before_ack(session) {
        return plain_words(&answer);
    }
    // Text blocks stay paragraphs, so a code fence that opens one still starts its line.
    let (text, _) = last_assistant_message_joined(session, "\n\n")?;
    plain_words(&text)
}

/// The answer to the user that a turn's closing `ok` stands after, when that `ok` is for a thread's
/// report or a note that reached the agent in the turn (`session_chat_joined_report.rs`): what the
/// finished turn has to say, as the agent wrote it. `None` for every other newest reply.
pub(crate) fn answer_before_ack(session: &Value) -> Option<String> {
    use crate::coordinators::{is_internal_coordinator_wake_text, is_quiet_ack_text};
    let messages = tail_messages(session)?;
    let newest_reply = |messages: &[crate::session_chat::SessionChatMessage]| {
        messages.iter().rposition(|message| {
            message.role == SessionChatRole::Assistant
                && !message.queued
                && !reply_text(message, " ").is_empty()
        })
    };
    if !is_quiet_ack_text(&reply_text(&messages[newest_reply(&messages)?], " ")) {
        return None;
    }
    let (messages, more_before) = tail_messages_and_more(session, EARLIER_TURNS_SCAN_LIMIT)?;
    let at = newest_reply(&messages)?;
    // A newer prompt's turn has not said anything yet.
    if messages[at + 1..].iter().any(|message| {
        message.role == SessionChatRole::User
            && !message.queued
            && !reply_text(message, " ").is_empty()
    }) {
        return None;
    }
    let turn = crate::session_chat_joined_report::turn_before_ack(
        &messages,
        at,
        crate::session_status::working_started_ms(
            session.pointer("/runtimeSettings/agentActivity"),
        ),
        more_before,
        is_internal_coordinator_wake_text,
    );
    let answer = turn.answer.filter(|_| turn.users && turn.internal)?;
    Some(reply_text(&messages[answer], "\n\n"))
}

fn plain_words(markdown: &str) -> Option<String> {
    let words = ghostex_gx_chat_core::transcript::reference_words::reference_words(markdown);
    crate::presentation::reply_preview::format_reply_preview(&words)
        .map(|preview| preview.lines().collect::<Vec<_>>().join(" "))
}

/// [`last_assistant_message_text`] with the message's transcript timestamp in milliseconds.
pub(crate) fn last_assistant_message(session: &Value) -> Option<(String, Option<i64>)> {
    last_assistant_message_joined(session, " ")
}

/// Up to `max_messages` newest non-empty assistant replies from the transcript tail, joined with
/// newlines (newest first). Used when a caller needs the full report text rather than the 600-char
/// `lastReport` excerpt (e.g. matching a shown Live page's file path in `coming_pages.rs`).
pub(crate) fn recent_assistant_messages_text(
    session: &Value,
    max_messages: usize,
) -> Option<String> {
    recent_assistant_messages_text_with(session, max_messages, true)
}

/// [`recent_assistant_messages_text`] reading only mirror files already on disk (never asks
/// OpenCode over HTTP under coordinator locks).
pub(crate) fn recent_assistant_messages_text_local(
    session: &Value,
    max_messages: usize,
) -> Option<String> {
    recent_assistant_messages_text_with(session, max_messages, false)
}

fn recent_assistant_messages_text_with(
    session: &Value,
    max_messages: usize,
    refresh_opencode: bool,
) -> Option<String> {
    if max_messages == 0 {
        return None;
    }
    let messages =
        tail_messages_within_with(session, NOTIFICATION_BODY_SCAN_LIMIT, refresh_opencode)?;
    let texts: Vec<String> = messages
        .iter()
        .rev()
        .filter(|message| message.role == SessionChatRole::Assistant && !message.queued)
        .filter_map(|message| {
            let text = reply_text(message, "\n");
            (!text.trim().is_empty()).then_some(text)
        })
        .take(max_messages)
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

/// The agent's newest reply as it wrote it (its text blocks one paragraph apart, so its lines keep
/// the Markdown structure the marked sections are read from), only while it is the newest text in
/// the transcript:
/// `None` when a prompt written after it (the reply to it not written yet) is newer, so a turn's
/// handover is never read from the turn before it.
pub(crate) fn newest_reply_markdown(session: &Value) -> Option<String> {
    let transcript_agent = crate::session_chat::resolve_session_chat_transcript_agent(
        session_chat_agent_for_session(session).as_deref(),
    )?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        transcript_agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    let page = crate::session_chat::read_session_chat_tail_page(
        transcript_agent,
        &path,
        NOTIFICATION_BODY_SCAN_LIMIT,
        None,
    )
    .ok()?;
    let SessionChatTailPage::Page { messages, .. } = &*page else {
        return None;
    };
    let text_of = |message: &crate::session_chat::SessionChatMessage| {
        message
            .blocks
            .iter()
            .filter_map(|block| match block {
                SessionChatBlock::Text { text } => Some(text.trim()),
                _ => None,
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    let (message, text) = messages
        .iter()
        .rev()
        .filter(|message| !message.queued && message.role != SessionChatRole::System)
        .map(|message| (message, text_of(message)))
        .find(|(_, text)| !text.is_empty())?;
    (message.role == SessionChatRole::Assistant).then_some(text)
}

/// The last reply of a session whose work is over, as it wrote it. Compactions after it are no turn;
/// `None` when it can't be read or a prompt after it was never answered.
pub(crate) fn last_report_markdown(session: &Value) -> Option<String> {
    let messages = tail_messages_within(session, EARLIER_TURNS_SCAN_LIMIT)?;
    let last = messages
        .iter()
        .rev()
        .filter(|message| {
            !message.queued
                && message.role != SessionChatRole::System
                && !is_compaction_row(message)
        })
        .find(|message| !reply_text(message, " ").is_empty())?;
    (last.role == SessionChatRole::Assistant).then(|| reply_text(last, "\n\n"))
}

/// What a coordinator thread's "finished its turn" report can say, from one read of its
/// transcript tail.
#[derive(Debug)]
pub(crate) enum FinishedTurnReply {
    /// The newest reply, written after the thread's last report (or with no time to compare).
    New(String),
    /// The newest reply is the one already forwarded, and nothing but system rows came after it:
    /// no turn ended since the last report.
    AlreadyReported,
    /// No reply newer than the last report could be read, though rows after it show a turn ran.
    Unreadable,
}

/// The newest reply for a thread last reported at `reported_ms`.
///
/// CDXC:Coordinators 2026-11-25 FIX:
/// GitHub #748: an OpenCode thread whose final report had reached its coordinator intact kept
/// sending "finished its turn, but its final message could not be read": five over two minutes
/// while leftover shells flipped it working and idle again, one after two hours of quiet when the
/// coordinator's next message was confirmed before its turn showed up, one after plain system
/// rows. Each flip set `observedWorking` again, and the report's lookup then filtered out the reply
/// it had already sent and called the turn unreadable. A reply already forwarded with nothing but
/// system rows after it now says so (`AlreadyReported`), and no report is sent for it; a turn that
/// did run since (a prompt, a tool row or any assistant row newer than the report) and left no
/// reply is still reported as unreadable.
///
/// CDXC:Coordinators 2026-12-23 WHY:
/// A compaction is not a turn either. Ghostex compacts an idle thread by sending it `/compact`, and
/// Claude records the command and its "Compacted" output as user rows, so each idle compaction told
/// the coordinator "finished its turn, but its final message could not be read".
pub(crate) fn finished_turn_reply(session: &Value, reported_ms: Option<i64>) -> FinishedTurnReply {
    finished_turn_reply_with(session, reported_ms, true)
}

/// [`finished_turn_reply`] reading only mirror files already on disk (never asks OpenCode over
/// HTTP).
pub(crate) fn finished_turn_reply_local(
    session: &Value,
    reported_ms: Option<i64>,
) -> FinishedTurnReply {
    finished_turn_reply_with(session, reported_ms, false)
}

fn finished_turn_reply_with(
    session: &Value,
    reported_ms: Option<i64>,
    refresh_opencode: bool,
) -> FinishedTurnReply {
    let Some(messages) =
        tail_messages_within_with(session, NOTIFICATION_BODY_SCAN_LIMIT, refresh_opencode)
    else {
        return FinishedTurnReply::Unreadable;
    };
    let messages: Vec<_> = messages.iter().filter(|message| !message.queued).collect();
    let Some(position) = messages.iter().rposition(|message| {
        message.role == SessionChatRole::Assistant && !reply_text(message, " ").is_empty()
    }) else {
        return FinishedTurnReply::Unreadable;
    };
    let reply = messages[position];
    match (reply.timestamp, reported_ms) {
        (Some(written), Some(reported)) if written <= reported => {
            let nothing_since = messages[position + 1..].iter().all(|message| {
                message.role == SessionChatRole::System
                    || message.timestamp.is_some_and(|at| at <= reported)
                    || is_compaction_row(message)
            });
            if nothing_since {
                FinishedTurnReply::AlreadyReported
            } else {
                FinishedTurnReply::Unreadable
            }
        }
        _ => FinishedTurnReply::New(reply_text(reply, " ")),
    }
}

/// The `/compact` that shortened the chat, or what it printed.
fn is_compaction_row(message: &crate::session_chat::SessionChatMessage) -> bool {
    message.role == SessionChatRole::User
        && ghostex_gx_chat_core::transcript::noise::is_compaction_user_text(&reply_text(
            message, " ",
        ))
}

/// Transcript rows read back for turns that ended since the last report: a turn's tool rows count,
/// so this reaches further than the newest reply needs.
pub(crate) const EARLIER_TURNS_SCAN_LIMIT: usize = 400;

/// The final replies of turns that ended after `since_ms` other than the newest turn, oldest first
/// (`coordinators::earlier_turn_replies`, GitHub #1525).
pub(crate) fn unreported_earlier_turns(session: &Value, since_ms: i64) -> Vec<String> {
    unreported_earlier_turns_with(session, since_ms, true)
}

/// [`unreported_earlier_turns`] reading only mirror files already on disk (never asks OpenCode
/// over HTTP).
pub(crate) fn unreported_earlier_turns_local(session: &Value, since_ms: i64) -> Vec<String> {
    unreported_earlier_turns_with(session, since_ms, false)
}

fn unreported_earlier_turns_with(
    session: &Value,
    since_ms: i64,
    refresh_opencode: bool,
) -> Vec<String> {
    let Some(messages) =
        tail_messages_within_with(session, EARLIER_TURNS_SCAN_LIMIT, refresh_opencode)
    else {
        return Vec::new();
    };
    let rows: Vec<_> = messages
        .iter()
        .map(crate::coordinators::earlier_turn_row)
        .collect();
    crate::coordinators::earlier_turn_replies(&rows, |row| row.at.is_some_and(|at| at > since_ms))
}

fn reply_text(message: &crate::session_chat::SessionChatMessage, separator: &str) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

fn tail_messages(session: &Value) -> Option<Vec<crate::session_chat::SessionChatMessage>> {
    tail_messages_within(session, NOTIFICATION_BODY_SCAN_LIMIT)
}

/// The newest `limit` messages of the session's transcript, oldest first (a Being built page's
/// request in `coordinators/coming_pages.rs` looks further back than a notification does).
pub(crate) fn tail_messages_within(
    session: &Value,
    limit: usize,
) -> Option<Vec<crate::session_chat::SessionChatMessage>> {
    tail_messages_and_more(session, limit).map(|(messages, _)| messages)
}

/// [`tail_messages_within`] reading only mirror files already on disk (never asks OpenCode over
/// HTTP under coordinator locks or hook ingest).
pub(crate) fn tail_messages_within_local(
    session: &Value,
    limit: usize,
) -> Option<Vec<crate::session_chat::SessionChatMessage>> {
    tail_messages_within_with(session, limit, false)
}

/// [`tail_messages_within`], and whether the transcript holds more before them.
pub(crate) fn tail_messages_and_more(
    session: &Value,
    limit: usize,
) -> Option<(Vec<crate::session_chat::SessionChatMessage>, bool)> {
    tail_messages_and_more_with(session, limit, true)
}

/// [`tail_messages_and_more`] reading only mirror files already on disk.
pub(crate) fn tail_messages_and_more_local(
    session: &Value,
    limit: usize,
) -> Option<(Vec<crate::session_chat::SessionChatMessage>, bool)> {
    tail_messages_and_more_with(session, limit, false)
}

fn tail_messages_within_with(
    session: &Value,
    limit: usize,
    refresh_opencode: bool,
) -> Option<Vec<crate::session_chat::SessionChatMessage>> {
    tail_messages_and_more_with(session, limit, refresh_opencode).map(|(messages, _)| messages)
}

fn tail_messages_and_more_with(
    session: &Value,
    limit: usize,
    refresh_opencode: bool,
) -> Option<(Vec<crate::session_chat::SessionChatMessage>, bool)> {
    let transcript_agent = crate::session_chat::resolve_session_chat_transcript_agent(
        session_chat_agent_for_session(session).as_deref(),
    )?;
    let path = if refresh_opencode {
        crate::session_chat::resolve_session_chat_transcript_path(
            transcript_agent,
            read_runtime_text(session, "agentSessionId").as_deref(),
            read_runtime_text(session, "agentSessionPath").as_deref(),
        )?
    } else {
        crate::session_chat::resolve_session_chat_transcript_path_local(
            transcript_agent,
            read_runtime_text(session, "agentSessionId").as_deref(),
            read_runtime_text(session, "agentSessionPath").as_deref(),
        )?
    };
    let page = if refresh_opencode {
        crate::session_chat::read_session_chat_tail_page(transcript_agent, &path, limit, None)
    } else {
        crate::session_chat::read_session_chat_tail_page_local(transcript_agent, &path, limit, None)
    }
    .ok()?;
    let SessionChatTailPage::Page {
        messages, has_more, ..
    } = &*page
    else {
        return None;
    };
    Some((messages.clone(), *has_more))
}

fn last_assistant_message_joined(
    session: &Value,
    separator: &str,
) -> Option<(String, Option<i64>)> {
    let messages = tail_messages(session)?;
    messages
        .iter()
        .rev()
        .filter(|message| message.role == SessionChatRole::Assistant && !message.queued)
        .find_map(|message| {
            let text = reply_text(message, separator);
            (!text.trim().is_empty()).then_some((text, message.timestamp))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// G5hii, G9cfn and G7flu, 2026-12-24: idle finished threads that were compacted.
    #[test]
    fn a_compaction_is_not_a_finished_turn() {
        let folder = tempfile::tempdir().expect("folder");
        let transcript = folder.path().join("thread.jsonl");
        let user = |uuid: &str, at: &str, text: &str| json!({"type": "user", "uuid": uuid, "timestamp": at, "message": {"role": "user", "content": text}});
        let mut summary = user(
            "c2",
            "2026-12-24T12:40:51.921Z",
            "This session is being continued from a previous conversation that ran out of context.",
        );
        summary["isCompactSummary"] = json!(true);
        summary["isVisibleInTranscriptOnly"] = json!(true);
        let mut caveat = user(
            "c3",
            "2026-12-24T12:40:25.150Z",
            "<local-command-caveat>The command below was run directly in Claude Code.</local-command-caveat>",
        );
        caveat["isMeta"] = json!(true);
        let mut rows = vec![
            user("u1", "2026-12-24T11:40:00.000Z", "Merge it"),
            json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-12-24T11:47:36.033Z", "message": {"id": "m1", "role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "Merged."}]}}),
            json!({"type": "system", "subtype": "compact_boundary", "uuid": "c1", "timestamp": "2026-12-24T12:40:51.926Z", "content": "Conversation compacted", "compactMetadata": {"trigger": "manual", "preTokens": 300_000}}),
            summary,
            caveat,
            user("c4", "2026-12-24T12:40:25.150Z", "<command-name>/compact</command-name>\n            <command-message>compact</command-message>\n            <command-args></command-args>"),
            user("c5", "2026-12-24T12:40:52.295Z", "<local-command-stdout>Compacted PreCompact ['/opt/ghostex/gxserver/bin/gxserver' acp-claude-session-start] completed successfully\nPostCompact [GHOSTEX_AGENT='claude' /bin/bash '/home/u/.local/share/ghostex/hooks/agent-shell-notify.sh'] completed successfully: {\"continue\":true}</local-command-stdout>"),
        ];
        let session = json!({
            "projectId": "p-compact", "sessionId": "s-compact", "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": {"agentName": "claude", "agentSessionPath": transcript},
        });
        let read = |rows: &[Value]| {
            let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
            std::fs::write(&transcript, text).expect("transcript");
            finished_turn_reply(&session, Some(1_798_112_868_000))
        };
        assert!(matches!(read(&rows), FinishedTurnReply::AlreadyReported));
        // A turn that ran since and left no reply still is one.
        rows.push(user("u2", "2026-12-24T12:41:30.000Z", "Carry on"));
        assert!(matches!(read(&rows), FinishedTurnReply::Unreadable));
    }
}
