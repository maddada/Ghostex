//! A chat that Ghostex put to sleep by itself while its recovery waits: once the wait is over, the
//! recovery pass wakes it and sends its Continue, as it would have in the running chat.
//!
//! CDXC:AgentProviders 2026-12-24 WHY:
//! Native idle release stops a chat after 1 idle minute (Codex) or 10 (the others), Auto Sleep a Terminal-based one, and a chat waiting for its limit to reset is idle. The pass left sleeping chats alone, so such a chat never moved to an account with room and never went on after its reset, while its card said it would. The agent still stops, since a wait can last days; only the wait stays. A chat the user put to sleep stays asleep (GitHub #750).
//! SEE-ALSO: server/src/session_native_release.rs, server/src/session_auto_sleep.rs, server/src/zmx/endpoint.rs (`note_sleep`).

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use super::{endpoint, launch, model::*, recovery};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

/// `accountRecovery` member of a wait its chat sleeps through: [`ASLEEP`], then [`TRIED`].
const KEY: &str = "sleptWhileWaiting";
const ASLEEP: &str = "asleep";
/// The chat was woken for its Continue, which it could not take yet: tried again at `nextAttemptAt`.
const TRIED: &str = "tried";
/// `accountRecovery` member: the wake moved the chat to another account, so its Continue says so.
const MOVED: &str = "movedOnWake";

/// The chat's agent was stopped: by Ghostex itself (`automatic`), a recovery that waits goes on
/// waiting; by the user, it no longer wakes the chat.
pub(crate) fn note_sleep(repository: &DomainRepository<'_>, session: &Value, automatic: bool) {
    if automatic {
        super::long_token::night_cover::note_sleep(repository.db, session);
    }
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let Some(recovery) = runtime
        .get_mut("accountRecovery")
        .filter(|recovery| recovery["status"] == "waiting")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    if automatic {
        recovery.insert(KEY.into(), json!(ASLEEP));
    } else if recovery.remove(KEY).is_none() {
        return;
    }
    let _ = endpoint::update_session_members(repository, session, &runtime, &["accountRecovery"]);
}

/// Makes `recovery` wait as through a sleep: its agent was started again and its screen shows no
/// sign of the limit (next_model.rs).
pub(super) fn wait_unseen(recovery: &mut Value) {
    recovery[KEY] = json!(ASLEEP);
}

/// Whether the session's recovery waits through a sleep Ghostex started.
pub(super) fn waits(session: &Value) -> bool {
    let recovery = &session["runtimeSettings"]["accountRecovery"];
    recovery["status"] == "waiting" && recovery[KEY].is_string()
}

/// Whether the wake moved the chat to another account.
pub(super) fn moved(session: &Value) -> bool {
    session["runtimeSettings"]["accountRecovery"][MOVED] == true
}

/// Whether the wait of `session` is over: another account has room, its own does again, or the time
/// of its next try has come.
#[allow(clippy::too_many_arguments)]
fn is_over(
    state: &AppState,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    snapshot: &Snapshot,
    project: &Value,
    session: &Value,
    provider: Provider,
    now: DateTime<Utc>,
) -> Result<bool, DomainStateError> {
    let policy = launch::effective_policy(registry, provider, session);
    let runtime = &session["runtimeSettings"];
    if !policy.enabled || runtime["accountRecoverySuppressed"] == true {
        return Ok(false);
    }
    let waiting = &runtime["accountRecovery"];
    let due = recovery::time(waiting.get("nextAttemptAt")).is_none_or(|at| at <= now);
    if waiting[KEY] == TRIED {
        return Ok(due);
    }
    if waiting["trigger"] != crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT {
        return Ok(due
            && policy.retry_errors
            && (!super::api_errors::is_connection_trigger(waiting)
                || super::api_errors::api_reachable(session)));
    }
    if runtime[super::hub::launch::RUNTIME_KEY].is_string() {
        return Ok(due);
    }
    // What the wake itself moves the chat to (wake_account.rs).
    if super::wake_account::rebind_target(repo, project, session)?.is_some() {
        return Ok(true);
    }
    let current = super::session_identity::display_account_id(
        registry,
        provider,
        session,
        &state.paths.home_dir,
    );
    let Some(current) = current else {
        return Ok(due);
    };
    let model = super::reset_used::session_model(session).unwrap_or_default();
    let limited_at = crate::session_chat_notice_progress::usage_limit_error_at(
        session["projectId"].as_str().unwrap_or_default(),
        session["sessionId"].as_str().unwrap_or_default(),
    )
    .or_else(|| recovery::time(waiting.get("noticeDetectedAt")))
    .or_else(|| recovery::time(waiting.pointer("/accountWait/since")));
    let named_reset = recovery::time(waiting.get("noticeResetAt"))
        .map(|at| at + chrono::Duration::seconds(recovery::NOTICE_CLOCK_RESET_MARGIN_SECS));
    Ok(snapshot
        .accounts
        .iter()
        .find(|account| endpoint::account_id(account) == current)
        .is_some_and(|account| {
            recovery::has_room(account, model, limited_at, now)
                || recovery::limit_ran_out(account, model, limited_at, named_reset, now)
        }))
}

/// The pass's look at a chat that [`waits`]: asleep, or awake again with nothing on its screen that
/// says what it waits for. Once the wait is over, wakes it and plans its Continue.
pub(super) fn plan(
    state: &AppState,
    db: &rusqlite::Connection,
    repo: &DomainRepository<'_>,
    snapshot: &Snapshot,
    project: &Value,
    session: &Value,
    provider: Provider,
) -> Result<Option<recovery::Plan>, DomainStateError> {
    let now = Utc::now();
    let registry = super::store::read(db)?;
    if !is_over(
        state, repo, &registry, snapshot, project, session, provider, now,
    )? {
        super::next_model::look_again(state, repo, &registry, project, session, provider)?;
        return Ok(None);
    }
    let _gate = state.accounts.mutation_gate();
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return Ok(None);
    };
    let Some(session) = repo.get_session(pid, sid)?.filter(|row| {
        waits(row)
            && row["lifecycleState"] == session["lifecycleState"]
            && row["runtimeSettings"]["accountId"] == session["runtimeSettings"]["accountId"]
    }) else {
        return Ok(None);
    };
    let mut waiting = session["runtimeSettings"]["accountRecovery"].clone();
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(db, pid, sid);
    if queue.queue.iter().any(|prompt| prompt.state != "queued") {
        waiting["status"] = json!("needsAttention");
        waiting["reason"] = json!(recovery::QUEUED_MESSAGE_NEEDS_REVIEW);
        recovery::save(state, repo, &session, waiting)?;
        return Ok(None);
    }
    if super::recovery_conversation::withhold_continue(
        &mut waiting,
        project,
        &session,
        &crate::agents::read_agent_settings(db)?,
    ) {
        recovery::save(state, repo, &session, waiting)?;
        return Ok(None);
    }
    let attempt = waiting["attempt"].as_u64().unwrap_or(0) + 1;
    let awake = session["lifecycleState"] == "running";
    let woken = if !awake {
        endpoint::cycle(state, repo, &session, "/api/wakeSession")
    } else if waiting[KEY] == ASLEEP
        && super::wake_account::rebind_target(repo, project, &session)?.is_some()
    {
        // The user opened it meanwhile; the start is what moves it to the account with room.
        endpoint::cycle(state, repo, &session, "/api/sleepSession")
            .and_then(|()| endpoint::cycle(state, repo, &session, "/api/wakeSession"))
    } else {
        Ok(())
    };
    let before = session["runtimeSettings"]["accountId"].clone();
    let session = repo.get_session(pid, sid)?.unwrap_or(session);
    if session["runtimeSettings"]["accountId"] != before {
        waiting[MOVED] = json!(true);
    }
    waiting["attempt"] = json!(attempt);
    waiting["updatedAt"] = json!(now.to_rfc3339());
    waiting[KEY] = json!(TRIED);
    if let Err(error) = woken {
        recovery::log(
            state,
            crate::logging::LogLevel::Warn,
            "accountRecoveryWakeFailed",
            Some(error.message),
            json!({ "projectId": pid, "sessionId": sid, "attempt": attempt }),
        );
        waiting["reason"] = json!("This chat could not start again. Ghostex will try again soon.");
        waiting["nextAttemptAt"] = json!((now + recovery::backoff(attempt)).to_rfc3339());
        recovery::save(state, repo, &session, waiting)?;
        return Ok(None);
    }
    let claim = uuid::Uuid::new_v4().to_string();
    waiting["status"] = json!("retrying");
    waiting["claim"] = json!(claim);
    waiting["previousAttemptAt"] = waiting["lastAttemptAt"].clone();
    waiting["lastAttemptAt"] = json!(now.to_rfc3339());
    waiting["healthySince"] = Value::Null;
    recovery::save(state, repo, &session, waiting)?;
    let coordinator = session["runtimeSettings"]
        .as_object()
        .is_some_and(crate::agents::session_is_coordinator);
    Ok(Some(recovery::Plan::for_recovery(
        pid.into(),
        sid.into(),
        claim,
        queue.deliverable_head().map(|prompt| prompt.id.clone()),
        coordinator,
    )))
}
