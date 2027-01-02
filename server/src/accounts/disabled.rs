//! CDXC:AgentProviders 2026-10-08 DECISION:
//! User: "why does sending a session to a session using this account not switch the thread to the sharptabs.com@gmail.com account which has usage (even tho there's error about subscription ending)". A Claude login whose organization disabled subscription access ("Your organization has disabled Claude subscription access for Claude Code", API 403 `oauth_not_allowed_for_organization`) can never answer again, so it is a reason to switch, not to wait or retry. The account is marked disabled and set to Manual, so no automatic rule picks it until the user sets it back to Automatic, selects it for a session or reconnects it. A message sent to a session on it switches to the best account set to Automatic first (resuming the same conversation), then sends. With Continue automatically on, the recovery pass switches by itself and sends the usual continuation dot, which makes the agent answer the message that failed. The wait-at-limit choice does not apply: waiting never revives the account.
//! WHY: The screen notice alone cannot say which login failed, because the resumed CLI repaints the previous login's error. Only a transcript error recorded after the session moved to its current account (`accountSuppressedUsageNoticeAt`, the switch time) and not followed by a real reply condemns the current account; otherwise one dead account would mark every account the session is moved to.
//! SEE-ALSO: session_chat_notice/rules.rs (the notice), session_chat_notice/watchdog_store.rs (hidden after a switch), session_chat_notice_progress.rs (lifted when the new login is refused too), recovery.rs (plan_session), session_chat_queue_runtime/send.rs (switch before send).

use super::{continuation::SwitchSource, endpoint, launch, model::*, store};
use crate::{
    domain::{DomainRepository, DomainStateError},
    logging::{GxserverLogInput, LogLevel},
    server::AppState,
    session_chat_history_facts::{history_facts, Newest, Window},
    storage::open_gxserver_database,
};
use chrono::Utc;
use serde_json::{json, Value};
use std::time::Duration;

const DISABLED_REASON: &str = "Its organization disabled Claude subscription access.";
const UNPAID_REASON: &str =
    "Its Claude plan can't be used: a payment is past due or the plan ended.";

/// Why Claude refused the login, in the words the account row and the card show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The organization turned off Claude Code for subscriptions.
    Organization,
    /// The plan lapsed: a payment is past due, or the subscription ended or was cancelled.
    Plan,
}

impl Refusal {
    fn reason(self) -> &'static str {
        match self {
            Self::Organization => DISABLED_REASON,
            Self::Plan => UNPAID_REASON,
        }
    }

    /// The card shown on a session whose account is set to Manual (rigid): it stays on the
    /// account (`SavedAccount::keeps_its_sessions`).
    fn stays_put(self) -> &'static str {
        match self {
            Self::Organization => "This account's organization disabled Claude subscription access. It is set to Manual (rigid), so this chat stays on it. Switch this chat's account to continue.",
            Self::Plan => "This account's Claude plan can't be used (a payment is past due or the plan ended). It is set to Manual (rigid), so this chat stays on it. Renew the plan or switch this chat's account.",
        }
    }

    /// The card shown when no other account can take the session over.
    fn no_replacement(self) -> &'static str {
        match self {
            Self::Organization => "This account's organization disabled Claude subscription access, and no other account set to Automatic has usage left. Switch this session's account to continue.",
            Self::Plan => "This account's Claude plan can't be used (a payment is past due or the plan ended), and no other account set to Automatic has usage left. Renew the plan or add another account.",
        }
    }
}

fn record_text(record: &Value) -> String {
    record["message"]["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

/// Claude saying the login's plan can't be used ("Claude Code can't use your Claude subscription, usually because a payment is past due", a lapsed or cancelled plan).
pub(crate) fn plan_refusal_text(text: &str) -> bool {
    let lower = text.to_lowercase().replace('\u{2019}', "'");
    lower.contains("can't use your claude subscription")
        || lower.contains("payment is past due")
        || lower.contains("subscription has expired")
        || lower.contains("subscription has been cancel")
        || lower.contains("subscription has ended")
}

/// Why a Claude transcript record is the API refusing this login for good, if it is one.
pub(crate) fn transcript_refusal(record: &Value) -> Option<Refusal> {
    if record["isApiErrorMessage"] != true {
        return None;
    }
    let text = record_text(record);
    if plan_refusal_text(&text) {
        return Some(Refusal::Plan);
    }
    (record["apiErrorCode"] == "oauth_not_allowed_for_organization"
        || record["error"] == "oauth_org_not_allowed"
        || text.contains("disabled Claude subscription access"))
    .then_some(Refusal::Organization)
}

/// Whether a Claude transcript record is the API refusing this login for good.
pub(crate) fn transcript_record_disabled(record: &Value) -> bool {
    transcript_refusal(record).is_some()
}

/// CDXC:AgentProviders 2026-10-11 WHY:
/// A CLI started by hand in the session's terminal (a bare `claude` typed after the account's launcher exited) runs on the computer's default login, not the session's account, and writes its transcript under that login's home. On 2026-10-11 a test agent did this, the default login was a disabled one, and its refusal marked the session's working account disabled, which refused every send to every session on that account. The transcript's home names the login that really answered, so a refusal from another login says nothing about the account.
pub(super) fn written_by_other_login(
    state: &AppState,
    registry: &Registry,
    session: &Value,
    account: &str,
) -> bool {
    let Some(saved) = registry.accounts.iter().find(|a| a.id == account) else {
        return false;
    };
    super::session_identity::transcript_login_identity(
        Provider::Claude,
        session,
        &state.paths.home_dir,
    )
    .is_some_and(|identity| !saved.identity.is_empty() && identity != saved.identity)
}

/// The newest refusal (time and why) and the newest real reply in a Claude transcript tail.
#[derive(Clone, Copy, Default)]
struct RefusalScan {
    refused: Option<(i64, Refusal)>,
    replied_at: Option<i64>,
}

/// The same two as the history file's rows give them (session_chat_history_facts.rs).
#[derive(Clone, Default)]
pub(crate) struct RefusalFacts {
    refused: Newest<(i64, Refusal)>,
    replied_at: Newest<i64>,
}

impl RefusalFacts {
    pub(crate) fn row(&mut self, at: u64, record: &Value) {
        let Some(timestamp) = crate::session_chat::parse_timestamp(record.get("timestamp")) else {
            return;
        };
        if let Some(refusal) = transcript_refusal(record) {
            self.refused.set(at, (timestamp, refusal));
        } else if record["type"] == "assistant"
            && record["isApiErrorMessage"] != true
            && record["message"]["model"]
                .as_str()
                .is_some_and(|model| model != "<synthetic>")
        {
            self.replied_at.set(at, timestamp);
        }
    }

    fn scan(&self, window: Window) -> RefusalScan {
        RefusalScan {
            refused: self.refused.get(window).copied(),
            replied_at: self.replied_at.get(window).copied(),
        }
    }
}

/// BLOCKING (`history_facts`): every recovery pass asks this of each running Claude session.
fn session_refusals(session: &Value) -> Option<RefusalScan> {
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(Some("claude"))?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        session
            .pointer("/runtimeSettings/agentSessionId")
            .and_then(Value::as_str),
        session
            .pointer("/runtimeSettings/agentSessionPath")
            .and_then(Value::as_str),
    )?;
    history_facts(&path, |facts, window| facts.refusals.scan(window))
}

/// The refusal in `scan` that still stands: recorded after the session moved to the account (`since`) and after the account last signed in (`signed_in_at`), with no real reply after it.
///
/// CDXC:AgentProviders 2026-12-19 WHY:
/// GitHub #1881: a plan was renewed and its account reconnected, but the chat's old refusal marked the account disabled again on the next send, and the blocked send meant no reply could ever replace that refusal. Only a sign-in counts here, not a good usage reading as in login_expired.rs: usage still reads fine on an account Claude refuses.
fn standing_refusal(scan: RefusalScan, since: i64, signed_in_at: Option<i64>) -> Option<Refusal> {
    let (refused, refusal) = scan.refused?;
    (refused > since
        && signed_in_at.is_none_or(|signed_in| refused > signed_in)
        && scan.replied_at.is_none_or(|replied| replied < refused))
    .then_some(refusal)
}

/// Why the session's current login was refused (`standing_refusal`), under this account's own login.
fn current_login_refused(
    state: &AppState,
    registry: &Registry,
    session: &Value,
    account: Option<&str>,
) -> Option<Refusal> {
    let scan = session_refusals(session)?;
    let since = session
        .pointer("/runtimeSettings/accountSuppressedUsageNoticeAt")
        .and_then(Value::as_str)
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp_millis())
        .unwrap_or(i64::MIN);
    let signed_in_at = account
        .and_then(|id| registry.accounts.iter().find(|a| a.id == id))
        .and_then(|a| a.signed_in_at.as_deref())
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp_millis());
    let refusal = standing_refusal(scan, since, signed_in_at)?;
    if account.is_some_and(|id| written_by_other_login(state, registry, session, id)) {
        return None;
    }
    Some(refusal)
}

/// CDXC:AgentProviders 2026-12-11 DECISION:
/// User: "it should've switched my account instead of trying to continue". A Claude account whose plan lapsed ("Claude Code can't use your Claude subscription, usually because a payment is past due") is unusable like a disabled organization: marked, moved off and never retried. It comes back on its own once it works again: a real reply on it after the mark clears the mark and sets it back to Automatic, as reconnecting or picking it already did.
fn clear_if_working(
    state: &AppState,
    db: &rusqlite::Connection,
    registry: &Registry,
    session: &Value,
) -> Result<(), DomainStateError> {
    if !registry.accounts.iter().any(|a| a.disabled.is_some()) {
        return Ok(());
    }
    let Some(id) = current_account(state, registry, session) else {
        return Ok(());
    };
    let (started, marked_at_raw, marked_at) = {
        let _gate = state.accounts.mutation_gate();
        let fresh = store::read(db)?;
        let Some(at_raw) = fresh
            .accounts
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.disabled.as_ref())
            .map(|d| d.at.clone())
        else {
            return Ok(());
        };
        let Some(at_ms) = chrono::DateTime::parse_from_rfc3339(&at_raw)
            .ok()
            .map(|t| t.timestamp_millis())
        else {
            return Ok(());
        };
        (super::epoch::current(&id), at_raw, at_ms)
    };
    let Some(scan) = session_refusals(session) else {
        return Ok(());
    };
    if !scan.replied_at.is_some_and(|replied| {
        replied > marked_at && scan.refused.is_none_or(|(refused, _)| replied > refused)
    }) || written_by_other_login(state, registry, session, &id)
    {
        return Ok(());
    }
    let _gate = state.accounts.mutation_gate();
    if !super::epoch::is_current(&id, started) {
        return Ok(());
    }
    let mut fresh = store::read(db)?;
    let Some(account) = fresh.accounts.iter_mut().find(|a| a.id == id) else {
        return Ok(());
    };
    if account.disabled.as_ref().map(|d| d.at.as_str()) != Some(marked_at_raw.as_str()) {
        return Ok(());
    }
    let Some(disabled) = account.disabled.take() else {
        return Ok(());
    };
    account.eligible = disabled.was_eligible.unwrap_or(true);
    let name = account.name.clone();
    store::write(db, &fresh)?;
    super::epoch::bump(&id);
    log(
        state,
        LogLevel::Info,
        "accountDisabledCleared",
        json!({ "accountId": id, "name": name }),
    );
    Ok(())
}

fn notice_shows_disabled(state: &AppState, project: &str, session: &str) -> bool {
    crate::session_chat_options::cached_session_chat_terminal_notice(state, project, session)
        .is_some_and(|notice| notice.account_disabled())
}

pub(super) fn switch_in_progress(session: &Value) -> bool {
    matches!(
        session
            .pointer("/runtimeSettings/accountSwitch/phase")
            .and_then(Value::as_str),
        Some("switching" | "resuming" | "continuing")
    )
}

pub(super) fn current_account(
    state: &AppState,
    registry: &Registry,
    session: &Value,
) -> Option<String> {
    super::session_identity::display_account_id(
        registry,
        Provider::Claude,
        session,
        &state.paths.home_dir,
    )
    .map(str::to_string)
}

/// Marks the account disabled and takes it out of automatic switching; false when it already was.
fn mark(
    state: &AppState,
    db: &rusqlite::Connection,
    registry: &mut Registry,
    id: &str,
    refusal: Refusal,
) -> Result<bool, DomainStateError> {
    let Some(account) = registry.accounts.iter_mut().find(|a| a.id == id) else {
        return Ok(false);
    };
    if account.disabled.is_some() {
        return Ok(false);
    }
    let was_eligible = account.eligible;
    account.eligible = false;
    account.disabled = Some(DisabledAccount {
        reason: refusal.reason().into(),
        at: Utc::now().to_rfc3339(),
        was_eligible: Some(was_eligible),
    });
    let name = account.name.clone();
    store::write(db, registry)?;
    super::epoch::bump(id);
    log(
        state,
        LogLevel::Warn,
        "accountDisabled",
        json!({ "accountId": id, "name": name, "reason": refusal.reason() }),
    );
    Ok(true)
}

fn log(state: &AppState, level: LogLevel, event: &str, details: Value) {
    let _ = state.logger.log(GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(details),
    });
}

/// The session's account `current` is set to Manual (rigid), so it is never replaced.
fn keeps_its_sessions(registry: &Registry, current: Option<&str>) -> bool {
    current
        .and_then(|id| registry.accounts.iter().find(|a| a.id == id))
        .is_some_and(SavedAccount::keeps_its_sessions)
}

/// The account a session on a disabled login moves to: the same ranking a usage-limit switch uses, over accounts set to Automatic with usage left.
fn replacement(
    registry: &Registry,
    snapshot: &Snapshot,
    session: &Value,
    current: Option<&str>,
    allowed_ids: Option<&[String]>,
) -> Option<String> {
    let policy = launch::effective_policy(registry, Provider::Claude, session);
    super::recovery::ranked_in_pool(
        registry,
        snapshot,
        Provider::Claude,
        current,
        "",
        policy.priority,
        allowed_ids,
    )
    .first()
    .map(|account| account.id.clone())
}

/// Recovery-pass step for one running Claude session; true when it owned the session this pass.
#[allow(clippy::too_many_arguments)]
pub(crate) fn recover(
    state: &AppState,
    db: &rusqlite::Connection,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    snapshot: &Snapshot,
    project: &Value,
    old: &Value,
    provider: Provider,
) -> Result<bool, DomainStateError> {
    let (Some(pid), Some(sid)) = (old["projectId"].as_str(), old["sessionId"].as_str()) else {
        return Ok(false);
    };
    // A session on its own login has no Ghostex account to replace (CDXC:AgentProviders 2026-10-09 in launch.rs).
    if provider != Provider::Claude || launch::session_uses_own_login(provider, old) {
        return Ok(false);
    }
    let pre_current = current_account(state, registry, old);
    let started_epoch = pre_current.as_deref().map(super::epoch::current);
    // The transcript decides as well as the screen: Claude's newer refusal wordings never matched a screen rule, and a refusal read as a generic error was retried every hour on the same unusable login.
    if !notice_shows_disabled(state, pid, sid) {
        if current_login_refused(state, registry, old, pre_current.as_deref()).is_none() {
            clear_if_working(state, db, registry, old)?;
            return Ok(false);
        }
    }
    let _gate = state.accounts.mutation_gate();
    if let (Some(id), Some(started)) = (pre_current.as_deref(), started_epoch) {
        if !super::epoch::is_current(id, started) {
            return Ok(false);
        }
    }
    let Some(session) = repo.get_session(pid, sid)? else {
        return Ok(true);
    };
    if session["lifecycleState"].as_str() != Some("running") || switch_in_progress(&session) {
        return Ok(true);
    }
    let mut registry = store::read(db)?;
    let current = current_account(state, &registry, &session);
    let Some(refusal) = current_login_refused(state, &registry, &session, current.as_deref())
    else {
        return Ok(false);
    };
    if let Some(id) = current.as_deref() {
        mark(state, db, &mut registry, id, refusal)?;
    }
    let policy = launch::effective_policy(&registry, provider, &session);
    if !policy.enabled
        || session
            .pointer("/runtimeSettings/accountRecoverySuppressed")
            .and_then(Value::as_bool)
            == Some(true)
        || session
            .pointer("/runtimeSettings/accountRecovery/status")
            .and_then(Value::as_str)
            == Some("needsAttention")
    {
        return Ok(true);
    }
    let attention = |reason: &str| {
        json!({
            "status": "needsAttention", "trigger": "accountDisabled", "attempt": 0,
            "reason": reason, "updatedAt": Utc::now().to_rfc3339()
        })
    };
    if keeps_its_sessions(&registry, current.as_deref()) {
        super::recovery::save(state, repo, &session, attention(refusal.stays_put()))?;
        return Ok(true);
    }
    let workspace_pool = super::workspace_pool::session_pool(db, project, &session, provider);
    let Some(target) = replacement(
        &registry,
        snapshot,
        &session,
        current.as_deref(),
        workspace_pool.as_deref(),
    ) else {
        super::recovery::save(state, repo, &session, attention(refusal.no_replacement()))?;
        return Ok(true);
    };
    match endpoint::select(
        state,
        repo,
        &registry,
        snapshot,
        project,
        &session,
        Some(&target),
        SwitchSource::Automatic,
    ) {
        Ok(()) => {
            log(
                state,
                LogLevel::Info,
                "accountDisabledSwitch",
                json!({ "projectId": pid, "sessionId": sid, "from": current, "to": target, "source": "recovery" }),
            );
            endpoint::publish(state, repo, &session)?;
        }
        Err(error) => {
            let session = repo.get_session(pid, sid)?.unwrap_or(session);
            super::recovery::save(state, repo, &session, attention(&error.message))?;
        }
    }
    Ok(true)
}

/// Send-path step: a message for a session whose login is disabled, or the first one of a chat its Space has other accounts for (space_hold.rs), moves the session to another account first, then waits for the resumed agent's input box. True when it switched.
pub(crate) async fn switch_before_send(
    state: &AppState,
    project: &str,
    session: &str,
) -> Result<bool, DomainStateError> {
    let owned = state.clone();
    let (pid, sid) = (project.to_string(), session.to_string());
    let (moved, switched) = tokio::task::spawn_blocking(move || {
        let moved = super::space_hold::move_unused(&owned, &pid, &sid)?;
        Ok::<_, DomainStateError>((moved, !moved && switch_if_disabled(&owned, &pid, &sid)?))
    })
    .await
    .map_err(store::error)??;
    if moved {
        wait_for_switch(
            state,
            project,
            session,
            "moving the chat to its Space's account",
        )
        .await?;
    } else if switched {
        let doing = "moving the session off its unusable Claude account";
        wait_for_switch(state, project, session, doing).await?;
    }
    Ok(moved || switched)
}

/// Why a message can't go out on the session's account `current`: the account is marked, or its login was just refused.
fn send_refusal(
    state: &AppState,
    registry: &Registry,
    session: &Value,
    current: Option<&str>,
) -> Option<Refusal> {
    current
        .and_then(|id| registry.accounts.iter().find(|a| a.id == id))
        .and_then(|account| account.disabled.as_ref())
        .map(|disabled| {
            if disabled.reason == UNPAID_REASON {
                Refusal::Plan
            } else {
                Refusal::Organization
            }
        })
        .or_else(|| current_login_refused(state, registry, session, current))
}

fn switch_if_disabled(state: &AppState, pid: &str, sid: &str) -> Result<bool, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(store::error)?;
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Some(session) = repo.get_session(pid, sid)? else {
        return Ok(false);
    };
    let Some(project) = repo.get_project(pid)? else {
        return Ok(false);
    };
    if launch::provider(&project, &session) != Some(Provider::Claude)
        || launch::session_uses_own_login(Provider::Claude, &session)
        || switch_in_progress(&session)
    {
        return Ok(false);
    }
    let registry = store::read(&db)?;
    let current = current_account(state, &registry, &session);
    if send_refusal(state, &registry, &session, current.as_deref()).is_none() {
        return Ok(false);
    }
    // Usage is read before taking the account gate: it can wait on the network.
    let snapshot = state.accounts.refresh(&state.paths.home_dir, false);
    let _gate = state.accounts.mutation_gate();
    let Some(session) = repo.get_session(pid, sid)? else {
        return Ok(false);
    };
    if switch_in_progress(&session) {
        return Ok(false);
    }
    // Read again: the account may have been reconnected while usage was read.
    let mut registry = store::read(&db)?;
    let Some(refusal) = send_refusal(state, &registry, &session, current.as_deref()) else {
        return Ok(false);
    };
    if let Some(id) = current.as_deref() {
        mark(state, &db, &mut registry, id, refusal)?;
    }
    if keeps_its_sessions(&registry, current.as_deref()) {
        return Err(DomainStateError::bad_request(format!(
            "{} The message was not sent.",
            refusal.stays_put()
        )));
    }
    let workspace_pool =
        super::workspace_pool::session_pool(&db, &project, &session, Provider::Claude);
    let Some(target) = replacement(
        &registry,
        &snapshot,
        &session,
        current.as_deref(),
        workspace_pool.as_deref(),
    ) else {
        return Err(DomainStateError::bad_request(match refusal {
            Refusal::Organization => "This session's Claude account can no longer be used: its organization disabled Claude subscription access. No other account set to Automatic has usage left, so the message was not sent. Switch the session to another account, or set one to Automatic in Settings > Accounts.",
            Refusal::Plan => "This session's Claude plan can't be used: a payment is past due or the plan ended. No other account set to Automatic has usage left, so the message was not sent. Renew the plan or add another account in Settings > Accounts.",
        }));
    };
    // A manual switch sends no continuation dot: the message being sent is the continuation.
    endpoint::select(
        state,
        &repo,
        &registry,
        &snapshot,
        &project,
        &session,
        Some(&target),
        SwitchSource::WithMessage,
    )?;
    log(
        state,
        LogLevel::Info,
        "accountDisabledSwitch",
        json!({ "projectId": pid, "sessionId": sid, "from": current, "to": target, "source": "send" }),
    );
    Ok(true)
}

/// Waits for the restart on the new account to finish and its input box to appear, about a minute and a half at most; the send's own checks take over after that.
#[crate::one_copy]
async fn wait_for_switch(
    state: &AppState,
    project: &str,
    session: &str,
    doing: &str,
) -> Result<(), DomainStateError> {
    let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
    for _ in 0..45 {
        let row = {
            let db = open_gxserver_database(&state.paths).map_err(store::error)?;
            let repo = DomainRepository::new(&db, &state.metadata.server_id);
            repo.get_session(project, session)?
                .ok_or_else(|| DomainStateError::not_found("Session not found."))?
        };
        if row
            .pointer("/runtimeSettings/accountSwitch/phase")
            .and_then(Value::as_str)
            == Some("failed")
        {
            return Err(DomainStateError::bad_request(format!(
                "The message was not sent: {doing} failed. {}",
                row.pointer("/runtimeSettings/accountSwitch/reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            )));
        }
        if !switch_in_progress(&row) {
            if row["lifecycleState"].as_str() != Some("running") {
                return Ok(());
            }
            let agent = crate::session_chat_composer::session_chat_composer_agent_id(&row);
            let detection = detector
                .detect(project, session, agent.as_deref(), true)
                .await;
            if detection.captured
                && detection.composer.state
                    == crate::session_chat_composer::SessionChatComposerState::Ready
            {
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFUSED_AT: &str = "2026-12-18T23:09:36Z";
    const BEFORE: &str = "2026-12-18T22:00:00Z";
    const AFTER: &str = "2026-12-18T23:49:29Z";

    fn ms(at: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(at)
            .unwrap()
            .timestamp_millis()
    }

    /// The 403 from GitHub #1881, trimmed to the fields the check reads.
    fn refusal(at: &str) -> String {
        json!({
            "type": "assistant", "timestamp": at, "isApiErrorMessage": true,
            "error": "oauth_org_not_allowed",
            "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "Claude Code can't use your Claude subscription, usually because your plan has ended or a payment is past due"}]}
        })
        .to_string()
    }

    #[test]
    fn only_a_refusal_after_the_last_sign_in_stands() {
        let (facts, window) =
            crate::session_chat_history_facts::HistoryFacts::of_text(&refusal(REFUSED_AT));
        let scan = facts.refusals.scan(window);
        let stands =
            |since, signed_in: Option<&str>| standing_refusal(scan, since, signed_in.map(ms));
        assert_eq!(stands(i64::MIN, None), Some(Refusal::Plan));
        assert_eq!(stands(i64::MIN, Some(BEFORE)), Some(Refusal::Plan));
        assert_eq!(stands(i64::MIN, Some(AFTER)), None);
        assert_eq!(stands(ms(AFTER), None), None);
    }

    /// A chat on one saved Claude account whose last reply is the refusal above.
    struct Chat {
        _temp: tempfile::TempDir,
        state: std::sync::Arc<AppState>,
        project: String,
        session: String,
    }

    impl Chat {
        fn new(signed_in_at: &str) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let state = crate::server::tests::helpers::test_app_state(
                crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf())),
            );
            let transcript = temp.path().join("chat.jsonl");
            std::fs::write(&transcript, refusal(REFUSED_AT)).unwrap();
            let db = open_gxserver_database(&state.paths).unwrap();
            let repo = DomainRepository::new(&db, &state.metadata.server_id);
            let project = repo
                .create_project(
                    json!({"name": "P", "path": temp.path()})
                        .as_object()
                        .unwrap(),
                )
                .unwrap()["projectId"]
                .as_str()
                .unwrap()
                .to_string();
            let session = repo
                .create_session(
                    json!({
                        "agentId": "claude", "kind": "agent", "projectId": project, "title": "Chat",
                        "runtimeSettings": {
                            "agentName": "claude", "accountId": "claude-1",
                            "agentSessionPath": transcript,
                        },
                    })
                    .as_object()
                    .unwrap(),
                    true,
                )
                .unwrap()["sessionId"]
                .as_str()
                .unwrap()
                .to_string();
            let mut registry = store::read(&db).unwrap();
            registry.accounts = vec![serde_json::from_value(json!({
                "id": "claude-1", "provider": "claude", "selector": "1", "identity": "a@example.com",
                "name": "A", "color": "neutral", "eligible": true, "sharedHistory": true,
                "signedInAt": signed_in_at,
                // A usage reading moved this one after the refusal; it never hides a refusal.
                "loginConfirmedAt": AFTER,
            }))
            .unwrap()];
            store::write(&db, &registry).unwrap();
            Self {
                _temp: temp,
                state,
                project,
                session,
            }
        }

        fn db(&self) -> crate::storage::GxserverDatabase {
            open_gxserver_database(&self.state.paths).unwrap()
        }

        fn row(&self, db: &rusqlite::Connection) -> Value {
            DomainRepository::new(db, &self.state.metadata.server_id)
                .get_session(&self.project, &self.session)
                .unwrap()
                .unwrap()
        }

        /// What the send path finds before it moves the session or blocks the message.
        fn send_refusal(&self) -> Option<Refusal> {
            let db = self.db();
            let registry = store::read(&db).unwrap();
            send_refusal(&self.state, &registry, &self.row(&db), Some("claude-1"))
        }

        /// One recovery pass; whether the account is marked disabled after it.
        fn marked_by_recovery(&self) -> bool {
            let db = self.db();
            let repo = DomainRepository::new(&db, &self.state.metadata.server_id);
            let mut session = self.row(&db);
            session = repo
                .update_session(
                    json!({
                        "projectId": session["projectId"], "sessionId": session["sessionId"],
                        "lifecycleState": "running",
                    })
                    .as_object()
                    .unwrap(),
                )
                .unwrap();
            let project = repo.get_project(&self.project).unwrap().unwrap();
            recover(
                &self.state,
                &db,
                &repo,
                &store::read(&db).unwrap(),
                &Snapshot::default(),
                &project,
                &session,
                Provider::Claude,
            )
            .unwrap();
            store::read(&db).unwrap().accounts[0].disabled.is_some()
        }
    }

    #[test]
    fn a_refusal_from_before_the_reconnect_lets_the_send_through() {
        let chat = Chat::new(AFTER);
        assert_eq!(chat.send_refusal(), None);
        assert!(!switch_if_disabled(&chat.state, &chat.project, &chat.session).unwrap());
        assert!(!chat.marked_by_recovery());
    }

    #[test]
    fn a_refusal_after_the_reconnect_still_disables_the_account() {
        let chat = Chat::new(BEFORE);
        assert_eq!(chat.send_refusal(), Some(Refusal::Plan));
        assert!(chat.marked_by_recovery());
    }
}
