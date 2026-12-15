//! CDXC:AgentProviders 2026-10-08 DECISION:
//! User: "why does sending a session to a session using this account not switch the thread to the sharptabs.com@gmail.com account which has usage (even tho there's error about subscription ending)". A Claude login whose organization disabled subscription access ("Your organization has disabled Claude subscription access for Claude Code", API 403 `oauth_not_allowed_for_organization`) can never answer again, so it is a reason to switch, not to wait or retry. The account is marked disabled and set to Manual, so no automatic rule picks it until the user sets it back to Automatic, selects it for a session or reconnects it. A message sent to a session on it switches to the best account set to Automatic first (resuming the same conversation), then sends. With Continue automatically on, the recovery pass switches by itself and sends the usual continuation dot, which makes the agent answer the message that failed. The wait-at-limit choice does not apply: waiting never revives the account.
//! WHY: The screen notice alone cannot say which login failed, because the resumed CLI repaints the previous login's error. Only a transcript error recorded after the session moved to its current account (`accountSuppressedUsageNoticeAt`, the switch time) and not followed by a real reply condemns the current account; otherwise one dead account would mark every account the session is moved to.
//! SEE-ALSO: session_chat_notice/rules.rs (the notice), session_chat_notice/watchdog_store.rs (hidden after a switch), session_chat_notice_progress.rs (lifted when the new login is refused too), recovery.rs (plan_session), session_chat_queue_runtime/send.rs (switch before send).

use super::{continuation::SwitchSource, endpoint, launch, model::*, store};
use crate::{
    domain::{DomainRepository, DomainStateError},
    logging::{GxserverLogInput, LogLevel},
    server::AppState,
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

    /// The card shown on a session whose account is set to Only when I pick it: it stays on the
    /// account (`SavedAccount::keeps_its_sessions`).
    fn stays_put(self) -> &'static str {
        match self {
            Self::Organization => "This account's organization disabled Claude subscription access. It is set to Only when I pick it, so this chat stays on it. Switch this chat's account to continue.",
            Self::Plan => "This account's Claude plan can't be used (a payment is past due or the plan ended). It is set to Only when I pick it, so this chat stays on it. Renew the plan or switch this chat's account.",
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

fn scan_refusals(text: &str) -> RefusalScan {
    let mut scan = RefusalScan::default();
    for line in text.lines() {
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if record["isSidechain"] == true {
            continue;
        }
        let Some(timestamp) = crate::session_chat::parse_timestamp(record.get("timestamp")) else {
            continue;
        };
        if let Some(refusal) = transcript_refusal(&record) {
            scan.refused = Some((timestamp, refusal));
        } else if record["type"] == "assistant"
            && record["isApiErrorMessage"] != true
            && record["message"]["model"]
                .as_str()
                .is_some_and(|model| model != "<synthetic>")
        {
            scan.replied_at = Some(timestamp);
        }
    }
    scan
}

/// BLOCKING (a bounded transcript tail read, kept while the file is unchanged): every recovery pass asks this of each running Claude session.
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
    static MEMO: std::sync::LazyLock<crate::file_memo::FileMemo<Option<RefusalScan>>> =
        std::sync::LazyLock::new(crate::file_memo::FileMemo::new);
    MEMO.get_or_read(&path, || {
        crate::session_chat_options::transcript_tail_text(&path)
            .ok()
            .map(|text| scan_refusals(&text))
    })
}

/// Why the session's current login was refused: a refusal recorded after the session moved to this account, under this account's own login, with no real reply after it.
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
    let (refused, refusal) = scan.refused?;
    if refused <= since || scan.replied_at.is_some_and(|replied| replied >= refused) {
        return None;
    }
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
    let Some(marked_at) = registry
        .accounts
        .iter()
        .find(|a| a.id == id)
        .and_then(|a| a.disabled.as_ref())
        .and_then(|d| chrono::DateTime::parse_from_rfc3339(&d.at).ok())
        .map(|t| t.timestamp_millis())
    else {
        return Ok(());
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
    let mut fresh = store::read(db)?;
    let Some(account) = fresh.accounts.iter_mut().find(|a| a.id == id) else {
        return Ok(());
    };
    let Some(disabled) = account.disabled.take() else {
        return Ok(());
    };
    account.eligible = disabled.was_eligible.unwrap_or(true);
    let name = account.name.clone();
    store::write(db, &fresh)?;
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

/// The session's account `current` is set to Only when I pick it, so it is never replaced.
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
    // The transcript decides as well as the screen: Claude's newer refusal wordings never matched a screen rule, and a refusal read as a generic error was retried every hour on the same unusable login.
    if !notice_shows_disabled(state, pid, sid) {
        let current = current_account(state, registry, old);
        if current_login_refused(state, registry, old, current.as_deref()).is_none() {
            clear_if_working(state, db, registry, old)?;
            return Ok(false);
        }
    }
    let _gate = state.accounts.mutation_gate();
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

/// Send-path step: a message for a session whose login is disabled moves the session to another account first, then waits for the resumed agent's input box. True when it switched.
pub(crate) async fn switch_before_send(
    state: &AppState,
    project: &str,
    session: &str,
) -> Result<bool, DomainStateError> {
    let owned = state.clone();
    let (pid, sid) = (project.to_string(), session.to_string());
    let switched = tokio::task::spawn_blocking(move || switch_if_disabled(&owned, &pid, &sid))
        .await
        .map_err(store::error)??;
    if switched {
        wait_for_switch(state, project, session).await?;
    }
    Ok(switched)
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
    let marked = current
        .as_deref()
        .and_then(|id| registry.accounts.iter().find(|a| a.id == id))
        .and_then(|account| account.disabled.as_ref())
        .map(|disabled| {
            if disabled.reason == UNPAID_REASON {
                Refusal::Plan
            } else {
                Refusal::Organization
            }
        });
    let Some(refusal) =
        marked.or_else(|| current_login_refused(state, &registry, &session, current.as_deref()))
    else {
        return Ok(false);
    };
    // Usage is read before taking the account gate: it can wait on the network.
    let snapshot = state.accounts.refresh(&state.paths.home_dir, false);
    let _gate = state.accounts.mutation_gate();
    let Some(session) = repo.get_session(pid, sid)? else {
        return Ok(false);
    };
    if switch_in_progress(&session) {
        return Ok(false);
    }
    let mut registry = store::read(&db)?;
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
        SwitchSource::Manual,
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
async fn wait_for_switch(
    state: &AppState,
    project: &str,
    session: &str,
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
                "The message was not sent: moving the session off its unusable Claude account failed. {}",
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
