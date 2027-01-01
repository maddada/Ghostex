//! Non-account-switched usage-limit waits (Antigravity CLI, and any agent without saved accounts
//! whose screen reports a `usageLimit` notice with a reset timer).
//!
//! CDXC:AgentProviders 2026-11-22 DECISION:
//! User answered the Antigravity quota Live page (Q4460-Q4463 = all A, with exact UX on Q4461):
//! - While quota-blocked (before user chooses): keep the red dot in the sidebar so the user sees
//!   the session or thread is blocked, alongside the reset countdown badge; stop quiet-monitor
//!   nudges, repeated coordinator spam reports, and Autopilot `TurnCutOff` retries immediately;
//!   and send one deduplicated Grok Bot notification when a coordinator itself hits quota.
//! - User can click **Dismiss** on the card to dismiss the red dot without arming auto-resume, or
//!   click **Wait for reset** to dismiss the red dot, keep a calm waiting/countdown state, and arm
//!   Ghostex to continue the session once automatically right after `resetsAt` (+ 20s buffer).
//! - User can click **Switch model** right on the card to pick another model without Ghostex
//!   silently downgrading.
//! - When a real assistant reply arrives (or user sends/switches model after reset), clear the
//!   quota state automatically.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use super::{endpoint, launch, recovery, store};
use crate::{
    domain::{DomainRepository, DomainStateError},
    logging::{GxserverLogInput, LogLevel},
    server::AppState,
    session_chat_notice::{
        parse_notice_reset_at, NoticeResetKind, SessionChatTerminalNotice,
        SessionChatTerminalNoticeAction, SessionChatTerminalNoticeActionKind,
        SESSION_CHAT_NOTICE_USAGE_LIMIT,
    },
    storage::open_gxserver_database,
};

/// Runtime settings key storing this session's non-account-switched quota wait state.
pub(crate) const RUNTIME_KEY: &str = "quotaLimit";
/// Card action id for "Wait for reset" (`restartAgent` lane so v11.2.1+ phones can click it too).
pub(crate) const ACTION_WAIT_FOR_RESET: &str = "waitForQuotaReset";
/// Card action id for "Dismiss" / "Stop" on a quota-blocked or waiting session.
pub(crate) const ACTION_DISMISS_USAGE_LIMIT: &str = "dismissUsageLimit";
/// Margin after the parsed `resetsAt` before sending the single automatic continuation (15-30s).
const RESUME_BUFFER_SECS: i64 = 20;
/// Fallback delay when the user clicks "Wait for reset" on a quota banner that named no timer.
const UNKNOWN_RESET_FALLBACK_MINUTES: i64 = 5;
/// Drop an armed `waiting` record if `resumeAt` is already stale by more than this (e.g. a
/// sleeping/closed session woken hours later) instead of firing an unexpected `"Continue."`.
const STALE_WAIT_DROP_MINUTES: i64 = 30;

fn states() -> &'static Mutex<HashMap<(String, String), Value>> {
    static STATES: OnceLock<Mutex<HashMap<(String, String), Value>>> = OnceLock::new();
    STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key(project_id: &str, session_id: &str) -> (String, String) {
    (project_id.to_string(), session_id.to_string())
}

fn parse_rfc3339(value: Option<&Value>) -> Option<DateTime<Utc>> {
    value
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
}

fn current_cached(project_id: &str, session_id: &str) -> Option<Value> {
    states()
        .lock()
        .ok()
        .and_then(|map| map.get(&key(project_id, session_id)).cloned())
}

fn set_cached(project_id: &str, session_id: &str, value: Option<Value>) {
    if let Ok(mut map) = states().lock() {
        let k = key(project_id, session_id);
        match value {
            Some(v) if v.is_object() => {
                map.insert(k, v);
            }
            _ => {
                map.remove(&k);
            }
        }
    }
}

/// Persists `runtimeSettings.quotaLimit` and notifies presentation + chat followers.
pub(super) fn save_state(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    quota_limit: Option<Value>,
) -> Result<(), DomainStateError> {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return Ok(());
    };
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    match &quota_limit {
        Some(value) if value.is_object() => {
            runtime.insert(RUNTIME_KEY.to_string(), value.clone());
        }
        _ => {
            runtime.remove(RUNTIME_KEY);
        }
    }
    endpoint::update_session_members(repo, session, &runtime, &[RUNTIME_KEY])?;
    set_cached(pid, sid, quota_limit);
    endpoint::publish(state, repo, session)?;
    Ok(())
}

/// `quotaLimit` member: the agent was started again after a switch that didn't come about, so its
/// screen no longer shows the limit it still has. Only a reply ends such a wait, or the user.
const UNSEEN: &str = "unseen";

pub(super) fn wait_unseen(mut record: Value) -> Value {
    record[UNSEEN] = json!(true);
    record
}

/// The record of a session that waits without its limit on screen, for its card
/// (`next_model::card`).
pub(super) fn unseen(project_id: &str, session_id: &str) -> Option<Value> {
    current_cached(project_id, session_id).filter(|record| {
        record[UNSEEN] == true && matches!(record["status"].as_str(), Some("blocked" | "waiting"))
    })
}

/// Whether `session` is managed by `quota_wait` (agents without Claude/Codex account switching,
/// such as Antigravity CLI).
fn applies_to_session(project: &Value, session: &Value) -> bool {
    launch::provider(project, session).is_none()
}

/// [`applies_to_session`] for a session whose project is not at hand.
///
/// CDXC:AgentProviders 2026-12-23 WHY:
/// `clear_for_session` used to record every session's banner as `suppressed`, Claude and Codex ones too, and `is_suppressed_notice` then hid each later limit that used the same words. A chat the user (or an agent) had written to at its limit therefore never showed that limit again, so nothing moved it to another account. Their limits belong to account recovery, so nothing is recorded for them here, and a record an older version stored is dropped.
fn belongs_here(repo: &DomainRepository<'_>, session: &Value) -> bool {
    session["projectId"]
        .as_str()
        .and_then(|id| repo.get_project(id).ok().flatten())
        .is_some_and(|project| applies_to_session(&project, session))
}

/// Observes the latest terminal detection for a session: records a new quota-blocked episode,
/// sends a deduplicated Grok Bot alert for coordinators, or clears the episode when a real reply
/// clears the notice.
pub(crate) fn observe(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    notice: Option<&SessionChatTerminalNotice>,
    model_label: Option<&str>,
) {
    // The card made from the record itself says nothing about the screen.
    let usage_limit_notice = notice
        .filter(|n| n.kind == SESSION_CHAT_NOTICE_USAGE_LIMIT && !super::next_model::is_card(n));
    let cached = current_cached(project_id, session_id);
    // Fast path: nothing cached and no usage-limit notice on screen.
    if usage_limit_notice.is_none() && cached.is_none() {
        return;
    }
    // Fast path: same notice episode already tracked.
    if let (Some(n), Some(existing)) = (usage_limit_notice, cached.as_ref()) {
        if existing["detectedAt"].as_str() == Some(n.detected_at.as_str()) {
            return;
        }
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(session)) = repo.get_session(project_id, session_id) else {
        set_cached(project_id, session_id, None);
        return;
    };
    let Ok(Some(project)) = repo.get_project(project_id) else {
        return;
    };
    if !applies_to_session(&project, &session) {
        return;
    }
    let existing = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .filter(|v| v.is_object())
        .cloned();
    let Some(n) = usage_limit_notice else {
        // Notice is no longer visible (screen clean or cleared by an assistant reply).
        let Some(existing) = existing else {
            set_cached(project_id, session_id, None);
            return;
        };
        let status = existing["status"].as_str().unwrap_or_default();
        let cleared_by_reply =
            crate::session_chat_notice_progress::has_cleared_error(state, project_id, session_id);
        let now = Utc::now();
        let wait_still_future = status == "waiting"
            && parse_rfc3339(existing.get("resumeAt")).is_some_and(|at| at > now);
        // Keep an armed Wait-for-reset alive if no assistant reply has arrived yet and the reset
        // timer is still in the future (a terminal redraw might momentarily scroll the banner out).
        if (wait_still_future || existing[UNSEEN] == true) && !cleared_by_reply {
            return;
        }
        let _ = save_state(state, &repo, &session, None);
        return;
    };
    if let Some(existing) = existing.as_ref() {
        if existing["detectedAt"].as_str() == Some(n.detected_at.as_str()) {
            set_cached(project_id, session_id, Some(existing.clone()));
            return;
        }
        // Keep active, dismissed, or suppressed episodes intact across gxserver restarts,
        // brief redraws, model switches, and post-resume probes while the same banner text is
        // still on screen so we never re-block, shift `resetsAt`, or double-ping Grok Bot.
        let status = existing["status"].as_str().unwrap_or_default();
        // A limit the agent dated itself needs no such guess: another time is another limit.
        if !n.is_recorded()
            && matches!(status, "blocked" | "waiting" | "dismissed" | "suppressed")
            && existing["evidence"].as_str().is_some()
            && existing["evidence"].as_str() == n.details.as_deref()
        {
            set_cached(project_id, session_id, Some(existing.clone()));
            return;
        }
    }
    let now = Utc::now();
    let anchor = DateTime::parse_from_rfc3339(&n.detected_at)
        .ok()
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or(now);
    let transcript_limit_at =
        crate::session_chat_notice_progress::usage_limit_error_at(project_id, session_id);
    let parsed_reset = parse_notice_reset_at(n, transcript_limit_at, anchor);
    let resets_at = parsed_reset.map(|reset| reset.at);
    if launch::account_provider(&project, &session) == Some(super::model::Provider::Grok)
        && !launch::session_uses_own_login(super::model::Provider::Grok, &session)
        && session
            .pointer("/runtimeSettings/accountSwitchAttempt")
            .is_none()
    {
        if let Some(reset) = resets_at.filter(|at| *at > now) {
            let limited_at = transcript_limit_at.unwrap_or(anchor);
            let since_switch =
                parse_rfc3339(session.pointer("/runtimeSettings/accountSwitch/updatedAt"))
                    .is_none_or(|switched| limited_at > switched);
            if since_switch {
                if let Ok(registry) = store::read(&db) {
                    if let Some(id) = super::session_identity::running_account_id(
                        &registry,
                        super::model::Provider::Grok,
                        &session,
                        &state.paths.home_dir,
                    ) {
                        let notice_text = [
                            Some(n.title.as_str()),
                            n.detail.as_deref(),
                            n.details.as_deref(),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ");
                        super::live_usage::refused_with_notice(
                            Some(state),
                            super::model::Provider::Grok,
                            id,
                            model_label.unwrap_or("grok"),
                            &notice_text,
                            limited_at,
                            reset,
                        );
                    }
                }
            }
        }
    }
    let resume_at = parsed_reset.map(|reset| {
        let buffer = match reset.kind {
            NoticeResetKind::Clock => 60,
            NoticeResetKind::Duration => RESUME_BUFFER_SECS,
        };
        reset.at + chrono::Duration::seconds(buffer)
    });
    let autopilot_covered = crate::autopilot::read_config(&state.paths).covers(
        project_id,
        crate::autopilot::main_project_of(&project).as_deref(),
        session_id,
    );
    let auto_arm = autopilot_covered
        && resume_at.is_some()
        && session
            .pointer("/runtimeSettings/accountRecoverySuppressed")
            .and_then(Value::as_bool)
            != Some(true);
    let prior_grokbot_notified = existing.as_ref().and_then(|e| {
        let notified = e["grokbotNotifiedAt"].as_str().filter(|s| !s.is_empty())?;
        let still_same_window = e["status"].as_str() == Some("blocked")
            || parse_rfc3339(e.get("resetsAt")).is_some_and(|at| at > now);
        still_same_window.then(|| notified.to_string())
    });
    let mut record = json!({
        "status": if auto_arm { "waiting" } else { "blocked" },
        "detectedAt": n.detected_at,
        "since": now.to_rfc3339(),
        "resetsAt": resets_at.map(|t| t.to_rfc3339()),
        "resumeAt": resume_at.map(|t| t.to_rfc3339()),
        "model": model_label.filter(|m| !m.trim().is_empty()),
        "evidence": n.details,
    });
    if auto_arm {
        record["autoArmedByAutopilot"] = json!(true);
    }
    if let Some(notified_at) = prior_grokbot_notified {
        record["grokbotNotifiedAt"] = json!(notified_at);
    }
    // Q4460: When a coordinator session itself hits quota, send a single Grok Bot alert
    // (deduplicated per episode via `grokbotNotifiedAt`).
    let runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let is_coordinator = crate::agents::session_is_coordinator(&runtime)
        || crate::coordinators::read_coordinator(&db, project_id, session_id)
            .ok()
            .flatten()
            .is_some();
    if is_coordinator && record["grokbotNotifiedAt"].as_str().is_none() {
        let title = session["title"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or("Coordinator");
        let agent_name = crate::presentation::session_agent_name(Some(&project), &session)
            .unwrap_or_else(|| "Antigravity".to_string());
        let project_name = project["name"].as_str();
        let global_ref = crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            project_id,
            session_id,
        );
        let text = match resets_at {
            Some(at) => format!(
                "Coordinator \"{title}\" hit {agent_name} quota (resets in {}, {}). Paused until reset or model switch.",
                short_countdown(at - now),
                local_clock(at),
            ),
            None => format!(
                "Coordinator \"{title}\" hit {agent_name} quota. Paused until reset or model switch."
            ),
        };
        if crate::grokbot::notify_internal(
            &state.paths,
            "blocked",
            &text,
            project_name,
            Some(&agent_name),
            Some(&global_ref),
        ) {
            record["grokbotNotifiedAt"] = json!(now.to_rfc3339());
        }
    }
    super::grok_limit::reached(state, &db, &project, &session, model_label, &mut record);
    // Another account of the same agent comes before another model of the thread's list.
    let next = if record["moveTo"].is_null() {
        super::next_model::next(
            state,
            &repo,
            &session,
            model_label.unwrap_or_default(),
            None,
        )
        .unwrap_or(super::next_model::Next::Nothing)
    } else {
        super::next_model::Next::Nothing
    };
    super::next_model::add_card_facts(&mut record, &next);
    let waiting = super::next_model::Waiting {
        quota: record.clone(),
        ..Default::default()
    };
    let _ = save_state(state, &repo, &session, Some(record));
    match next {
        super::next_model::Next::Exact { named, .. } => {
            super::next_model::announce_exact(state, &repo, &session, &named);
        }
        super::next_model::Next::Go(steps) => {
            if let Ok(true) = super::next_model::go(
                state,
                &repo,
                &project,
                &session,
                model_label,
                None,
                steps,
                waiting,
            ) {
                return;
            }
        }
        _ => {}
    }
    if auto_arm {
        if let Some(at) = resume_at {
            super::api_errors::wake_at(state, project_id, session_id, at);
        }
    }
}

/// Suppresses the current quota banner when the user switches model or sends a message, clearing
/// the sidebar red dot and armed wait while keeping the stale terminal banner suppressed until it
/// scrolls off screen or changes.
pub(crate) fn clear_for_session(state: &AppState, project_id: &str, session_id: &str) {
    let cached = current_cached(project_id, session_id);
    let notice = crate::session_chat_options::cached_session_chat_terminal_notice(
        state, project_id, session_id,
    )
    .filter(|n| n.kind == SESSION_CHAT_NOTICE_USAGE_LIMIT);
    if cached.is_none() && notice.is_none() {
        return;
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        set_cached(project_id, session_id, None);
        return;
    };
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(session)) = repo.get_session(project_id, session_id) else {
        set_cached(project_id, session_id, None);
        return;
    };
    let existing = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .filter(|v| v.is_object())
        .cloned()
        .or(cached);
    if !belongs_here(&repo, &session) {
        if existing.is_some() {
            let _ = save_state(state, &repo, &session, None);
        }
        return;
    }
    let detected_at = existing
        .as_ref()
        .and_then(|e| e["detectedAt"].as_str())
        .map(str::to_string)
        .or_else(|| notice.as_ref().map(|n| n.detected_at.clone()));
    let evidence = existing
        .as_ref()
        .and_then(|e| e["evidence"].as_str())
        .map(str::to_string)
        .or_else(|| notice.as_ref().and_then(|n| n.details.clone()));
    let next = if detected_at.is_some() || evidence.is_some() {
        Some(json!({
            "status": "suppressed",
            "detectedAt": detected_at,
            "evidence": evidence,
            "updatedAt": Utc::now().to_rfc3339(),
        }))
    } else {
        None
    };
    let _ = save_state(state, &repo, &session, next);
    let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
    detector.publish_screen_state(project_id, session_id);
}

/// Drops any stored `quotaLimit` when a session sleeps, closes, or wakes so an armed wait cannot
/// fire an unexpected `"Continue."` hours later after a lifecycle change.
pub(crate) fn clear_on_lifecycle_change(repo: &DomainRepository<'_>, session: &Value) {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    set_cached(pid, sid, None);
    if session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .is_none_or(Value::is_null)
    {
        return;
    }
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    runtime.remove(RUNTIME_KEY);
    let _ = endpoint::update_session_members(repo, session, &runtime, &[RUNTIME_KEY]);
}

/// Whether `notice` is a stale `usageLimit` banner already dismissed (`Cancel wait` / `Dismiss`)
/// or superseded by a model switch, manual send, or automatic continuation (`suppressed`).
pub(crate) fn is_suppressed_notice(
    project_id: &str,
    session_id: &str,
    notice: &SessionChatTerminalNotice,
) -> bool {
    if notice.kind != SESSION_CHAT_NOTICE_USAGE_LIMIT {
        return false;
    }
    let Some(record) = current_cached(project_id, session_id) else {
        return false;
    };
    if !matches!(record["status"].as_str(), Some("dismissed" | "suppressed")) {
        return false;
    }
    let same_detected = record["detectedAt"]
        .as_str()
        .is_some_and(|d| d == notice.detected_at.as_str());
    let same_evidence = !notice.is_recorded()
        && record["evidence"]
            .as_str()
            .is_some_and(|e| notice.details.as_deref() == Some(e));
    same_detected || same_evidence
}

/// Card action: user clicked "Wait for reset" on the quota card (Q4461).
/// Dismisses the sidebar red dot and arms one automatic continuation after `resetsAt` (+ 20s).
pub(crate) async fn answer_wait_for_reset(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let field = |k: &str| {
        params
            .get(k)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| DomainStateError::bad_request(format!("{k} is required.")))
    };
    let (pid, sid) = (field("projectId")?, field("sessionId")?);
    let state_bg = state.clone();
    let (pid_bg, sid_bg) = (pid.clone(), sid.clone());
    tokio::task::spawn_blocking(move || -> Result<(), DomainStateError> {
        let _gate = state_bg.accounts.mutation_gate();
        let db = open_gxserver_database(&state_bg.paths).map_err(store::error)?;
        let repo = DomainRepository::new(&db, &state_bg.metadata.server_id);
        let session = repo
            .get_session(&pid_bg, &sid_bg)?
            .ok_or_else(|| DomainStateError::not_found("This session no longer exists."))?;
        let now = Utc::now();
        let mut record = session
            .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| {
                let notice = crate::session_chat_options::cached_session_chat_terminal_notice(
                    &state_bg, &pid_bg, &sid_bg,
                );
                let transcript_limit_at =
                    crate::session_chat_notice_progress::usage_limit_error_at(&pid_bg, &sid_bg);
                let resets_at = notice
                    .as_ref()
                    .and_then(|notice| parse_notice_reset_at(notice, transcript_limit_at, now))
                    .map(|reset| reset.at);
                json!({
                    "detectedAt": notice.as_ref().map(|n| n.detected_at.clone()).unwrap_or_else(|| now.to_rfc3339()),
                    "since": now.to_rfc3339(),
                    "resetsAt": resets_at.map(|t| t.to_rfc3339()),
                })
            });
        let resets_at = parse_rfc3339(record.get("resetsAt"));
        let resume_at = resets_at
            .map(|t| t + chrono::Duration::seconds(RESUME_BUFFER_SECS))
            .unwrap_or_else(|| now + chrono::Duration::minutes(UNKNOWN_RESET_FALLBACK_MINUTES));
        record["status"] = json!("waiting");
        record["resumeAt"] = json!(resume_at.to_rfc3339());
        record["updatedAt"] = json!(now.to_rfc3339());
        save_state(&state_bg, &repo, &session, Some(record))?;
        super::api_errors::wake_at(&state_bg, &pid_bg, &sid_bg, resume_at);
        let detector = crate::session_chat_options::SessionChatOptionDetector::new(&state_bg);
        detector.publish_screen_state(&pid_bg, &sid_bg);
        Ok(())
    })
    .await
    .map_err(|_| DomainStateError::bad_request("Could not arm wait for reset."))?
}

/// Card action: user clicked "Dismiss" (on blocked card) or "Stop" (on waiting card) (Q4461).
/// Dismisses the sidebar red dot and cancels any armed auto-resume.
pub(crate) async fn answer_dismiss(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let field = |k: &str| {
        params
            .get(k)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| DomainStateError::bad_request(format!("{k} is required.")))
    };
    let (pid, sid) = (field("projectId")?, field("sessionId")?);
    let state_bg = state.clone();
    let (pid_bg, sid_bg) = (pid.clone(), sid.clone());
    tokio::task::spawn_blocking(move || -> Result<(), DomainStateError> {
        let _gate = state_bg.accounts.mutation_gate();
        let db = open_gxserver_database(&state_bg.paths).map_err(store::error)?;
        let repo = DomainRepository::new(&db, &state_bg.metadata.server_id);
        let Some(session) = repo.get_session(&pid_bg, &sid_bg)? else {
            set_cached(&pid_bg, &sid_bg, None);
            return Ok(());
        };
        let now = Utc::now();
        let mut record = session
            .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        record["status"] = json!("dismissed");
        record["resumeAt"] = Value::Null;
        record["updatedAt"] = json!(now.to_rfc3339());
        save_state(&state_bg, &repo, &session, Some(record))?;
        let detector = crate::session_chat_options::SessionChatOptionDetector::new(&state_bg);
        detector.publish_screen_state(&pid_bg, &sid_bg);
        Ok(())
    })
    .await
    .map_err(|_| DomainStateError::bad_request("Could not dismiss quota alert."))?
}

/// Attaches `quotaWait` (and a backwards-compatible `Wait for reset` action for v11.2.1+ phones)
/// to a `usageLimit` notice when this session has an active quota-wait state.
pub(crate) fn attach_to_notice(
    project_id: &str,
    session_id: &str,
    notice: &mut SessionChatTerminalNotice,
) {
    if notice.kind != SESSION_CHAT_NOTICE_USAGE_LIMIT {
        return;
    }
    let Some(record) = current_cached(project_id, session_id) else {
        return;
    };
    let mode = match record["status"].as_str() {
        Some("blocked") => "quotaBlocked",
        Some("waiting") => "quotaWaiting",
        _ => return,
    };
    let mut wait = json!({
        "mode": mode,
        "resetsAt": record.get("resetsAt").cloned().unwrap_or(Value::Null),
        "resumeAt": record.get("resumeAt").cloned().unwrap_or(Value::Null),
        "model": record.get("model").cloned().unwrap_or(Value::Null),
    });
    // Why a coordinator's thread stays, or the model it can go on with (next_model.rs).
    for key in ["exactModel", "nextModel"] {
        if let Some(fact) = record.get(key) {
            wait[key] = fact.clone();
        }
    }
    notice.quota_wait = Some(wait);
    // Include Wait for reset as a standard `restartAgent` action on the notice when blocked, so
    // even older v11.2.1+ phones that ignore `quotaWait` can arm automatic continuation.
    if mode == "quotaBlocked" && !notice.actions.iter().any(|a| a.id == ACTION_WAIT_FOR_RESET) {
        notice.actions.insert(
            0,
            SessionChatTerminalNoticeAction {
                id: ACTION_WAIT_FOR_RESET.to_string(),
                label: "Wait for reset".to_string(),
                kind: SessionChatTerminalNoticeActionKind::RestartAgent,
                send: None,
            },
        );
    }
    if let Some(name) = record["moveTo"]["name"].as_str() {
        notice.actions.insert(
            0,
            SessionChatTerminalNoticeAction {
                id: super::grok_limit::ACTION_MOVE.to_string(),
                label: format!("Use {name}"),
                kind: SessionChatTerminalNoticeActionKind::RestartAgent,
                send: None,
            },
        );
    }
}

/// The account the limit card offers to move the chat to (grok_limit.rs).
pub(super) fn move_target(project_id: &str, session_id: &str) -> Option<String> {
    let record = current_cached(project_id, session_id)?;
    matches!(record["status"].as_str(), Some("blocked" | "waiting"))
        .then(|| record["moveTo"]["id"].as_str().map(str::to_string))?
}

/// A chat waiting here is moving to another account: ends its wait in `runtime`, so its old
/// screen's limit neither shows again nor sends anything.
pub(super) fn end_for_switch(session: &Value, runtime: &mut Map<String, Value>) {
    let Some(record) = runtime.get_mut(RUNTIME_KEY).filter(|r| r.is_object()) else {
        return;
    };
    record["status"] = json!("suppressed");
    record["claim"] = Value::Null;
    record["resumeAt"] = Value::Null;
    record["moveTo"] = Value::Null;
    record["updatedAt"] = json!(Utc::now().to_rfc3339());
    if let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str()) {
        set_cached(pid, sid, Some(record.clone()));
    }
}

/// Sidebar red dot state (`blockedSince`, `blockedReason`) for a quota-blocked session.
/// Returns `None` once the user clicks "Wait for reset" or "Dismiss" (Q4461).
pub(crate) fn blocked_state(session: &Value) -> Option<(String, String)> {
    let record = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .filter(|v| v.is_object())?;
    if record["status"].as_str() != Some("blocked") {
        return None;
    }
    let since = record["since"]
        .as_str()
        .or_else(|| record["detectedAt"].as_str())
        .unwrap_or_default()
        .to_string();
    let reason = match parse_rfc3339(record.get("resetsAt")) {
        Some(at) if at > Utc::now() => format!(
            "Blocked: quota reached (resets in {}). Open to wait for reset, switch model, or dismiss.",
            short_countdown(at - Utc::now())
        ),
        _ => "Blocked: quota reached. Open to wait for reset, switch model, or dismiss.".to_string(),
    };
    Some((since, reason))
}

/// Additive presentation fields `(quotaResetsAt, quotaWaitState)` for the sidebar countdown badge.
pub(crate) fn presentation_fields(session: &Value) -> Option<(Option<String>, &'static str)> {
    let record = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .filter(|v| v.is_object())?;
    let state = match record["status"].as_str() {
        Some("blocked") => "blocked",
        Some("waiting") => "waiting",
        _ => return None,
    };
    let resets_at = record["resetsAt"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((resets_at, state))
}

/// Whether this session is currently paused on a non-account-switched quota limit (`blocked` or
/// `waiting`), used to suppress quiet nudges, stall dots, coordinator report delivery, and
/// Autopilot `TurnCutOff` retries.
pub(crate) fn is_quota_paused(session: &Value) -> bool {
    session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}/status"))
        .and_then(Value::as_str)
        .is_some_and(|status| matches!(status, "blocked" | "waiting"))
}

/// Restores saved `quotaLimit` state into memory on gxserver startup and re-arms any pending
/// wait-for-reset wake timer.
pub(crate) fn restore(state: &AppState, repo: &DomainRepository<'_>, session: &Value) {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    let Some(mut record) = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .filter(|v| v.is_object())
        .cloned()
    else {
        return;
    };
    if !belongs_here(repo, session) {
        let _ = save_state(state, repo, session, None);
        return;
    }
    match record["status"].as_str() {
        Some("resuming") => {
            // Restart interrupted an in-flight continuation: return to blocked so the user sees it
            // rather than double-sending.
            record["status"] = json!("blocked");
            record["claim"] = Value::Null;
            record["updatedAt"] = json!(Utc::now().to_rfc3339());
            let _ = save_state(state, repo, session, Some(record));
        }
        Some("waiting") => {
            let now = Utc::now();
            let lifecycle = session["lifecycleState"].as_str().unwrap_or_default();
            let stale = lifecycle != "running"
                || parse_rfc3339(record.get("resumeAt")).is_some_and(|at| {
                    now - at > chrono::Duration::minutes(STALE_WAIT_DROP_MINUTES)
                });
            if stale {
                let _ = save_state(state, repo, session, None);
            } else {
                set_cached(pid, sid, Some(record.clone()));
                if let Some(resume_at) = parse_rfc3339(record.get("resumeAt")) {
                    super::api_errors::wake_at(state, pid, sid, resume_at);
                }
            }
        }
        Some("blocked" | "dismissed" | "suppressed") => {
            set_cached(pid, sid, Some(record));
        }
        _ => {
            set_cached(pid, sid, None);
        }
    }
}

/// A coordinator's thread that found no model of its list with room when it stopped looks again
/// while it waits, as an agent with saved accounts does (recovery.rs). Whether it goes on now.
fn look_again(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    record: &Value,
) -> Result<bool, DomainStateError> {
    use super::next_model::{add_card_facts, go, next, Next, Waiting};
    // A reset that is due sends Continue instead.
    let due = |key: &str| parse_rfc3339(record.get(key)).is_some_and(|at| at <= Utc::now());
    if !matches!(record["status"].as_str(), Some("blocked" | "waiting"))
        || !session["runtimeSettings"][crate::coordinators::THREAD_MODELS_KEY].is_object()
        || !record["moveTo"].is_null()
        || due("resumeAt")
        || due("resetsAt")
    {
        return Ok(false);
    }
    let model = record["model"].as_str().unwrap_or_default();
    match next(state, repo, session, model, None)? {
        Next::Moving => Ok(true),
        Next::Go(steps) => {
            let Some(project) = repo.get_project(session["projectId"].as_str().unwrap_or(""))?
            else {
                return Ok(false);
            };
            let waiting = Waiting {
                quota: record.clone(),
                ..Default::default()
            };
            let from = Some(model).filter(|model| !model.is_empty());
            go(state, repo, &project, session, from, None, steps, waiting)
        }
        offer @ Next::Offer(_) => {
            let mut offered = record.clone();
            add_card_facts(&mut offered, &offer);
            if offered != *record {
                save_state(state, repo, session, Some(offered))?;
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

/// Ends the wait of `session` as its card's Dismiss does, for a Stop from elsewhere. Whether it
/// waited.
pub(super) fn stop(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
) -> Result<bool, DomainStateError> {
    if !is_quota_paused(session) {
        return Ok(false);
    }
    let mut record = session["runtimeSettings"][RUNTIME_KEY].clone();
    record["status"] = json!("dismissed");
    record["resumeAt"] = Value::Null;
    record["updatedAt"] = json!(Utc::now().to_rfc3339());
    save_state(state, repo, session, Some(record))?;
    Ok(true)
}

/// Called from `recovery::collect` for every running session: if this session is armed in
/// `quotaLimit.status == "waiting"` and `resumeAt <= now`, claims a one-shot continuation plan.
pub(crate) fn plan_due_resume(
    state: &AppState,
    db: &rusqlite::Connection,
    repo: &DomainRepository<'_>,
    session: &Value,
) -> Result<Option<recovery::Plan>, DomainStateError> {
    if session["lifecycleState"].as_str() != Some("running") {
        return Ok(None);
    }
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return Ok(None);
    };
    let Some(record) = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .filter(|v| v.is_object())
    else {
        return Ok(None);
    };
    if look_again(state, repo, session, record)? {
        return Ok(None);
    }
    if record["status"].as_str() != Some("waiting") {
        return Ok(None);
    }
    if record["autoArmedByAutopilot"].as_bool() == Some(true) {
        let covered = repo.get_project(pid)?.is_some_and(|project| {
            crate::autopilot::read_config(&state.paths).covers(
                pid,
                crate::autopilot::main_project_of(&project).as_deref(),
                sid,
            )
        });
        if !covered {
            let mut reverted = record.clone();
            reverted["status"] = json!("blocked");
            reverted["autoArmedByAutopilot"] = Value::Null;
            reverted["updatedAt"] = json!(Utc::now().to_rfc3339());
            save_state(state, repo, session, Some(reverted))?;
            return Ok(None);
        }
    }
    let now = Utc::now();
    // If an assistant reply already cleared the error, clear the wait without sending anything.
    if crate::session_chat_notice_progress::has_cleared_error(state, pid, sid) {
        save_state(state, repo, session, None)?;
        return Ok(None);
    }
    if let Some(resume_at) = parse_rfc3339(record.get("resumeAt")) {
        if resume_at > now {
            super::api_errors::wake_at(state, pid, sid, resume_at);
            return Ok(None);
        }
        if now - resume_at > chrono::Duration::minutes(STALE_WAIT_DROP_MINUTES) {
            save_state(state, repo, session, None)?;
            return Ok(None);
        }
    }
    if crate::session_chat_send::transcript_pending_question_prompt(session).is_some() {
        return Ok(None);
    }
    let _gate = state.accounts.mutation_gate();
    let Some(fresh) = repo.get_session(pid, sid)? else {
        return Ok(None);
    };
    if fresh
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}/status"))
        .and_then(Value::as_str)
        != Some("waiting")
    {
        return Ok(None);
    }
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(db, pid, sid);
    if queue.queue.iter().any(|p| p.state != "queued") {
        return Ok(None);
    }
    let claim = uuid::Uuid::new_v4().to_string();
    let mut updated = fresh
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    updated["status"] = json!("resuming");
    updated["claim"] = json!(claim);
    updated["resumedAt"] = json!(now.to_rfc3339());
    updated["updatedAt"] = json!(now.to_rfc3339());
    save_state(state, repo, &fresh, Some(updated))?;
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Info,
        event: "quotaWaitResuming".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({ "projectId": pid, "sessionId": sid })),
    });
    let coordinator = fresh["runtimeSettings"]
        .as_object()
        .is_some_and(crate::agents::session_is_coordinator);
    Ok(Some(recovery::Plan::for_quota_wait(
        pid.into(),
        sid.into(),
        claim,
        queue.deliverable_head().map(|p| p.id.clone()),
        coordinator,
    )))
}

/// Settles a `quota_wait` continuation claim after `recovery::deliver` finishes sending.
pub(crate) fn finish_delivery(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    claim: &str,
    result: Result<(), DomainStateError>,
) {
    let _gate = state.accounts.mutation_gate();
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(session)) = repo.get_session(project_id, session_id) else {
        return;
    };
    let Some(mut record) = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
        .filter(|v| v.is_object())
        .cloned()
    else {
        return;
    };
    if record["claim"].as_str() != Some(claim) {
        return;
    }
    match result {
        Ok(()) => {
            // Suppress the old banner until it scrolls off screen so the next 5s probe does not
            // re-block on the pre-continuation terminal output.
            record["status"] = json!("suppressed");
            record["claim"] = Value::Null;
            record["resumeAt"] = Value::Null;
            record["updatedAt"] = json!(Utc::now().to_rfc3339());
            let _ = save_state(state, &repo, &session, Some(record));
            crate::server::request_report_retry(&(project_id.to_string(), session_id.to_string()));
            crate::server::note_thread_resumed_after_limit(state, &db, &session);
        }
        Err(error) => {
            let now = Utc::now();
            if super::continuation::not_ready(&error) {
                let next = now + chrono::Duration::minutes(2);
                record["status"] = json!("waiting");
                record["claim"] = Value::Null;
                record["resumeAt"] = json!(next.to_rfc3339());
                record["updatedAt"] = json!(now.to_rfc3339());
                let _ = save_state(state, &repo, &session, Some(record));
                super::api_errors::wake_at(state, project_id, session_id, next);
            } else {
                record["status"] = json!("blocked");
                record["claim"] = Value::Null;
                record["updatedAt"] = json!(now.to_rfc3339());
                let _ = save_state(state, &repo, &session, Some(record));
            }
        }
    }
    let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
    detector.publish_screen_state(project_id, session_id);
}

fn short_countdown(remaining: chrono::Duration) -> String {
    let secs = remaining.num_seconds().max(0);
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", (secs + 59) / 60)
    } else {
        let hours = secs / 3600;
        let mins = (secs % 3600) / 60;
        if mins == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {mins}m")
        }
    }
}

fn local_clock(at: DateTime<Utc>) -> String {
    let local = at.with_timezone(&chrono::Local);
    let today = chrono::Local::now().date_naive();
    let clock = crate::clock_text::moment(&local, "{time}");
    if local.date_naive() == today {
        format!("at {clock}")
    } else if Some(local.date_naive()) == today.succ_opt() {
        format!("tomorrow at {clock}")
    } else {
        format!("on {} at {clock}", local.format("%b %-d"))
    }
}
