use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use serde_json::Value;

use crate::{
    domain::DomainRepository,
    session_chat_history_facts::{history_facts, Newest, Window},
    session_chat_notice::SessionChatTerminalNotice,
};

struct ClearedNotice {
    instance: String,
    response_at: i64,
}

struct RewoundInputRejected {
    /// `notice.identity()`, independent of `detected_at` so a rewind pager overwriting the option
    /// cache and forcing a fresh `detected_at` cannot resurrect the cleared 400 banner.
    identity: String,
    rewound_at: i64,
}

fn cleared() -> &'static Mutex<HashMap<String, ClearedNotice>> {
    static CLEARED: OnceLock<Mutex<HashMap<String, ClearedNotice>>> = OnceLock::new();
    CLEARED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn rewound_input_rejected() -> &'static Mutex<HashMap<String, RewoundInputRejected>> {
    static REWOUND: OnceLock<Mutex<HashMap<String, RewoundInputRejected>>> = OnceLock::new();
    REWOUND.get_or_init(|| Mutex::new(HashMap::new()))
}

fn usage_limit_errors() -> &'static Mutex<HashMap<String, i64>> {
    static USAGE_LIMIT_ERRORS: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    USAGE_LIMIT_ERRORS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// When the session's transcript last recorded an open usage-limit error (at or after the latest
/// assistant reply), if `refresh` has observed one. Anchors dateless clock reset times such as
/// `"resets 2:50pm (Europe/Berlin)"` across a gxserver restart.
pub(crate) fn usage_limit_error_at(
    project: &str,
    session: &str,
) -> Option<chrono::DateTime<chrono::Utc>> {
    let ms = usage_limit_errors()
        .lock()
        .ok()
        .and_then(|entries| entries.get(&key(project, session)).copied())?;
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
}

fn key(project: &str, session: &str) -> String {
    crate::server::session_observer_key(project, session)
}

fn instance(notice: &SessionChatTerminalNotice) -> String {
    format!("{}\n{}", notice.identity(), notice.detected_at)
}

/// Whether an agent's error message is it reporting a usage limit: Claude's "You've hit your session limit", "You've reached your weekly limit", "You're out of usage credits" and "You're out of extra usage", Codex's "hit your usage limit" and the other three its screen rule knows (spend cap, workspace credits, quota), and a Codex turn that ended on a 429 (the usage-limit screen rule in session_chat_notice/rules.rs says why).
/// Shared by the transcript scan below and the Native chat's failed-turn notice (session_chat_options/detection.rs), so both paths call the same words a limit.
pub(crate) fn usage_limit_error_message(message: &str) -> bool {
    let text = message.to_lowercase();
    text.contains("usage limit")
        || text.contains("last status: 429")
        || text.contains("unexpected status 429")
        || text.contains("out of usage credits")
        || text.contains("out of extra usage")
        || text.contains("your workspace is out of credits")
        || text.contains("hit your spend cap")
        || text.contains("quota exceeded. check your plan")
        || ((text.contains("hit your") || text.contains("reached your")) && text.contains("limit"))
}

pub(crate) fn has_cleared_error(
    state: &crate::server::AppState,
    project: &str,
    session: &str,
) -> bool {
    state.session_chat_option_cache.lock().is_ok_and(|entries| {
        entries
            .get(&key(project, session))
            .and_then(|entry| entry.value.notice.as_ref())
            .is_some_and(|notice| !visible(project, session, notice))
    })
}

pub(crate) fn visible(project: &str, session: &str, notice: &SessionChatTerminalNotice) -> bool {
    // Native (ACP) `inputRejected` notices come directly from live `acp_state["lastError"]`,
    // which is already cleared on turn start, `/clear`, and rewind; terminal scrollback
    // suppression must never hide a live Native error.
    if notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
        && notice.source == crate::session_chat_notice::SessionChatTerminalNoticeSource::Watchdog
    {
        return true;
    }
    if notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
        && rewound_input_rejected()
            .lock()
            .ok()
            .and_then(|entries| {
                entries
                    .get(&key(project, session))
                    .map(|entry| entry.identity.clone())
            })
            .as_deref()
            == Some(notice.identity().as_str())
    {
        return false;
    }
    cleared()
        .lock()
        .ok()
        .and_then(|entries| {
            entries
                .get(&key(project, session))
                .map(|entry| entry.instance.clone())
        })
        .as_deref()
        != Some(instance(notice).as_str())
}

/// Captures the identity of any currently cached (or recently retired) Terminal `inputRejected`
/// screen notice BEFORE a rewind opens the agent's TUI pager and overwrites the option cache.
pub(crate) fn current_input_rejected_identity(
    state: &crate::server::AppState,
    project: &str,
    session: &str,
) -> Option<String> {
    let matches_screen_rejected = |notice: &SessionChatTerminalNotice| {
        notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
            && notice.source == crate::session_chat_notice::SessionChatTerminalNoticeSource::Screen
    };
    state
        .session_chat_option_cache
        .lock()
        .ok()
        .and_then(|entries| {
            let entry = entries.get(&key(project, session))?;
            entry
                .value
                .notice
                .as_ref()
                .filter(|notice| matches_screen_rejected(notice))
                .or_else(|| {
                    entry
                        .retired_notice
                        .as_ref()
                        .map(|(notice, _)| notice)
                        .filter(|notice| matches_screen_rejected(notice))
                })
                .map(SessionChatTerminalNotice::identity)
        })
}

/// Records that a Terminal `inputRejected` banner was cleared by a rewind. Keyed by `identity`
/// (without `detected_at`) so pager cache churn cannot resurrect the stale scrollback line, and
/// lifted automatically by `refresh` if a newer `inputRejected` error lands in the transcript
/// after `rewound_at`.
pub(crate) fn mark_input_rejected_rewound(project: &str, session: &str, identity: String) {
    if let Ok(mut entries) = rewound_input_rejected().lock() {
        entries.insert(
            key(project, session),
            RewoundInputRejected {
                identity,
                rewound_at: chrono::Utc::now().timestamp_millis(),
            },
        );
    }
}

/// BLOCKING (`history_facts`). Returns `true` when a newer user prompt was recorded strictly
/// after a Terminal `inputRejected` notice's error (for example, the user sent a later message
/// and interrupted it with Esc before any assistant reply), proving that the scrollback banner
/// no longer belongs to the latest prompt.
pub(crate) fn terminal_input_rejected_superseded_by_newer_prompt(
    session: &Value,
    notice: &SessionChatTerminalNotice,
) -> bool {
    let agent = crate::session_chat_follower::session_chat_agent_for_session(session);
    let Some(transcript_agent) =
        crate::session_chat::resolve_session_chat_transcript_agent(agent.as_deref())
    else {
        return false;
    };
    let Some(path) = crate::session_chat::resolve_session_chat_transcript_path(
        transcript_agent,
        session
            .pointer("/runtimeSettings/agentSessionId")
            .and_then(Value::as_str),
        session
            .pointer("/runtimeSettings/agentSessionPath")
            .and_then(Value::as_str),
    ) else {
        return false;
    };
    let Some((input_rejected_error_at, user_prompt_at)) = history_facts(&path, |facts, window| {
        let scan = facts.notice.scan(window, None);
        (scan.input_rejected_error_at, scan.user_prompt_at)
    }) else {
        return false;
    };
    let Some(prompt_at) = user_prompt_at else {
        return false;
    };
    let error_anchor = input_rejected_error_at.or_else(|| {
        chrono::DateTime::parse_from_rfc3339(&notice.detected_at)
            .ok()
            .map(|t| t.timestamp_millis())
    });
    error_anchor.is_some_and(|anchor| prompt_at > anchor)
}

/// CDXC:AgentScreenDetection 2026-09-08 DECISION:
/// User: when AI messages arrive in the transcript after an error, that error is old and must no longer be shown.
/// Keep the raw screen notice in the detection cache so repeated captures retain the cleared instance's identity, while UI and recovery consumers receive only the visible notice.
pub(crate) fn refresh(
    repository: &DomainRepository<'_>,
    project: &str,
    session: &str,
    agent: Option<&str>,
    notice: &SessionChatTerminalNotice,
) {
    let is_screen_input_rejected = notice.kind
        == crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
        && notice.source == crate::session_chat_notice::SessionChatTerminalNoticeSource::Screen;
    if !(crate::accounts::recovery::retryable(notice)
        || notice.sign_in_error()
        || is_screen_input_rejected)
        || (notice.is_answerable()
            && notice.kind != crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT)
    {
        return;
    }
    let Some(transcript_agent) = crate::session_chat::resolve_session_chat_transcript_agent(agent)
    else {
        return;
    };
    let Ok(Some(row)) = repository.get_session(project, session) else {
        return;
    };
    let Some(path) = crate::session_chat::resolve_session_chat_transcript_path(
        transcript_agent,
        row.pointer("/runtimeSettings/agentSessionId")
            .and_then(Value::as_str),
        row.pointer("/runtimeSettings/agentSessionPath")
            .and_then(Value::as_str),
    ) else {
        return;
    };
    let Some(observed_at) = chrono::DateTime::parse_from_rfc3339(&notice.detected_at)
        .ok()
        .map(|t| t.timestamp_millis())
    else {
        return;
    };
    let detail = if notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED {
        notice.details.as_deref().or(notice.detail.as_deref())
    } else {
        notice.detail.as_deref()
    };
    let Some(scan) = history_facts(&path, |facts, window| facts.notice.scan(window, detail)) else {
        return;
    };
    let TranscriptScan {
        response_at,
        mut error_at,
        usage_limit_error_at,
        account_disabled_error_at,
        sign_in_error_at,
        input_rejected_error_at,
        chat_full_error_at,
        compacted_at,
        user_prompt_at: _,
    } = scan;
    // CDXC:AgentProviders 2026-09-11 WHY:
    // A limit the transcript records after the account switch is the new login running out, whatever the screen says: the resumed CLI repaints the old limit with other glyphs and wording, so the screen text cannot tell old from new. Only a transcript error written after the switch time lifts the suppression, in memory and in the row, so the notice can show and the switch pass can act on it.
    if notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT {
        lift_switch_suppression_after(repository, &row, project, session, usage_limit_error_at);
        if let Ok(mut entries) = usage_limit_errors().lock() {
            let open_limit_at = usage_limit_error_at
                .filter(|at| response_at.is_none_or(|response| *at >= response));
            if let Some(at) = open_limit_at {
                entries.insert(key(project, session), at);
            } else {
                entries.remove(&key(project, session));
            }
        }
    }
    // A disabled account's error repainted after a switch is the previous login's; one the transcript records after the switch is the new login refusing too, so it lifts the suppression the same way a new usage limit does and the recovery pass can move on to the next account.
    if notice.account_disabled() {
        lift_switch_suppression_after(
            repository,
            &row,
            project,
            session,
            account_disabled_error_at,
        );
        error_at = account_disabled_error_at.or(error_at);
    }
    // A sign-in error works the same way: the repaint of the previous login's "Login expired" stays hidden, and only one the transcript records after the switch is the new login failing (see `account_usage_notice_suppressed`).
    if notice.sign_in_error() {
        lift_switch_suppression_after(repository, &row, project, session, sign_in_error_at);
        error_at = sign_in_error_at.or(error_at);
    }
    // The limit chooser's body contains options, not the transcript's error
    // text. Its quota error still anchors progress and lifts switch suppression.
    if notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT {
        error_at = usage_limit_error_at.or(error_at);
    }
    // Terminal `inputRejected` banners wrap across lines on screen, so verbatim substring matching
    // against `self.errors` misses them; `input_rejected_error_at` anchors progress and lifts
    // post-rewind suppression whenever a brand-new rejected-input error lands in the transcript.
    if is_screen_input_rejected {
        error_at = input_rejected_error_at.or(error_at);
        if let Some(error) = error_at {
            if let Ok(mut entries) = rewound_input_rejected().lock() {
                if entries
                    .get(&key(project, session))
                    .is_some_and(|entry| error > entry.rewound_at)
                {
                    entries.remove(&key(project, session));
                }
            }
        }
    }
    if notice.chat_full() {
        error_at = chat_full_error_at.or(error_at);
    }
    let mut recovered = response_at.filter(|response| *response > error_at.unwrap_or(observed_at));
    // A compaction answers a full chat, whose old error line can stay on the screen under it.
    if recovered.is_none() && notice.chat_full() {
        recovered = compacted_at.filter(|compacted| *compacted > error_at.unwrap_or(observed_at));
    }
    // A Terminal-based Claude on the computer's own login that reads signed in again since its last
    // sign-in error (the user ran `/login`, or signed in elsewhere on the computer): the error is
    // old, so the messages waiting behind it go out (CDXC:AgentProviders 2026-12-15 in
    // session_chat_own_login.rs). A sign-in error recorded after that is the login failing again.
    if recovered.is_none()
        && notice.sign_in_error()
        && !crate::acp::session_is_acp(&row)
        && crate::session_chat_own_login::runs_default_claude_login(repository, &row)
    {
        recovered = crate::session_chat_own_login::claude_signed_in_since()
            .filter(|since| sign_in_error_at.is_none_or(|error| error < *since));
    }
    if let Ok(mut entries) = cleared().lock() {
        if let Some(response_at) = recovered {
            entries.insert(
                key(project, session),
                ClearedNotice {
                    instance: instance(notice),
                    response_at,
                },
            );
        } else if error_at.is_some_and(|error| {
            entries
                .get(&key(project, session))
                .is_some_and(|entry| error > entry.response_at)
        }) {
            // CDXC:AgentProviders 2026-09-22 WHY:
            // The screen can report a new limit before its transcript record arrives. Comparing the later record with screen-detection time kept that limit hidden forever; compare it with the response that actually cleared the old error instead.
            entries.remove(&key(project, session));
        }
    }
}

/// Lifts an account switch's suppression, in memory and in the row, when the transcript recorded
/// the error after the switch time: the new login failing, not the previous one's repaint.
fn lift_switch_suppression_after(
    repository: &DomainRepository<'_>,
    row: &Value,
    project: &str,
    session: &str,
    recorded_at: Option<i64>,
) {
    let Some(since) =
        crate::session_chat_notice::account_usage_notice_suppression(project, session)
    else {
        return;
    };
    if !recorded_at.is_some_and(|error| error > since.timestamp_millis()) {
        return;
    }
    crate::session_chat_notice::lift_account_usage_notice_suppression(project, session);
    let mut runtime = row["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    runtime.remove("accountSuppressedUsageNotice");
    runtime.remove("accountSuppressedUsageNoticeAt");
    let _ = crate::accounts::endpoint::update_session(repository, row, runtime);
}

fn transcript_path(session: &Value) -> Option<std::path::PathBuf> {
    let agent = crate::session_chat_follower::session_chat_agent_for_session(session);
    crate::session_chat::resolve_session_chat_transcript_path(
        crate::session_chat::resolve_session_chat_transcript_agent(agent.as_deref())?,
        session
            .pointer("/runtimeSettings/agentSessionId")
            .and_then(Value::as_str),
        session
            .pointer("/runtimeSettings/agentSessionPath")
            .and_then(Value::as_str),
    )
}

/// BLOCKING (`history_facts`). When the agent last answered and when it last recorded a usage limit, in milliseconds.
fn answer_and_limit(session: &Value) -> Option<(Option<i64>, Option<i64>)> {
    let path = transcript_path(session)?;
    history_facts(&path, |facts, window| {
        let scan = facts.notice.scan(window, None);
        (scan.response_at, scan.usage_limit_error_at)
    })
}

/// BLOCKING, as `answer_and_limit`. When the agent last wrote something of its own, an error record
/// of its CLI's not counted; `None` when its conversation cannot be read or holds nothing of the
/// agent's.
pub(crate) fn last_answer_at(session: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    answer_and_limit(session)?
        .0
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
}

/// BLOCKING, as `answer_and_limit`. When the agent recorded the usage limit its conversation ends
/// on; `None` once it answered after it.
pub(crate) fn open_usage_limit_at(session: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    let (answered, limit) = answer_and_limit(session)?;
    limit
        .filter(|at| answered.is_none_or(|answered| *at >= answered))
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
}

/// Whether a history row records that the conversation was compacted (Claude's boundary row, Codex's
/// `compacted` item).
pub(crate) fn compaction_record(record: &Value) -> bool {
    (record["type"] == "system" && record["subtype"] == "compact_boundary")
        || record["type"] == "compacted"
}

/// BLOCKING, as `answer_and_limit`. Whether the conversation was compacted at or after `at`; `None`
/// when it cannot be read.
pub(crate) fn compacted_since(session: &Value, at: chrono::DateTime<chrono::Utc>) -> Option<bool> {
    let path = transcript_path(session)?;
    history_facts(&path, |facts, window| {
        facts.notice.scan(window, None).compacted_at
    })
    .map(|compacted| compacted.is_some_and(|compacted| compacted >= at.timestamp_millis()))
}

/// What one transcript tail says about a notice: when the agent last answered, and when it last recorded this error, a usage limit, a disabled account or a sign-in error.
#[derive(Clone, Copy)]
struct TranscriptScan {
    response_at: Option<i64>,
    error_at: Option<i64>,
    usage_limit_error_at: Option<i64>,
    account_disabled_error_at: Option<i64>,
    sign_in_error_at: Option<i64>,
    input_rejected_error_at: Option<i64>,
    chat_full_error_at: Option<i64>,
    compacted_at: Option<i64>,
    user_prompt_at: Option<i64>,
}

/// What the history file's rows say about notices (session_chat_history_facts.rs).
#[derive(Clone, Default)]
pub(crate) struct NoticeFacts {
    response_at: Newest<i64>,
    /// When each error was last recorded, by its message, with the place of its row.
    errors: HashMap<String, (u64, i64)>,
    usage_limit_error_at: Newest<i64>,
    account_disabled_error_at: Newest<i64>,
    sign_in_error_at: Newest<i64>,
    input_rejected_error_at: Newest<i64>,
    chat_full_error_at: Newest<i64>,
    compacted_at: Newest<i64>,
    user_prompt_at: Newest<i64>,
}

impl NoticeFacts {
    /// `detail` is the notice's detail text, which an error record must quote to count as this error.
    fn scan(&self, window: Window, detail: Option<&str>) -> TranscriptScan {
        let error_at = detail.and_then(|detail| {
            self.errors
                .iter()
                .filter(|(message, (at, _))| window.holds(*at) && detail.contains(message.as_str()))
                .max_by_key(|(_, (at, _))| *at)
                .map(|(_, (_, time))| *time)
        });
        TranscriptScan {
            response_at: self.response_at.get(window).copied(),
            error_at,
            usage_limit_error_at: self.usage_limit_error_at.get(window).copied(),
            account_disabled_error_at: self.account_disabled_error_at.get(window).copied(),
            sign_in_error_at: self.sign_in_error_at.get(window).copied(),
            input_rejected_error_at: self.input_rejected_error_at.get(window).copied(),
            chat_full_error_at: self.chat_full_error_at.get(window).copied(),
            compacted_at: self.compacted_at.get(window).copied(),
            user_prompt_at: self.user_prompt_at.get(window).copied(),
        }
    }

    pub(crate) fn forget_before(&mut self, window: Window) {
        self.errors.retain(|_, (at, _)| window.holds(*at));
    }

    pub(crate) fn row(&mut self, at: u64, record: &Value) {
        let Some(timestamp) = crate::session_chat::parse_timestamp(
            record.get("timestamp").or_else(|| record.get("createdAt")),
        ) else {
            return;
        };
        if compaction_record(record) {
            self.compacted_at.set(at, timestamp);
        }
        let payload = &record["payload"];
        let error_message = if record["type"] == "event_msg"
            && matches!(payload["type"].as_str(), Some("error" | "stream_error"))
        {
            payload["message"].as_str().map(str::to_owned)
        } else if record["type"] == "event_msg" && payload["type"] == "task_complete" {
            // CDXC:AgentProviders 2026-09-17 WHY:
            // Codex also records usage limits in task_complete.error, without a separate error event. Missing that record leaves a fresh limit hidden by the previous account switch or mistaken for an error the agent already recovered from.
            payload["error"]["message"].as_str().map(str::to_owned)
        } else if record["isApiErrorMessage"] == true {
            record["message"]["content"].as_array().map(|blocks| {
                blocks
                    .iter()
                    .filter_map(|block| block["text"].as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
        } else {
            None
        };
        if crate::accounts::disabled::transcript_record_disabled(record) {
            self.account_disabled_error_at.set(at, timestamp);
        } else if crate::accounts::login_expired::transcript_record_login_expired(record) {
            self.sign_in_error_at.set(at, timestamp);
        }
        if let Some(message) = error_message {
            if record["type"] == "event_msg" && codex_sign_in_error_message(&message) {
                self.sign_in_error_at.set(at, timestamp);
            }
            if !message.trim().is_empty() {
                self.errors
                    .insert(message.trim().to_string(), (at, timestamp));
            }
            if usage_limit_error_message(&message) {
                self.usage_limit_error_at.set(at, timestamp);
            }
            if crate::session_chat_notice::classify_input_rejected_error(
                None, &message, "codex", "Codex",
            )
            .is_some()
            {
                self.input_rejected_error_at.set(at, timestamp);
            }
            if crate::session_chat_notice::classify_refused_request(None, &message)
                .is_some_and(crate::session_chat_notice::RefusedRequest::chat_full)
            {
                self.chat_full_error_at.set(at, timestamp);
            }
        }
        // CDXC:SessionChat 2026-08-01 in session_chat_decode_codex.rs: `response_item` `message`
        // `role: "user"` carries harness envelopes (`<turn_aborted>`, `<environment_context>`,
        // `<subagent_notification>`) and must not count as a user prompt; only clean `event_msg`
        // user prompt rows do.
        let codex_user_prompt = record["type"] == "event_msg"
            && (payload["type"] == "user_message"
                || (payload["type"] == "item_completed"
                    && payload["item"]["type"] == "UserMessage"));
        let claude_user_prompt = record["type"] == "user"
            && record["isMeta"] != true
            && !record["message"]["content"]
                .as_array()
                .is_some_and(|blocks| {
                    !blocks.is_empty() && blocks.iter().all(|b| b["type"] == "tool_result")
                });
        if codex_user_prompt || claude_user_prompt {
            self.user_prompt_at.set(at, timestamp);
        }
        let codex_response = (record["type"] == "response_item"
            && payload["type"] == "message"
            && payload["role"] == "assistant")
            || (record["type"] == "event_msg" && payload["type"] == "agent_message")
            || (record["type"] == "event_msg"
                && payload["type"] == "item_completed"
                && payload["item"]["type"] == "AgentMessage");
        let claude_response = record["type"] == "assistant"
            && record["isApiErrorMessage"] != true
            && record["message"]["model"]
                .as_str()
                .is_some_and(|model| model != "<synthetic>");
        let antigravity_response = record["part"] == "assistant";
        if codex_response || claude_response || antigravity_response {
            self.response_at.set(at, timestamp);
        }
    }
}

/// Whether a Codex error event is the sign-in failure its screen shows as "Codex reported a sign-in
/// error" (the same wordings the screen rule matches).
fn codex_sign_in_error_message(message: &str) -> bool {
    let text = message.to_lowercase();
    text.contains("access token could not be refreshed")
        || (text.contains("login expired") && text.contains("/login"))
}

#[cfg(test)]
mod input_rejected_progress_tests {
    use super::*;
    use crate::session_chat_notice::{
        SessionChatTerminalNoticeSeverity, SessionChatTerminalNoticeSource,
        SESSION_CHAT_NOTICE_INPUT_REJECTED,
    };
    use serde_json::json;

    #[test]
    fn rewound_terminal_input_rejected_stays_hidden_across_fresh_detected_at_and_never_hides_watchdog(
    ) {
        let project = "proj-input-rejected-vis";
        let session = "sess-input-rejected-vis";
        let mut screen_v1 = SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_INPUT_REJECTED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Screen,
            "Codex rejected an input",
        )
        .with_detail("The audio input is too long.")
        .with_details(Some(
            "■ unexpected status 400 Bad Request: The audio input is too long.".to_string(),
        ));
        screen_v1.detected_at = "2026-12-28T10:00:00.000Z".to_string();

        let mut screen_v2_after_pager = screen_v1.clone();
        screen_v2_after_pager.detected_at = "2026-12-28T10:00:05.000Z".to_string();

        let watchdog_native = SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_INPUT_REJECTED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            "Codex rejected an input",
        )
        .with_detail("The audio input is too long.")
        .with_details(Some(
            "■ unexpected status 400 Bad Request: The audio input is too long.".to_string(),
        ));

        mark_input_rejected_rewound(project, session, screen_v1.identity());

        // B1: stays hidden even after pager churn mints a brand-new detected_at.
        assert!(!visible(project, session, &screen_v1));
        assert!(!visible(project, session, &screen_v2_after_pager));
        // B2: Native (Watchdog) inputRejected is never hidden by scrollback suppression.
        assert!(visible(project, session, &watchdog_native));

        if let Ok(mut entries) = rewound_input_rejected().lock() {
            entries.remove(&key(project, session));
        }
    }

    #[test]
    fn notice_facts_tracks_input_rejected_and_user_prompt_timestamps() {
        let path = std::env::temp_dir().join(format!(
            "ghostex-input-rejected-facts-{}-{}.jsonl",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let line1 = json!({
            "timestamp": "2026-12-28T10:00:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "item_completed",
                "item": { "id": "m1", "type": "UserMessage" }
            }
        });
        let line2 = json!({
            "timestamp": "2026-12-28T10:00:05.000Z",
            "type": "event_msg",
            "payload": {
                "type": "error",
                "message": r#"{"error":{"message":"User subscription sharing supports text, image, and file input. Remove unsupported content or use an API key instead.","type":"invalid_request_error","param":"input","code":"subscription_sharing_unsupported_capability"}}"#
            }
        });
        // Harness-injected `response_item` `role: "user"` envelopes after the error (e.g.
        // `<turn_aborted>` or `<environment_context>`) must never bump `user_prompt_at`.
        let harness_envelope = json!({
            "timestamp": "2026-12-28T10:00:08.000Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "<turn_aborted/>" }]
            }
        });
        std::fs::write(&path, format!("{line1}\n{line2}\n{harness_envelope}\n"))
            .expect("write jsonl");

        let (err1, prompt1) = history_facts(&path, |facts, window| {
            let scan = facts.notice.scan(window, None);
            (scan.input_rejected_error_at, scan.user_prompt_at)
        })
        .expect("facts 1");
        assert!(err1.is_some());
        assert!(prompt1.is_some());
        assert!(prompt1.unwrap() < err1.unwrap());

        // Later prompt sent after the error (e.g. interrupted with Esc) supersedes the error.
        let line3 = json!({
            "timestamp": "2026-12-28T10:01:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "item_completed",
                "item": { "id": "m2", "type": "UserMessage" }
            }
        });
        std::fs::write(
            &path,
            format!("{line1}\n{line2}\n{harness_envelope}\n{line3}\n"),
        )
        .expect("write jsonl 2");
        let (err2, prompt2) = history_facts(&path, |facts, window| {
            let scan = facts.notice.scan(window, None);
            (scan.input_rejected_error_at, scan.user_prompt_at)
        })
        .expect("facts 2");
        assert!(prompt2.unwrap() > err2.unwrap());

        let _ = std::fs::remove_file(&path);
    }
}
