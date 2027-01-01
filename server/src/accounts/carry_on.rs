//! Whether a chat Ghostex moved to another account, or continued after a limit, has carried on.
//!
//! CDXC:AgentProviders 2026-12-23 DECISION:
//! User, on the page "Why some chats stop for good at a usage limit" (Q2378 `hold-messages`, which includes the saved note): "Each moved chat gets a saved 'still has to carry on' note. Only an answer, your Stop or closing the chat clears it. Ghostex checks the notes every 30 seconds, also after a restart." Until then a "." the agent accepted counted as success, so a chat whose agent died with it, or never picked it up, stayed silent for good.
//! Q2379 `once-more`: when Ghostex is unsure whether the "." arrived, it sends it once more, only if the chat is idle and has no new answer; after that the card shows, with the red dot, the bell row and the phone push of other blocked chats.
//! Q2380 `follow-setting`: a gxserver restart in the middle of a switch follows "Resume sessions after a restart or power loss": on, the chat carries on by itself; off, the card asks.
//! A message of the user's (or another agent's) counts as the first send: it is what the chat answers now.
//! SEE-ALSO: accounts/continuation.rs (the send), accounts/recovery.rs (`collect` runs `check`, `restore_session` runs `restore`), session_chat_notice/watchdog_store.rs (the card), presentation/attention_alerts.rs (the red dot).
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Map, Value};

use super::{continuation, endpoint, model::Registry};
use crate::{
    domain::{DomainRepository, DomainStateError},
    server::AppState,
    session_chat_notice::{
        SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
        SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
        SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_USAGE_LIMIT,
    },
};

type Key = (String, String);

/// The `runtimeSettings` member holding a moved chat's note: `since`, `sentAt`, `sends`,
/// `stoppedAt`, what the card names (`account`, `agent`, `why`) and, after a restart, `askFirst`
/// or `redoSwitch`.
pub(crate) const RUNTIME_KEY: &str = "carryOn";
pub(crate) const NOTICE_KIND: &str = "carryOnStopped";
/// The card's buttons, answered as `restartAgent` with these ids, which every client sends.
pub(crate) const ACTION_CONTINUE: &str = "continueMovedChat";
pub(crate) const ACTION_DISMISS: &str = "dismissMovedChat";
pub(crate) const BLOCKED_REASON: &str =
    "Blocked: it moved to another account but didn't continue. Open it and press Continue.";
/// The `account` of a chat that stayed on its account and runs on the account's one-year token now (long_token/night_cover.rs).
pub(super) const LONG_TOKEN: &str = "the one-year sign-in";
const LONG_TOKEN_REASON: &str =
    "Blocked: it moved to the one-year sign-in but didn't continue. Open it and press Continue.";
const SWITCH_FAILED_REASON: &str =
    "Blocked: changing its account didn't work. Open it and press Retry.";

/// How long a chat that never answers holds back what waits for its answer.
const ANSWER_WAIT: Duration = Duration::minutes(10);
/// How long an idle chat gets to answer before the message counts as lost.
pub(crate) const SETTLE: Duration = Duration::seconds(60);
/// The first message and the one more Q2379 allows.
const MAX_SENDS: u64 = 2;
/// Past this a chat is asked about, never messaged out of the blue (it slept meanwhile, say). The
/// time the computer was off does not count when the user wants chats resumed (`resumedAt`).
const STALE: Duration = Duration::minutes(30);

fn time(value: &Value) -> Option<DateTime<Utc>> {
    value
        .as_str()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.with_timezone(&Utc))
}

fn note(session: &Value) -> Option<&Value> {
    session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .filter(|note| note.is_object())
}

/// Whether the chat still has to carry on.
pub(super) fn owed(session: &Value) -> bool {
    note(session).is_some()
}

fn key(session: &Value) -> Key {
    let text = |name: &str| session[name].as_str().unwrap_or_default().to_string();
    (text("projectId"), text("sessionId"))
}

/// The cards showing now, because a chat's card is resolved without the database.
static CARDS: LazyLock<Mutex<HashMap<Key, Value>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn remember_card(key: Key, note: Option<&Value>) {
    let mut cards = CARDS.lock().unwrap_or_else(|e| e.into_inner());
    // A switch that failed has its own card, with Retry: never two cards for one thing.
    match note.filter(|note| note["stoppedAt"].is_string() && note["switchFailed"] != true) {
        Some(note) => cards.insert(key, note.clone()),
        None => cards.remove(&key),
    };
}

/// BLOCKING. Whether the agent wrote or finished something after `since`: its conversation says so,
/// or its hooks reported the end of a turn (a conversation Ghostex cannot read).
pub(crate) fn answered_since(session: &Value, since: DateTime<Utc>) -> bool {
    let (project, id) = key(session);
    crate::session_chat_notice_progress::last_answer_at(session).is_some_and(|at| at > since)
        || super::api_errors::last_try_answered(&project, &id, Some(since))
}

/// BLOCKING. Whether the moved chat already answered on its new account, so nothing has to be sent.
pub(crate) fn already_answered(session: &Value) -> bool {
    note(session)
        .and_then(|note| time(&note["sentAt"]).or_else(|| time(&note["since"])))
        .is_some_and(|since| answered_since(session, since))
}

/// Whether the session is on its way to another account or being continued, or was continued and
/// has not answered yet. Restarting its agent now would lose the message that carries it on.
/// `sentAt` is when that message was about to go out, so a quick answer still counts; a recovery
/// that ended because the agent answered has none.
pub(crate) async fn unanswered(session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    if runtime["accountSwitchAttempt"].is_string()
        || matches!(
            runtime["accountSwitch"]["phase"].as_str(),
            Some("switching" | "resuming" | "continuing")
        )
        || runtime["accountRecovery"]["status"] == "retrying"
    {
        return true;
    }
    let sent_at = note(session)
        .and_then(|note| time(&note["sentAt"]).or_else(|| time(&note["since"])))
        .or_else(|| {
            (runtime["accountRecovery"]["status"] == "resumed")
                .then(|| time(&runtime["accountRecovery"]["sentAt"]))
                .flatten()
        })
        .filter(|at| Utc::now() - *at < ANSWER_WAIT);
    let Some(sent_at) = sent_at else {
        return false;
    };
    let session = session.clone();
    tokio::task::spawn_blocking(move || !answered_since(&session, sent_at))
        .await
        .unwrap_or(true)
}

/// Notes that the chat still has to carry on, as its switch to `account` starts or its agent is
/// there. A note it already has keeps what its card names.
pub(crate) fn owe(
    runtime: &mut Map<String, Value>,
    session: &Value,
    account: Option<&str>,
    why: Option<&str>,
) {
    remember_card(key(session), None);
    let before = runtime.get(RUNTIME_KEY).cloned().unwrap_or(Value::Null);
    let kept = |name: &str, value: Option<&str>| {
        value.map_or_else(|| before[name].clone(), |value| json!(value))
    };
    let agent = crate::presentation::session_agent_name(None, session);
    runtime.insert(
        RUNTIME_KEY.into(),
        json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "since": Utc::now().to_rfc3339(),
            "sends": 0,
            // An account named by its email address stays unnamed: a card can't hide it.
            "account": kept("account", account.filter(|name| !name.contains('@'))),
            // Set by the switch to another model on the same account (model_fallback.rs).
            "model": if account.is_some() { Value::Null } else { before["model"].clone() },
            "why": kept("why", why),
            "agent": agent,
        }),
    );
}

/// Drops the note: Stop, a switch by hand, Dismiss, or the chat was closed.
pub(crate) fn forget(runtime: &mut Map<String, Value>, session: &Value) {
    runtime.remove(RUNTIME_KEY);
    remember_card(key(session), None);
}

/// A message somebody wrote goes to the chat: that is what it answers now.
pub(crate) fn note_message(runtime: &mut Map<String, Value>, session: &Value) {
    if let Some(note) = runtime.get_mut(RUNTIME_KEY).filter(|note| note.is_object()) {
        note["sends"] = json!(1);
        note["sentAt"] = json!(Utc::now().to_rfc3339());
        if let Some(fields) = note.as_object_mut() {
            for field in ["stoppedAt", "switchFailed", "askFirst", "redoSwitch"] {
                fields.remove(field);
            }
        }
        remember_card(key(session), None);
    }
}

/// Closing the chat ends its note; sleeping keeps it (Ghostex sleeps and wakes a chat to restart
/// its agent).
pub(crate) fn clear_when_closed(repo: &DomainRepository<'_>, session: &Value) {
    if session["lifecycleState"] != "stopped" || note(session).is_none() {
        return;
    }
    let mut runtime = runtime_of(session);
    forget(&mut runtime, session);
    let _ = endpoint::update_session_members(repo, session, &runtime, &[RUNTIME_KEY]);
}

/// The agent never got ready to take the message: the next pass asks instead of trying on.
pub(super) fn give_up(runtime: &mut Map<String, Value>) {
    if let Some(note) = runtime.get_mut(RUNTIME_KEY).filter(|note| note.is_object()) {
        note["askFirst"] = json!(true);
    }
}

fn runtime_of(session: &Value) -> Map<String, Value> {
    session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default()
}

/// Counts a send BEFORE it goes out, so a gxserver that stops in the middle of it counts it too,
/// and gives the count back (`sent` false) when the agent never got the message.
pub(super) fn count_send(
    state: &AppState,
    project: &str,
    session: &str,
    claim: &str,
    sent: bool,
) -> bool {
    let _gate = state.accounts.mutation_gate();
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return false;
    };
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(row)) = repo.get_session(project, session) else {
        return false;
    };
    let mut runtime = runtime_of(&row);
    if runtime
        .get("accountRecovery")
        .is_none_or(|recovery| recovery["claim"] != claim)
    {
        return false;
    }
    let Some(note) = runtime.get_mut(RUNTIME_KEY).filter(|note| note.is_object()) else {
        return false;
    };
    let sends = note["sends"].as_u64().unwrap_or(0);
    if sent {
        note["previousSentAt"] = note["sentAt"].clone();
        note["sentAt"] = json!(Utc::now().to_rfc3339());
        note["sends"] = json!(sends + 1);
    } else {
        note["sentAt"] = note["previousSentAt"].clone();
        note["sends"] = json!(sends.saturating_sub(1));
    }
    endpoint::update_session_members(&repo, &row, &runtime, &[RUNTIME_KEY]).is_ok()
}

/// After a gxserver restart: what the restart cut off either carries on or asks (Q2380). The
/// settings to store, when they changed; `check` does the rest on the first pass.
pub(crate) fn restore(session: &Value, carries_on: bool) -> Option<Map<String, Value>> {
    let mut settings = runtime_of(session);
    let runtime = &mut settings;
    match note(session) {
        Some(note) if note["stoppedAt"].is_string() => {
            remember_card(key(session), Some(note));
            return None;
        }
        Some(_) => {}
        // A switch an older version was in the middle of when it stopped for the update.
        None if matches!(
            session["runtimeSettings"]["accountSwitch"]["phase"].as_str(),
            Some("switching" | "resuming" | "continuing")
        ) && matches!(
            session["runtimeSettings"]["accountSwitch"]["source"].as_str(),
            Some("automatic" | "autopilot")
        ) =>
        {
            owe(runtime, session, None, None)
        }
        None => return None,
    }
    let phase = runtime
        .get("accountSwitch")
        .and_then(|switch| switch["phase"].as_str())
        .unwrap_or_default()
        .to_string();
    let switching = matches!(phase.as_str(), "switching" | "resuming");
    if runtime
        .get("accountRecovery")
        .is_some_and(|recovery| recovery["trigger"] == "accountSwitch")
    {
        runtime.remove("accountRecovery");
    }
    runtime.remove("accountSwitchAttempt");
    if switching {
        super::switch_progress::set_phase(
            runtime,
            "failed",
            Some("Ghostex restarted during the account switch. Retry when you are ready."),
        );
    } else if phase == "continuing" {
        super::switch_progress::set_phase(runtime, "success", None);
    }
    if let Some(note) = runtime.get_mut(RUNTIME_KEY) {
        if !carries_on {
            note["askFirst"] = json!(true);
        } else {
            // A chat that sleeps is not resumed by this: it keeps its age.
            if session["lifecycleState"] == "running" {
                note["resumedAt"] = json!(Utc::now().to_rfc3339());
            }
            if switching {
                note["redoSwitch"] = json!(true);
            }
        }
    }
    Some(settings)
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Wait,
    /// It carried on, or something else owns it now.
    Clear,
    Send,
    /// A restart cut the switch itself off, and the setting says to go on.
    Switch,
    /// Ghostex is done trying: the card.
    Ask,
}

/// What one pass finds out about the chat, apart from its stored row.
struct Seen {
    answered: bool,
    /// Its agent works, asks something, or has a message waiting to go in.
    busy: bool,
    at_limit: bool,
    /// This gxserver is sending the message right now.
    sending: bool,
}

fn decide(session: &Value, note: &Value, seen: &Seen, now: DateTime<Utc>) -> Next {
    let runtime = &session["runtimeSettings"];
    if seen.answered {
        return Next::Clear;
    }
    if note["stoppedAt"].is_string() {
        return Next::Wait;
    }
    let last = time(&note["sentAt"]).or_else(|| time(&note["since"]));
    let stale = last
        .max(time(&note["resumedAt"]))
        .is_none_or(|at| now - at >= STALE);
    if note["redoSwitch"] == true {
        return if stale { Next::Ask } else { Next::Switch };
    }
    let recovery = &runtime["accountRecovery"]["status"];
    match runtime["accountSwitch"]["phase"].as_str() {
        // The switch itself failed: its own card with Retry shows, and `ask` adds the red dot.
        Some("failed") => return Next::Ask,
        Some("switching" | "resuming") => return Next::Wait,
        _ => {}
    }
    if runtime["accountRecoverySuppressed"] == true
        || matches!(
            recovery.as_str(),
            Some("waiting" | "paused" | "needsAttention")
        )
        || recovery == "retrying" && runtime["accountRecovery"]["trigger"] != "accountSwitch"
    {
        return Next::Clear;
    }
    if seen.sending || seen.busy || seen.at_limit || runtime["accountSwitchAttempt"].is_string() {
        return Next::Wait;
    }
    if note["askFirst"] == true || stale {
        return Next::Ask;
    }
    if note["sentAt"].is_string() && last.is_some_and(|at| now - at < SETTLE) {
        return Next::Wait;
    }
    if note["sends"].as_u64().unwrap_or(0) >= MAX_SENDS {
        Next::Ask
    } else {
        Next::Send
    }
}

/// One session's turn in the 30-second pass. The caller holds no lock.
pub(crate) fn check(
    state: &AppState,
    db: &rusqlite::Connection,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    session: &Value,
) -> Result<(), DomainStateError> {
    if note(session).is_none() {
        // The note went with what the chat was: another agent took it over.
        remember_card(key(session), None);
        return Ok(());
    }
    if session["lifecycleState"] != "running" {
        return Ok(());
    }
    let (project_id, session_id) = key(session);
    // The row as stored now: the pass read its list before it worked through the others.
    let Some(row) = repo.get_session(&project_id, &session_id)? else {
        return Ok(());
    };
    let Some(before) = note(&row).cloned() else {
        return Ok(());
    };
    let now = Utc::now();
    let since = ["stoppedAt", "sentAt", "since"]
        .iter()
        .find_map(|field| time(&before[*field]));
    let seen = Seen {
        answered: since.is_some_and(|since| answered_since(&row, since)),
        busy: crate::presentation::presentation_activity(&row, &now.to_rfc3339()) == "working"
            || crate::session_chat_send::transcript_pending_question_prompt(&row).is_some()
            || crate::session_approval::session_awaits_approval(&row, &now.to_rfc3339())
            || crate::session_approval::session_awaits_answer(&row)
            || crate::session_chat_queue::session_has_pending_session_chat_queue(
                db,
                &project_id,
                &session_id,
            ),
        at_limit: crate::session_chat_options::cached_session_chat_terminal_notice(
            state,
            &project_id,
            &session_id,
        )
        .is_some_and(|notice| notice.kind == SESSION_CHAT_NOTICE_USAGE_LIMIT),
        sending: continuation::sending(&row),
    };
    let next = decide(&row, &before, &seen, now);
    if next == Next::Wait {
        return Ok(());
    }
    if next == Next::Switch {
        // Looks the accounts up, which can take seconds, before the lock every send needs.
        state.accounts.refresh(&state.paths.home_dir, false);
    }
    let _gate = state.accounts.mutation_gate();
    let Some(row) = repo.get_session(&project_id, &session_id)? else {
        return Ok(());
    };
    // Stop, a message or another switch came in between: they decide.
    if note(&row) != Some(&before) || row["lifecycleState"] != "running" {
        return Ok(());
    }
    match next {
        Next::Wait => Ok(()),
        Next::Clear => {
            let mut runtime = runtime_of(&row);
            forget(&mut runtime, &row);
            endpoint::update_session_members(repo, &row, &runtime, &[RUNTIME_KEY])?;
            endpoint::publish(state, repo, &row)
        }
        Next::Send => continuation::send_again(state, repo, &row),
        Next::Switch => {
            let redone = redo_switch(state, repo, registry, &row);
            match redone {
                Ok(()) => Ok(()),
                Err(error) => {
                    let row = repo.get_session(&project_id, &session_id)?.unwrap_or(row);
                    super::switch_progress::fail(state, repo, &row, &error.message);
                    let row = repo.get_session(&project_id, &session_id)?.unwrap_or(row);
                    ask(state, repo, &row)
                }
            }
        }
        Next::Ask => ask(state, repo, &row),
    }
}

/// Makes the switch a gxserver restart cut off again, from its start.
fn redo_switch(
    state: &AppState,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    row: &Value,
) -> Result<(), DomainStateError> {
    let project = row["projectId"]
        .as_str()
        .and_then(|id| repo.get_project(id).ok().flatten())
        .ok_or_else(|| DomainStateError::not_found("Project not found."))?;
    let snapshot = state.accounts.snapshot();
    let target = row
        .pointer("/runtimeSettings/accountSwitch/toAccountId")
        .and_then(Value::as_str);
    endpoint::select(
        state,
        repo,
        registry,
        &snapshot,
        &project,
        row,
        target,
        continuation::SwitchSource::Automatic,
    )?;
    endpoint::publish(state, repo, row)
}

/// Ghostex can't get the chat going itself: the card, the red dot, the bell row and the push.
fn ask(state: &AppState, repo: &DomainRepository<'_>, row: &Value) -> Result<(), DomainStateError> {
    let mut runtime = runtime_of(row);
    let Some(note) = runtime.get_mut(RUNTIME_KEY).filter(|note| note.is_object()) else {
        return Ok(());
    };
    note["stoppedAt"] = json!(Utc::now().to_rfc3339());
    note["switchFailed"] = json!(row["runtimeSettings"]["accountSwitch"]["phase"] == "failed");
    if let Some(fields) = note.as_object_mut() {
        fields.remove("askFirst");
        fields.remove("redoSwitch");
    }
    let stopped = note.clone();
    endpoint::update_session_members(repo, row, &runtime, &[RUNTIME_KEY])?;
    remember_card(key(row), Some(&stopped));
    super::limit_wait::announce_blocked_chat(
        state,
        repo,
        row,
        blocked_reason(&stopped),
        crate::push::BlockedWhy::Usage,
    );
    endpoint::publish(state, repo, row)?;
    refresh_card(state, row);
    Ok(())
}

fn refresh_card(state: &AppState, row: &Value) {
    let (project, session) = key(row);
    crate::session_chat_options::SessionChatOptionDetector::new(state)
        .publish_screen_state(&project, &session);
}

/// Since when, and why, the chat needs the user: its red dot.
pub(crate) fn blocked_state(session: &Value) -> Option<(String, String)> {
    let note = note(session)?;
    let at = note["stoppedAt"].as_str()?;
    Some((at.to_string(), blocked_reason(note).to_string()))
}

fn blocked_reason(note: &Value) -> &'static str {
    if note["switchFailed"] == true {
        SWITCH_FAILED_REASON
    } else if note["account"] == LONG_TOKEN {
        LONG_TOKEN_REASON
    } else {
        BLOCKED_REASON
    }
}

/// The card on a chat that moved to another account and did not carry on.
pub(crate) fn card(project: &str, session: &str) -> Option<SessionChatTerminalNotice> {
    let note = CARDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&(project.to_string(), session.to_string()))
        .cloned()?;
    let moved = match (note["model"].as_str(), note["account"].as_str()) {
        (Some(model), _) => format!("It changed to {model}"),
        (None, Some(account)) => format!("It moved to {account}"),
        (None, None) => "It moved to another account".to_string(),
    };
    let why = if note["why"] == SESSION_CHAT_NOTICE_USAGE_LIMIT {
        " after a usage limit"
    } else {
        ""
    };
    let agent = note["agent"].as_str().unwrap_or("the agent");
    let action = |id: &str, label: &str| SessionChatTerminalNoticeAction {
        id: id.to_string(),
        label: label.to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    };
    let mut notice = SessionChatTerminalNotice::new(
        NOTICE_KIND,
        SessionChatTerminalNoticeSeverity::Error,
        SessionChatTerminalNoticeSource::Watchdog,
        "This chat didn't continue",
    )
    .with_detail(format!(
        "{moved}{why}, but {agent} hasn't answered. Press Continue to pick up where it stopped."
    ))
    .with_actions(vec![
        action(ACTION_CONTINUE, "Continue"),
        action(ACTION_DISMISS, "Dismiss"),
    ])
    .with_input_blocking(false);
    notice.owns_dismiss = true;
    notice.detected_at = note["stoppedAt"].as_str()?.to_string();
    Some(notice)
}

/// The card's Continue (`carry_on`) and Dismiss. A second press finds no stopped note and does
/// nothing, so one Continue never sends twice.
#[crate::one_copy]
pub(crate) async fn answer(
    state: &AppState,
    params: &Map<String, Value>,
    carry_on: bool,
) -> Result<(), DomainStateError> {
    let text = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| DomainStateError::bad_request("Missing session."))
    };
    let (project, session) = (text("projectId")?, text("sessionId")?);
    let state = state.clone();
    // The continuation it starts runs on this runtime.
    tokio::task::spawn_blocking(move || -> Result<(), DomainStateError> {
        let _gate = state.accounts.mutation_gate();
        let db =
            crate::storage::open_gxserver_database(&state.paths).map_err(super::store::error)?;
        let repo = DomainRepository::new(&db, &state.metadata.server_id);
        let row = repo
            .get_session(&project, &session)?
            .ok_or_else(|| DomainStateError::not_found("This chat no longer exists."))?;
        if blocked_state(&row).is_none() {
            return Ok(());
        }
        let mut runtime = runtime_of(&row);
        if !carry_on {
            forget(&mut runtime, &row);
            endpoint::update_session_members(&repo, &row, &runtime, &[RUNTIME_KEY])?;
            endpoint::publish(&state, &repo, &row)?;
            refresh_card(&state, &row);
            return Ok(());
        }
        if row["lifecycleState"] != "running" {
            endpoint::cycle(&state, &repo, &row, "/api/wakeSession")?;
        }
        let row = repo.get_session(&project, &session)?.unwrap_or(row);
        let mut runtime = runtime_of(&row);
        owe(&mut runtime, &row, None, None);
        let row = endpoint::update_session_members(&repo, &row, &runtime, &[RUNTIME_KEY])?;
        continuation::send_again(&state, &repo, &row)?;
        refresh_card(&state, &row);
        Ok(())
    })
    .await
    .map_err(|_| DomainStateError::bad_request("Could not continue this chat."))?
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUIET: Seen = Seen {
        answered: false,
        busy: false,
        at_limit: false,
        sending: false,
    };

    fn at(minutes: i64, seconds: i64) -> Value {
        json!((Utc::now() - Duration::minutes(minutes) - Duration::seconds(seconds)).to_rfc3339())
    }

    fn next(note: Value, runtime: Value, seen: Seen) -> Next {
        decide(
            &json!({ "runtimeSettings": runtime }),
            &note,
            &seen,
            Utc::now(),
        )
    }

    #[test]
    fn it_sends_once_more_and_then_asks() {
        let sent = |sends: u64, seconds: i64| json!({ "since": at(5, 0), "sentAt": at(0, seconds), "sends": sends });
        let run = |note: Value| next(note, json!({}), QUIET);
        assert_eq!(run(json!({ "since": at(0, 5), "sends": 0 })), Next::Send);
        assert_eq!(run(sent(1, 20)), Next::Wait);
        assert_eq!(run(sent(1, 90)), Next::Send);
        assert_eq!(run(sent(2, 20)), Next::Wait);
        assert_eq!(run(sent(2, 90)), Next::Ask);
        // Nothing goes to a chat hours later (it slept, or the computer did).
        assert_eq!(run(json!({ "since": at(45, 0), "sends": 0 })), Next::Ask);
        let redo = |note: Value| {
            run(
                json!({ "redoSwitch": true, "since": note["since"], "resumedAt": note["resumedAt"] }),
            )
        };
        assert_eq!(redo(json!({ "since": at(45, 0) })), Next::Ask);
        // Unless the user wants chats resumed after the computer was off.
        let resumed = json!({ "since": at(600, 0), "resumedAt": at(0, 5) });
        assert_eq!(redo(resumed.clone()), Next::Switch);
        assert_eq!(run(resumed), Next::Send);
    }

    #[test]
    fn a_chat_that_answers_works_or_was_stopped_gets_nothing() {
        let note = || json!({ "since": at(5, 0), "sentAt": at(2, 0), "sends": 1 });
        let seen = |change: fn(&mut Seen)| {
            let mut seen = Seen { ..QUIET };
            change(&mut seen);
            seen
        };
        for (seen, expected) in [
            (seen(|seen| seen.answered = true), Next::Clear),
            (seen(|seen| seen.busy = true), Next::Wait),
            (seen(|seen| seen.at_limit = true), Next::Wait),
            (seen(|seen| seen.sending = true), Next::Wait),
        ] {
            assert_eq!(next(note(), json!({}), seen), expected);
        }
        let stopped = json!({ "accountRecoverySuppressed": true });
        assert_eq!(next(note(), stopped, QUIET), Next::Clear);
        // Every account is full: the wait for one owns the chat, with its own card.
        let waiting = json!({ "accountRecovery": { "status": "waiting" } });
        assert_eq!(next(note(), waiting, QUIET), Next::Clear);
    }

    #[test]
    fn a_restart_follows_the_resume_setting() {
        for (phase, carries_on, expected) in [
            ("resuming", true, Next::Switch),
            ("resuming", false, Next::Ask),
            ("continuing", true, Next::Send),
            ("continuing", false, Next::Ask),
        ] {
            let session = json!({ "projectId": "p", "sessionId": "s", "runtimeSettings": {
                "accountSwitch": { "phase": phase }, "accountSwitchAttempt": "a",
                "accountRecovery": { "status": "retrying", "trigger": "accountSwitch" },
                RUNTIME_KEY: { "since": at(0, 20), "sends": 0 },
            } });
            let runtime = restore(&session, carries_on).unwrap();
            let note = runtime[RUNTIME_KEY].clone();
            let got = next(note, Value::Object(runtime), QUIET);
            assert_eq!(got, expected, "{phase} {carries_on}");
        }
    }
}
