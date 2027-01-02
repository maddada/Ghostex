//! What a thread is doing, decided once in gxserver for the supervisor, the sidebar, the chat's
//! Threads panel and `ghostex coordinator status`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use super::records::SessionKey;

use crate::agents::session_chat_prompt_setting;
use crate::presentation::{
    effective_lifecycle_state, presentation_activity, working_only_in_background,
};
use crate::server::autopilot_terminal_card::{
    asks_another, asks_other_than, readable_request, ShownRequest,
};
use crate::session_chat_interactive::{
    parse_stored_session_chat_prompt, SessionChatInteractivePrompt,
};
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SESSION_CHAT_NOTICE_AGENT_EXITED,
    SESSION_CHAT_NOTICE_EMPRYO_SIGN_IN, SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
    SESSION_CHAT_NOTICE_PERMISSIONS_WARNING, SESSION_CHAT_NOTICE_PERMISSION_PROMPT,
    SESSION_CHAT_NOTICE_TRUST_PROMPT, SESSION_CHAT_NOTICE_USAGE_LIMIT,
};
use crate::session_chat_send::over_approvals::{self, Compared};
use crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE;

/// CDXC:Coordinators 2026-09-30 WHY:
/// Claude's Overview groups threads as Ready for review, Waiting on you, Working, Landing, Idle and Resolved. The first and fourth depend on pull requests, which a Ghostex thread does not always open, so a finished turn is one state (`finished`) and the report says whether there is a branch or pull request. A sleeping thread is still open work, not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadState {
    /// A question, an approval, or another prompt that needs an answer is on its screen.
    Waiting,
    Working,
    /// Its turn ended and nobody resolved it yet.
    Finished,
    Sleeping,
    /// Its session was closed or no longer exists.
    Closed,
    /// Resolved by the user or the coordinator.
    Done,
}

impl ThreadState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Working => "working",
            Self::Finished => "finished",
            Self::Sleeping => "sleeping",
            Self::Closed => "closed",
            Self::Done => "done",
        }
    }

    /// The heading the CLI prints over a group of threads in this state.
    pub fn heading(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting on you",
            Self::Working => "Working",
            Self::Finished => "Finished",
            Self::Sleeping => "Sleeping",
            Self::Closed => "Closed",
            Self::Done => "Done",
        }
    }

    /// Display order: what needs someone first.
    pub fn order(self) -> u8 {
        match self {
            Self::Waiting => 0,
            Self::Finished => 1,
            Self::Working => 2,
            Self::Sleeping => 3,
            Self::Closed => 4,
            Self::Done => 5,
        }
    }
}

/// The question or approval a thread is showing, as one line for a report, and a key that changes
/// whenever a different prompt appears.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadPrompt {
    pub key: String,
    pub summary: String,
}

/// Why a thread is paused or waiting, so work items, the dock, the Work panel, and the Workers
/// popover can separate real user blockers from usage-limit pauses and coordinator-handled waits
/// (CDXC:Coordinators 2026-11-22 DECISION, Q4476-Q4478).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadWaitKind {
    /// Permission prompt, hook approval, folder trust dialog, or Connectors card.
    Approval,
    /// Private secret request card (`ghostex secret request`) waiting on the user.
    Secret,
    /// Expired login or sign-in dialog requiring manual user action.
    SignIn,
    /// Usage or quota limit (either auto-recovering / waiting for reset, or exhausted pool).
    UsageLimit,
    /// Interactive question in the thread (typically coordinator-handled).
    Question,
    /// Agent exited back to shell or failed to start.
    AgentExited,
    /// Other blocking terminal dialog or non-turnComplete attention.
    Other,
}

impl ThreadWaitKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Secret => "secret",
            Self::SignIn => "signIn",
            Self::UsageLimit => "usageLimit",
            Self::Question => "question",
            Self::AgentExited => "agentExited",
            Self::Other => "other",
        }
    }
}

/// First pending secret request owned directly by `session`, if any.
fn session_pending_secret(session: &Value) -> Option<crate::secret_requests::SecretRequestView> {
    let pid = session.get("projectId").and_then(Value::as_str)?;
    let sid = session.get("sessionId").and_then(Value::as_str)?;
    crate::secret_requests::pending_for_session(pid, sid)
        .into_iter()
        .next()
}

/// Whether `session` itself currently has a pending secret request.
fn session_has_pending_secret(session: &Value) -> bool {
    let (Some(pid), Some(sid)) = (
        session.get("projectId").and_then(Value::as_str),
        session.get("sessionId").and_then(Value::as_str),
    ) else {
        return false;
    };
    crate::secret_requests::has_pending_for_session(pid, sid)
}

/// Structured wait metadata for a thread row (`waitKind`, `waitSummary`, `waitResetsAt`,
/// `waitAutoRecover`, `waitNeedsUser`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadWaitInfo {
    pub kind: ThreadWaitKind,
    /// Plain one-line description of what the thread is waiting on.
    pub summary: String,
    /// RFC3339 timestamp when a usage-limit reset is expected, if known.
    pub resets_at: Option<String>,
    /// True when Ghostex or Autopilot is waiting to resume automatically.
    pub auto_recover: bool,
    /// True when this wait genuinely requires the user in Needs you.
    pub needs_user: bool,
}

/// What the thread record adds to the session's own state.
#[derive(Clone, Copy, Debug)]
pub struct ThreadProgress {
    pub resolved: bool,
    /// It has run a turn since it was started (seen working, or a turn was already reported).
    pub has_run: bool,
}

impl ThreadProgress {
    pub fn of(thread: &super::records::ThreadRecord) -> Self {
        Self {
            resolved: thread.is_resolved(),
            has_run: thread.observed_working || thread.reported_at.is_some(),
        }
    }
}

/// `transcript_working` is the supervisor's own reading of the transcript (mid-turn or not); the
/// projection passes false and relies on the hook state alone.
pub fn classify_thread_session(
    session: Option<&Value>,
    progress: ThreadProgress,
    now_iso: &str,
    transcript_working: bool,
) -> ThreadState {
    if progress.resolved {
        return ThreadState::Done;
    }
    let Some(session) = session else {
        return ThreadState::Closed;
    };
    match effective_lifecycle_state(session).as_str() {
        "running" => {}
        "sleeping" => return ThreadState::Sleeping,
        _ => return ThreadState::Closed,
    }
    // CDXC:Coordinators 2026-12-06 FIX (work-items review Card 9):
    // When a thread's terminal/host died and self-heal gave up, `lifecycleState` stays `"running"`
    // and its stale `agentActivity` hook may still say `"working"`. Never classify a gave-up
    // crashed thread as `Working` — return `Waiting` (classified as `AgentExited` in
    // `thread_wait_info`) so its work item drops to Not being worked on at once.
    if let (Some(pid), Some(sid)) = (
        session.get("projectId").and_then(Value::as_str),
        session.get("sessionId").and_then(Value::as_str),
    ) {
        if crate::session_self_heal::attention_detail(pid, sid).is_some() {
            return ThreadState::Waiting;
        }
    }
    // CDXC:Coordinators 2026-10-15 DECISION: User: "report to the orchestrator once the fast stage gives up". A thread whose turn ended on a connection or server error is still working while one of Ghostex's quick tries is ahead; it is reported, with the slow schedule noted, only after they all failed (accounts/api_errors.rs).
    if crate::accounts::api_errors::quick_retry_pending(session) {
        return ThreadState::Working;
    }
    let activity = presentation_activity(session, now_iso);
    // A turn that ended with only a background job still running is idle for the thread
    // (CDXC:Coordinators 2026-11-13 in session_status/model.rs).
    let working = (activity == "working" && !working_only_in_background(session, now_iso))
        || transcript_working;
    if applicable_screen_wait(session, working).is_some() {
        return ThreadState::Waiting;
    }
    // A worker waiting inside `ghostex secret request` keeps its Bash tool hook at "working":
    // treat it as Waiting so the stall watch never nudges it and its coordinator/sidebar show it.
    if session_has_pending_secret(session) {
        return ThreadState::Waiting;
    }
    if working {
        return ThreadState::Working;
    }
    if thread_prompt(session).is_some()
        || crate::accounts::api_errors::failed_turn_since(session).is_some()
    {
        return ThreadState::Waiting;
    }
    // A Stop hook's attention is a finished turn; any other attention (a permission, a bell, an
    // "Action Required" title) is the agent waiting for someone.
    // CDXC:Coordinators 2026-11-22 DECISION (Q4463):
    // For Antigravity CLI, bare `attention` with no screen prompt (`applicable_screen_wait`) and
    // no stored prompt (`thread_prompt`) comes from `🔔 agy` / startup bell noise, never from a
    // real question or permission prompt. Real Antigravity prompts (`session_chat_antigravity_permission.rs`,
    // folder trust, `ask_question`) are caught above before reaching this fallback.
    if activity == "attention"
        && !matches!(
            attention_source(session).as_deref(),
            Some(
                TURN_COMPLETE_ATTENTION_SOURCE
                    | crate::session_status::MANUAL_UNREAD_ATTENTION_SOURCE
            )
        )
        && !is_antigravity_session(session)
        // A Native chat asks only through a card (caught above) and has no screen to look at, so
        // attention without a card asks nothing (CDXC:Coordinators 2026-12-24 in
        // server/coordinator_remote_runtime.rs).
        && !crate::acp::session_is_non_cli(session)
    {
        // Or its hooks left it there for an approval that was answered since: Claude tells of one that
        // was allowed when the command ends, and of any other never.
        match answered_since_it_rang(session) {
            Some(true) => return ThreadState::Working,
            Some(false) => {}
            None => return ThreadState::Waiting,
        }
    }
    // A thread whose brief has not run yet is starting, not finished: its agent is still coming
    // up, or its first message is waiting for the input box. A session that has worked did run:
    // a restart forgets `observedWorking` (CDXC:Coordinators 2026-11-29 in
    // server/session_self_heal_runtime.rs), and a first turn cut off that way read as "starting",
    // so `status`, the board and `item list --check` called it in progress all day.
    if !progress.has_run && !session_has_seen_working(session) {
        return ThreadState::Working;
    }
    ThreadState::Finished
}

/// True when a running thread waits only because its hooks left it in attention: no turn-complete
/// or manual-unread source, no stored card, no question, no screen reading and no usage limit.
/// That is the "waiting for someone to look at its screen" fallback (`waiting_report_prompt` in
/// server/src/server/coordinator_runtime/), which `thread_needs_user_approval` counts as an
/// approval.
pub fn waits_only_on_bare_attention(session: &Value) -> bool {
    rang_without_a_prompt(session)
        && !crate::session_approval::session_has_question(session)
        && session_usage_limit_info(session, None, false).is_none()
}

/// True when a running session is in an attention that no card and no screen reading explains, also
/// with an earlier question open or at a usage limit.
pub fn rang_without_a_prompt(session: &Value) -> bool {
    effective_lifecycle_state(session) == "running"
        && presentation_activity(session, &crate::presentation::now_iso()) == "attention"
        && !matches!(
            attention_source(session).as_deref(),
            Some(
                TURN_COMPLETE_ATTENTION_SOURCE
                    | crate::session_status::MANUAL_UNREAD_ATTENTION_SOURCE
            )
        )
        && recorded_screen_wait(session).is_none()
        && !session_has_pending_secret(session)
        && thread_prompt(session).is_none()
        && answered_since_it_rang(session).is_none()
}

/// Whether the thread's agent goes on after an approval that was answered since the session was
/// last in another state; `None` when that is not what its attention is about. A Native chat's host
/// reports its own answers.
fn answered_since_it_rang(session: &Value) -> Option<bool> {
    if crate::acp::session_is_acp(session) {
        return None;
    }
    let (project_id, session_id) = session_key(session);
    let (answered_ms, goes_on) = over_approvals::last_answer(&project_id, &session_id)?;
    let rang = session
        .pointer("/runtimeSettings/agentActivity/lastChangedAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())?;
    (answered_ms >= rang.timestamp_millis()).then_some(goes_on)
}

/// What a session's row tells of its agent's turn after a card ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TurnAfterCard {
    Works,
    Over,
    /// Finished by its row, which opening a chat that asks makes of it too: what was allowed there
    /// can still run.
    Idle,
    Unknown,
}

impl TurnAfterCard {
    pub(super) fn of(session: &Value, state: ThreadState) -> Self {
        let answered = answered_since_it_rang(session);
        let says_so = session.pointer("/runtimeSettings/agentActivity/activity")
            == Some(&Value::from("working"));
        match state {
            // By the answer alone.
            ThreadState::Working if answered == Some(true) && !says_so => Self::Unknown,
            ThreadState::Working => Self::Works,
            ThreadState::Finished
                if crate::acp::session_is_acp(session)
                    || attention_source(session).as_deref()
                        == Some(TURN_COMPLETE_ATTENTION_SOURCE)
                    || answered == Some(false) =>
            {
                Self::Over
            }
            ThreadState::Finished => Self::Idle,
            _ => Self::Unknown,
        }
    }

    /// As another computer reads it (`turnIsOver`).
    pub(super) fn is_over(self) -> Option<bool> {
        match self {
            Self::Works => Some(false),
            Self::Over => Some(true),
            Self::Idle | Self::Unknown => None,
        }
    }

    /// By what another computer read; an older Ghostex says only its state.
    pub(super) fn of_read(read: &Value) -> Self {
        match read["turnIsOver"].as_bool() {
            Some(true) => Self::Over,
            Some(false) => Self::Works,
            None if read["state"] == ThreadState::Finished.as_str() => Self::Idle,
            None => Self::Unknown,
        }
    }
}

fn session_has_seen_working(session: &Value) -> bool {
    session
        .pointer("/runtimeSettings/agentActivity/hasSeenWorking")
        .and_then(Value::as_bool)
        == Some(true)
}

fn attention_source(session: &Value) -> Option<String> {
    session
        .pointer("/runtimeSettings/agentActivity/attentionSource")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn is_antigravity_session(session: &Value) -> bool {
    crate::session_chat_follower::session_chat_agent_for_session(session).as_deref()
        == Some("antigravity")
        || session
            .pointer("/runtimeSettings/agentActivity/agentName")
            .and_then(Value::as_str)
            == Some("antigravity")
}

/// A waiting thread is blocked on something only the user can grant: an approval card, or attention
/// that is no question at all (a permission notification, a folder-trust dialog). A question in its
/// chat is the coordinator's to answer, so it does not count. Usage limits, exited agents, and
/// sign-in notices never count as approvals (CDXC:Coordinators 2026-11-22, Q4476-Q4478).
pub fn thread_needs_user_approval(session: &Value) -> bool {
    if session_has_pending_secret(session) {
        return true;
    }
    let screen = recorded_screen_wait(session);
    if let Some(wait) = screen.as_ref() {
        if wait.user_approval || wait.approval {
            return true;
        }
    }
    if let Some(prompt) = asked_card_text(session)
        .and_then(|stored| parse_stored_session_chat_prompt(&stored))
        .filter(|_| !crate::model_switch_question::writes_summary(session))
    {
        // A Connectors card asks as a question, but only the user may grant it. Check stored
        // approvals ahead of advisory screen notices (usage limits, questions, exited agents) so
        // a lingering banner never masks a live hook approval or Connectors card.
        if matches!(prompt, SessionChatInteractivePrompt::Approval { .. })
            || super::is_users_card(&prompt)
        {
            return true;
        }
        if screen.is_none() {
            return false;
        }
    }
    if screen.is_some() {
        return false;
    }
    if session_usage_limit_info(session, None, false).is_some() {
        return false;
    }
    crate::accounts::api_errors::failed_turn_since(session).is_none()
        && !crate::session_approval::session_has_question(session)
}

/// Structured wait classification for a thread row, reading cached screen notices/prompts,
/// stored chat prompts, `accountRecovery.accountWait`, and `quotaLimit` state.
pub fn thread_wait_info(session: &Value, state: ThreadState) -> Option<ThreadWaitInfo> {
    if matches!(
        state,
        ThreadState::Working | ThreadState::Done | ThreadState::Closed
    ) {
        return None;
    }
    if state != ThreadState::Waiting {
        return session_usage_limit_info(session, None, false);
    }
    if let (Some(pid), Some(sid)) = (
        session.get("projectId").and_then(Value::as_str),
        session.get("sessionId").and_then(Value::as_str),
    ) {
        if let Some(detail) = crate::session_self_heal::attention_detail(pid, sid) {
            return Some(ThreadWaitInfo {
                kind: ThreadWaitKind::AgentExited,
                summary: detail.to_string(),
                resets_at: None,
                auto_recover: false,
                needs_user: false,
            });
        }
    }
    if let Some(secret) = session_pending_secret(session) {
        return Some(ThreadWaitInfo {
            kind: ThreadWaitKind::Secret,
            summary: format!("Secret requested: {}", secret.label),
            resets_at: None,
            auto_recover: false,
            needs_user: true,
        });
    }
    let screen = recorded_screen_wait(session);
    if let Some(wait) = screen
        .as_ref()
        .filter(|wait| wait.kind == ThreadWaitKind::Approval)
    {
        return Some(ThreadWaitInfo {
            kind: ThreadWaitKind::Approval,
            summary: wait.short_summary.clone(),
            resets_at: None,
            auto_recover: false,
            needs_user: true,
        });
    }
    let stored_prompt = asked_card_text(session)
        .and_then(|stored| parse_stored_session_chat_prompt(&stored))
        .filter(|_| !crate::model_switch_question::writes_summary(session));
    // Live stored approvals and Connectors cards take precedence over advisory screen waits
    // (lingering usage-limit banners, screen questions, exited notices).
    if let Some(prompt) = stored_prompt.as_ref().filter(|prompt| {
        matches!(prompt, SessionChatInteractivePrompt::Approval { .. })
            || super::is_users_card(prompt)
    }) {
        return Some(ThreadWaitInfo {
            kind: ThreadWaitKind::Approval,
            summary: short_prompt_summary(prompt),
            resets_at: None,
            auto_recover: false,
            needs_user: true,
        });
    }
    if let Some(wait) = screen {
        return Some(match wait.kind {
            ThreadWaitKind::UsageLimit => session_usage_limit_info(
                session,
                wait.notice_resets_at.as_deref(),
                wait.notice_auto_recover,
            )
            .unwrap_or_else(|| ThreadWaitInfo {
                kind: ThreadWaitKind::UsageLimit,
                summary: if wait.notice_auto_recover {
                    "Waiting for reset".to_string()
                } else {
                    "Paused on usage limit".to_string()
                },
                resets_at: wait.notice_resets_at,
                auto_recover: wait.notice_auto_recover,
                needs_user: false,
            }),
            ThreadWaitKind::Approval => ThreadWaitInfo {
                kind: ThreadWaitKind::Approval,
                summary: wait.short_summary,
                resets_at: None,
                auto_recover: false,
                needs_user: true,
            },
            ThreadWaitKind::Secret => ThreadWaitInfo {
                kind: ThreadWaitKind::Secret,
                summary: wait.short_summary,
                resets_at: None,
                auto_recover: false,
                needs_user: true,
            },
            ThreadWaitKind::SignIn => ThreadWaitInfo {
                kind: ThreadWaitKind::SignIn,
                summary: wait.short_summary,
                resets_at: None,
                auto_recover: false,
                needs_user: true,
            },
            ThreadWaitKind::AgentExited => ThreadWaitInfo {
                kind: ThreadWaitKind::AgentExited,
                summary: wait.short_summary,
                resets_at: None,
                auto_recover: false,
                needs_user: false,
            },
            ThreadWaitKind::Question => ThreadWaitInfo {
                kind: ThreadWaitKind::Question,
                summary: wait.short_summary,
                resets_at: None,
                auto_recover: false,
                needs_user: false,
            },
            ThreadWaitKind::Other => ThreadWaitInfo {
                kind: ThreadWaitKind::Other,
                summary: wait.short_summary,
                resets_at: None,
                auto_recover: false,
                needs_user: wait.blocking,
            },
        });
    }
    if let Some(prompt) = stored_prompt {
        return Some(ThreadWaitInfo {
            kind: ThreadWaitKind::Question,
            summary: short_prompt_summary(&prompt),
            resets_at: None,
            auto_recover: false,
            needs_user: false,
        });
    }
    if crate::session_chat_async_questions::pending_question_count(session) > 0 {
        return Some(ThreadWaitInfo {
            kind: ThreadWaitKind::Question,
            summary: "Asked a question".to_string(),
            resets_at: None,
            auto_recover: false,
            needs_user: false,
        });
    }
    if let Some(limit) = session_usage_limit_info(session, None, false) {
        return Some(limit);
    }
    if crate::accounts::api_errors::failed_turn_since(session).is_some() {
        return Some(ThreadWaitInfo {
            kind: ThreadWaitKind::Other,
            summary: crate::accounts::api_errors::failed_turn_summary(session),
            resets_at: None,
            auto_recover: false,
            needs_user: false,
        });
    }
    let approval = thread_needs_user_approval(session);
    Some(ThreadWaitInfo {
        kind: if approval {
            ThreadWaitKind::Approval
        } else {
            ThreadWaitKind::Question
        },
        summary: if approval {
            "Waiting for approval".to_string()
        } else {
            "Waiting for an answer".to_string()
        },
        resets_at: None,
        auto_recover: false,
        needs_user: approval,
    })
}

/// The usage limit of a session whose own question card is open: [`thread_wait_info`] names the
/// question, and answered, the session still would not go on. `None` once it moved to another account.
pub(crate) fn usage_limit_behind_question(session: &Value) -> Option<ThreadWaitInfo> {
    if crate::accounts::carry_on::blocked_state(session).is_some() {
        return None;
    }
    session_usage_limit_info(session, None, false)
}

/// Reads usage-limit recovery / quota-wait state from `runtimeSettings.accountRecovery` and
/// `runtimeSettings.quotaLimit` (Q4476, Q4478): calm auto-recovering waits stay out of Needs you,
/// while exhausted pools with no auto-resume escalate to manual user action.
fn session_usage_limit_info(
    session: &Value,
    screen_resets_at: Option<&str>,
    screen_auto_recover: bool,
) -> Option<ThreadWaitInfo> {
    if crate::accounts::carry_on::blocked_state(session).is_some() {
        return Some(ThreadWaitInfo {
            kind: ThreadWaitKind::UsageLimit,
            summary: "Moved to another account but didn't continue".to_string(),
            resets_at: None,
            auto_recover: false,
            needs_user: true,
        });
    }
    let runtime = session.get("runtimeSettings");
    let recovery = runtime.and_then(|rt| rt.get("accountRecovery"));
    let fallback_reset = || {
        screen_resets_at
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    if let Some(recovery) = recovery {
        if crate::accounts::limit_wait::limit_gave_up(recovery) {
            let resets_at = recovery
                .pointer("/accountWait/resetsAt")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .or_else(fallback_reset);
            return Some(ThreadWaitInfo {
                kind: ThreadWaitKind::UsageLimit,
                summary: "All accounts full; switch model or account".to_string(),
                resets_at,
                auto_recover: false,
                needs_user: true,
            });
        }
        if recovery["status"] == "paused" && recovery["accountWait"]["mode"] == "afterRestart" {
            let resets_at = recovery
                .pointer("/accountWait/resetsAt")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .or_else(fallback_reset);
            return Some(ThreadWaitInfo {
                kind: ThreadWaitKind::UsageLimit,
                summary: "Paused on usage limit after restart".to_string(),
                resets_at,
                auto_recover: false,
                needs_user: true,
            });
        }
    }
    if let Some((resets_at, wait_state)) = crate::accounts::limit_wait::presentation_fields(session)
    {
        let resets_at = resets_at.or_else(fallback_reset);
        let is_no_room = recovery.is_some_and(|rec| {
            rec["status"] == "waiting" && rec["reason"] == crate::accounts::limit_wait::NO_ROOM
        });
        if is_no_room && wait_state == "blocked" && resets_at.is_none() {
            return Some(ThreadWaitInfo {
                kind: ThreadWaitKind::UsageLimit,
                summary: "All accounts full; switch model or account".to_string(),
                resets_at: None,
                auto_recover: false,
                needs_user: true,
            });
        }
        return Some(ThreadWaitInfo {
            kind: ThreadWaitKind::UsageLimit,
            summary: "Waiting for reset".to_string(),
            resets_at,
            auto_recover: true,
            needs_user: false,
        });
    }
    if let Some((resets_at, wait_state)) = crate::accounts::quota_wait::presentation_fields(session)
    {
        let resets_at = resets_at.or_else(fallback_reset);
        let auto_recover = wait_state == "waiting" || screen_auto_recover;
        return Some(ThreadWaitInfo {
            kind: ThreadWaitKind::UsageLimit,
            summary: if auto_recover {
                "Waiting for reset".to_string()
            } else {
                "Paused on usage limit".to_string()
            },
            resets_at,
            auto_recover,
            needs_user: false,
        });
    }
    None
}

fn short_prompt_summary(prompt: &SessionChatInteractivePrompt) -> String {
    if let Some(title) = crate::model_switch_question::card_title(prompt) {
        return title.to_string();
    }
    match prompt {
        SessionChatInteractivePrompt::Approval { tool, summary, .. } => match summary {
            Some(summary) if !summary.trim().is_empty() => {
                // Drawn as a plain line in the Work panel and the board, so its hidden characters
                // are written out (packages/gx-chat-core/src/questions/approval_text.rs).
                let first = visible(summary.trim().lines().next().unwrap_or_default().trim());
                if tool.eq_ignore_ascii_case("bash") || tool.eq_ignore_ascii_case("shell") {
                    format!("Run command: {first}")
                } else {
                    format!("{}: {first}", visible(tool))
                }
            }
            _ => format!("Approval for {tool}"),
        },
        SessionChatInteractivePrompt::Question { questions, .. } => questions
            .first()
            .map(|q| q.question.trim().lines().next().unwrap_or_default().trim())
            .filter(|line| !line.is_empty())
            .unwrap_or("Waiting for an answer")
            .to_string(),
    }
}

/// The prompt a thread is showing: the stored question or approval card, or the async questions
/// Claude asks without blocking.
pub fn thread_prompt(session: &Value) -> Option<ThreadPrompt> {
    if let Some(stored) = asked_card_text(session) {
        if let Some(prompt) = parse_stored_session_chat_prompt(&stored) {
            let summary = prompt_summary(&prompt);
            return Some(ThreadPrompt {
                key: stored_prompt_key(&stored),
                summary,
            });
        }
    }
    let pending = crate::session_chat_async_questions::pending_question_count(session);
    if pending > 0 {
        let ids = session
            .pointer("/runtimeSettings/sessionChatAsyncQuestionIds")
            .map(Value::to_string)
            .unwrap_or_default();
        return Some(ThreadPrompt {
            key: stored_prompt_key(&ids),
            summary: if pending == 1 {
                "It asked a question in its chat.".to_string()
            } else {
                format!("It asked {pending} questions in its chat.")
            },
        });
    }
    None
}

/// One line per question (with its options), or the approval and what it is for.
pub(crate) fn prompt_summary(prompt: &SessionChatInteractivePrompt) -> String {
    // A safety check's card says what happened in its title and what to do in its question.
    let title = crate::model_switch_question::card_title(prompt)
        .map(|title| format!("{title}.\n"))
        .unwrap_or_default();
    let summary = match prompt {
        SessionChatInteractivePrompt::Question { questions, .. } => questions
            .iter()
            .map(|question| {
                let options = question
                    .options
                    .iter()
                    .map(|option| option.label.trim())
                    .filter(|label| !label.is_empty())
                    .collect::<Vec<_>>();
                if options.is_empty() {
                    question.question.trim().to_string()
                } else {
                    format!(
                        "{} (options: {})",
                        question.question.trim(),
                        options.join(" / ")
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        // CDXC:SessionChat 2026-11-29 WHY: This text is the body of the thread's "waiting for an answer" report, which the coordinator's chat draws as Markdown right above the card that answers it. The command went in raw, so its hidden characters stayed hidden and its own Markdown (links, a code block of its choosing) was drawn. It now goes in with its hidden characters written out, in a code block no line of it can close.
        SessionChatInteractivePrompt::Approval { tool, summary, .. } => match summary {
            Some(summary) if !summary.trim().is_empty() => {
                format!(
                    "Approval for {}:\n{}",
                    visible(tool),
                    ghostex_gx_chat_core::questions::approval_text::markdown_fenced(&visible(
                        summary.trim()
                    ))
                )
            }
            _ => format!("Approval for {}", visible(tool)),
        },
    };
    format!("{title}{summary}")
}

/// `text` with its hidden, direction-changing and control characters written out as markers.
fn visible(text: &str) -> String {
    ghostex_gx_chat_core::questions::approval_text::plain_visible(text)
}

/// What the chat last read off a thread's screen that only a person can answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadScreenWait {
    prompt: ThreadPrompt,
    /// Structured wait category for work items, the dock, and the Work panel.
    kind: ThreadWaitKind,
    /// True when this wait came from a terminal notice (gives precedence in `waiting_prompt`).
    from_notice: bool,
    /// A screen that genuinely blocks user input (not a usage limit or exited agent).
    blocking: bool,
    /// A permission prompt, folder-trust dialog, or settings approval only the user can grant.
    user_approval: bool,
    /// A question or an approval, which counts even while hooks say working.
    asks: bool,
    /// A permission prompt or an approval read off the screen: the user's to grant.
    approval: bool,
    /// The agent is no longer running: its screen is back at the shell.
    agent_gone: bool,
    /// The screen shows a usage limit, which counts even while hooks say working.
    at_limit: bool,
    /// Plain one-line summary for dock and Work panel rows.
    short_summary: String,
    /// Expected reset timestamp read off a usage-limit notice, if any.
    notice_resets_at: Option<String>,
    /// True when the usage-limit notice says it continues automatically at reset.
    notice_auto_recover: bool,
    /// The notice itself, as a chat frame carries it: the card its coordinator's chat relays
    /// (relay.rs `relay_card`), for every screen a thread waits on.
    notice: Option<Value>,
    /// What a permission prompt asks, when all of it can be read off the screen.
    request: Option<ShownRequest>,
}

impl ThreadScreenWait {
    /// Whether the screen certainly asks something else than the stored approval `card`.
    pub(super) fn asks_another(&self, card: &SessionChatInteractivePrompt) -> bool {
        (self.request.as_ref()).is_some_and(|shown| asks_another(shown, card))
    }

    /// What tells this prompt from every other: when it was first seen.
    pub(super) fn name(&self) -> Option<&str> {
        self.notice.as_ref()?["detectedAt"].as_str()
    }

    /// Tells the record of answers which prompt was the one answered on the hook's card, when this
    /// reading is the first to see it.
    pub(super) fn name_if_answered(&self, thread: &SessionKey, read_at: std::time::Instant) {
        if let Some(notice) = (self.name()).filter(|_| self.asks && !self.is_answered(thread)) {
            let compare = |tool: &str, summary: Option<&str>| match &self.request {
                None => Compared::Unreadable,
                Some(shown) if asks_other_than(shown, tool, summary) => Compared::Another,
                Some(_) => Compared::Same,
            };
            over_approvals::name_answered_prompt(&thread.0, &thread.1, notice, read_at, compare);
        }
    }

    /// A prompt that was answered and is still up at this reading.
    pub(super) fn is_answered(&self, thread: &SessionKey) -> bool {
        (self.name())
            .is_some_and(|notice| over_approvals::prompt_is_answered(&thread.0, &thread.1, notice))
    }

    /// A permission prompt that names itself (`detectedAt`), so its answer can be told apart.
    pub(super) fn is_permission_prompt(&self) -> bool {
        self.approval && self.notice.is_some()
    }

    /// Something asked that an answer ends; a usage limit goes on.
    pub(super) fn is_question(&self) -> bool {
        self.asks && !self.at_limit
    }
}

fn notice_wait_kind(notice: &SessionChatTerminalNotice) -> ThreadWaitKind {
    match notice.kind.as_str() {
        SESSION_CHAT_NOTICE_PERMISSION_PROMPT
        | SESSION_CHAT_NOTICE_TRUST_PROMPT
        | SESSION_CHAT_NOTICE_PERMISSIONS_WARNING => ThreadWaitKind::Approval,
        SESSION_CHAT_NOTICE_LOGIN_EXPIRED => ThreadWaitKind::SignIn,
        SESSION_CHAT_NOTICE_EMPRYO_SIGN_IN if notice.blocks_input() => ThreadWaitKind::SignIn,
        SESSION_CHAT_NOTICE_USAGE_LIMIT => ThreadWaitKind::UsageLimit,
        SESSION_CHAT_NOTICE_AGENT_EXITED => ThreadWaitKind::AgentExited,
        _ if notice.is_permission_request()
            || notice.permission_request.is_some()
            || notice
                .approval_command
                .as_deref()
                .is_some_and(|cmd| !cmd.trim().is_empty())
            || (notice.kind
                == crate::session_chat_notice::SESSION_CHAT_NOTICE_CODEX_INPUT_BLOCKED
                && notice.title.to_ascii_lowercase().contains("approv")) =>
        {
            ThreadWaitKind::Approval
        }
        _ => ThreadWaitKind::Other,
    }
}

fn notice_short_summary(notice: &SessionChatTerminalNotice, kind: ThreadWaitKind) -> String {
    if let Some(subject) = notice
        .permission_request
        .as_ref()
        .and_then(|req| req.subject.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return visible(subject.lines().next().unwrap_or(subject).trim());
    }
    if let Some(cmd) = notice
        .approval_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let first = visible(cmd.lines().next().unwrap_or(cmd).trim());
        return format!("Run command: {first}");
    }
    match kind {
        ThreadWaitKind::Approval => {
            if notice.kind == SESSION_CHAT_NOTICE_TRUST_PROMPT {
                "Trust this folder?".to_string()
            } else {
                notice
                    .detail
                    .as_deref()
                    .and_then(|d| d.lines().map(str::trim).find(|line| !line.is_empty()))
                    .map(str::to_string)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| notice.title.trim().to_string())
            }
        }
        ThreadWaitKind::SignIn => {
            let title = notice.title.trim();
            if title.is_empty() {
                "Account login expired".to_string()
            } else {
                title.to_string()
            }
        }
        ThreadWaitKind::UsageLimit => "Paused on usage limit".to_string(),
        ThreadWaitKind::AgentExited => {
            let title = notice.title.trim();
            if title.is_empty() {
                "Agent stopped".to_string()
            } else {
                title.to_string()
            }
        }
        _ => {
            let title = notice.title.trim();
            if title.is_empty() {
                "Waiting for input".to_string()
            } else {
                title.to_string()
            }
        }
    }
}

fn notice_resets_at(notice: &SessionChatTerminalNotice) -> Option<String> {
    if notice.kind != SESSION_CHAT_NOTICE_USAGE_LIMIT {
        return None;
    }
    for source in [notice.account_wait.as_ref(), notice.quota_wait.as_ref()] {
        if let Some(at) = source
            .and_then(|w| w.get("resetsAt"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(at.to_string());
        }
    }
    let reset = crate::session_chat_notice::parse_notice_reset(notice, chrono::Utc::now())?;
    Some(reset.at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn notice_auto_recover(notice: &SessionChatTerminalNotice) -> bool {
    if notice.kind != SESSION_CHAT_NOTICE_USAGE_LIMIT {
        return false;
    }
    if notice
        .account_wait
        .as_ref()
        .is_some_and(|w| w["mode"] == "reset" || w["acknowledgedAt"].is_string())
    {
        return true;
    }
    if notice
        .quota_wait
        .as_ref()
        .is_some_and(|w| w["mode"] == "quotaWaiting")
    {
        return true;
    }
    notice
        .detail
        .as_deref()
        .is_some_and(|detail| detail.contains("continues by itself"))
}

impl ThreadScreenWait {
    /// What the chat's cached reading of a thread's screen waits on: a screen that blocks input
    /// first (one Ghostex is answering on its own does not count), then a question read off it.
    pub fn from_screen(
        notice: Option<&SessionChatTerminalNotice>,
        prompt: Option<&SessionChatInteractivePrompt>,
        thread_ref: &str,
    ) -> Option<Self> {
        // CDXC:Coordinators 2026-11-17 WHY:
        // A Codex at a usage limit can sleep inside its turn on the provider's Retry-After (days, through a local proxy), so its hooks say working and its screen never changes. As a working thread it was nudged, which cost one more refused request each time, and its coordinator got "still not moving" every 8 minutes: 206 reports overnight, none of which it could act on. A usage limit on screen now makes the thread wait on it, working or not: one report saying so, no nudges, and the next report once something else happens (accounts/reset_used.rs continues it after a reset).
        let at_limit =
            |notice: &SessionChatTerminalNotice| notice.kind == SESSION_CHAT_NOTICE_USAGE_LIMIT;
        // Only blocking sign-in prompts (`loginExpired`, never informational `empryoSignIn`
        // banners or passive removed-account cards on healthy running chats) turn into a wait.
        let is_sign_in = |notice: &SessionChatTerminalNotice| {
            (notice.kind == SESSION_CHAT_NOTICE_LOGIN_EXPIRED && !notice.passive_account_removed)
                || (notice.kind == SESSION_CHAT_NOTICE_EMPRYO_SIGN_IN && notice.blocks_input())
        };
        // A dialog the chat reads off the screen ("Enter plan mode?") or a screen it can only pass
        // keys to holds the agent until someone answers it, though it is not marked as blocking
        // input: it waits on the user too, and its card is relayed (CDXC:Coordinators 2026-12-05
        // in relay.rs).
        let on_screen_question = |notice: &SessionChatTerminalNotice| {
            notice.dialog.is_some() || notice.passes_keys_through()
        };
        if let Some(notice) = notice.filter(|notice| {
            (notice.blocks_input()
                || at_limit(notice)
                || is_sign_in(notice)
                || on_screen_question(notice))
                && !notice.auto_trust
        }) {
            let kind = notice_wait_kind(notice);
            // What the screen asks, with its hidden characters written out; an approval's detail
            // (which holds the command) in a code block, like a hook approval's (`prompt_summary`).
            let title = visible(notice.title.trim());
            let detail = notice
                .detail
                .as_deref()
                .map(str::trim)
                .filter(|detail| !detail.is_empty())
                .map(|detail| {
                    if matches!(kind, ThreadWaitKind::Approval) {
                        format!(
                            "{}\n\n",
                            ghostex_gx_chat_core::questions::approval_text::markdown_fenced(
                                &visible(detail)
                            )
                        )
                    } else {
                        format!("{}\n\n", visible(detail))
                    }
                })
                .unwrap_or_default();
            let next = screen_fix(notice, thread_ref)
                .unwrap_or_else(|| "Someone has to answer it in that thread.".to_string());
            let summary = format!("Its screen shows: {title}\n\n{detail}{next}");
            let user_approval = matches!(kind, ThreadWaitKind::Approval);
            // Usage limits and exited agents never count as user-approval blocking screens.
            let blocking = notice.blocks_input()
                && !matches!(
                    kind,
                    ThreadWaitKind::UsageLimit | ThreadWaitKind::AgentExited
                );
            return Some(Self {
                prompt: ThreadPrompt {
                    key: format!("notice:{}:{}", notice.kind, notice.title),
                    summary,
                },
                kind,
                from_notice: true,
                blocking,
                user_approval,
                // OMP's approval that the chat leaves to the terminal is a screen approval like a
                // permission prompt (`is_screen_approval`, CDXC:SessionChat 2026-11-25 in
                // session_chat_omp_blocking.rs); its relayed card carries the notice, whose card
                // points to the terminal and offers no answers.
                // A dialog read off the screen asks too, so a thread whose hooks still say
                // working waits on it (`applicable_screen_wait`).
                asks: notice.is_screen_approval() || on_screen_question(notice),
                approval: notice.is_screen_approval(),
                agent_gone: notice.kind == SESSION_CHAT_NOTICE_AGENT_EXITED,
                at_limit: at_limit(notice),
                short_summary: notice_short_summary(notice, kind),
                notice_resets_at: notice_resets_at(notice),
                notice_auto_recover: notice_auto_recover(notice),
                notice: Some(notice.to_value()),
                request: readable_request(notice),
            });
        }
        let prompt = prompt?;
        let summary = prompt_summary(prompt);
        let approval = matches!(prompt, SessionChatInteractivePrompt::Approval { .. })
            || super::is_users_card(prompt);
        Some(Self {
            prompt: ThreadPrompt {
                key: format!("screen:{}", stored_prompt_key(&summary)),
                summary,
            },
            kind: if approval {
                ThreadWaitKind::Approval
            } else {
                ThreadWaitKind::Question
            },
            from_notice: false,
            blocking: false,
            user_approval: approval,
            asks: true,
            approval,
            agent_gone: false,
            at_limit: false,
            short_summary: short_prompt_summary(prompt),
            notice_resets_at: None,
            notice_auto_recover: false,
            notice: None,
            request: None,
        })
    }
}

/// The `ghostex` verbs that fix a screen an orchestrator can fix itself: a start that failed on an
/// account without a saved login, a usage limit, an agent that exited.
fn screen_fix(notice: &SessionChatTerminalNotice, thread_ref: &str) -> Option<String> {
    // CDXC:Coordinators 2026-11-22 DECISION:
    // User, on the Usage room rules page (Q4409 "never"): Ghostex moves threads between accounts
    // itself; a coordinator runs `agents switch-account` only when the user asks. This used to tell
    // the coordinator to pick an account and switch.
    let switch = format!(
        "Ghostex moves a thread to another account itself; do not switch it on your own (only if the user asks: `ghostex accounts status`, then `ghostex agents switch-account {thread_ref} --account <number>`)"
    );
    if notice.missing_login() {
        // The user reads this as the coordinator repeats it: the account by its short name or
        // email, never its slot number (CDXC:AgentProviders 2026-12-03 on
        // `SavedAccount::display_name`).
        let account = notice
            .missing_login_slot()
            .map(|slot| crate::session_chat_notice::claude_slot_card_name(&slot))
            .unwrap_or_else(|| "the account".to_string());
        return Some(format!(
            "{switch}. If no account works, ask the user to sign in to {account} (Settings > Accounts)."
        ));
    }
    if notice.kind == SESSION_CHAT_NOTICE_USAGE_LIMIT {
        if notice.quota_wait.is_some()
            || notice
                .detail
                .as_deref()
                .is_some_and(|detail| detail.starts_with("Antigravity"))
        {
            return Some(
                "Wait for its quota to reset, or switch models in that thread.".to_string(),
            );
        }
        // CDXC:Coordinators 2026-11-27 WHY:
        // The user's coordinator relayed "It moves to another automatic account by itself" for
        // five threads while no other account could take them (#4 and #5 were signed out on this
        // computer), and nobody told the user to sign in. When recovery is waiting with no
        // account to move to (`accountWait` with a provider and no mode, limit_wait.rs), the
        // report says why in the card's own words and, when a sign-in or turning an account on
        // would fix it, that only the user can do that.
        if let Some(wait) = notice
            .account_wait
            .as_ref()
            .and_then(Value::as_object)
            .filter(|wait| {
                wait.get("provider")
                    .and_then(Value::as_str)
                    .is_some_and(|provider| !provider.is_empty())
                    && wait.get("mode").is_none_or(Value::is_null)
            })
        {
            let offset = chrono::Local::now().offset().local_minus_utc() / 60;
            let words = ghostex_gx_chat_core::questions::account_wait::wait_words(
                wait,
                false,
                chrono::Utc::now().timestamp_millis() as f64,
                offset,
                ghostex_gx_chat_core::ClockFormat {
                    hour24: crate::clock_text::hour24(),
                    ..Default::default()
                },
            );
            let user_fix = wait
                .get("blocked")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|entry| matches!(entry["why"].as_str(), Some("signIn" | "off")));
            // CDXC:AgentProviders 2026-11-27 DECISION (Q5297): one Needs you line from the
            // coordinator says why, and nothing is sent to the stopped threads. Ghostex keeps that
            // line itself (server/src/accounts/usage_warning.rs), so the coordinator only points at it.
            let ask = if user_fix {
                " Ghostex already put one line in the user's Needs you saying which account to sign in to or turn on (Settings > Accounts): only they can, and the thread stays stopped until then or the reset. Mention it once in your reply; don't add another Needs you item and don't message the stopped threads."
            } else {
                " Don't message the stopped threads: they carry on by themselves."
            };
            return Some(format!(
                "Ghostex can't move it to another account right now. {}{ask} {switch}.",
                words.detail.trim()
            ));
        }
        return Some(format!("It moves to another automatic account by itself or continues when the limit resets. {switch}."));
    }
    // A start that failed fails the same way on a reload; when its saved chat came back empty after a crash, nothing brings that conversation back.
    if notice.start_failed() {
        return Some(
            if notice.detail.as_deref() == Some(crate::session_chat_start_failure::LOST_CHAT_DETAIL)
            {
                format!("Its conversation was lost, so a reload cannot resume it. Start a new thread with the task, pointing it at the work already on disk (`ghostex read-text {thread_ref}` shows the last screen).")
            } else {
                format!("A reload starts it the same way, so fix what `ghostex read-text {thread_ref}` shows first, then run `ghostex agents reload {thread_ref}`.")
            },
        );
    }
    if notice.kind == SESSION_CHAT_NOTICE_AGENT_EXITED {
        return Some(format!(
            "`ghostex agents reload {thread_ref}` starts it again on the same conversation."
        ));
    }
    None
}

/// CDXC:Coordinators 2026-10-06 WHY:
/// Empryo has no hook for a question or an approval: the PreToolUse of the tool that asks leaves its hooks at working while its choice panel waits, so its thread never showed as waiting. The coordinator lists record what the chat's screen reading shows for every running thread, and every surface (its reports, the Threads panel, `ghostex coordinator status`, the sidebar's crew count) classifies from that record. While hooks say working only a question or a permission prompt counts (Claude's own permission prompt moves its hooks to attention, so Claude and Codex threads read as before); any other blocking screen counts once hooks stop saying working. The record follows every reading of the screen as it is made (screen_questions.rs), and the screen is read when it changes and after an answer, so an answered question leaves at once.
/// SEE-ALSO: server/src/server/coordinator_runtime/empryo.rs (`refresh_thread_screen_waits`), server/src/session_chat_empryo_question.rs (the panel reading).
fn thread_screen_waits() -> &'static Mutex<ScreenWaits> {
    static WAITS: OnceLock<Mutex<ScreenWaits>> = OnceLock::new();
    WAITS.get_or_init(Default::default)
}

#[derive(Default)]
struct ScreenWaits {
    /// The threads the lists follow, each in the supervisor's last pass.
    followed: HashSet<SessionKey>,
    waits: HashMap<SessionKey, ThreadScreenWait>,
    /// The stored card of each thread that was seen behind another prompt.
    behind: HashMap<SessionKey, String>,
}

static THREAD_SCREEN_WAITS_GEN: AtomicU64 = AtomicU64::new(1);

/// Monotonic generation bumped only when what a thread's screen waits on changes.
pub fn thread_screen_waits_generation() -> u64 {
    THREAD_SCREEN_WAITS_GEN.load(Ordering::Acquire)
}

pub(super) fn screen_waits_changed() {
    THREAD_SCREEN_WAITS_GEN.fetch_add(1, Ordering::Release);
}

/// The running threads the supervisor's pass goes through: only their screens are recorded.
pub fn follow_thread_screens(threads: HashSet<SessionKey>) {
    if let Ok(mut table) = thread_screen_waits().lock() {
        let before = table.waits.len();
        table.waits.retain(|thread, _| threads.contains(thread));
        table.behind.retain(|thread, _| threads.contains(thread));
        if table.waits.len() != before {
            screen_waits_changed();
        }
        table.followed = threads;
    }
}

pub(super) fn follows_screen_of(thread: &SessionKey) -> bool {
    let table = thread_screen_waits().lock();
    table.is_ok_and(|table| table.followed.contains(thread))
}

/// What `thread`'s screen waits on, as just read. Returns what it waited on before when that is
/// news, `None` otherwise.
pub(super) fn note_screen_wait(
    thread: &SessionKey,
    wait: Option<ThreadScreenWait>,
) -> Option<Option<ThreadScreenWait>> {
    let mut table = thread_screen_waits().lock().ok()?;
    if !table.followed.contains(thread) || table.waits.get(thread) == wait.as_ref() {
        return None;
    }
    screen_waits_changed();
    Some(match wait {
        Some(wait) => table.waits.insert(thread.clone(), wait),
        None => table.waits.remove(thread),
    })
}

/// The stored card `card` of `thread` waits behind another prompt, or (`None`) no card is known to.
pub(super) fn note_behind(thread: &SessionKey, card: Option<String>) {
    if let Ok(mut table) = thread_screen_waits().lock() {
        match card {
            Some(card) => table.behind.insert(thread.clone(), card),
            None => table.behind.remove(thread),
        };
    }
}

/// Whether a card of `thread` was seen behind another prompt; it may be over since.
pub(super) fn had_one_behind(thread: &SessionKey) -> bool {
    let table = thread_screen_waits().lock();
    table.is_ok_and(|table| table.behind.contains_key(thread))
}

/// Whether the thread's stored card was seen behind another prompt of its screen.
pub(super) fn waits_behind(session: &Value) -> bool {
    let stored = session_chat_prompt_setting(session);
    let table = thread_screen_waits().lock();
    table.is_ok_and(|table| {
        stored.is_some() && table.behind.get(&session_key(session)) == stored.as_ref()
    })
}

pub(super) fn session_key(session: &Value) -> SessionKey {
    let text = |key: &str| session[key].as_str().unwrap_or_default().to_string();
    (text("projectId"), text("sessionId"))
}

fn last_screen_wait(session: &Value) -> Option<ThreadScreenWait> {
    let table = thread_screen_waits().lock().ok()?;
    table.waits.get(&session_key(session)).cloned()
}

/// What the thread's screen asks, unless that very prompt was answered since it was read.
fn recorded_screen_wait(session: &Value) -> Option<ThreadScreenWait> {
    last_screen_wait(session).filter(|wait| !wait.is_answered(&session_key(session)))
}

/// Whether the thread's screen asks something, at its last reading.
pub(super) fn screen_asks(session: &Value) -> bool {
    recorded_screen_wait(session).is_some_and(|wait| wait.is_question())
}

/// The thread's stored card, while it is what is asked. A terminal agent's hooks take an answered
/// card away only when the command ends, or never. And the card is that of the last request, or of
/// the newest call when the agent has no hooks: once it was seen behind another prompt, only the
/// screen says when, or whether, it is asked. A Native chat's card is its host's to take away, and
/// that of an agent whose screen cannot be read is its hooks'.
pub(super) fn asked_card_text(session: &Value) -> Option<String> {
    let text = session_chat_prompt_setting(session)?;
    let card = parse_stored_session_chat_prompt(&text);
    if !screen_can_be_read(session) {
        return Some(text);
    }
    let (project_id, session_id) = session_key(session);
    let is_over = card.is_some_and(|card| {
        over_approvals::stored_card_is_answered(&project_id, &session_id, &card)
    });
    let waits_its_turn = waits_behind(session) && recorded_screen_wait(session).is_none();
    (!is_over && !waits_its_turn).then_some(text)
}

/// Whether the thread runs in a terminal that shows Ghostex what its agent asks.
pub(super) fn screen_can_be_read(session: &Value) -> bool {
    let agent = crate::session_chat_composer::session_chat_composer_agent_id(session);
    !crate::acp::session_is_acp(session)
        && crate::session_chat_options::session_chat_option_agent(agent.as_deref()).is_some()
}

/// CDXC:Coordinators 2026-11-04 WHY:
/// An exited agent counts even while hooks say working. A Claude that dies without a Stop hook (the computer crashed mid-turn, then Ghostex's restore printed "No conversation found" because the crash had zeroed the transcript) leaves its last hook state at working forever, so G80sv on 2026-11-04 sat under Working at a bare PowerShell prompt for 20 minutes before the transcript check reported it. A shell prompt is stronger evidence than a hook that can no longer fire.
fn applicable_screen_wait(session: &Value, hook_working: bool) -> Option<ThreadScreenWait> {
    recorded_screen_wait(session)
        .filter(|wait| wait.asks || wait.agent_gone || wait.at_limit || !hook_working)
}

/// True when a thread's last screen reading shows a permission prompt or an approval, which only
/// the user can grant (Empryo, Copilot and the other agents whose approvals exist only on screen).
pub fn screen_waits_on_approval(session: &Value) -> bool {
    recorded_screen_wait(session).is_some_and(|wait| wait.approval)
}

/// Whether the thread's screen asks something else than its stored approval, which comes after it.
pub(super) fn screen_asks_another(session: &Value) -> bool {
    let stored = asked_card_text(session).and_then(|it| parse_stored_session_chat_prompt(&it));
    stored.is_some_and(|stored| {
        recorded_screen_wait(session).is_some_and(|wait| wait.asks_another(&stored))
    })
}

/// The permission prompt or folder-trust question a thread's screen last showed, as a chat frame
/// carries it. With no screen wait recorded, OMP's terminal card for a bash hook card answered in
/// the terminal that no screen reading has shown yet (CDXC:SessionChat 2026-11-26 in
/// session_chat_notice/classify.rs).
pub fn screen_wait_notice(session: &Value) -> Option<Value> {
    match recorded_screen_wait(session) {
        Some(wait) => wait.notice,
        None => crate::session_chat_notice::with_omp_hook_terminal_notice(
            crate::session_chat_composer::session_chat_composer_agent_id(session).as_deref(),
            asked_card_text(session).as_deref(),
            None,
        )
        .map(|notice| notice.to_value()),
    }
}

/// True when the thread waits on something its screen shows; the supervisor's transcript check
/// does not overrule that, since the turn that asked is still open.
pub fn waits_on_screen(session: &Value) -> bool {
    recorded_screen_wait(session).is_some()
}

/// When the failed turn or exited screen was seen. The screen's own timestamp does not
/// move when another note or message reaches the worker.
pub(super) fn worker_failure_since(session: &Value) -> Option<String> {
    crate::accounts::api_errors::failed_turn_since(session)
        .map(str::to_string)
        .or_else(|| {
            let wait = recorded_screen_wait(session)?;
            (wait.kind == ThreadWaitKind::AgentExited)
                .then(|| wait.name().map(str::to_string))
                .flatten()
        })
}

/// What a waiting thread waits on: a screen that blocks input, else its stored question or
/// approval card, else a question read off its screen.
/// Keys keep the `prompt:` prefix the supervisor always gave stored cards, so a thread already
/// reported as waiting is not reported again after an upgrade.
pub fn waiting_prompt(session: &Value) -> Option<ThreadPrompt> {
    if let Some(secret) = session_pending_secret(session) {
        let summary = if secret.reason.trim().is_empty() {
            format!("Secret requested: {}", secret.label)
        } else {
            format!("Secret requested: {} ({})", secret.label, secret.reason)
        };
        return Some(ThreadPrompt {
            key: format!("secret:{}", secret.id),
            summary,
        });
    }
    let screen = recorded_screen_wait(session);
    match screen {
        Some(wait) if wait.from_notice || wait.blocking => Some(wait.prompt),
        _ => thread_prompt(session)
            .map(|prompt| ThreadPrompt {
                key: format!("prompt:{}", prompt.key),
                summary: prompt.summary,
            })
            .or(screen.map(|wait| wait.prompt))
            .or_else(|| {
                let since = crate::accounts::api_errors::failed_turn_since(session)?;
                Some(ThreadPrompt {
                    key: format!("failed:{since}"),
                    summary: crate::accounts::api_errors::failed_turn_summary(session),
                })
            }),
    }
}

fn stored_prompt_key(stored: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(stored.as_bytes()))
        .chars()
        .take(16)
        .collect()
}

/// CDXC:Coordinators 2026-09-30 DECISION:
/// User (question 1, answer 1B): a coordinator's threads trust the worktrees of a project the user already trusted, so a worktree thread starts without stopping at the agent's folder-trust question. The project counts as trusted because its coordinator runs in it (the user created it there and answered that folder's own question). Only an open thread qualifies, and only in the project's own folder or a worktree Ghostex made for it; any other folder still asks.
/// SEE-ALSO: server/src/session_chat_trust_memory.rs (`session_folders_remembered` asks this), the "Trust and Remember" decision there.
/// CDXC:Coordinators 2026-11-08 DECISION:
/// GitHub #502: threads a Mac coordinator started on a connected headless Linux computer stopped at Claude Code's "Trust this folder?", and only someone at that computer could answer. User (question 1, answer 1A): a coordinator's thread on a connected computer, in a worktree Ghostex made there, gets its folder-trust question answered like a local thread's. That computer keeps no record of the link, so `start-thread --computer --worktree` names the coordinator on the create (`REMOTE_COORDINATOR_THREAD_OF_PARAM`) and the session keeps it; only the worktree Ghostex made for that session counts, never the project's own folder or any other.
pub fn coordinator_thread_folder_trusted(
    repository: &crate::domain::DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> bool {
    let Ok(Some(thread)) = super::records::read_thread(repository.db, project_id, session_id)
    else {
        return remote_coordinator_worktree_thread(repository, project_id, session_id);
    };
    if thread.is_resolved() {
        return false;
    }
    let coordinator_alive = repository
        .get_session(
            &thread.coordinator_project_id,
            &thread.coordinator_session_id,
        )
        .ok()
        .flatten()
        .is_some();
    if !coordinator_alive || thread.coordinator_project_id != project_id {
        return false;
    }
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return false;
    };
    let cwd = session.get("cwd").and_then(Value::as_str).map(str::trim);
    let project_path = repository
        .get_project(project_id)
        .ok()
        .flatten()
        .and_then(|project| {
            project
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    match cwd.filter(|cwd| !cwd.is_empty()) {
        None => true,
        Some(cwd) if project_path.as_deref().map(str::trim) == Some(cwd) => true,
        Some(cwd) => crate::worktree_sessions::read_worktree_session_marker(&session)
            .is_some_and(|marker| marker.path.trim() == cwd),
    }
}

/// A session a coordinator on another computer started in a worktree Ghostex made for it, running
/// in that worktree (the 2026-11-08 decision on `coordinator_thread_folder_trusted`).
fn remote_coordinator_worktree_thread(
    repository: &crate::domain::DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> bool {
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return false;
    };
    let started_remotely = session
        .pointer(&format!(
            "/runtimeSettings/{}",
            super::REMOTE_COORDINATOR_THREAD_KEY
        ))
        .and_then(Value::as_str)
        .is_some_and(|reference| !reference.trim().is_empty());
    let cwd = session
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    started_remotely
        && !cwd.is_empty()
        && crate::worktree_sessions::read_worktree_session_marker(&session)
            .is_some_and(|marker| marker.path.trim() == cwd)
}
