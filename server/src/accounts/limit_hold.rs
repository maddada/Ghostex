//! Messages for a Claude or Codex chat that stands at its usage limit wait in its queue.
//!
//! CDXC:AgentProviders 2026-12-23 DECISION:
//! User, on the page "Why some chats stop for good at a usage limit" (Q2378 `hold-messages`): "Messages sent to a chat at its limit wait in its queue. They go in, in order, once it has moved. The sender is told 'waiting for an account'." Until then each one was typed into the full account, which only answered with the limit again.
//! The user's two musts: a misread limit never holds a message a working chat could take, with a visible way to send anyway; and Stop always wins.
//! So words on the screen alone hold nothing: the agent's own conversation has to end on the limit, or the account's usage reading has to say it is full (`open_limit_at`). Send now on the waiting message and Interrupt and send go in whatever this says. The queue asks the same question every second about a message it holds, so none slips into the full account before the recovery has marked the chat as waiting; after Stop, and while a wait paused by a restart asks for Continue, they stay where they are until the user acts (`row_waits_for`).
//! SEE-ALSO: session_chat_send/send_http.rs (holds a new message), session_chat_queue_runtime/scheduler.rs (keeps the row), session_chat_queue_runtime/wait_reason.rs (its words), ghostex_cli/agents/delivery.rs (what a sending agent is told), accounts/carry_on.rs (the note of a moved chat).
use std::path::Path;

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::{
    launch,
    model::{Registry, Snapshot},
    recovery, reset_used, session_identity, store, wake_account,
};
use crate::{
    domain::DomainRepository,
    server::AppState,
    session_chat_notice::{SessionChatTerminalNotice, SESSION_CHAT_NOTICE_USAGE_LIMIT},
};

/// What a sender is told about a message held here (`queuedReason`).
pub(crate) const QUEUED_REASON: &str = "waitingForAccount";

/// Commands the CLI answers itself, limit or not; some of them are the way out of it.
const COMMANDS_THAT_NEED_NO_ACCOUNT: [&str; 10] = [
    "/login",
    "/logout",
    "/usage",
    "/extra-usage",
    "/usage-credits",
    "/upgrade",
    "/model",
    "/status",
    "/limits",
    "/clear",
];

fn time(value: &Value) -> Option<DateTime<Utc>> {
    value
        .as_str()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.with_timezone(&Utc))
}

fn stopped(session: &Value) -> bool {
    session["runtimeSettings"]["accountRecoverySuppressed"] == true
}

fn recovery_at_limit(session: &Value, statuses: &[&str]) -> bool {
    let recovery = &session["runtimeSettings"]["accountRecovery"];
    recovery["trigger"] == SESSION_CHAT_NOTICE_USAGE_LIMIT
        && recovery["status"]
            .as_str()
            .is_some_and(|status| statuses.contains(&status))
}

/// BLOCKING. When the agent's conversation ended on a usage limit of the login it runs on now.
/// A limit from before its last switch is the login it left.
fn limit_in_conversation(session: &Value) -> Option<DateTime<Utc>> {
    let left_at = time(&session["runtimeSettings"]["accountSuppressedUsageNoticeAt"]);
    crate::session_chat_notice_progress::open_usage_limit_at(session)
        .filter(|at| left_at.is_none_or(|left| *at > left))
}

/// Whether a turn started after `since` is running.
fn works_since(session: &Value, since: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    crate::presentation::presentation_activity(session, &now.to_rfc3339()) == "working"
        && time(&session["runtimeSettings"]["agentActivity"]["lastChangedAt"])
            .is_some_and(|started| started > since)
}

/// Whether the recovery told the chat to go on after `since`: its wait is over.
fn told_to_go_on_since(session: &Value, since: DateTime<Utc>) -> bool {
    let recovery = &session["runtimeSettings"]["accountRecovery"];
    recovery["status"] == "resumed" && time(&recovery["updatedAt"]).is_some_and(|told| told > since)
}

/// BLOCKING (a transcript read kept while the file is unchanged, for a chat that waits). Whether the
/// agent answered after the limit its recovery waits out: a message sent anyway got through, so the
/// limit is over or was none.
///
/// CDXC:AgentProviders 2026-12-23 WHY:
/// The recovery took a wait for over only from a limit notice left on the terminal's screen. A Native chat has none after a good turn, so one short answer left its wait, and every message behind it, standing until the reset days later (seen live on a private server).
pub(crate) fn answered_since(session: &Value) -> bool {
    recovery_at_limit(session, &["waiting"])
        && time(&session["runtimeSettings"]["accountRecovery"]["noticeDetectedAt"]).is_some_and(
            |hit| {
                crate::session_chat_notice_progress::last_answer_at(session)
                    .is_some_and(|answered| answered > hit)
            },
        )
        && limit_in_conversation(session).is_none()
}

/// What Ghostex knows apart from the chat's own row.
struct Known<'a> {
    registry: &'a Registry,
    accounts: &'a Snapshot,
    notice: Option<&'a SessionChatTerminalNotice>,
    home: &'a Path,
}

/// BLOCKING. Since when the chat stands at a limit nothing says is over: its conversation ends on
/// one, or the screen shows one and the account's reading agrees. An answer since, Ghostex having
/// told it to go on since, a reset that has passed and a newer reading with room each say it is over.
fn open_limit_at(
    provider: super::model::Provider,
    session: &Value,
    known: &Known<'_>,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    let model = reset_used::session_model(session).unwrap_or_default();
    let account =
        session_identity::display_account_id(known.registry, provider, session, known.home)
            .and_then(|id| {
                known
                    .accounts
                    .accounts
                    .iter()
                    .find(|account| super::endpoint::account_id(account) == id)
            });
    let on_screen = known
        .notice
        .filter(|notice| notice.kind == SESSION_CHAT_NOTICE_USAGE_LIMIT);
    let in_conversation = limit_in_conversation(session);
    let at = in_conversation.or_else(|| {
        let shown_at = time(&Value::from(on_screen?.detected_at.as_str()))?;
        let answered = crate::session_chat_notice_progress::last_answer_at(session)
            .is_some_and(|answer| answer > shown_at);
        (!answered && wake_account::at_limit(account?, model, now)).then_some(shown_at)
    })?;
    if told_to_go_on_since(session, at) {
        return None;
    }
    let reset_passed = on_screen
        .and_then(|notice| {
            crate::session_chat_notice::parse_notice_reset_at(notice, in_conversation, now)
        })
        .is_some_and(|reset| recovery::notice_reset_resume_at(reset) <= now);
    // An older reading with room was there before the limit; one that shows another model's window
    // full means the user changed the model since.
    let has_room = account.is_some_and(|account| {
        recovery::trusted_room(account, model)
            && (recovery::reading_time_for(account, model).is_some_and(|read| read > at)
                || account.limits().any(|window| {
                    window.used_percent >= 100. && !recovery::relevant(window, model)
                }))
    });
    (!reset_passed && !has_room).then_some(at)
}

/// BLOCKING. Whether a new message to this chat waits for an account instead of going in now. A turn
/// running since the limit takes it: somebody set the chat going again.
pub(crate) fn holds_message(state: &AppState, session: &Value, text: &str) -> bool {
    at_limit_since(state, session, text).is_some_and(|at| !works_since(session, at, Utc::now()))
}

/// BLOCKING. Since when the chat stands at a limit a message like `text` would run into. A chat
/// nothing would move or continue takes its messages as before.
fn at_limit_since(state: &AppState, session: &Value, text: &str) -> Option<DateTime<Utc>> {
    let command = text.split_whitespace().next().unwrap_or_default();
    if COMMANDS_THAT_NEED_NO_ACCOUNT
        .iter()
        .any(|name| command.eq_ignore_ascii_case(name))
    {
        return None;
    }
    let (Some(project_id), Some(session_id)) =
        (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return None;
    };
    let notice = crate::session_chat_options::cached_session_chat_terminal_notice(
        state, project_id, session_id,
    );
    // The queue asks every second: a chat with no limit in sight costs no more than this.
    if notice
        .as_ref()
        .is_none_or(|notice| notice.kind != SESSION_CHAT_NOTICE_USAGE_LIMIT)
        && limit_in_conversation(session).is_none()
    {
        return None;
    }
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return None;
    };
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(project)) = repo.get_project(project_id) else {
        return None;
    };
    let (Some(provider), Ok(registry)) = (launch::provider(&project, session), store::read(&db))
    else {
        return None;
    };
    let policy = launch::effective_policy(&registry, provider, session);
    if !policy.enabled
        || (recovery::stays_stopped_at_limit(&registry, provider, &policy)
            && !recovery_at_limit(session, &["waiting", "paused"]))
    {
        return None;
    }
    let accounts = state.accounts.snapshot();
    let known = Known {
        registry: &registry,
        accounts: &accounts,
        notice: notice.as_ref(),
        home: &state.paths.home_dir,
    };
    open_limit_at(provider, session, &known, Utc::now())
}

/// `holds_message` for a message that is being sent, and what follows when it does (`held`).
///
/// CDXC:AgentProviders 2026-12-23 WHY:
/// Asked before any other reason to queue the message: written to a stopped chat that sleeps or has a model change pending, it went into the queue without ending Stop, and then waited there as "Stopped" although the user had just written.
pub(crate) async fn hold_sent(state: &AppState, session: &Value, text: &str) -> bool {
    let (state, session, text) = (state.clone(), session.clone(), text.to_string());
    tokio::task::spawn_blocking(move || {
        let holds = holds_message(&state, &session, &text);
        let by_user = || {
            crate::session_chat_send::sender_mark::is_user_send(
                &state.paths,
                session["projectId"].as_str().unwrap_or_default(),
                session["sessionId"].as_str().unwrap_or_default(),
                &text,
            )
        };
        if holds {
            held(&state, &session, by_user());
        } else if asks_user(&session) && limit_in_conversation(&session).is_some() && by_user() {
            // It may still wait for another reason, and `row_waits_for` asks no more than this.
            held(&state, &session, true);
        }
        holds
    })
    .await
    .unwrap_or(false)
}

/// Whether only the user sets the chat going again.
fn asks_user(session: &Value) -> bool {
    stopped(session) || session["runtimeSettings"]["accountRecovery"]["status"] == "paused"
}

/// A message was put behind the limit. The user's own (`by_user`) sets a chat they stopped, or whose
/// wait asks them for Continue, going again, as sending it would have; another agent's does not.
/// Anyone's starts a wait that gave up anew. Then the recovery looks at the chat now.
fn held(state: &AppState, session: &Value, by_user: bool) {
    let (Some(project_id), Some(session_id)) =
        (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    let gave_up = session["runtimeSettings"]["accountRecovery"]["status"] == "needsAttention";
    if (asks_user(session) && by_user) || (!asks_user(session) && gave_up) {
        let _ = recovery::user_action(state, project_id, session_id, false);
    }
    state.accounts.recovery.wake(project_id, session_id);
}

/// Why a message already waiting stays where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowWaitsFor {
    /// The chat stands at its limit and goes on once an account has room.
    Account,
    /// The user stopped the chat at its limit: only the user sets it going again.
    Stopped,
    /// A restart paused the wait, whose card asks for Continue.
    Continue,
    /// The switch away from the limit failed, whose card offers Retry (restart.rs `fail`).
    Retry,
}

/// BLOCKING (a transcript read kept while the file is unchanged).
///
/// CDXC:AgentProviders 2026-12-23 WHY:
/// A running turn does not free the waiting messages, only its first answer does: after Send now on one of them the agent works for a moment before the full account refuses it, and the next one would go in behind it.
pub(crate) fn row_waits_for(state: &AppState, session: &Value, text: &str) -> Option<RowWaitsFor> {
    let waits_for = if stopped(session) {
        // A failed switch turns the automatic recovery off as Stop does.
        if session["runtimeSettings"]["accountSwitch"]["phase"] == "failed" {
            RowWaitsFor::Retry
        } else {
            RowWaitsFor::Stopped
        }
    } else if recovery_at_limit(session, &["paused"]) {
        RowWaitsFor::Continue
    } else {
        return at_limit_since(state, session, text).map(|_| RowWaitsFor::Account);
    };
    limit_in_conversation(session).map(|_| waits_for)
}

/// Whether the account a row waits for is one with room, after a usage limit.
pub(crate) fn waits_at_limit(session: &Value) -> bool {
    recovery_at_limit(session, &["waiting", "retrying"])
        || (session["runtimeSettings"]["accountRecovery"]["trigger"] == "accountSwitch"
            && session["runtimeSettings"][super::carry_on::RUNTIME_KEY]["why"]
                == SESSION_CHAT_NOTICE_USAGE_LIMIT)
}
