use super::{endpoint, launch, model::*, store};
use crate::{
    domain::{DomainRepository, DomainStateError},
    logging::{GxserverLogInput, LogLevel},
    server::AppState,
    session_chat_notice::SessionChatTerminalNotice,
    session_chat_options::SessionChatOptionDetector,
    session_chat_queue_runtime::{send_session_chat_message_internal, SessionChatMessageSource},
    storage::open_gxserver_database,
};
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};
type SessionKey = (String, String);
#[derive(Default)]
struct PendingRecovery {
    observed: BTreeMap<SessionKey, String>,
    pending: BTreeSet<SessionKey>,
    /// True when a config change (e.g. Autopilot toggled on/off) should sweep all running sessions.
    full_sweep: bool,
    /// Saved accounts a new usage reading shows reset before their reset time (reset_used.rs).
    resets: Vec<(Provider, String)>,
}
/// CDXC:AgentProviders 2026-09-22 WHY:
/// A limit already visible in chat used to wait for the 30-second recovery sweep. Fresh visible notices now wake a targeted pass; remembering each instance prevents the pass's own screen probe from scheduling itself forever.
#[derive(Default)]
pub(crate) struct RecoverySignals {
    changed: tokio::sync::Notify,
    state: Mutex<PendingRecovery>,
}
impl RecoverySignals {
    pub(crate) fn observe(
        &self,
        project: &str,
        session: &str,
        notice: Option<&SessionChatTerminalNotice>,
    ) {
        let key = (project.to_string(), session.to_string());
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(notice) = notice.filter(|notice| retryable(notice) || notice.sign_in_error())
        else {
            state.observed.remove(&key);
            return;
        };
        let instance = format!("{}\n{}", notice.identity(), notice.detected_at);
        if state.observed.get(&key) == Some(&instance) {
            return;
        }
        state.observed.insert(key.clone(), instance);
        state.pending.insert(key);
        self.changed.notify_one();
    }
    /// Runs a targeted pass for one session now (api_errors.rs: a failed turn, a quick try due).
    pub(crate) fn wake(&self, project: &str, session: &str) {
        let key = (project.to_string(), session.to_string());
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .insert(key);
        self.changed.notify_one();
    }
    /// Runs a full pass over all non-stopped sessions now (e.g. when Autopilot is toggled on/off).
    pub(crate) fn wake_all(&self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .full_sweep = true;
        self.changed.notify_one();
    }
    fn take(&self) -> Option<BTreeSet<SessionKey>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let pending = std::mem::take(&mut state.pending);
        if std::mem::take(&mut state.full_sweep) {
            None
        } else {
            Some(pending)
        }
    }
    /// A usage reading says this saved account was reset early (runtime.rs): the recovery loop,
    /// which holds the app state, continues the sessions waiting on it (reset_used.rs).
    pub(crate) fn note_reset(&self, provider: Provider, account_id: String) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resets
            .push((provider, account_id));
        self.changed.notify_one();
    }
    fn take_resets(&self) -> Vec<(Provider, String)> {
        std::mem::take(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()).resets)
    }
}
const CONTINUE: &str = "Continue the unfinished task from the last confirmed progress after the temporary error or usage limit. Check the current state first and do not repeat completed actions. If the task is already complete, report that and stop.";
/// CDXC:AgentProviders 2026-11-14 DECISION:
/// GitHub #608: a user with no saved accounts left Ghostex closed overnight, and on launch account recovery restarted their orchestrator and typed the Continue prompt, about 10% of their usage, with nothing in the app saying so. From the decision page (i608-fix), the user picked: with no saved account recovery does nothing at a usage limit, so the session stays at the agent's own limit notice (Q3227 "stay stopped"; "Wait for reset", picked on purpose, still waits); a limit wait left from before a gxserver restart never sends on its own, the limit card asks instead (Q3228 "ask first"); every wait shows on the limit card with Stop, and the prompt Ghostex types says Ghostex sent it (Q3229 "card and line"); Switch accounts stays the default (Q3230).
/// CDXC:AgentProviders 2026-11-29 DECISION:
/// GitHub #812: extends #608 for sessions covered by Autopilot. When Autopilot is on, the account policy is enabled (not explicitly set to "Do nothing"), and no saved account can take over, Ghostex reads the reset time from the agent's own limit message ("resets in ..." or clock time with timezone like "resets 3pm (Europe/Berlin)"), schedules one carry-on right after that reset (+ small margin), sends the usual Continue message, and tells the coordinator its threads resumed. When Autopilot is off (on Switch accounts) or the policy is explicitly set to "Do nothing", Q3227 stays unchanged: nothing is scheduled or sent, and "I reset it, continue" stays the way.
/// SEE-ALSO: server/src/accounts/limit_wait.rs (the card's facts), packages/gx-chat-core/src/questions/account_wait.rs (its words and buttons), server/src/session_chat_send/answer_http.rs (Continue, Not now and Stop), server/src/session_chat_notice/classify.rs (`parse_notice_reset`), server/src/server/coordinator_runtime/limit_resume.rs (`note_thread_resumed_after_limit`).
pub(crate) const PAUSED_AFTER_RESTART: &str =
    "Ghostex restarted while this session waited for its usage limit.";
/// Why a chat with a queued message that failed is not continued.
pub(super) const QUEUED_MESSAGE_NEEDS_REVIEW: &str =
    "A queued message needs your review before this chat can continue.";
/// Small margin past the reset time parsed from an agent's own limit message before sending
/// Continue: clock times ("resets 3pm") only carry minute precision, so a full minute clears
/// the boundary; relative durations ("resets in 30s") carry seconds.
pub(super) const NOTICE_CLOCK_RESET_MARGIN_SECS: i64 = 60;
const NOTICE_DURATION_RESET_MARGIN_SECS: i64 = 30;
pub(crate) fn notice_reset_resume_at(
    reset: crate::session_chat_notice::NoticeReset,
) -> DateTime<Utc> {
    let margin = match reset.kind {
        crate::session_chat_notice::NoticeResetKind::Clock => NOTICE_CLOCK_RESET_MARGIN_SECS,
        crate::session_chat_notice::NoticeResetKind::Duration => NOTICE_DURATION_RESET_MARGIN_SECS,
    };
    reset.at + chrono::Duration::seconds(margin)
}
fn autopilot_covers_session(state: &AppState, project: &Value, session: &Value) -> bool {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return false;
    };
    crate::autopilot::read_config(&state.paths).covers(
        pid,
        crate::autopilot::main_project_of(project).as_deref(),
        sid,
    )
}
/// Q3227: at a usage limit with Switch accounts and no saved account of this provider there is
/// nothing to switch to, so recovery leaves the session where the agent stopped it.
pub(super) fn stays_stopped_at_limit(
    registry: &Registry,
    provider: Provider,
    policy: &Policy,
) -> bool {
    policy.at_limit == LimitAction::Switch
        && !registry
            .accounts
            .iter()
            .any(|account| account.provider == provider)
}
/// Q3228: a usage-limit wait found at gxserver start waits for the user's Continue on its card.
/// The card's Compact first checkbox (CDXC:AgentProviders 2026-11-14 in
/// server/src/carry_on_compaction.rs): shown when the agent has a compact command, ticked when the
/// last known context is at or above the size.
fn pause_after_restart(repo: &DomainRepository<'_>, session: &Value, recovery: &mut Value) {
    let now = Utc::now().to_rfc3339();
    recovery["status"] = json!("paused");
    recovery["reason"] = json!(PAUSED_AFTER_RESTART);
    recovery["nextAttemptAt"] = Value::Null;
    recovery["updatedAt"] = json!(now);
    let prior_provider = recovery
        .pointer("/accountWait/provider")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            session["projectId"]
                .as_str()
                .and_then(|pid| repo.get_project(pid).ok().flatten())
                .and_then(|project| launch::provider(&project, session))
                .map(|provider| provider.id().to_string())
        });
    let prior_pool_key = recovery
        .pointer("/accountWait/poolKey")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut wait = json!({ "mode": "afterRestart", "since": now });
    if let Some(provider) = prior_provider {
        wait["provider"] = json!(provider);
    }
    if let Some(pool_key) = prior_pool_key {
        wait["poolKey"] = json!(pool_key);
    }
    if crate::carry_on_compaction::compact_command(session).is_some() {
        let tokens = crate::carry_on_compaction::context_tokens(repo, session);
        let checked = tokens
            .is_some_and(|tokens| crate::carry_on_compaction::at_size(repo.db, session, tokens));
        wait["compact"] = json!({
            "tokens": tokens,
            "checked": checked,
            "hint": crate::carry_on_compaction::COMPACT_HINT,
        });
        recovery["compactFirst"] = json!(checked);
    }
    recovery["accountWait"] = wait;
}
/// Q3229: the prompt names who sent it, so the transcript says why the agent started a turn.
fn continue_prompt(trigger: Option<&str>, moved: bool, compacted: bool) -> String {
    let lead = if moved {
        "Ghostex moved this chat to another account and sent this automatically."
    } else if compacted {
        "Ghostex compacted this chat because it was full and sent this automatically."
    } else if trigger == Some("usageLimit") {
        "Ghostex sent this automatically after the usage limit reset."
    } else {
        "Ghostex sent this automatically after a temporary error."
    };
    format!("{lead} {CONTINUE}")
}
/// CDXC:AgentProviders 2026-10-16 DECISION:
/// User (2026-10-16) picked "Don't count blocked tries": when something on the agent's screen blocks a quick retry (a Claude popup, for example), that try must not use up one of the five quick tries; only a try that actually reached the agent counts. A blocked try waits and tries again once the screen is clear, the card's countdown and try number stay true, and a screen that stays blocked is shown on the card by what blocks it (`screen_block` in api_errors.rs, from what the chat already knows) instead of looping unseen. This extends the 2026-10-15 decision below.
/// User (2026-10-15): "also i noticed you didn't retry when i got this error please fix! should've retried!", then chose "fast first then the existing schedule: wait for the network, retry after 5s, 15s, 1m, 2m, 5m; if all fail, fall back to the 5/10/20/40/60-minute schedule until it works or Stop; report to the orchestrator once the fast stage gives up", and "keep the one existing 'Retry after temporary errors' switch". This extends the 2026-09-05 decision ("automatic continuation after errors with increasingly slower retries so unattended work can recover. Temporary errors retry after 5, 10, 20, 40, then 60 minutes; the one-hour cap continues until recovery or Stop"): a connection or server error (`streamError`) now gets the five quick tries first, each one sent only once the provider's API host answers again, and other temporary errors keep the slow schedule alone. A full chat and a refused request no longer retry until Stop (2026-12-30 decision in refused_request.rs). Schedule and detection: api_errors.rs.
/// WHY: A durable claim precedes every send. An interrupted or ambiguous send requires attention rather than replaying a possibly accepted prompt; only the "." after an automatic account switch is sent once more (CDXC:AgentProviders 2026-12-23, Q2379, in carry_on.rs). Authentication, approvals, refusals and uncertain delivery are not temporary errors.
pub(crate) fn start(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(Duration::from_secs(30));
        let mut first = true;
        loop {
            let targets = tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => None,
                _ = state.accounts.recovery.changed.notified() => {
                    state.accounts.recovery.take()
                }
            };
            for (provider, account) in state.accounts.recovery.take_resets() {
                super::reset_used::spawn(
                    &state,
                    provider,
                    super::reset_used::Login::Account(account),
                    super::reset_used::Source::Reading,
                );
            }
            let scan = state.clone();
            let restart = first;
            match tokio::task::spawn_blocking(move || collect(&scan, restart, targets)).await {
                Ok(Ok(plans)) => {
                    first = false;
                    let (coordinators, rest): (Vec<Plan>, Vec<Plan>) =
                        plans.into_iter().partition(|plan| plan.coordinator);
                    if coordinators.is_empty() {
                        for plan in rest {
                            let state = state.clone();
                            tokio::spawn(async move {
                                deliver(state, plan).await;
                            });
                        }
                    } else {
                        let state = state.clone();
                        tokio::spawn(async move {
                            for plan in coordinators {
                                deliver(state.clone(), plan).await;
                            }
                            for plan in rest {
                                let state = state.clone();
                                tokio::spawn(async move {
                                    deliver(state, plan).await;
                                });
                            }
                        });
                    }
                }
                Ok(Err(error)) => log(
                    &state,
                    LogLevel::Warn,
                    "accountRecoveryPassFailed",
                    Some(error.message),
                    json!({ "restart": restart }),
                ),
                Err(join) => log(
                    &state,
                    LogLevel::Error,
                    "accountRecoveryPassPanicked",
                    Some(join.to_string()),
                    json!({ "restart": restart }),
                ),
            }
        }
    });
}
pub(super) fn log(
    state: &AppState,
    level: LogLevel,
    event: &str,
    error: Option<String>,
    details: Value,
) {
    let _ = state.logger.log(GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error,
        details: Some(details),
    });
}
pub(crate) struct Plan {
    project: String,
    session: String,
    claim: String,
    prompt: Option<String>,
    quota_wait: bool,
    coordinator: bool,
}
impl Plan {
    pub(super) fn session_key(&self) -> (&str, &str) {
        (&self.project, &self.session)
    }
    /// Whether the stored recovery is still the one this continuation was claimed for.
    pub(super) fn owns(&self, session: &Value) -> bool {
        let claim = if self.quota_wait {
            "/runtimeSettings/quotaLimit/claim"
        } else {
            "/runtimeSettings/accountRecovery/claim"
        };
        session.pointer(claim).and_then(Value::as_str) == Some(&self.claim)
    }
    pub(super) fn for_recovery(
        project: String,
        session: String,
        claim: String,
        prompt: Option<String>,
        coordinator: bool,
    ) -> Self {
        Self {
            project,
            session,
            claim,
            prompt,
            quota_wait: false,
            coordinator,
        }
    }
    pub(super) fn for_quota_wait(
        project: String,
        session: String,
        claim: String,
        prompt: Option<String>,
        coordinator: bool,
    ) -> Self {
        Self {
            project,
            session,
            claim,
            prompt,
            quota_wait: true,
            coordinator,
        }
    }
}
/// A disabled account counts: another account recovers it (disabled.rs), although retrying on the same one never does.
pub(crate) fn retryable(notice: &SessionChatTerminalNotice) -> bool {
    // An agent whose automatic restart is spent waits for the user's Restart, not for one more
    // automatic restart (CDXC:SessionChat 2026-12-17 in session_chat_start_failure.rs).
    if notice.exited_again() {
        return false;
    }
    matches!(
        notice.kind.as_str(),
        "usageLimit" | "streamError" | "agentExited" | "agentError"
    ) || notice.account_disabled()
}
pub(crate) fn holds_queue(
    repository: &DomainRepository<'_>,
    session: &Value,
    notice: &SessionChatTerminalNotice,
) -> bool {
    if notice.sign_in_error() {
        return true;
    }
    retryable(notice)
        && recovery_retries(
            repository,
            session,
            notice.kind == "usageLimit" || notice.account_disabled(),
        )
}
/// Whether this pass would retry the session's failed turn by itself: its recovery is on and not
/// stopped, and for anything but a usage limit (or a disabled account) retries after temporary
/// errors are on too.
pub(crate) fn recovery_retries(
    repository: &DomainRepository<'_>,
    session: &Value,
    usage_limit: bool,
) -> bool {
    if session
        .pointer("/runtimeSettings/accountRecoverySuppressed")
        .and_then(Value::as_bool)
        == Some(true)
    {
        return false;
    }
    let Some(pid) = session["projectId"].as_str() else {
        return false;
    };
    let Ok(Some(project)) = repository.get_project(pid) else {
        return false;
    };
    let Some(provider) = launch::provider(&project, session) else {
        return false;
    };
    let Ok(registry) = store::read(repository.db) else {
        return false;
    };
    let policy = launch::effective_policy(&registry, provider, session);
    policy.enabled && (usage_limit || policy.retry_errors)
}
pub(super) fn time(value: Option<&Value>) -> Option<DateTime<Utc>> {
    value
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
}
/// Ends a recovery that waits to retry an agent that exited, once that agent was restarted (by the
/// user from its card, or for a message): the restart is what it waited for, and while it stands
/// every queued message waits for the account instead of going out (GitHub #1794).
pub(crate) fn end_exited_agent_wait(
    state: &AppState,
    repo: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    let Some(session) = repo.get_session(project_id, session_id)? else {
        return Ok(());
    };
    let recovery = &session["runtimeSettings"]["accountRecovery"];
    if recovery["status"] == "waiting"
        && recovery["trigger"] == crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_EXITED
    {
        save(state, repo, &session, Value::Null)?;
    }
    Ok(())
}
pub(super) fn backoff(attempt: u64) -> chrono::Duration {
    chrono::Duration::minutes((5_i64.saturating_mul(1_i64 << attempt.min(4))).min(60))
}
pub(crate) fn save(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    recovery: Value,
) -> Result<(), DomainStateError> {
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if recovery["status"] == "needsAttention"
        && runtime.get("accountSwitch").is_some_and(|progress| {
            matches!(
                progress["phase"].as_str(),
                Some("switching" | "resuming" | "continuing")
            )
        })
    {
        super::switch_progress::set_phase(&mut runtime, "failed", recovery["reason"].as_str());
    }
    let previous = runtime
        .insert("accountRecovery".into(), recovery)
        .unwrap_or(Value::Null);
    // And the episode's failed row when due (CDXC:Notifications 2026-10-31 in api_errors.rs).
    super::api_errors::store_recovery(state, repo, session, &previous, runtime)?;
    endpoint::publish(state, repo, session)
}
/// CDXC:AgentProviders 2026-09-11 WHY:
/// One session used to end the whole pass: a `?` or a panic anywhere in the loop skipped every session behind it in the list, silently, for as long as the fault lasted.
/// Each session is now planned on its own, with its errors and panics logged, and the pass outcome is logged too, because three sessions sat at the Fable limit for an hour with nothing in gxserver.jsonl to say why.
pub(crate) fn collect(
    state: &AppState,
    restart: bool,
    selected: Option<BTreeSet<SessionKey>>,
) -> Result<Vec<Plan>, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(store::error)?;
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let _ = super::login_expired::heal(state, &db);
    let registry = store::read(&db)?;
    let selected = selected.filter(|_| !restart);
    // CDXC:AgentProviders 2026-10-23 WHY:
    // The 30-second pass and the startup pass hydrated every session row (over ten thousand on a long-lived registry, about 148 MB, at startup alongside the other startup passes) although `plan_session` acts only on running and sleeping rows. Both now read the rows that are not stopped; what a stopped row still took part in is kept exactly: the policy-override test below runs over every row in SQL, a stopped session's usage-limit wait is still settled after the loop, and the startup repair picks its rows, closed ones included, from the few fields it acts on (`restore_candidates`).
    // True for every pass that reads only the rows that are not stopped (all but a targeted one).
    let narrowed = selected.is_none();
    let repairs = if restart {
        restore_candidates(&db, &registry)?
    } else {
        Vec::new()
    };
    let targets = if let Some(selected) = selected {
        selected
            .into_iter()
            .map(|(pid, sid)| repo.get_session(&pid, &sid))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect()
    } else {
        repo.list_sessions_excluding_stopped(None)?
    };
    if restart {
        let _gate = state.accounts.mutation_gate();
        for (pid, sid) in &repairs {
            let (pid, sid) = (pid.as_str(), sid.as_str());
            if let Err(error) = restore_session(state, &repo, &registry, pid, sid) {
                log(
                    state,
                    LogLevel::Warn,
                    "accountRecoveryRestoreFailed",
                    Some(error.message),
                    json!({ "projectId": pid, "sessionId": sid }),
                );
            }
        }
    }
    if narrowed {
        super::api_errors::retain_continuations(&targets);
    }
    // A failed row an episode owes cannot wait for what follows, which may skip the session.
    for session in &targets {
        super::api_errors::settle_failure_notice(state, &repo, session);
    }
    let mut plans = vec![];
    // Non-account-switched usage-limit waits (Antigravity Wait for reset, quota_wait.rs) run even
    // when no Claude/Codex accounts are saved.
    for session in &targets {
        match super::quota_wait::plan_due_resume(state, &db, &repo, session) {
            Ok(Some(plan)) => plans.push(plan),
            Ok(None) => {}
            Err(error) => log(
                state,
                LogLevel::Warn,
                "quotaWaitPlanFailed",
                Some(error.message),
                json!({
                    "projectId": session["projectId"],
                    "sessionId": session["sessionId"],
                }),
            ),
        }
    }
    // Chats that moved to another account and have not carried on yet (carry_on.rs).
    for session in &targets {
        if let Err(error) = super::carry_on::check(state, &db, &repo, &registry, session) {
            log(
                state,
                LogLevel::Warn,
                "carryOnCheckFailed",
                Some(error.message),
                json!({
                    "projectId": session["projectId"],
                    "sessionId": session["sessionId"],
                }),
            );
        }
    }
    // A provider with nothing saved follows `Policy::default`, which is on. Explicit "Do nothing"
    // (!policy.enabled) wins over Autopilot, though any active wait still settles first.
    if registry.accounts.is_empty()
        && super::limit_wait::waiting_sessions().is_empty()
        && [Provider::Claude, Provider::Codex]
            .into_iter()
            .all(|provider| {
                !registry
                    .defaults
                    .get(&provider)
                    .cloned()
                    .unwrap_or_default()
                    .enabled
            })
        && !(if narrowed {
            any_session_enables_policy_override(&db)?
        } else {
            targets.iter().any(|s| {
                s.pointer("/runtimeSettings/accountPolicyOverride/enabled")
                    .and_then(Value::as_bool)
                    == Some(true)
            })
        })
        && !targets
            .iter()
            .any(super::login_expired::holds_login_expired)
    {
        return Ok(plans);
    }
    let snapshot = state.accounts.refresh(&state.paths.home_dir, false);
    let detector = SessionChatOptionDetector::new(state);
    let mut settled = BTreeSet::new();
    for old in targets {
        let (Some(pid), Some(sid)) = (old["projectId"].as_str(), old["sessionId"].as_str()) else {
            continue;
        };
        let planned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            plan_session(state, &db, &repo, &registry, &snapshot, &detector, &old)
        }));
        super::limit_wait::settle(state, &repo, pid, sid);
        if narrowed {
            settled.insert((pid.to_string(), sid.to_string()));
        }
        match planned {
            Ok(Ok(Some(plan))) => plans.push(plan),
            Ok(Ok(None)) => {}
            Ok(Err(error)) => log(
                state,
                LogLevel::Warn,
                "accountRecoverySessionFailed",
                Some(error.message),
                json!({ "projectId": pid, "sessionId": sid }),
            ),
            Err(panic) => {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "panic".to_string());
                log(
                    state,
                    LogLevel::Error,
                    "accountRecoverySessionPanicked",
                    Some(message),
                    json!({ "projectId": pid, "sessionId": sid }),
                );
            }
        }
    }
    if narrowed {
        // The stopped rows this pass no longer reads: a wait that is still open for one of them
        // ends here, as it did when the pass walked every row.
        for (pid, sid) in super::limit_wait::waiting_sessions() {
            if !settled.contains(&(pid.clone(), sid.clone())) {
                super::limit_wait::settle(state, &repo, &pid, &sid);
            }
        }
        super::limit_wait::settle_pools(state, &repo, &registry, &snapshot);
    }
    Ok(plans)
}
/// Whether any session row, stopped ones included, turns its account policy on by itself (`accountPolicyOverride.enabled` is JSON `true`).
fn any_session_enables_policy_override(
    db: &rusqlite::Connection,
) -> Result<bool, DomainStateError> {
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM sessions WHERE json_type(runtimeSettingsJson, '$.accountPolicyOverride.enabled') = 'true')",
        [],
        |row| row.get::<_, bool>(0),
    )
    .map_err(store::error)
}
/// The rows the startup repair may change, closed ones included, in `list_sessions` order: those
/// `restore_may_apply` accepts, judged from the few runtime fields it reads, which SQLite extracts
/// so no row is hydrated.
fn restore_candidates(
    db: &rusqlite::Connection,
    registry: &Registry,
) -> Result<Vec<SessionKey>, DomainStateError> {
    let mut statement = db
        .prepare(
            "SELECT projectId, sessionId,
                    CASE WHEN json_type(runtimeSettingsJson, '$.accountId') = 'text'
                         THEN json_extract(runtimeSettingsJson, '$.accountId') END,
                    json_type(runtimeSettingsJson, '$.accountSlot'),
                    CASE WHEN json_type(runtimeSettingsJson, '$.accountSlot') = 'text'
                         THEN json_extract(runtimeSettingsJson, '$.accountSlot') END,
                    json_type(runtimeSettingsJson, '$.accountColor') IS NOT NULL,
                    json_type(runtimeSettingsJson, '$.accountRecovery.accountWait') = 'object',
                    json_type(runtimeSettingsJson, '$.accountSuppressedUsageNoticeAt') IS NOT NULL,
                    CASE WHEN json_type(runtimeSettingsJson, '$.accountRecovery.status') = 'text'
                         THEN json_extract(runtimeSettingsJson, '$.accountRecovery.status') END,
                    CASE WHEN json_type(runtimeSettingsJson, '$.accountSwitch.phase') = 'text'
                         THEN json_extract(runtimeSettingsJson, '$.accountSwitch.phase') END,
                    json_type(runtimeSettingsJson, '$.quotaLimit') = 'object',
                    json_type(runtimeSettingsJson, '$.carryOn') = 'object'
             FROM sessions
             ORDER BY updatedAt DESC, projectId ASC, sessionId ASC",
        )
        .map_err(store::error)?;
    let rows = statement
        .query_map([], |row| {
            // The same fields of a hydrated row, so `restore_may_apply` decides exactly as before.
            let mut runtime = serde_json::Map::new();
            if let Some(id) = row.get::<_, Option<String>>(2)? {
                runtime.insert("accountId".into(), json!(id));
            }
            if row.get::<_, Option<String>>(3)?.is_some() {
                runtime.insert(
                    "accountSlot".into(),
                    row.get::<_, Option<String>>(4)?
                        .map_or(Value::Null, Value::String),
                );
            }
            if row.get::<_, bool>(5)? {
                runtime.insert("accountColor".into(), Value::Null);
            }
            let mut recovery = serde_json::Map::new();
            if row.get::<_, Option<bool>>(6)? == Some(true) {
                recovery.insert("accountWait".into(), json!({}));
            }
            if let Some(status) = row.get::<_, Option<String>>(8)? {
                recovery.insert("status".into(), json!(status));
            }
            runtime.insert("accountRecovery".into(), Value::Object(recovery));
            if row.get::<_, bool>(7)? {
                runtime.insert("accountSuppressedUsageNoticeAt".into(), Value::Null);
            }
            if let Some(phase) = row.get::<_, Option<String>>(9)? {
                runtime.insert("accountSwitch".into(), json!({ "phase": phase }));
            }
            if row.get::<_, Option<bool>>(10)? == Some(true) {
                runtime.insert("quotaLimit".into(), json!({}));
            }
            if row.get::<_, Option<bool>>(11)? == Some(true) {
                runtime.insert(super::carry_on::RUNTIME_KEY.into(), json!({}));
            }
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                json!({ "runtimeSettings": runtime }),
            ))
        })
        .map_err(store::error)?;
    let mut candidates = Vec::new();
    for row in rows {
        let (pid, sid, session) = row.map_err(store::error)?;
        if restore_may_apply(registry, &session) {
            candidates.push((pid, sid));
        }
    }
    Ok(candidates)
}
/// Whether `restore_session` can do anything for this row: each of its steps starts from one of these fields.
///
/// CDXC:AgentProviders 2026-10-23 WHY:
/// The startup pass re-read every session row (10,900 on 2026-10-23) one at a time while holding `accounts.mutations`, so account requests waited out the whole walk after each start, though only about a hundred rows carry anything to repair. Rows without these fields are skipped; the rest are still re-read under the lock before anything is written, as before.
fn restore_may_apply(registry: &Registry, session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    let stale_slot = registry
        .accounts
        .iter()
        .find(|account| runtime["accountId"].as_str() == Some(account.id.as_str()))
        .is_some_and(|account| {
            runtime["accountSlot"] != json!(account.selector)
                || runtime.get("accountColor").is_some()
        });
    stale_slot
        || runtime["accountRecovery"]["accountWait"].is_object()
        || runtime["quotaLimit"].is_object()
        || runtime[super::carry_on::RUNTIME_KEY].is_object()
        || runtime.get("accountSuppressedUsageNoticeAt").is_some()
        || runtime["accountRecovery"]["status"] == "retrying"
        || runtime["accountRecovery"]["status"] == "waiting"
        || matches!(
            runtime["accountSwitch"]["phase"].as_str(),
            Some("switching" | "resuming" | "continuing")
        )
}
/// Startup repair for one session: slot migration, the suppressed usage notice, and a recovery interrupted by the restart.
pub(crate) fn restore_session(
    state: &AppState,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    pid: &str,
    sid: &str,
) -> Result<(), DomainStateError> {
    let Some(mut session) = repo.get_session(pid, sid)? else {
        return Ok(());
    };
    if let Some(account) = registry.accounts.iter().find(|account| {
        session
            .pointer("/runtimeSettings/accountId")
            .and_then(Value::as_str)
            == Some(account.id.as_str())
    }) {
        let mut runtime = session["runtimeSettings"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        runtime.insert("accountSlot".into(), json!(account.selector));
        runtime.remove("accountColor");
        // CDXC:AgentProviders 2026-10-23 WHY:
        // The slot migration rewrote every session bound to a saved account on every gxserver start, closed ones included (1,818 rows on 2026-10-23, all already migrated), which made each start write the whole set and stamp all of them with the start time as `updatedAt`. Only a row the migration actually changes is written now.
        if session["runtimeSettings"].as_object() != Some(&runtime) {
            endpoint::update_session(repo, &session, runtime)?;
            session = repo.get_session(pid, sid)?.unwrap_or(session);
        }
    }
    super::limit_wait::restore(&session);
    super::quota_wait::restore(state, repo, &session);
    if let Some(runtime) = super::carry_on::restore(
        &session,
        crate::computer_startup::ComputerStartupSettings::read(&state.paths).resume_sessions,
    ) {
        endpoint::update_session_changes(repo, &session, &runtime, Map::new())?;
        session = repo.get_session(pid, sid)?.unwrap_or(session);
    }
    if let Some(since) = time(session.pointer("/runtimeSettings/accountSuppressedUsageNoticeAt")) {
        crate::session_chat_notice::suppress_account_usage_notice(pid, sid, since);
    }
    if session
        .pointer("/runtimeSettings/accountRecovery/status")
        .and_then(Value::as_str)
        == Some("retrying")
        // Its next pass goes on where the restart cut it off.
        && !super::long_token::night_cover::owns_recovery(&session)
    {
        let mut recovery = session["runtimeSettings"]["accountRecovery"].clone();
        recovery["status"] = json!("needsAttention");
        recovery["reason"] = json!("Ghostex restarted during a recovery attempt. Check the conversation before continuing.");
        recovery["updatedAt"] = json!(Utc::now().to_rfc3339());
        save(state, repo, &session, recovery)?;
    } else if super::space_hold::is_held(&session) {
        // Its agent never started; the next start says again when it can't.
        super::limit_wait::forget(state, repo, &session);
        save(state, repo, &session, Value::Null)?;
    } else if session
        .pointer("/runtimeSettings/accountRecovery/status")
        .and_then(Value::as_str)
        == Some("waiting")
        && session
            .pointer("/runtimeSettings/accountRecovery/trigger")
            .and_then(Value::as_str)
            == Some("usageLimit")
    {
        // CDXC:AgentProviders 2026-11-14 DECISION in `pause_after_restart`, extended by #812.
        let leaves_alone = repo
            .get_project(pid)?
            .and_then(|project| {
                let provider = launch::provider(&project, &session)?;
                let policy = launch::effective_policy(registry, provider, &session);
                let covered = autopilot_covers_session(state, &project, &session);
                Some(
                    !policy.enabled
                        || (stays_stopped_at_limit(registry, provider, &policy) && !covered),
                )
            })
            .unwrap_or(false);
        // Q3235: with "Resume sessions after a restart" on, the wait carries on without the card.
        let carries_on =
            crate::computer_startup::ComputerStartupSettings::read(&state.paths).resume_sessions;
        if leaves_alone || !carries_on {
            let recovery = if leaves_alone {
                Value::Null
            } else {
                let mut recovery = session["runtimeSettings"]["accountRecovery"].clone();
                pause_after_restart(repo, &session, &mut recovery);
                recovery
            };
            super::limit_wait::forget(state, repo, &session);
            save(state, repo, &session, recovery)?;
            if let Some(row) = repo.get_session(pid, sid)? {
                super::limit_wait::restore(&row);
            }
        } else if let Some(next_at) =
            time(session.pointer("/runtimeSettings/accountRecovery/nextAttemptAt"))
        {
            if next_at > Utc::now() {
                super::api_errors::wake_at(state, pid, sid, next_at);
            }
        }
    } else if matches!(
        session
            .pointer("/runtimeSettings/accountSwitch/phase")
            .and_then(Value::as_str),
        Some("switching" | "resuming" | "continuing")
    ) {
        super::switch_progress::fail(
            state,
            repo,
            &session,
            "Ghostex restarted during the account switch. Retry when you are ready.",
        );
    }
    Ok(())
}
/// Decides what one session needs this pass: nothing, a state update, an account switch, a restart, or a continuation send (the returned plan).
pub(crate) fn plan_session(
    state: &AppState,
    db: &rusqlite::Connection,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    snapshot: &Snapshot,
    detector: &SessionChatOptionDetector,
    old: &Value,
) -> Result<Option<Plan>, DomainStateError> {
    let Some(pid) = old["projectId"].as_str() else {
        return Ok(None);
    };
    let Some(sid) = old["sessionId"].as_str() else {
        return Ok(None);
    };
    if crate::server::stop_all_agents::held(old) {
        return Ok(None);
    }
    if super::space_hold::is_held(old) {
        super::space_hold::pass(state, repo, old)?;
        return Ok(None);
    }
    if old["lifecycleState"].as_str() != Some("running") {
        if old["lifecycleState"].as_str() == Some("sleeping")
            && old
                .pointer("/runtimeSettings/accountRecovery/restartRequired")
                .and_then(Value::as_bool)
                == Some(true)
            && old
                .pointer("/runtimeSettings/accountRecovery/status")
                .and_then(Value::as_str)
                == Some("waiting")
            && time(old.pointer("/runtimeSettings/accountRecovery/nextAttemptAt"))
                .is_none_or(|t| t <= Utc::now())
        {
            let _gate = state.accounts.mutation_gate();
            let Some(row) = repo.get_session(pid, sid)? else {
                return Ok(None);
            };
            if row["lifecycleState"].as_str() != Some("sleeping")
                || row
                    .pointer("/runtimeSettings/accountRecovery/restartRequired")
                    .and_then(Value::as_bool)
                    != Some(true)
            {
                return Ok(None);
            }
            let mut recovery = row["runtimeSettings"]["accountRecovery"].clone();
            match endpoint::cycle(state, repo, &row, "/api/wakeSession") {
                Ok(()) => recovery["restartRequired"] = json!(false),
                Err(e) => {
                    let attempt = recovery["attempt"].as_u64().unwrap_or(0) + 1;
                    recovery["attempt"] = json!(attempt);
                    recovery["reason"] = json!(e.message);
                    recovery["nextAttemptAt"] = json!((Utc::now() + backoff(attempt)).to_rfc3339());
                }
            }
            let row = repo.get_session(pid, sid)?.unwrap_or(row);
            save(state, repo, &row, recovery)?;
        } else if old["lifecycleState"].as_str() == Some("sleeping")
            && super::login_expired::holds_login_expired(old)
        {
            if let Some(provider) = repo
                .get_project(pid)?
                .and_then(|project| launch::provider(&project, old))
            {
                let _ =
                    super::login_expired::release_hold_if_proven(state, db, repo, old, provider)?;
            }
        } else if old["lifecycleState"].as_str() == Some("sleeping") && super::asleep::waits(old) {
            let Some(project) = repo.get_project(pid)? else {
                return Ok(None);
            };
            let Some(provider) = launch::provider(&project, old) else {
                return Ok(None);
            };
            return super::asleep::plan(state, db, repo, snapshot, &project, old, provider);
        }
        return Ok(None);
    }
    let Some(project) = repo.get_project(pid)? else {
        return Ok(None);
    };
    let Some(provider) = launch::provider(&project, old) else {
        return Ok(None);
    };
    // Ahead of the Continue automatically check too: a login a session reported expired marks its account Needs sign-in whatever this session's policy says, and with Continue automatically on moves the session to another ready account.
    if super::login_expired::recover(state, db, repo, snapshot, &project, old, provider)? {
        return Ok(None);
    }
    // Ahead of the Continue automatically check: a disabled login is marked out of automatic switching whatever this session's policy says.
    if super::disabled::recover(state, db, repo, registry, snapshot, &project, old, provider)? {
        return Ok(None);
    }
    // Free a chat held on an expired login once that login is proven to work again, even if its
    // card is gone, Continue automatically was turned off since, or the screen has not been read
    // yet after a restart.
    if super::login_expired::release_hold_if_proven(state, db, repo, old, provider)? {
        return Ok(None);
    }
    let policy = launch::effective_policy(registry, provider, old);
    if !policy.enabled
        || old
            .pointer("/runtimeSettings/accountRecoverySuppressed")
            .and_then(Value::as_bool)
            == Some(true)
    {
        // Explicit "Do nothing" (!policy.enabled) wins over Autopilot (including hub sessions):
        // clear any stale usage-limit wait left from before the policy was turned off.
        if !policy.enabled
            && old
                .pointer("/runtimeSettings/accountRecovery/trigger")
                .and_then(Value::as_str)
                == Some("usageLimit")
            && matches!(
                old.pointer("/runtimeSettings/accountRecovery/status")
                    .and_then(Value::as_str),
                Some("waiting" | "paused")
            )
        {
            let _gate = state.accounts.mutation_gate();
            if let Some(session) = repo.get_session(pid, sid)? {
                let current_policy =
                    launch::effective_policy(&store::read(db)?, provider, &session);
                if !current_policy.enabled {
                    super::limit_wait::forget(state, repo, &session);
                    save(state, repo, &session, Value::Null)?;
                }
            }
        }
        return Ok(None);
    }
    let detection = detector.detect_blocking(pid, sid, Some(provider.id()), false);
    if !detection.captured {
        return Ok(None);
    }
    let _gate = state.accounts.mutation_gate();
    let Some(session) = repo.get_session(pid, sid)? else {
        return Ok(None);
    };
    if session["lifecycleState"].as_str() != Some("running")
        || session
            .pointer("/runtimeSettings/accountRecoverySuppressed")
            .and_then(Value::as_bool)
            == Some(true)
    {
        return Ok(None);
    }
    let registry = store::read(db)?;
    let autopilot_covered = autopilot_covers_session(state, &project, &session);
    let policy = launch::effective_policy(&registry, provider, &session);
    if !policy.enabled {
        if session
            .pointer("/runtimeSettings/accountRecovery/trigger")
            .and_then(Value::as_str)
            == Some("usageLimit")
            && matches!(
                session
                    .pointer("/runtimeSettings/accountRecovery/status")
                    .and_then(Value::as_str),
                Some("waiting" | "paused")
            )
        {
            super::limit_wait::forget(state, repo, &session);
            save(state, repo, &session, Value::Null)?;
        }
        return Ok(None);
    }
    let mut recovery = session
        .pointer("/runtimeSettings/accountRecovery")
        .cloned()
        .unwrap_or(Value::Null);
    let now = Utc::now();
    if recovery["status"].as_str() == Some("needsAttention") {
        return Ok(None);
    }
    if recovery["status"].as_str() == Some("retrying") {
        return Ok(None);
    }
    let has_to_go_on = super::refused_request::still_has_to_go_on(&recovery, || {
        crate::session_chat_notice_progress::last_answer_at(&session)
    });
    if recovery["status"].as_str() == Some("waiting")
        && !has_to_go_on
        && (crate::session_chat_notice_progress::has_cleared_error(state, pid, sid)
            || super::limit_hold::answered_since(&session))
        && crate::session_chat_options::cached_session_chat_terminal_notice(state, pid, sid)
            .filter(|notice| !notice.passive_account_removed && !super::next_model::is_card(notice))
            .is_none()
    {
        recovery["status"] = json!("resumed");
        recovery["reason"] = json!("The agent is responding again.");
        recovery["nextAttemptAt"] = Value::Null;
        recovery["updatedAt"] = json!(now.to_rfc3339());
        save(state, repo, &session, recovery.clone())?;
        crate::server::request_report_retry(&(pid.to_string(), sid.to_string()));
    }
    // CDXC:AgentProviders 2026-09-11 WHY:
    // The screen keeps the finished turn's rows, and the activity detector still classifies them: the last `⏺` message, the tool gutter that holds the limit text itself, a "done" status row.
    // The chat hides those behind the hook-derived working flag; this pass read the raw value, took the idle screen for progress and never recovered a session whose limit arrived mid-turn.
    // Activity counts as progress only while the session is working, or while Claude compacts, which the hooks do not report.
    let working =
        crate::presentation::presentation_activity(&session, &now.to_rfc3339()) == "working";
    let live_activity = detection.activity.as_ref().is_some_and(|activity| {
        working
            || activity.kind
                == crate::session_chat_terminal_activity::SESSION_CHAT_ACTIVITY_COMPACTING
    });
    // A visible limit has already passed transcript-progress and account-switch
    // suppression. Leftover tool rows and a working hook cannot overrule it.
    let usage_limit = detection.notice.as_ref().is_some_and(|notice| {
        notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT
    });
    // Q3228: a wait paused by a restart sends nothing; it ends once the agent works again (the
    // user continued it), or through its card (Continue, Not now).
    if recovery["status"].as_str() == Some("paused") {
        if !usage_limit && working {
            save(state, repo, &session, Value::Null)?;
        }
        return Ok(None);
    }
    if !usage_limit
        && (live_activity || (working && !detection.notice.as_ref().is_some_and(retryable)))
    {
        // A failed-episode marker alone is no recovery to report progress on.
        if recovery["status"].is_string() {
            if let Some(since) = time(recovery.get("healthySince")) {
                if now - since >= chrono::Duration::minutes(1) {
                    recovery["attempt"] = json!(0);
                    recovery["status"] = json!("resumed");
                    recovery["reason"] = json!("The agent is making progress again.");
                    recovery["nextAttemptAt"] = Value::Null;
                    if let Some(fields) = recovery.as_object_mut() {
                        fields.remove("noticeDetectedAt");
                        fields.remove("noticeEvidence");
                        fields.remove("noticeResetAt");
                        fields.remove("autopilotResetWait");
                    }
                }
            } else {
                recovery["healthySince"] = json!(now.to_rfc3339());
            }
            save(state, repo, &session, recovery)?;
        }
        return Ok(None);
    }
    if detection.prompt.is_some()
        || crate::session_chat_send::transcript_pending_question_prompt(&session).is_some()
    {
        return Ok(None);
    }
    // Claude records a failed call itself, which the screen list can miss; a screen notice that
    // is retryable or blocks the input still comes first (api_errors.rs).
    let transcript_failure = (provider == Provider::Claude)
        .then(|| super::api_errors::claude_open_failure(&session))
        .flatten();
    let notice =
        match crate::session_chat_options::cached_session_chat_terminal_notice(state, pid, sid)
            .filter(|notice| !notice.passive_account_removed && !super::next_model::is_card(notice))
        {
            // Its card asks the user for Restart. An open API failure in the transcript must not
            // plan a wait either, or the queued message says it waits for the account.
            Some(notice) if notice.exited_again() => return Ok(None),
            Some(notice) if retryable(&notice) || notice.blocks_input() => Some(notice),
            other => transcript_failure
                .as_ref()
                .map(super::api_errors::OpenFailure::notice)
                .or(other),
        };
    let Some(mut notice) = notice else {
        // A chat that slept through its wait and is awake again shows no sign of the limit.
        if !working && super::asleep::waits(&session) {
            drop(_gate);
            return super::asleep::plan(state, db, repo, snapshot, &project, &session, provider);
        }
        if has_to_go_on && time(recovery.get("nextAttemptAt")).is_none_or(|at| at <= now) {
            let attempts = recovery["attempt"].as_u64().unwrap_or(0);
            return claim_continuation(state, repo, db, &session, recovery, attempts, now);
        }
        return Ok(None);
    };
    // CDXC:AgentProviders 2026-09-11 WHY:
    // Restored sessions can display a saved login through its configured home without a persisted accountId. Checking only that field delayed their first usage-limit switch by five minutes even when another account was ready.
    // Use the same identity as the account panel, exclude it from candidates, and let an available replacement release that initial wait. Failed switch attempts still keep their retry backoff.
    let current_id = super::session_identity::display_account_id(
        &registry,
        provider,
        &session,
        &state.paths.home_dir,
    )
    .map(str::to_string);
    let model = detection
        .options
        .as_ref()
        .and_then(|o| o.selection.model.as_ref())
        .map(|m| m.value.clone())
        .or_else(|| super::reset_used::session_model(&session).map(str::to_string))
        .unwrap_or_default();
    // CDXC:AgentProviders 2026-11-26 WHY: GitHub #770: Native Claude chats on an account at its
    // weekly limit ended on an error recovery did not recognise, and it sent "Continue" on that
    // same full account five times over an hour instead of switching. An agent error from a
    // session whose account reads 100% in a window this model uses, with that window's reset
    // still ahead, is that limit whatever its wording: it is handled as one, so the session moves
    // to an account with room (or waits for the reset) instead of retrying where it cannot run.
    if notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_ERROR
        && !notice.account_disabled()
        && snapshot.accounts.iter().any(|account| {
            Some(endpoint::account_id(account).as_str()) == current_id.as_deref()
                && super::wake_account::at_limit(account, &model, now)
        })
    {
        notice.kind = crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT.to_string();
        notice.title = "Usage limit reached".to_string();
    }
    // CDXC:AgentProviders 2026-12-25 WHY:
    // A Native chat's notice calls every failure it has no better name for an `agentError`, a busy or failing service included, so whether that failure got the quick tries depended on which was read first: the transcript, or a screen reading that already held the notice. Most lost, waited five minutes and showed no countdown. The words are compared because an `agentError` can also be news the failed call does not tell.
    if provider == Provider::Claude
        && notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_AGENT_ERROR
    {
        let told = notice.details.as_deref().map(str::trim);
        let same = |failure: &super::api_errors::OpenFailure| told == Some(failure.text.as_str());
        if let Some(failure) = transcript_failure.as_ref().filter(|failure| same(failure)) {
            notice = failure.notice();
        } else {
            match super::api_errors::native_last_call(pid, sid) {
                Some(super::api_errors::NativeCall::Failed(failure)) if same(&failure) => {
                    notice = failure.notice();
                }
                // The reading is from before the try that is running now: nothing failed since.
                Some(super::api_errors::NativeCall::NoError) => return Ok(None),
                _ => {}
            }
        }
    }
    // A disabled account that disabled.rs did not act on is not retried here: the same login refuses every continuation.
    if !retryable(&notice)
        || notice.account_disabled()
        || (notice.kind != "usageLimit" && !policy.retry_errors)
    {
        if !recovery.is_null() && recovery["status"].as_str() == Some("waiting") {
            recovery["status"] = json!("needsAttention");
            recovery["reason"] = json!(notice.title);
            recovery["updatedAt"] = json!(now.to_rfc3339());
            save(state, repo, &session, recovery)?;
        } else if policy.enabled
            && retryable(&notice)
            && !notice.account_disabled()
            && matches!(
                notice.kind.as_str(),
                crate::session_chat_notice::SESSION_CHAT_NOTICE_STREAM_ERROR | "agentError"
            )
        {
            // An error recovery never retries because retries are off, whatever an earlier
            // recovery that ended left behind: announced once.
            super::api_errors::announce_episode_for(state, repo, &session, |recovery| {
                super::refused_request::note_reason(recovery, &notice)
            })?;
        }
        return Ok(None);
    }
    if notice.chat_full() {
        use super::refused_request::FullChat;
        let answered_at = crate::session_chat_notice_progress::last_answer_at(&session);
        return match super::refused_request::plan_full_chat(
            &session,
            &recovery,
            &notice,
            answered_at,
            now,
        ) {
            FullChat::Wait => Ok(None),
            FullChat::Stop(stopped) => {
                save(state, repo, &session, stopped)?;
                Ok(None)
            }
            FullChat::Compact(next) => {
                let attempts = next["attempt"].as_u64().unwrap_or(0);
                claim_continuation(state, repo, db, &session, next, attempts, now)
            }
        };
    }
    if notice.refused.is_some() {
        let answered_at = crate::session_chat_notice_progress::last_answer_at(&session);
        if let Some(stopped) =
            super::refused_request::give_up_on_refusal(&mut recovery, &notice, answered_at, now)
        {
            save(state, repo, &session, stopped)?;
            return Ok(None);
        }
    }
    // Q3227 & GitHub #812: with no saved account on Switch accounts, Autopilot-off stays stopped
    // at the agent's own limit notice (and clears any wait left from before Autopilot turned off).
    // When Autopilot covers this session and the limit message names a reset time, schedule a
    // carry-on right after that reset (+ small margin). Explicit "Do nothing" (!policy.enabled)
    // already returned above so it always wins over Autopilot.
    // A session on a CLIProxyAPI hub (accounts/hub/) waits for the hub whatever accounts are saved.
    let hub_id = old
        .pointer(&format!(
            "/runtimeSettings/{}",
            super::hub::launch::RUNTIME_KEY
        ))
        .and_then(Value::as_str);
    let transcript_limit_at = crate::session_chat_notice_progress::usage_limit_error_at(pid, sid);
    let notice_reset = (notice.kind == "usageLimit")
        .then(|| {
            crate::session_chat_notice::parse_notice_reset_at(&notice, transcript_limit_at, now)
        })
        .flatten();
    let limited_at =
        transcript_limit_at.or_else(|| time(Some(&Value::from(notice.detected_at.as_str()))));
    let old_resumed_limit = notice.kind == "usageLimit"
        && recovery["status"].as_str() == Some("resumed")
        && recovery["trigger"].as_str() == Some("usageLimit")
        && time(recovery.get("lastAttemptAt")).is_some_and(|tried| {
            transcript_limit_at.is_some_and(|at| at < tried)
                && now - tried < chrono::Duration::minutes(10)
        });
    // Record live usage-limit refusals against the account actually running this session BEFORE
    // `stays_stopped` returns early, so an account's real limit always beats an older,
    // better-looking reading even when auto-switching is off or only one account is saved.
    let running_id = super::session_identity::running_account_id(
        &registry,
        provider,
        &session,
        &state.paths.home_dir,
    )
    .map(str::to_string);
    let mut refusal_recorded = false;
    if notice.kind == "usageLimit"
        && hub_id.is_none()
        && !old_resumed_limit
        && session
            .pointer("/runtimeSettings/accountSwitchAttempt")
            .is_none()
    {
        if let (Some(id), Some(at), Some(reset)) = (
            running_id.as_deref(),
            limited_at,
            notice_reset.map(|reset| reset.at).filter(|at| *at > now),
        ) {
            // After a switch the notice of the account it left stays in sight for a while.
            let since_switch = time(session.pointer("/runtimeSettings/accountSwitch/updatedAt"))
                .is_none_or(|switched| at > switched);
            if since_switch {
                let notice_text = [
                    Some(notice.title.as_str()),
                    notice.detail.as_deref(),
                    notice.details.as_deref(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
                refusal_recorded = super::live_usage::refused_with_notice(
                    Some(state),
                    provider,
                    id,
                    &model,
                    &notice_text,
                    at,
                    reset,
                );
            }
        }
    }
    let updated_snapshot;
    let snapshot = if refusal_recorded {
        updated_snapshot = state.accounts.snapshot();
        &updated_snapshot
    } else {
        snapshot
    };
    let stays_stopped = stays_stopped_at_limit(&registry, provider, &policy);
    // A coordinator's thread with a list goes on with its next model without a saved account too,
    // or says on its card why it doesn't (next_model.rs).
    let has_a_say = notice.kind == "usageLimit"
        && hub_id.is_none()
        && stays_stopped
        && super::next_model::has_a_say(repo, &session);
    let autopilot_reset_wait = notice.kind == "usageLimit"
        && hub_id.is_none()
        && (autopilot_covered || has_a_say)
        && notice_reset.is_some()
        && stays_stopped;
    if notice.kind == "usageLimit" && hub_id.is_none() && stays_stopped && !autopilot_reset_wait {
        if recovery["trigger"].as_str() == Some("usageLimit") {
            super::limit_wait::forget(state, repo, &session);
            save(state, repo, &session, Value::Null)?;
        }
        return Ok(None);
    }
    // CDXC:AgentProviders 2026-11-13 WHY: GitHub #595: a Codex that quit before its first message
    // has no conversation, so recovery could only withhold its Continue (recovery_conversation.rs,
    // GitHub #366), yet its "waiting" record held the queue: on a throwaway Windows server the
    // message the user sent after the quit sat queued behind it although the send had already
    // restarted Codex. No recovery starts for such an exit; the card's Restart and the send heal
    // (send_heal.rs) bring the agent back.
    if notice.kind == "agentExited"
        && recovery.is_null()
        && super::recovery_conversation::withhold_continue(
            &mut Value::Null,
            &project,
            &session,
            &crate::agents::read_agent_settings(db)?,
        )
    {
        return Ok(None);
    }
    // The limit stays in sight until the agent answers the Continue it was sent: not a new one.
    if old_resumed_limit {
        return Ok(None);
    }
    let connection_error =
        notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_STREAM_ERROR;
    // The last continuation was answered: what still looks like a failure is the old one.
    if connection_error
        && recovery["status"].as_str() == Some("resumed")
        && super::api_errors::last_try_answered(pid, sid, time(recovery.get("lastAttemptAt")))
    {
        return Ok(None);
    }
    // The API answered after the last try: that try worked, so this is a new failure and the quick tries start over.
    let answered_since_last_try = recovery["status"].as_str() == Some("resumed")
        && transcript_failure.as_ref().is_some_and(|failure| {
            failure.replied_at_ms.is_some_and(|replied| {
                time(recovery.get("lastAttemptAt"))
                    .is_none_or(|tried| replied > tried.timestamp_millis())
            })
        });
    let attempts = if answered_since_last_try {
        0
    } else {
        recovery["attempt"].as_u64().unwrap_or(0)
    };
    // CDXC:AgentProviders 2026-11-18 WHY: a hub refusing with every account cooling down names when
    // one has room again ("reset after 1h10m0s", or `reset_seconds` in the body Codex shows), so the
    // wait lasts until then instead of the usual 5 to 60 minutes; without it, the hub's pool says
    // when its first account frees up (accounts/hub/cooldown.rs, `pool_free_at`).
    let hub_reset_at = (notice.kind == "usageLimit")
        .then(|| super::hub::cooldown::reset_after_notice(&notice, hub_id, provider, now))
        .flatten();
    let message_resume_at = (notice.kind == "usageLimit" && hub_reset_at.is_none())
        .then(|| notice_reset.map(notice_reset_resume_at))
        .flatten();
    let network_outage = connection_error
        && (notice
            .detail
            .as_deref()
            .is_some_and(super::api_errors::is_network_outage_error)
            || notice
                .details
                .as_deref()
                .is_some_and(super::api_errors::is_network_outage_error)
            || transcript_failure
                .as_ref()
                .is_some_and(|failure| super::api_errors::is_network_outage_error(&failure.text)));
    if network_outage && super::api_errors::outage_backoff(attempts).is_none() {
        let paused = json!({
            "status": "paused",
            "reason": "Paused automatic retries after 3 network/DNS errors. Send a message or retry once online.",
            "trigger": notice.kind,
            "attempt": attempts,
            "nextAttemptAt": Value::Null,
            "updatedAt": now.to_rfc3339(),
            "lastAttemptAt": recovery["lastAttemptAt"],
            "errorText": notice.detail,
            "pausedForOutage": true,
        });
        save(state, repo, &session, paused)?;
        return Ok(None);
    }
    let delay = if let Some(at) = hub_reset_at {
        (at - now).max(chrono::Duration::minutes(1))
    } else if let Some(at) = message_resume_at {
        (at - now).max(chrono::Duration::zero())
    } else if network_outage {
        super::api_errors::outage_backoff(attempts)
            .unwrap_or_else(|| super::api_errors::error_backoff(attempts))
    } else if connection_error {
        super::api_errors::error_backoff(attempts)
    } else {
        backoff(attempts)
    };
    let selection = detection.options.as_ref().map(|o| &o.selection);
    let effort = selection
        .and_then(|s| s.effort.as_ref())
        .map(|e| e.value.clone())
        .unwrap_or_default();
    let model_label = super::model_fallback::model_label(
        &model,
        selection
            .and_then(|s| s.model.as_ref())
            .map(|m| m.label.as_str()),
    );
    // A workspace that pins one or more accounts keeps automatic usage-limit moves inside
    // that workspace's pool (never crossing into another workspace's accounts); GBot API chats
    // and Help chats stay outside workspace pools.
    let workspace_pool = super::workspace_pool::session_pool(db, &project, &session, provider);
    // A session on its own login keeps waiting for its limit to reset instead of moving to an account (CDXC:AgentProviders 2026-10-09 in launch.rs).
    let target = if notice.kind == "usageLimit"
        && policy.enabled
        && policy.at_limit == LimitAction::Switch
        && !launch::session_uses_own_login(provider, &session)
    {
        switch_target_in_pool(
            &registry,
            snapshot,
            provider,
            current_id.as_deref(),
            &model,
            policy.priority,
            &session,
            workspace_pool.as_deref(),
        )
    } else {
        SwitchTarget::None
    };
    let switch_account = match &target {
        SwitchTarget::Move(id) => Some(id.clone()),
        _ => None,
    };
    // No account has room for the session's Fable: the strongest Opus on an account with room for
    // it, which the session continues on by itself when the setting allows and the card offers as
    // its button otherwise (model_fallback.rs). A model change already waiting is that same step
    // still on its way, so it is not taken twice.
    let alternative = (matches!(target, SwitchTarget::None)
        && notice.kind == "usageLimit"
        && policy.enabled
        && policy.at_limit == LimitAction::Switch
        && !launch::session_uses_own_login(provider, &session))
    .then(|| {
        super::model_fallback::alternative_in_pool(
            &registry,
            snapshot,
            provider,
            current_id.as_deref(),
            &model,
            &effort,
            policy.priority,
            &session,
            workspace_pool.as_deref(),
        )
    })
    .flatten();
    // A coordinator's thread goes on with the next model of its list, or says why it doesn't.
    let list_accounts = super::next_model::Accounts {
        registry: &registry,
        snapshot,
        provider,
        current: current_id.as_deref(),
        priority: policy.priority,
        pool: workspace_pool.as_deref(),
    };
    // The account it is on has room again (the limit reset while it waited for the user, or while
    // the computer slept): it continues there.
    let own_room = match snapshot
        .accounts
        .iter()
        .find(|a| Some(endpoint::account_id(a).as_str()) == current_id.as_deref())
    {
        Some(account) => {
            has_room(account, &model, limited_at, now)
                || limit_ran_out(account, &model, limited_at, message_resume_at, now)
        }
        None => message_resume_at.is_some_and(|at| at <= now),
    };
    let mut next_model = if matches!(target, SwitchTarget::None)
        && !own_room
        && notice.kind == "usageLimit"
        && policy.enabled
        && policy.at_limit == LimitAction::Switch
    {
        super::next_model::next(state, repo, &session, &model, Some(&list_accounts))?
    } else {
        super::next_model::Next::Nothing
    };
    if matches!(next_model, super::next_model::Next::Moving) {
        return Ok(None);
    }
    if let super::next_model::Next::Go(steps) = next_model {
        super::limit_wait::forget(state, repo, &session);
        let from = model_label.as_deref();
        let accounts = Some(&list_accounts);
        let again = message_resume_at.unwrap_or(now + chrono::Duration::minutes(5));
        let waiting = super::next_model::Waiting {
            recovery: json!({
                "status": "waiting",
                "reason": notice.title,
                "trigger": notice.kind,
                "attempt": attempts,
                "nextAttemptAt": again.to_rfc3339(),
                "updatedAt": now.to_rfc3339(),
                "errorText": notice.detail,
                "noticeDetectedAt": notice.detected_at,
                "noticeEvidence": notice.details,
                "noticeResetAt": notice_reset.map(|reset| reset.at.to_rfc3339()),
            }),
            ..Default::default()
        };
        if super::next_model::go(
            state, repo, &project, &session, from, accounts, steps, waiting,
        )? {
            return Ok(None);
        }
        next_model = super::next_model::Next::Nothing;
    }
    let fall_back = alternative.as_ref().filter(|_| {
        !next_model.keeps_model()
            && super::model_fallback::enabled(state)
            && crate::session_chat_model_selection::read_pending(db, pid, sid)
                .is_none_or(|pending| pending.state == "failed")
    });
    // One carry-on per limit episode: if we already sent Continue for this exact banner and it is
    // still sitting in scrollback before a new turn clears it, do not send a second Continue.
    if notice.kind == "usageLimit"
        && hub_id.is_none()
        && switch_account.is_none()
        && fall_back.is_none()
        && (current_id.is_none() || autopilot_reset_wait)
        && recovery["status"].as_str() == Some("resumed")
        && recovery["trigger"].as_str() == Some("usageLimit")
        && (recovery["noticeDetectedAt"].as_str() == Some(notice.detected_at.as_str())
            || (notice.details.is_some()
                && recovery["noticeEvidence"].as_str() == notice.details.as_deref()
                && time(recovery.get("lastAttemptAt"))
                    .is_some_and(|tried| now - tried < chrono::Duration::hours(1))))
    {
        return Ok(None);
    }
    let exact_next_at = hub_reset_at
        .map(|at| at.max(now + chrono::Duration::minutes(1)))
        .or_else(|| {
            message_resume_at.map(|at| {
                // Refused again although the named time has passed: not one Continue after another.
                let earliest = if attempts > 0 && at <= now {
                    now + backoff(attempts)
                } else {
                    now
                };
                at.max(earliest)
            })
        })
        .unwrap_or_else(|| now + delay);
    let same_waiting_notice = recovery["status"].as_str() == Some("waiting")
        && (message_resume_at.is_none()
            || recovery["noticeDetectedAt"].as_str() == Some(notice.detected_at.as_str())
            || (notice.details.is_some()
                && recovery["noticeEvidence"].as_str() == notice.details.as_deref()));
    if recovery.is_null() || !same_waiting_notice {
        let last_attempt_at = recovery["lastAttemptAt"].clone();
        let previous = std::mem::take(&mut recovery);
        recovery = json!({"status":"waiting","reason":notice.title,"trigger":notice.kind,"attempt":attempts,"nextAttemptAt":exact_next_at.to_rfc3339(),"updatedAt":now.to_rfc3339(),"lastAttemptAt":last_attempt_at,"errorText":notice.detail});
        super::refused_request::carry_over(&previous, &mut recovery, &notice);
        if let Some(reset) = notice_reset {
            recovery["noticeDetectedAt"] = json!(notice.detected_at);
            recovery["noticeEvidence"] = json!(notice.details);
            recovery["noticeResetAt"] = json!(reset.at.to_rfc3339());
        }
        if autopilot_reset_wait {
            recovery["autopilotResetWait"] = json!(true);
        }
        // Right after a Continue: the chat waits for the time the agent named, or for another account.
        if attempts > 0
            && hub_id.is_none()
            && policy.enabled
            && policy.at_limit == LimitAction::Switch
            && message_resume_at.is_some()
        {
            recovery["waitsForNamedReset"] = json!(true);
        }
        if connection_error {
            super::api_errors::wake_at(state, pid, sid, exact_next_at);
        } else if message_resume_at.is_some()
            && (current_id.is_none() || autopilot_reset_wait)
            && switch_account.is_none()
            && exact_next_at > now
        {
            super::api_errors::wake_at(state, pid, sid, exact_next_at);
        }
        if notice.kind == "usageLimit"
            && policy.enabled
            && (current_id.is_some() || switch_account.is_some())
            && attempts == 0
        {
            recovery["nextAttemptAt"] = json!(now.to_rfc3339());
        }
        save(state, repo, &session, recovery.clone())?;
    }
    // A second limit in a row waits until the time the agent named, or until another account has
    // room. In a chat of a Space that is only until a reading says its account is full: then the
    // chat asks, or moves inside the Space.
    let named_reset_wait = recovery["waitsForNamedReset"] == json!(true);
    let space_asks = notice.kind == "usageLimit"
        && policy.enabled
        && policy.at_limit == LimitAction::Switch
        && recovery["accountWait"].is_null()
        && workspace_pool.as_ref().is_some_and(|pool| {
            super::space_pool::is_used_up(pool, snapshot, current_id.as_deref(), &model, now)
        });
    if time(recovery.get("nextAttemptAt")).is_some_and(|t| t > now)
        && !(attempts == 0 && switch_account.is_some())
        && !(named_reset_wait && (switch_account.is_some() || fall_back.is_some()))
        && !space_asks
    {
        // Q3229: a usage-limit wait that no every-account-full card covers (Wait for reset, or a
        // login Ghostex does not track) shows on the limit card when it will continue, with Stop.
        let next_at = time(recovery.get("nextAttemptAt"));
        if notice.kind == "usageLimit"
            && (policy.at_limit == LimitAction::Wait
                || current_id.is_none()
                || autopilot_reset_wait
                || named_reset_wait)
            && super::limit_wait::enter_reset(
                state,
                repo,
                &session,
                &mut recovery,
                next_at,
                &next_model,
            )
        {
            save(state, repo, &session, recovery)?;
        }
        return Ok(None);
    }
    // A try the agent's screen would refuse (a popup, a dialog, a question) never reaches it, so
    // a connection error waits here without spending a try, looking again every few seconds.
    if connection_error {
        if let Some(block) = super::api_errors::screen_block(&detection, &session) {
            if recovery["blockedBy"].as_str() != Some(block.as_str()) {
                super::api_errors::mark_blocked(&mut recovery, &block, now);
                save(state, repo, &session, recovery)?;
            }
            super::api_errors::wake_at(
                state,
                pid,
                sid,
                now + chrono::Duration::from_std(super::api_errors::BLOCKED_RECHECK)
                    .unwrap_or_default(),
            );
            return Ok(None);
        }
        super::api_errors::clear_blocked(&mut recovery);
    }
    // A try sent while the API host cannot be reached fails the same way and spends a try for
    // nothing, so a connection error waits here, looking again every few seconds.
    if connection_error {
        if !super::api_errors::api_reachable(&session) {
            if recovery["waitingForNetwork"] != true {
                recovery["waitingForNetwork"] = json!(true);
                recovery["updatedAt"] = json!(now.to_rfc3339());
                save(state, repo, &session, recovery)?;
            }
            super::api_errors::wake_at(
                state,
                pid,
                sid,
                now + chrono::Duration::from_std(super::api_errors::NETWORK_RECHECK)
                    .unwrap_or_default(),
            );
            return Ok(None);
        }
        if let Some(fields) = recovery.as_object_mut() {
            fields.remove("waitingForNetwork");
        }
    }
    let mut session = session;
    if notice.kind == "usageLimit" {
        let current = snapshot
            .accounts
            .iter()
            .find(|a| Some(endpoint::account_id(a).as_str()) == current_id.as_deref());
        if let Some(id) = switch_account {
            if let Err(error) = endpoint::select(
                state,
                repo,
                &registry,
                snapshot,
                &project,
                &session,
                Some(&id),
                super::continuation::SwitchSource::Automatic,
            ) {
                recovery["reason"] = json!(error.message);
                recovery["nextAttemptAt"] = json!((now + backoff(attempts)).to_rfc3339());
                recovery["attempt"] = json!(attempts + 1);
                recovery["waitsForNamedReset"] = Value::Null;
                session = repo.get_session(pid, sid)?.unwrap_or(session);
                recovery["restartRequired"] =
                    json!(session["lifecycleState"].as_str() == Some("sleeping"));
                save(state, repo, &session, recovery)?;
                return Ok(None);
            }
            // The switch owns its one-shot dot; do not also send the generic recovery prompt.
            endpoint::publish(state, repo, &session)?;
            return Ok(None);
        } else if let Some(alternative) = fall_back {
            if let Err(error) = super::model_fallback::continue_with(
                state,
                repo,
                &registry,
                snapshot,
                &project,
                &session,
                alternative,
                model_label.as_deref(),
                super::continuation::SwitchSource::Automatic,
            ) {
                session = repo.get_session(pid, sid)?.unwrap_or(session);
                recovery["reason"] = json!(error.message);
                recovery["nextAttemptAt"] = json!((now + backoff(attempts)).to_rfc3339());
                recovery["attempt"] = json!(attempts + 1);
                recovery["waitsForNamedReset"] = Value::Null;
                save(state, repo, &session, recovery)?;
                return Ok(None);
            }
            endpoint::publish(state, repo, &session)?;
            return Ok(None);
        } else if !current.is_some_and(|a| {
            has_room(a, &model, limited_at, now)
                || limit_ran_out(a, &model, limited_at, message_resume_at, now)
        }) {
            let reset = current
                .and_then(|a| {
                    a.limits()
                        .filter(|w| relevant(w, &model) && w.used_percent >= 100.)
                        .filter_map(|w| {
                            time(
                                w.resets_at
                                    .as_ref()
                                    .map(|s| Value::String(s.clone()))
                                    .as_ref(),
                            )
                        })
                        .max()
                })
                .or(message_resume_at);
            let held_back = match &target {
                SwitchTarget::HeldBack { name, left_at, .. } => Some(format!(
                    "Waiting for a new usage reading of {name} before moving back to it: this session left it at {}.",
                    crate::clock_text::moment(&left_at.with_timezone(&chrono::Local), "{time}")
                )),
                _ => None,
            };
            let reason = if let Some(held_back) = held_back.as_deref() {
                held_back
            } else if current_id.is_none() && autopilot_reset_wait {
                "Continuing after the usage limit reset."
            } else if policy.at_limit == LimitAction::Switch {
                super::limit_wait::NO_ROOM
            } else {
                "Waiting for this account's usage to reset."
            };
            // Once per wait: the 30-second passes re-save the same reason. The 2026-10-11 G9ow7 delay left nothing in gxserver.jsonl to say which account readings held the switch back.
            if policy.at_limit == LimitAction::Switch
                && !(current_id.is_none() && autopilot_reset_wait)
                && recovery["reason"] != reason
            {
                let candidates: Vec<Value> = registry
                    .accounts
                    .iter()
                    .filter(|a| {
                        a.provider == provider
                            && a.takes_chats()
                            && super::workspace_pool::in_pool(&a.id, workspace_pool.as_deref())
                    })
                    .map(|a| {
                        let found = snapshot
                            .accounts
                            .iter()
                            .find(|d| endpoint::account_id(d) == a.id);
                        json!({
                            "slot": a.selector,
                            "current": Some(a.id.as_str()) == current_id.as_deref(),
                            "status": found.map(|d| d.status.as_str()),
                            "usageError": found.and_then(|d| d.usage_error.as_deref()),
                            "usageUpdatedAt": found.and_then(|d| d.usage_updated_at.as_deref()),
                            "maxUsedPercent": found.map(|d| d.limits().filter(|w| relevant(w, &model)).map(|w| w.used_percent).fold(0f64, f64::max)),
                            "heldBackUntilNewReading": matches!(&target, SwitchTarget::HeldBack { id, .. } if *id == a.id),
                        })
                    })
                    .collect();
                log(
                    state,
                    LogLevel::Warn,
                    if held_back.is_some() {
                        "accountRecoveryWaitingForReading"
                    } else {
                        "accountRecoveryNoAccountWithRoom"
                    },
                    None,
                    json!({ "projectId": pid, "sessionId": sid, "model": model, "leftAt": left_account(&session).map(|(_, at)| at.to_rfc3339()), "accounts": candidates }),
                );
            }
            recovery["reason"] = json!(reason);
            recovery["nextAttemptAt"] = json!(reset
                .filter(|t| *t > now)
                .map(|t| if policy.at_limit == LimitAction::Switch {
                    t.min(now + chrono::Duration::minutes(2))
                } else {
                    t
                })
                .unwrap_or(
                    now + if reset.is_some_and(|t| now - t < chrono::Duration::minutes(10)) {
                        // The limit has just reset: its next reading is a minute or two away.
                        chrono::Duration::minutes(1)
                    } else {
                        backoff(attempts)
                    },
                )
                .to_rfc3339());
            // An untracked default login has no trustworthy quota reading. Retry it conservatively rather than inventing an available percentage.
            if current_id.is_some() {
                // Not the every-account-full card: an account has room, it only needs a newer reading.
                if policy.at_limit == LimitAction::Switch && held_back.is_none() {
                    let mut wait = super::limit_wait::describe_in_pool(
                        &registry,
                        snapshot,
                        provider,
                        current_id.as_deref(),
                        &model,
                        model_label.as_deref(),
                        next_model.offers_same_agent().or(alternative.as_ref()),
                        workspace_pool.as_deref(),
                        now,
                    );
                    super::next_model::add_card_facts(&mut wait, &next_model);
                    if let Some(pool) = &workspace_pool {
                        super::space_pool::add_card_facts(
                            &mut wait,
                            &registry,
                            snapshot,
                            provider,
                            current_id.as_deref(),
                            &model,
                            pool,
                        );
                    }
                    super::limit_wait::enter_in_pool(
                        state,
                        repo,
                        &session,
                        &mut recovery,
                        wait,
                        provider,
                        workspace_pool.as_ref(),
                    );
                }
                save(state, repo, &session, recovery)?;
                return Ok(None);
            }
        }
    }
    if notice.kind == "agentExited"
        || (notice.kind == "usageLimit"
            && notice.blocks_input()
            && session["runtimeSettings"]["accountId"] == old["runtimeSettings"]["accountId"])
    {
        // CDXC:AgentProviders 2026-10-31: a session id is not a conversation (GitHub #366); see recovery_conversation.rs.
        if super::recovery_conversation::withhold_continue(
            &mut recovery,
            &project,
            &session,
            &crate::agents::read_agent_settings(db)?,
        ) {
            save(state, repo, &session, recovery)?;
            return Ok(None);
        }
        recovery["restartRequired"] = json!(true);
        save(state, repo, &session, recovery.clone())?;
        if let Err(e) = endpoint::cycle(state, repo, &session, "/api/sleepSession")
            .and_then(|_| endpoint::cycle(state, repo, &session, "/api/wakeSession"))
        {
            session = repo.get_session(pid, sid)?.unwrap_or(session);
            recovery["reason"] = json!(e.message);
            recovery["attempt"] = json!(attempts + 1);
            recovery["nextAttemptAt"] = json!((now + backoff(attempts + 1)).to_rfc3339());
            save(state, repo, &session, recovery)?;
            return Ok(None);
        }
        session = repo.get_session(pid, sid)?.unwrap_or(session);
    }
    claim_continuation(state, repo, db, &session, recovery, attempts, now)
}
/// Claims `recovery`'s next continuation: the message waiting first, or the Continue prompt. `None`
/// when a queued message needs the user's look first.
fn claim_continuation(
    state: &AppState,
    repo: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    session: &Value,
    mut recovery: Value,
    attempts: u64,
    now: DateTime<Utc>,
) -> Result<Option<Plan>, DomainStateError> {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return Ok(None);
    };
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(db, pid, sid);
    if queue.queue.iter().any(|p| p.state != "queued") {
        recovery["status"] = json!("needsAttention");
        recovery["reason"] = json!(QUEUED_MESSAGE_NEEDS_REVIEW);
        save(state, repo, session, recovery)?;
        return Ok(None);
    }
    let claim = uuid::Uuid::new_v4().to_string();
    recovery["restartRequired"] = json!(false);
    recovery["status"] = json!("retrying");
    recovery["claim"] = json!(claim);
    recovery["attempt"] = json!(attempts + 1);
    recovery["updatedAt"] = json!(now.to_rfc3339());
    // Kept so a try the screen turns away can give its slot back (api_errors::give_back_blocked_try).
    recovery["previousAttemptAt"] = recovery["lastAttemptAt"].clone();
    recovery["lastAttemptAt"] = json!(now.to_rfc3339());
    recovery["healthySince"] = Value::Null;
    save(state, repo, session, recovery)?;
    let coordinator = session["runtimeSettings"]
        .as_object()
        .is_some_and(crate::agents::session_is_coordinator);
    Ok(Some(Plan {
        project: pid.into(),
        session: sid.into(),
        claim,
        prompt: queue.deliverable_head().map(|p| p.id.clone()),
        quota_wait: false,
        coordinator,
    }))
}
/// The compact command to send before this continuation, if any (`compactFirst` from the card, or
/// the size rule).
fn compaction_before_continue(state: &AppState, plan: &Plan) -> Option<&'static str> {
    let db = open_gxserver_database(&state.paths).ok()?;
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let row = repo.get_session(&plan.project, &plan.session).ok()??;
    let command = crate::carry_on_compaction::compact_command(&row)?;
    match row
        .pointer("/runtimeSettings/accountRecovery/compactFirst")
        .and_then(Value::as_bool)
    {
        Some(checked) => checked.then_some(command),
        None => crate::carry_on_compaction::worth_compacting(&repo, &row).map(|_| command),
    }
}
/// Waits until the compaction's turn has ended and the composer takes input again, up to 15
/// minutes. False when the continuation is no longer ours (Stop, or another pass took it).
pub(super) async fn wait_for_compaction(
    state: &Arc<AppState>,
    detector: &SessionChatOptionDetector,
    plan: &Plan,
) -> bool {
    tokio::time::sleep(Duration::from_secs(5)).await;
    for _ in 0..300 {
        let row = {
            let Ok(db) = open_gxserver_database(&state.paths) else {
                return false;
            };
            let repo = DomainRepository::new(&db, &state.metadata.server_id);
            let Ok(Some(row)) = repo.get_session(&plan.project, &plan.session) else {
                return false;
            };
            row
        };
        let active_claim = if plan.quota_wait {
            row.pointer("/runtimeSettings/quotaLimit/claim")
                .and_then(Value::as_str)
        } else {
            row.pointer("/runtimeSettings/accountRecovery/claim")
                .and_then(Value::as_str)
        };
        if active_claim != Some(&plan.claim) {
            return false;
        }
        let working =
            crate::presentation::presentation_activity(&row, &Utc::now().to_rfc3339()) == "working";
        if !working {
            let agent = crate::session_chat_composer::session_chat_composer_agent_id(&row);
            let detection = detector
                .detect(&plan.project, &plan.session, agent.as_deref(), true)
                .await;
            if detection.captured
                && detection.composer.state
                    == crate::session_chat_composer::SessionChatComposerState::Ready
            {
                return true;
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    true
}
pub(super) fn relevant(window: &UsageWindow, model: &str) -> bool {
    window.model.as_ref().is_none_or(|m| model_counts(m, model))
}
/// Whether the own limit of the model named `m` counts for a session on `model`.
pub(super) fn model_counts(m: &str, model: &str) -> bool {
    !model.contains("claude")
        && !model.contains("gpt")
        && !model.contains("opus")
        && !model.contains("sonnet")
        && !model.contains("haiku")
        || model.to_lowercase().contains(&m.to_lowercase())
        || m.to_lowercase().contains(&model.to_lowercase())
}
pub(super) fn reading_time(account: &DiscoveredAccount) -> Option<DateTime<Utc>> {
    account
        .usage_updated_at
        .as_ref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
}
/// When everything that limits a session on `model` was read. The limits of an account on a one-year
/// token come one by one (long_token/usage.rs), so a new 5h number says nothing about Fable's week.
pub(super) fn reading_time_for(account: &DiscoveredAccount, model: &str) -> Option<DateTime<Utc>> {
    if account.long_token {
        return super::long_token::usage::read_for(&endpoint::account_id(account), model);
    }
    reading_time(account)
}
/// CDXC:AgentProviders 2026-10-11 WHY:
/// A switch target used to also need a usage reading under 5 minutes old, but cswap polls an idle account only every 5 to 10 minutes (`poll_policy.py`, kept under the usage endpoint's hourly budget), so a session at its limit sat on "Waiting for an eligible account to have capacity" until cswap next polled the target: G9ow7 waited 2m10s for slot 2's 11:54:15 reading although slot 2 was at 11% and 3%.
/// cswap already judges whether a reading is trustworthy enough for a switch and reports `unavailable` (which sets `usage_error`) when it is not, so a candidate goes on that judgment alone. The current account keeps the 5-minute rule in `has_room`, because the limit notice is newer evidence than any older reading of it.
pub(super) fn trusted_room(account: &DiscoveredAccount, model: &str) -> bool {
    account.status == "ready"
        && account.usage_error.is_none()
        && reading_time(account).is_some()
        && !account.usage.is_empty()
        && account
            .limits()
            .filter(|w| relevant(w, model))
            .all(|w| w.used_percent < 100.)
}
/// Whether a session limited at `limited_at` can go on where it is.
///
/// CDXC:AgentProviders 2026-12-24 WHY:
/// Accounts are read every two minutes at most, so when a chat runs into its limit the last reading usually still says 97% or so. With no other account free that counted as room: the chat was told "Continue" on the full account, was refused, and then waited for the reset the agent named, days for a 7d limit, without a card and without moving when another account had room. Only a reading taken after the limit says the account has room again.
pub(super) fn has_room(
    account: &DiscoveredAccount,
    model: &str,
    limited_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    trusted_room(account, model)
        && reading_time_for(account, model).is_some_and(|read| {
            now - read < chrono::Duration::minutes(5) && limited_at.is_none_or(|at| read > at)
        })
}
/// Whether the limit met at `limited_at` is over by the clock: every window the last reading had full
/// has reset since, and so has the limit the agent named (`named_reset`), where they name a time.
///
/// CDXC:AgentProviders 2026-12-24 WHY:
/// A chat that waits keeps its agent running, and Claude Swap leaves an account's login to the Claude that runs on it. That login expires after some hours and renews only when Claude next does something, so from then on the account's usage could not be read any more, and the chat, which waited for a reading with room, never went on after its reset. The first message there renews the login; if the account is still full after all, its agent says so and the wait starts again.
pub(super) fn limit_ran_out(
    account: &DiscoveredAccount,
    model: &str,
    limited_at: Option<DateTime<Utc>>,
    named_reset: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    let resets = if account.long_token {
        super::long_token::usage::full_until(&endpoint::account_id(account), model)
    } else {
        account
            .usage
            .iter()
            .filter(|w| w.id != "spend" && relevant(w, model) && w.used_percent >= 100.)
            .map(|w| time(w.resets_at.clone().map(Value::from).as_ref()))
            .collect()
    };
    let full: Vec<_> = resets
        .into_iter()
        // One that had reset before the limit is an older limit's.
        .filter(|reset| !reset.is_some_and(|at| limited_at.is_some_and(|hit| at <= hit)))
        .collect();
    let margin = chrono::Duration::seconds(NOTICE_CLOCK_RESET_MARGIN_SECS);
    account.status == "ready"
        && (named_reset.is_some() || !full.is_empty())
        && named_reset.is_none_or(|at| at <= now)
        && full
            .iter()
            .all(|reset| reset.is_some_and(|at| at + margin <= now))
}
/// Whether an account on a one-year token had room when its usage was last known (its age is on
/// the row). Such an account has no usage page to poll, so after a quiet hour it would never be
/// picked again and chats would wait beside a free account.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// It counts only after every account with a current reading (`ranked_in_pool`). If it is full
/// after all, Claude says so with the first message, which is a new reading, and the chat moves on.
pub(super) fn last_known_room(account: &DiscoveredAccount, model: &str) -> bool {
    account.long_token
        && account.usage_stale
        && account.status == "ready"
        && reading_time(account).is_some()
        && !account.usage.is_empty()
        && account
            .limits()
            .filter(|w| relevant(w, model))
            .all(|w| w.used_percent < 100.)
}
/// Where an automatic switch at a usage limit takes the session.
#[derive(Debug, PartialEq)]
pub(super) enum SwitchTarget {
    /// The best account with room.
    Move(String),
    /// The only accounts with room include the one this session automatically left, whose last reading predates leaving: it may still show the limit the session left it for.
    HeldBack {
        id: String,
        name: String,
        left_at: DateTime<Utc>,
    },
    /// No account has room.
    None,
}
/// The account this session last left by an automatic switch, and when.
///
/// CDXC:AgentProviders 2026-11-08 WHY:
/// The coordinator G9jt7 hit account 4's weekly limit at 08:27 (Dubai) and logged "no account with room" although account 5 was ready at 42%: it had moved from 5 to 4 automatically on 6 Nov, and this read the leave time from `accountSwitch.updatedAt`, which every later phase change re-stamps. A message sent from the composer marks the old switch `cancelled` (`user_action`), so the coordinator's reports at 08:25 and 08:27 moved "left at" past account 5's 08:24 reading, and account 5 was held back as if just left. The switch now stamps `leftAt` once; a record saved before that falls back to `updatedAt` only while no later `cancelled` has overwritten it.
pub(super) fn left_account(session: &Value) -> Option<(&str, DateTime<Utc>)> {
    let progress = session
        .pointer("/runtimeSettings/accountSwitch")
        .filter(|progress| progress["source"] == "automatic")?;
    let at = time(progress.get("leftAt")).or_else(|| {
        (progress["phase"] != "cancelled")
            .then(|| time(progress.get("updatedAt")))
            .flatten()
    })?;
    Some((progress["fromAccountId"].as_str()?, at))
}
/// The account a usage-limit switch moves `session` to. An account this session automatically left counts again only once a reading taken after it left says so: candidates no longer need a fresh reading (see `trusted_room`), and an older one would bounce the session straight back to the account whose limit it just hit.
#[allow(dead_code)]
pub(super) fn switch_target(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: Option<&str>,
    model: &str,
    priority: Priority,
    session: &Value,
) -> SwitchTarget {
    switch_target_in_pool(
        registry, snapshot, provider, current, model, priority, session, None,
    )
}

/// Like [`switch_target`], restricted to `allowed_ids` when the session's workspace pins a Claude
/// account pool so automatic limit moves never cross workspaces.
#[allow(clippy::too_many_arguments)]
pub(super) fn switch_target_in_pool(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: Option<&str>,
    model: &str,
    priority: Priority,
    session: &Value,
    allowed_ids: Option<&[String]>,
) -> SwitchTarget {
    let left = left_account(session);
    let mut held_back = SwitchTarget::None;
    for account in ranked_in_pool(
        registry,
        snapshot,
        provider,
        current,
        model,
        priority,
        allowed_ids,
    ) {
        let Some((from, at)) = left.filter(|(from, _)| *from == account.id) else {
            return SwitchTarget::Move(account.id.clone());
        };
        let read_since = snapshot
            .accounts
            .iter()
            .find(|d| endpoint::account_id(d) == from)
            .and_then(|d| reading_time_for(d, model))
            .is_some_and(|t| t > at);
        if read_since {
            return SwitchTarget::Move(account.id.clone());
        }
        held_back = SwitchTarget::HeldBack {
            id: account.id.clone(),
            name: account.name.clone(),
            left_at: at,
        };
    }
    held_back
}
#[allow(dead_code)]
pub(super) fn ranked<'a>(
    registry: &'a Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: Option<&str>,
    model: &str,
    priority: Priority,
) -> Vec<&'a SavedAccount> {
    ranked_in_pool(registry, snapshot, provider, current, model, priority, None)
}
pub(super) fn ranked_in_pool<'a>(
    registry: &'a Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: Option<&str>,
    model: &str,
    priority: Priority,
    allowed_ids: Option<&[String]>,
) -> Vec<&'a SavedAccount> {
    let mut rows: Vec<_> = registry
        .accounts
        .iter()
        .filter(|a| {
            a.provider == provider
                && a.takes_chats()
                && Some(a.id.as_str()) != current
                && super::workspace_pool::in_pool(&a.id, allowed_ids)
        })
        .filter_map(|a| {
            snapshot
                .accounts
                .iter()
                .find(|d| {
                    endpoint::account_id(d) == a.id
                        && (trusted_room(d, model) || last_known_room(d, model))
                })
                .map(|d| (a, d))
        })
        .collect();
    rows.sort_by(|(a, ua), (b, ub)| {
        let score = |u: &DiscoveredAccount| {
            u.limits()
                .filter(|w| relevant(w, model))
                .map(|w| w.used_percent)
                .fold(0f64, f64::max)
        };
        let reset = |u: &DiscoveredAccount| {
            u.limits()
                .filter(|w| relevant(w, model))
                .filter_map(|w| {
                    w.resets_at
                        .as_ref()
                        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                })
                .map(|t| t.timestamp())
                .min()
        };
        let order = match priority {
            Priority::LeastUsed => score(ua).total_cmp(&score(ub)),
            Priority::MostUsed => score(ub).total_cmp(&score(ua)),
            Priority::SoonestReset | Priority::LatestReset => match (reset(ua), reset(ub)) {
                (Some(a), Some(b)) => {
                    if matches!(priority, Priority::LatestReset) {
                        b.cmp(&a)
                    } else {
                        a.cmp(&b)
                    }
                }
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            },
        };
        let old = |u: &DiscoveredAccount| {
            u.usage_stale
                || u.long_token
                    && reading_time_for(u, model)
                        .is_some_and(|read| Utc::now() - read > chrono::Duration::minutes(15))
        };
        old(ua)
            .cmp(&old(ub))
            .then(order)
            .then_with(|| a.id.cmp(&b.id))
    });
    rows.into_iter().map(|(a, _)| a).collect()
}
#[crate::one_copy]
pub(super) async fn deliver(state: Arc<AppState>, plan: Plan) {
    // A newly resumed CLI needs time to paint its composer. Waiting here has not sent any bytes.
    let detector = SessionChatOptionDetector::new(&state);
    // What the screen showed while the composer was not ready, for a try it turns away.
    let mut screen_block = None;
    // What the recovery waited on, for the words the Continue prompt opens with.
    let mut trigger: Option<String> = None;
    let mut moved = false;
    let mut before = super::refused_request::Before::Nothing;
    for _ in 0..30 {
        let row = {
            let Ok(db) = open_gxserver_database(&state.paths) else {
                return;
            };
            let repo = DomainRepository::new(&db, &state.metadata.server_id);
            let Ok(Some(row)) = repo.get_session(&plan.project, &plan.session) else {
                return;
            };
            row
        };
        let active_claim = if plan.quota_wait {
            row.pointer("/runtimeSettings/quotaLimit/claim")
                .and_then(Value::as_str)
        } else {
            row.pointer("/runtimeSettings/accountRecovery/claim")
                .and_then(Value::as_str)
        };
        if active_claim != Some(&plan.claim) {
            return;
        }
        trigger = if plan.quota_wait {
            Some("usageLimit".to_string())
        } else {
            row.pointer("/runtimeSettings/accountRecovery/trigger")
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        moved = super::asleep::moved(&row);
        if !plan.quota_wait {
            before = super::refused_request::before_continuing(
                &row["runtimeSettings"]["accountRecovery"],
            );
        }
        let agent = crate::session_chat_composer::session_chat_composer_agent_id(&row);
        let detection = detector
            .detect(&plan.project, &plan.session, agent.as_deref(), true)
            .await;
        if detection.captured
            && detection.composer.state
                == crate::session_chat_composer::SessionChatComposerState::Ready
        {
            break;
        }
        screen_block = super::api_errors::screen_block(&detection, &row);
        if detection
            .notice
            .as_ref()
            .is_some_and(|n| n.blocks_queued_delivery() && !retryable(n))
        {
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    // Q3237: a usage-limit continuation compacts first when the card's checkbox said so, or, with
    // no card, when the chat is at or above the size (CDXC:AgentProviders 2026-11-14 in
    // server/src/carry_on_compaction.rs).
    if trigger.as_deref() == Some("usageLimit") {
        let command = compaction_before_continue(&state, &plan);
        if let Some(command) = command {
            let _ = crate::chat_compactions::with_cause(
                Some(crate::chat_compactions::LIMIT),
                send_session_chat_message_internal(
                    &state,
                    &plan.project,
                    &plan.session,
                    command,
                    &[],
                    SessionChatMessageSource::AutomaticRecovery,
                ),
            )
            .await;
            if !wait_for_compaction(&state, &detector, &plan).await {
                return;
            }
        }
    }
    let mut compaction_failed = None;
    if before == super::refused_request::Before::Compact {
        use super::refused_request::Compacted;
        match super::refused_request::compact(&state, &detector, &plan).await {
            Compacted::Yes => {}
            Compacted::NotOurs => return,
            Compacted::Failed(error) => compaction_failed = Some(error),
        }
    }
    let not_compacted = compaction_failed.is_some();
    let sent_at = json!(Utc::now().to_rfc3339());
    let result = if let Some(error) = compaction_failed {
        Err(error)
    } else if let Some(prompt) = &plan.prompt {
        let owned = state.clone();
        let pid = plan.project.clone();
        let sid = plan.session.clone();
        let claim = plan.claim.clone();
        let sender: crate::session_chat_queue::SessionChatQueueSender =
            Arc::new(move |text, _images| {
                let state = owned.clone();
                let (pid, sid) = (pid.clone(), sid.clone());
                // Its prompt hook is this continuation (api_errors::end_failure_episode).
                super::api_errors::note_continuation(&pid, &sid, &claim, &text);
                Box::pin(async move {
                    send_session_chat_message_internal(
                        &state,
                        &pid,
                        &sid,
                        &text,
                        &[],
                        SessionChatMessageSource::AutomaticRecovery,
                    )
                    .await
                    .map(|_| ())
                })
            });
        crate::session_chat_queue::deliver_session_chat_queued_prompt(
            &state.paths,
            &state.metadata.server_id,
            &plan.project,
            &plan.session,
            prompt,
            &sender,
            crate::session_chat_queue::SessionChatQueueDeliveryOptions {
                hold_when_composer_missing: false,
                allow_paused: false,
            },
        )
        .await
        .and_then(|d| {
            // A row the send's guard put back (a prompt appeared) waits in the queue and goes out
            // once the prompt is answered (session_chat_queue.rs).
            if d.sent || d.held_for_prompt {
                Ok(())
            } else if d.held {
                // Back in the queue, never typed: this continuation is tried again.
                Err(DomainStateError {
                    code: crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING,
                    message: "Waiting for the agent to be ready.".to_string(),
                })
            } else {
                Err(store::error(d.error_message.unwrap_or_default()))
            }
        })
    } else {
        let prompt = continue_prompt(
            trigger.as_deref(),
            moved,
            before != super::refused_request::Before::Nothing,
        );
        super::api_errors::note_continuation(&plan.project, &plan.session, &plan.claim, &prompt);
        send_session_chat_message_internal(
            &state,
            &plan.project,
            &plan.session,
            &prompt,
            &[],
            SessionChatMessageSource::AutomaticRecovery,
        )
        .await
        .map(|_| ())
    };
    if plan.quota_wait {
        super::quota_wait::finish_delivery(
            &state,
            &plan.project,
            &plan.session,
            &plan.claim,
            result,
        );
        return;
    }
    let _gate = state.accounts.mutation_gate();
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(session)) = repo.get_session(&plan.project, &plan.session) else {
        return;
    };
    let mut recovery = session
        .pointer("/runtimeSettings/accountRecovery")
        .cloned()
        .unwrap_or(Value::Null);
    if recovery["claim"].as_str() != Some(&plan.claim) {
        return;
    }
    recovery["updatedAt"] = json!(Utc::now().to_rfc3339());
    match result {
        Ok(()) => {
            recovery["nextAttemptAt"] = Value::Null;
            recovery["status"] = json!("resumed");
            recovery["reason"] =
                json!("Continuation sent. Ghostex is watching for further errors.");
            recovery["sentAt"] = sent_at;
            if let Some(fields) = recovery.as_object_mut() {
                fields.remove("accountWait");
            }
            crate::server::request_report_retry(&(plan.project.clone(), plan.session.clone()));
            if trigger.as_deref()
                == Some(crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT)
            {
                crate::server::note_thread_resumed_after_limit(&state, &db, &session);
            }
        }
        Err(error) => {
            // A queued row that failed for good needs its own review; one that went back to the queue
            // does not.
            let not_ready = super::continuation::not_ready(&error)
                && (plan.prompt.is_none()
                    || not_compacted
                    || error.code == crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING);
            if not_ready && super::api_errors::is_connection_trigger(&recovery) {
                // Nothing reached the agent: the try does not count.
                super::api_errors::give_back_blocked_try(
                    &mut recovery,
                    screen_block.as_deref().unwrap_or(&error.message),
                    Utc::now(),
                );
                if let Some(next) = time(recovery.get("nextAttemptAt")) {
                    super::api_errors::wake_at(&state, &plan.project, &plan.session, next);
                }
            } else if not_ready {
                let attempt = recovery["attempt"].as_u64().unwrap_or(1);
                // An agent that is starting or busy is asked again soon: the wait itself is over.
                let next = Utc::now()
                    + if matches!(
                        error.code,
                        crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING
                            | crate::session_chat_send_wake::SESSION_CHAT_AGENT_BUSY
                    ) {
                        chrono::Duration::minutes(1)
                    } else {
                        backoff(attempt)
                    };
                recovery["status"] = json!("waiting");
                recovery["nextAttemptAt"] = json!(next.to_rfc3339());
                super::api_errors::wake_at(&state, &plan.project, &plan.session, next);
            } else {
                recovery["status"] = json!("needsAttention");
            }
            recovery["reason"] = json!(error.message);
        }
    }
    super::refused_request::settle(&mut recovery, not_compacted);
    let _ = save(&state, &repo, &session, recovery);
    super::limit_wait::settle(&state, &repo, &plan.project, &plan.session);
}
/// Retry now on an API error card: resume the turn at once, whatever the schedule, the network
/// wait, Stop retrying, or the Continue automatically switch say, because the user asked. The
/// caller holds `accounts.mutations`.
pub(crate) fn retry_now(
    state: &AppState,
    repo: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    session: &Value,
) -> Result<(), DomainStateError> {
    if session["projectId"].as_str().is_none() || session["sessionId"].as_str().is_none() {
        return Ok(());
    }
    let plan = claim_by_hand(repo, db, session, |previous| {
        let error_text = previous["errorText"]
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                super::api_errors::claude_open_failure(session).map(|failure| failure.text)
            });
        json!({
            "trigger": crate::session_chat_notice::SESSION_CHAT_NOTICE_STREAM_ERROR,
            "reason": "Retrying now.",
            "errorText": error_text,
        })
    })?;
    let state = Arc::new(state.clone());
    tokio::spawn(async move { deliver(state, plan).await });
    Ok(())
}
/// Claims the continuation the user asked for on a running session whose turn has ended, with the
/// `fields` that say what it is. The caller holds `accounts.mutations` and delivers the plan.
pub(super) fn claim_by_hand(
    repo: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    session: &Value,
    fields: impl FnOnce(&Value) -> Value,
) -> Result<Plan, DomainStateError> {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return Err(DomainStateError::bad_request(
            "This session no longer exists.",
        ));
    };
    if session["lifecycleState"].as_str() != Some("running") {
        return Err(DomainStateError::bad_request(
            "Wake the session before retrying.",
        ));
    }
    if crate::presentation::presentation_activity(session, &Utc::now().to_rfc3339()) == "working" {
        return Err(DomainStateError::bad_request(
            "The agent is already working.",
        ));
    }
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let previous = runtime
        .get("accountRecovery")
        .cloned()
        .unwrap_or(Value::Null);
    let claim = uuid::Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    runtime.insert("accountRecoverySuppressed".into(), json!(false));
    let mut recovery = fields(&previous);
    recovery["status"] = json!("retrying");
    recovery["claim"] = json!(claim);
    recovery["attempt"] = json!(previous["attempt"].as_u64().unwrap_or(0));
    recovery["previousAttemptAt"] = previous["lastAttemptAt"].clone();
    recovery["lastAttemptAt"] = json!(now);
    recovery["updatedAt"] = json!(now);
    // A retry the user asked for continues the episode: no second failed notification.
    super::api_errors::reconcile_failure_notice(&previous, &mut recovery);
    runtime.insert("accountRecovery".into(), recovery);
    let members = &["accountRecoverySuppressed", "accountRecovery"];
    endpoint::update_session_members(repo, session, &runtime, members)?;
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(db, pid, sid);
    let coordinator = crate::agents::session_is_coordinator(&runtime);
    Ok(Plan {
        project: pid.into(),
        session: sid.into(),
        claim,
        prompt: queue.deliverable_head().map(|p| p.id.clone()),
        quota_wait: false,
        coordinator,
    })
}
/// Sends `text` to the session `plan` continues, as recovery's own message.
pub(super) async fn send_by_itself(
    state: &Arc<AppState>,
    plan: &Plan,
    text: &str,
) -> Result<(), DomainStateError> {
    send_session_chat_message_internal(
        state,
        &plan.project,
        &plan.session,
        text,
        &[],
        SessionChatMessageSource::AutomaticRecovery,
    )
    .await
    .map(|_| ())
}
/// The user used a reset (reset_used.rs): claims a usage-limit Continue for a running session whose
/// turn has ended, whatever the schedule, Stop or the Continue automatically switch said, like
/// `retry_now`. `None` when another continuation is already on its way. The caller holds
/// `accounts.mutations`.
pub(super) fn claim_after_reset(
    state: &AppState,
    repo: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    session: &Value,
) -> Result<Option<Plan>, DomainStateError> {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return Ok(None);
    };
    if session["lifecycleState"].as_str() != Some("running") {
        return Ok(None);
    }
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let previous = runtime
        .get("accountRecovery")
        .cloned()
        .unwrap_or(Value::Null);
    if previous["status"] == "retrying" {
        return Ok(None);
    }
    super::limit_wait::forget(state, repo, session);
    let claim = uuid::Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    runtime.insert("accountRecoverySuppressed".into(), json!(false));
    let mut recovery = json!({
        "status": "retrying",
        "trigger": crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT,
        "claim": claim,
        "attempt": 0,
        "reason": "The usage limit was reset.",
        "previousAttemptAt": previous["lastAttemptAt"],
        "lastAttemptAt": now,
        "updatedAt": now,
    });
    // The card's compaction choice carries over, so an unchecked box is not read as "unset".
    if let Some(checked) = previous.get("compactFirst") {
        recovery["compactFirst"] = checked.clone();
    }
    runtime.insert("accountRecovery".into(), recovery);
    let members = &["accountRecoverySuppressed", "accountRecovery"];
    endpoint::update_session_members(repo, session, &runtime, members)?;
    if let Some(row) = repo.get_session(pid, sid)? {
        endpoint::publish(state, repo, &row)?;
    }
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(db, pid, sid);
    let coordinator = crate::agents::session_is_coordinator(&runtime);
    Ok(Some(Plan {
        project: pid.into(),
        session: sid.into(),
        claim,
        prompt: queue.deliverable_head().map(|p| p.id.clone()),
        quota_wait: false,
        coordinator,
    }))
}
/// Whether a session without its own Customize settings is covered by an enabled provider default, so Stop and the next send still record the recovery suppression flag.
fn follows_enabled_defaults(
    repo: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    project: &str,
    session: &Value,
) -> Result<bool, DomainStateError> {
    let Some(project) = repo.get_project(project)? else {
        return Ok(false);
    };
    let Some(provider) = launch::provider(&project, session) else {
        return Ok(false);
    };
    Ok(launch::effective_policy(&store::read(db)?, provider, session).enabled)
}
pub(crate) fn user_action(
    state: &AppState,
    project: &str,
    session: &str,
    stop: bool,
) -> Result<(), DomainStateError> {
    super::quota_wait::clear_for_session(state, project, session);
    let _gate = state.accounts.mutation_gate();
    let db = open_gxserver_database(&state.paths).map_err(store::error)?;
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Some(row) = repo.get_session(project, session)? else {
        return Ok(());
    };
    let mut runtime = row["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if stop {
        super::carry_on::forget(&mut runtime, &row);
    } else {
        super::carry_on::note_message(&mut runtime, &row);
    }
    if !runtime.contains_key("accountRecovery")
        && row
            .pointer(&format!(
                "/runtimeSettings/{}",
                super::carry_on::RUNTIME_KEY
            ))
            .is_none()
        && !runtime.contains_key("accountRecoverySuppressed")
        && !runtime.contains_key("accountPolicyOverride")
        && !follows_enabled_defaults(&repo, &db, project, &row)?
    {
        // A wait for a reset (quota_wait.rs), ended above, may have its message on the way.
        crate::pi_chat_channel::withdraw_unwanted(project, session);
        return Ok(());
    }
    runtime.remove("accountRecovery");
    super::api_errors::forget_continuation(project, session);
    super::switch_progress::set_phase(&mut runtime, "cancelled", None);
    runtime.insert("accountRecoverySuppressed".into(), json!(stop));
    endpoint::update_session(&repo, &row, runtime)?;
    crate::pi_chat_channel::withdraw_unwanted(project, session);
    endpoint::publish(state, &repo, &row)
}
