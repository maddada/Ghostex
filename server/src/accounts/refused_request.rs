//! What automatic recovery does when the service refused the request itself
//! (server/src/session_chat_notice/refused_request.rs): a full chat, and a request it calls invalid.
//!
//! CDXC:AgentProviders 2026-12-30 DECISION:
//! GitHub #3474, from the user's picks on its page. A full chat (Q3960, "Compact once, then go on"): "Ghostex compacts the chat and tells it to continue. If that fails, it stops and says so." Never a Continue into a chat that is still full. A request refused again and again (Q3961, "After 3 refusals of the same request"): "Three tries over about 35 minutes, then it stops and says why. Busy services, lost connections and usage limits keep today's retries." The second narrows the 2026-09-05 decision in recovery.rs (retries until it works or Stop) for refused requests only.
//! WHY: both follow the Retry after temporary errors switch, and both end in `needsAttention` with `stoppedFor`, which the failed row, the card and the coordinator's report read their words from.

use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use super::recovery::{self, Plan};
use crate::{
    domain::{DomainRepository, DomainStateError},
    server::AppState,
    session_chat_notice::{
        classify_refused_request, refusal_words, RefusedRequest, SessionChatTerminalNotice,
        SessionChatTerminalNoticeAction, CHAT_FULL_TITLE, SESSION_CHAT_NOTICE_AGENT_ERROR,
    },
    session_chat_options::SessionChatOptionDetector,
    storage::open_gxserver_database,
};

/// Tries at one refused request before recovery stops.
const REFUSED_TRIES: u64 = 3;
/// A chat that is full again this soon after a compaction is not compacted again.
const COMPACT_AGAIN_AFTER_MINUTES: i64 = 10;
/// How long a compaction that has ended may take to show in the agent's history file.
const COMPACTION_RECORD_LOOKS: u32 = 10;

/// `accountRecovery` members: this recovery compacts a full chat, when it last did, what recovery
/// stopped for, and the refused request's words with how many tries it refused.
const FULL_CHAT: &str = "fullChat";
const COMPACTED_AT: &str = "fullChatCompactedAt";
pub(crate) const STOPPED_FOR: &str = "stoppedFor";
const REFUSED_WORDS: &str = "refusedWords";
const REFUSALS: &str = "refusals";
/// When this episode began, which limits how long its coordinator hears nothing.
const REFUSED_SINCE: &str = "refusedSince";
/// `STOPPED_FOR` values.
const STOPPED_FULL: &str = "fullChat";
const STOPPED_REFUSED: &str = "refusedRequest";

const COULD_NOT_COMPACT: &str = "This chat is full and could not be compacted.";

/// A compaction may take 20 minutes, and three tries about 35. Past these something holds recovery
/// back (words left in the agent's box, say), and its coordinator has to know.
const COMPACTING_QUIET_MINUTES: i64 = 25;
const REFUSED_QUIET_MINUTES: i64 = 60;

fn quiet_for(recovery: &Value, minutes: i64) -> bool {
    recovery::time(recovery.get(REFUSED_SINCE))
        .is_none_or(|since| Utc::now() - since < chrono::Duration::minutes(minutes))
}

fn compacts(recovery: &Value) -> bool {
    recovery[FULL_CHAT] == true
}

/// Whether recovery is about to compact this full chat, or is doing it, so its thread still counts
/// as working.
pub(crate) fn compaction_pending(session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    let recovery = &runtime["accountRecovery"];
    runtime["accountRecoverySuppressed"] != true
        && compacts(recovery)
        && matches!(recovery["status"].as_str(), Some("waiting" | "retrying"))
        && quiet_for(recovery, COMPACTING_QUIET_MINUTES)
}

/// Whether recovery still works on a refused request, so its coordinator hears nothing yet.
pub(crate) fn recovery_pending(session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    let recovery = &runtime["accountRecovery"];
    compaction_pending(session)
        || (runtime["accountRecoverySuppressed"] != true
            && recovery[REFUSED_WORDS].is_string()
            && matches!(recovery["status"].as_str(), Some("waiting" | "retrying"))
            && quiet_for(recovery, REFUSED_QUIET_MINUTES))
}

/// BLOCKING (the history file, or one request to a Native chat's host). The refused request the
/// session's last turn ended on.
fn open_refusal(session: &Value) -> Option<RefusedRequest> {
    let (project, id) = (
        session["projectId"].as_str()?,
        session["sessionId"].as_str()?,
    );
    if let Some(state) = crate::acp::channel::channel_state(project, id) {
        let error = &state["lastError"];
        return classify_refused_request(error["code"].as_str(), error["message"].as_str()?);
    }
    if crate::session_chat_follower::session_chat_agent_for_session(session).as_deref()
        != Some("claude")
    {
        return None;
    }
    super::api_errors::claude_open_failure(session)?.refused()
}

/// BLOCKING, as `open_refusal`. Whether the session's last turn ended on a refused request that
/// recovery takes care of but has not planned yet.
pub(crate) fn recovery_will_handle(repository: &DomainRepository<'_>, session: &Value) -> bool {
    session["runtimeSettings"]["accountRecovery"]["status"] != "needsAttention"
        && recovery::recovery_retries(repository, session, false)
        && open_refusal(session).is_some()
}

/// BLOCKING, as `open_refusal`. Why the session is stuck, for its coordinator: recovery stopped on
/// a refused request, or the chat is full and nothing compacts it.
pub(crate) fn stuck_reason(session: &Value) -> Option<String> {
    let recovery = &session["runtimeSettings"]["accountRecovery"];
    // The stop stays stored until the next message. `ghostex compact-command` since then ended it.
    let stopped_for = recovery[STOPPED_FOR]
        .as_str()
        .filter(|_| recovery["status"] == "needsAttention")
        .filter(|_| {
            recovery::time(recovery.get("updatedAt"))
                .and_then(|at| crate::session_chat_notice_progress::compacted_since(session, at))
                != Some(true)
        });
    match stopped_for {
        Some(STOPPED_FULL) => {
            return Some("its chat is full and could not be compacted".to_string())
        }
        Some(STOPPED_REFUSED) => {
            let error = recovery["errorText"]
                .as_str()
                .map(|text| text.trim().chars().take(400).collect::<String>())
                .filter(|text| !text.is_empty())
                .map(|text| format!(": {text}"))
                .unwrap_or_default();
            return Some(format!(
                "the same request was refused after {REFUSED_TRIES} more tries, so Ghostex stopped retrying it{error}"
            ));
        }
        _ => {}
    }
    open_refusal(session)
        .filter(|refused| refused.chat_full())
        .map(|_| "its chat is full".to_string())
}

/// The failed row's words for the episode `recovery` ends, when it has a reason of its own.
pub(crate) fn failed_body(recovery: &Value) -> Option<&'static str> {
    match recovery[STOPPED_FOR].as_str()? {
        STOPPED_FULL if recovery["status"] == "needsAttention" => {
            Some("This chat is full and could not be compacted. Its task is not done.")
        }
        STOPPED_FULL => Some("This chat is full. Compact it to go on."),
        STOPPED_REFUSED => {
            Some("The same request was refused again and again, so Ghostex stopped retrying it.")
        }
        _ => None,
    }
}

/// Marks an episode recovery won't retry with why, for the words of its failed row.
pub(super) fn note_reason(recovery: &mut Value, notice: &SessionChatTerminalNotice) {
    if notice.chat_full() {
        recovery[STOPPED_FOR] = json!(STOPPED_FULL);
    }
}

fn stopped(
    recovery: &Value,
    notice: &SessionChatTerminalNotice,
    stopped_for: &str,
    reason: &str,
    now: DateTime<Utc>,
) -> Value {
    json!({
        "status": "needsAttention",
        "trigger": SESSION_CHAT_NOTICE_AGENT_ERROR,
        "reason": reason,
        STOPPED_FOR: stopped_for,
        "attempt": recovery["attempt"].as_u64().unwrap_or(0),
        "nextAttemptAt": Value::Null,
        "lastAttemptAt": recovery["lastAttemptAt"],
        "updatedAt": now.to_rfc3339(),
        "errorText": notice.details.as_deref().or(notice.detail.as_deref()),
    })
}

/// What the pass does about a full chat.
pub(super) enum FullChat {
    /// Compact it and go on, from this recovery state.
    Compact(Value),
    /// The composer was not ready for the compaction yet; the stored state says when to look again.
    Wait,
    /// Give up, with this state.
    Stop(Value),
}

/// `answered_at`: when the agent last wrote something of its own.
pub(super) fn plan_full_chat(
    session: &Value,
    recovery: &Value,
    notice: &SessionChatTerminalNotice,
    answered_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> FullChat {
    let compacted_at = recovery::time(recovery.get(COMPACTED_AT));
    let compacted_for_nothing = compacted_at.is_some_and(|at| {
        answered_at.is_none_or(|answered| answered <= at)
            || now - at < chrono::Duration::minutes(COMPACT_AGAIN_AFTER_MINUTES)
    });
    if notice.refused == Some(RefusedRequest::ChatFullAfterCompacting)
        || compacted_for_nothing
        || crate::carry_on_compaction::compact_command(session).is_none()
    {
        return FullChat::Stop(stopped(
            recovery,
            notice,
            STOPPED_FULL,
            COULD_NOT_COMPACT,
            now,
        ));
    }
    if compacts(recovery)
        && recovery["status"] == "waiting"
        && recovery::time(recovery.get("nextAttemptAt")).is_some_and(|at| at > now)
    {
        return FullChat::Wait;
    }
    let since = recovery::time(recovery.get(REFUSED_SINCE))
        .filter(|_| compacts(recovery))
        .unwrap_or(now);
    FullChat::Compact(json!({
        REFUSED_SINCE: since.to_rfc3339(),
        "status": "waiting",
        "trigger": SESSION_CHAT_NOTICE_AGENT_ERROR,
        "reason": "This chat is full. Ghostex compacts it, then it goes on with the task.",
        FULL_CHAT: true,
        "attempt": recovery["attempt"].as_u64().unwrap_or(0),
        "nextAttemptAt": now.to_rfc3339(),
        "lastAttemptAt": recovery["lastAttemptAt"],
        "updatedAt": now.to_rfc3339(),
        "errorText": notice.details,
    }))
}

/// Puts what must outlast a rebuilt wait onto it: when the chat was compacted, and how often this
/// request was refused.
pub(super) fn carry_over(previous: &Value, next: &mut Value, notice: &SessionChatTerminalNotice) {
    if let Some(at) = previous.get(COMPACTED_AT) {
        next[COMPACTED_AT] = at.clone();
    }
    if notice.refused == Some(RefusedRequest::Invalid) {
        next[REFUSED_WORDS] = json!(notice_words(notice));
        next[REFUSALS] = json!(refusals(previous, notice));
        let since = recovery::time(previous.get(REFUSED_SINCE))
            .filter(|_| previous[REFUSED_WORDS] == next[REFUSED_WORDS])
            .unwrap_or_else(Utc::now);
        next[REFUSED_SINCE] = json!(since.to_rfc3339());
    }
}

fn notice_words(notice: &SessionChatTerminalNotice) -> String {
    refusal_words(
        notice
            .details
            .as_deref()
            .or(notice.detail.as_deref())
            .unwrap_or_default(),
    )
}

/// How many tries this same request has already refused.
fn refusals(recovery: &Value, notice: &SessionChatTerminalNotice) -> u64 {
    if recovery[REFUSED_WORDS].as_str() != Some(notice_words(notice).as_str()) {
        return 0;
    }
    let counted = recovery[REFUSALS].as_u64().unwrap_or(0);
    // `resumed`: the last try was sent, and here is the same refusal again.
    counted + u64::from(recovery["status"] == "resumed")
}

/// The state recovery stops in once the same request was refused often enough. `answered_at`: when
/// the agent last wrote something of its own, which makes the refusal a new one.
pub(super) fn give_up_on_refusal(
    recovery: &mut Value,
    notice: &SessionChatTerminalNotice,
    answered_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<Value> {
    if notice.refused != Some(RefusedRequest::Invalid) {
        return None;
    }
    let answered_since = recovery::time(recovery.get("lastAttemptAt"))
        .zip(answered_at)
        .is_some_and(|(tried, answered)| answered > tried);
    if answered_since {
        if let Some(fields) = recovery.as_object_mut() {
            fields.remove(REFUSED_WORDS);
            fields.remove(REFUSALS);
        }
        return None;
    }
    (refusals(recovery, notice) >= REFUSED_TRIES).then(|| {
        stopped(
            recovery,
            notice,
            STOPPED_REFUSED,
            "The same request was refused 3 times in a row. Ghostex stopped retrying it.",
            now,
        )
    })
}

/// How the compaction of a full chat ended.
pub(super) enum Compacted {
    Yes,
    /// The recovery is no longer this one's (Stop, a message, another pass).
    NotOurs,
    /// Nothing was sent, or the chat is as full as before.
    Failed(DomainStateError),
}

/// Compacts the full chat `plan` continues and waits for the end of it.
pub(super) async fn compact(
    state: &Arc<AppState>,
    detector: &SessionChatOptionDetector,
    plan: &Plan,
) -> Compacted {
    let Some(session) = stored(state, plan) else {
        return Compacted::NotOurs;
    };
    let Some(command) = crate::carry_on_compaction::compact_command(&session) else {
        return Compacted::Failed(could_not_compact());
    };
    let asked_at = Utc::now();
    let sent = crate::chat_compactions::with_cause(
        Some(crate::chat_compactions::FULL_CHAT),
        recovery::send_by_itself(state, plan, command),
    )
    .await;
    if let Err(error) = sent {
        return Compacted::Failed(error);
    }
    if !note_compacted(state, plan, asked_at) {
        return Compacted::NotOurs;
    }
    let mut looks = 0;
    loop {
        if !recovery::wait_for_compaction(state, detector, plan).await {
            return Compacted::NotOurs;
        }
        let Some(session) = stored(state, plan) else {
            return Compacted::NotOurs;
        };
        let compacting =
            crate::session_chat_compacting::session_chat_compacting_detected_at(&session).is_some();
        let recorded = tokio::task::spawn_blocking(move || {
            crate::session_chat_notice_progress::compacted_since(&session, asked_at)
        })
        .await
        .unwrap_or(None);
        match recorded {
            // Without a history file to read, the next refusal says whether it helped.
            Some(true) | None => return Compacted::Yes,
            Some(false) if compacting => {}
            Some(false) => looks += 1,
        }
        if looks >= COMPACTION_RECORD_LOOKS || Utc::now() - asked_at > chrono::Duration::minutes(20)
        {
            return Compacted::Failed(could_not_compact());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

fn could_not_compact() -> DomainStateError {
    DomainStateError {
        code: "chatFull",
        message: COULD_NOT_COMPACT.to_string(),
    }
}

/// The session as stored, while the recovery is still `plan`'s.
fn stored(state: &AppState, plan: &Plan) -> Option<Value> {
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let (project, id) = plan.session_key();
    repository
        .get_session(project, id)
        .ok()
        .flatten()
        .filter(|session| plan.owns(session))
}

/// Remembers, before anything follows the compaction, that this chat had its one.
fn note_compacted(state: &AppState, plan: &Plan, at: DateTime<Utc>) -> bool {
    let _gate = state.accounts.mutation_gate();
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let (project, id) = plan.session_key();
    let Ok(Some(session)) = repository.get_session(project, id) else {
        return false;
    };
    if !plan.owns(&session) {
        return false;
    }
    let mut recovery = session["runtimeSettings"]["accountRecovery"].clone();
    recovery[COMPACTED_AT] = json!(at.to_rfc3339());
    recovery["reason"] = json!("Compacting the full chat. It goes on with the task right after.");
    recovery::save(state, &repository, &session, recovery).is_ok()
}

/// What a stored recovery does about a full chat before it continues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Before {
    Nothing,
    Compact,
    /// The compaction went through and only the continuation is missing.
    AlreadyCompacted,
}

pub(super) fn before_continuing(recovery: &Value) -> Before {
    match (compacts(recovery), recovery[COMPACTED_AT].is_string()) {
        (false, _) => Before::Nothing,
        (true, false) => Before::Compact,
        (true, true) => Before::AlreadyCompacted,
    }
}

/// Whether the chat was compacted and the message that goes on was turned away, by a screen that
/// was not ready say, so it still has to be sent. The compaction cleared the notice, so nothing
/// else tells the pass. `answered_at`: when the agent last wrote something of its own.
pub(super) fn still_has_to_go_on(
    recovery: &Value,
    answered_at: impl FnOnce() -> Option<DateTime<Utc>>,
) -> bool {
    recovery["status"] == "waiting"
        && before_continuing(recovery) == Before::AlreadyCompacted
        && recovery::time(recovery.get(COMPACTED_AT))
            .is_some_and(|at| answered_at().is_none_or(|answered| answered <= at))
}

/// What a finished delivery leaves on the recovery: a compaction that failed is final.
pub(super) fn settle(recovery: &mut Value, compaction_failed: bool) {
    if compaction_failed && recovery["status"] == "needsAttention" {
        recovery[STOPPED_FOR] = json!(STOPPED_FULL);
    }
    if recovery["status"] != "waiting" {
        if let Some(fields) = recovery.as_object_mut() {
            fields.remove(FULL_CHAT);
        }
    }
}

/// The card's words and button, from what recovery does about the refusal. One already read as
/// refused only; every other notice is left alone.
pub(crate) fn enrich_notice(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    notice: &mut SessionChatTerminalNotice,
) {
    if notice.refused.is_none() {
        return;
    }
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    let stopped_for = session["runtimeSettings"]["accountRecovery"][STOPPED_FOR].as_str();
    let gave_up = session["runtimeSettings"]["accountRecovery"]["status"] == "needsAttention";
    if !notice.chat_full() {
        if gave_up && stopped_for == Some(STOPPED_REFUSED) {
            notice.detail = Some(
                "The same request was refused 3 times in a row, so Ghostex stopped retrying it. Change your message, or start a new chat."
                    .to_string(),
            );
        }
        return;
    }
    let can_compact = crate::carry_on_compaction::compact_command(&session).is_some();
    if gave_up && stopped_for == Some(STOPPED_FULL) {
        notice.title = format!("{CHAT_FULL_TITLE} and could not be compacted");
        notice.detail =
            Some("Ghostex stopped trying. Start a new chat to go on with the task.".to_string());
        if can_compact {
            notice.actions.insert(
                0,
                SessionChatTerminalNoticeAction::compact_full_chat("Try compacting again"),
            );
        }
    } else if can_compact
        && !gave_up
        && notice.refused == Some(RefusedRequest::ChatFull)
        && recovery::recovery_retries(repository, &session, false)
    {
        notice.detail = Some("Ghostex compacts it now, then it goes on with the task.".to_string());
    } else if can_compact {
        notice.actions.insert(
            0,
            SessionChatTerminalNoticeAction::compact_full_chat("Compact and continue"),
        );
    }
}

/// The card's button: compact the full chat and go on, whatever recovery decided or the Retry
/// after temporary errors switch says, because the user asked.
pub(crate) async fn compact_now(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, "restartAgent")?;
    let app = state.clone();
    let (project, id) = (target.project_id.clone(), target.session_id.clone());
    let claimed = tokio::task::spawn_blocking(move || {
        let _gate = app.accounts.mutation_gate();
        let db = open_gxserver_database(&app.paths).map_err(super::store::error)?;
        let repository = DomainRepository::new(&db, &app.metadata.server_id);
        let session = repository
            .get_session(&project, &id)?
            .ok_or_else(|| DomainStateError::bad_request("This session no longer exists."))?;
        let still_full =
            crate::session_chat_options::cached_session_chat_terminal_notice(&app, &project, &id)
                .is_some_and(|notice| notice.chat_full());
        if !still_full {
            return Err(DomainStateError {
                code: "invalidState",
                message: "This chat is no longer full, so nothing was compacted.".to_string(),
            });
        }
        // A second press would type a second /compact.
        if session["runtimeSettings"]["accountRecovery"]["status"] == "retrying"
            && compaction_pending(&session)
        {
            return Err(DomainStateError {
                code: "invalidState",
                message: "This chat is already being compacted.".to_string(),
            });
        }
        let plan = recovery::claim_by_hand(&repository, &db, &session, |previous| {
            json!({
                REFUSED_SINCE: Utc::now().to_rfc3339(),
                "trigger": SESSION_CHAT_NOTICE_AGENT_ERROR,
                "reason": "Compacting the full chat. It goes on with the task right after.",
                FULL_CHAT: true,
                "errorText": previous["errorText"],
            })
        })?;
        if let Some(row) = repository.get_session(&project, &id)? {
            super::endpoint::publish(&app, &repository, &row)?;
        }
        Ok::<_, DomainStateError>(plan)
    })
    .await
    .map_err(|error| DomainStateError::bad_request(error.to_string()))??;
    let state = Arc::new(state.clone());
    tokio::spawn(async move { recovery::deliver(state, claimed).await });
    Ok(())
}

#[cfg(test)]
#[path = "refused_request_tests.rs"]
mod tests;
