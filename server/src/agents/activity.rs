use std::path::Path;

use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::*;
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::project_session_title_projection;
use crate::session_status::{
    compute_activity_update, is_stale_activity_event, normalize_agent_activity_value, parse_iso_ms,
    ActivityUpdate, TURN_COMPLETE_ATTENTION_SOURCE,
};

pub(crate) const FIRST_PROMPT_AUTO_TITLE_ATTEMPT_ID_KEY: &str =
    "gxserverFirstPromptAutoTitleAttemptId";
pub(crate) fn cancel_first_prompt_auto_title(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let session = require_session(repository, lifecycle)?;
    let runtime_settings = object_field(&session, "runtimeSettings");
    let previous_status =
        read_text_from_map(&runtime_settings, "gxserverFirstPromptAutoTitleStatus");
    if previous_status.as_deref() != Some("running") {
        let mut result = Map::new();
        result.insert("changed".to_string(), Value::Bool(false));
        if let Some(status) = previous_status.clone() {
            result.insert("previousStatus".to_string(), Value::String(status.clone()));
            result.insert(
                "reason".to_string(),
                Value::String(format!("already-{status}")),
            );
        } else {
            result.insert(
                "reason".to_string(),
                Value::String("not-running".to_string()),
            );
        }
        result.insert("session".to_string(), session);
        return Ok(Value::Object(result));
    }
    let mut next_runtime = runtime_settings;
    next_runtime.insert(
        "gxserverFirstPromptAutoTitleCancelledAt".to_string(),
        json!(now_iso()),
    );
    if let Some(prompt) = read_text_from_map(&next_runtime, "firstUserMessage") {
        next_runtime.insert(
            "gxserverFirstPromptAutoTitleCancelledPrompt".to_string(),
            json!(prompt),
        );
    }
    next_runtime.insert(
        "gxserverFirstPromptAutoTitleReason".to_string(),
        json!(read_text(params, "reason").unwrap_or_else(|| "userCancelled".to_string())),
    );
    next_runtime.insert(
        "gxserverFirstPromptAutoTitleStatus".to_string(),
        json!("cancelled"),
    );
    let mut update = lifecycle_update(lifecycle);
    update.insert("runtimeSettings".to_string(), Value::Object(next_runtime));
    let updated = repository.update_session(&update)?;
    Ok(json!({
        "changed": true,
        "previousStatus": "running",
        "reason": "cancelled",
        "session": updated,
    }))
}

pub(crate) fn update_agent_activity_endpoint(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    update_agent_activity_endpoint_with_presence(repository, lifecycle, params, None)
}

pub(crate) fn update_agent_activity_endpoint_with_presence(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
    client_presence: Option<&crate::client_presence::ClientPresence>,
) -> Result<Value, DomainStateError> {
    struct AcpStateInvalidator<'a>(&'a LifecycleParams);
    impl Drop for AcpStateInvalidator<'_> {
        fn drop(&mut self) {
            crate::acp::channel::invalidate_channel_state(&self.0.project_id, &self.0.session_id);
        }
    }
    crate::acp::channel::invalidate_channel_state(&lifecycle.project_id, &lifecycle.session_id);
    let _invalidate_on_exit = AcpStateInvalidator(lifecycle);
    let current = require_session(repository, lifecycle)?;
    if launch_agent_mismatch(&current, read_text(params, "agentName").as_deref()) {
        let previous = normalize_agent_activity_value(
            object_field(&current, "runtimeSettings").get("agentActivity"),
            "idle",
        );
        return Ok(json!({
            "activity": previous,
            "enteredAttention": false,
            "previousActivity": previous.get("activity").and_then(Value::as_str).unwrap_or("idle"),
            "session": current,
        }));
    }
    let mut update = compute_activity_update(&current, params, None);
    // Explicit activity RPCs (bell, escape, acknowledge, …) must not erase a
    // pending Session Chat card; hook ingest and the transcript retire it.
    let escape_denied_approval = escape_denies_stored_approval(&current, params);
    if !escape_denied_approval {
        carry_session_chat_prompt(&current, &mut update.activity);
    }
    // A coordinator's turn that ends while its workers run is stored as seen
    // (CDXC:Notifications 2026-11-14 in coordinators/quiet_turn_end.rs).
    // The end of the turn Ghostex's own idle compaction started changes nothing the user sees
    // (CDXC:Notifications 2026-11-30 in agents/idle_compaction.rs).
    let compaction_turn_end =
        super::idle_compaction::quiet_compaction_turn_end(&current, &mut update);
    // A Terminal-based Claude chat's command turn (program_status/command_turn.rs).
    let no_model_turn_end =
        !compaction_turn_end && super::command_turns::quiet_no_model_turn_end(params, &mut update);
    let recovered = !compaction_turn_end
        && !no_model_turn_end
        && params.get(crate::program_status::PROGRAM_STATUS_ERROR_PARAM)
            != Some(&Value::Bool(true))
        && crate::accounts::api_errors::turn_recovers_failure(&current, &update);
    let quiet_turn_end = !compaction_turn_end
        && !no_model_turn_end
        && crate::coordinators::quiet_turn_end(repository, &current, &mut update);
    let quiet_answer = quiet_turn_end
        .then(|| crate::coordinators::answers_user(repository, &current))
        .flatten();
    if !compaction_turn_end && !no_model_turn_end && !quiet_turn_end {
        quiet_viewed_turn_end(&current, &mut update, client_presence);
    }
    // The user's own opening of a working chat is final.
    if read_text(params, "event").as_deref() != Some("acknowledge") {
        crate::coordinators::keep_answer_unread(&current, &mut update, client_presence);
    }
    let mut runtime_settings = object_field(&current, "runtimeSettings");
    if recovered {
        crate::accounts::api_errors::clear_recovered_failure(&mut runtime_settings);
    }
    crate::coordinators::follow_unread_answer(&mut runtime_settings, &update);
    if compaction_turn_end {
        super::idle_compaction::forget_compaction_turn(&mut runtime_settings);
    }
    runtime_settings.insert("agentActivity".to_string(), update.activity.clone());
    promote_draft_on_first_activity(
        &current,
        &mut runtime_settings,
        update.last_active_at.as_deref(),
    );
    let mut session_update = lifecycle_update(lifecycle);
    session_update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    if let Some(last_active_at) = update.last_active_at.clone() {
        session_update.insert("lastActiveAt".to_string(), json!(last_active_at));
    }
    let session = repository.update_session(&session_update)?;
    let mut result = json!({
        "activity": update.activity,
        "enteredAttention": update.entered_attention,
        "previousActivity": update.previous_activity,
        "session": session,
    });
    if escape_denied_approval {
        result["sessionChatPromptChanged"] = json!(true);
    }
    if quiet_turn_end {
        result["quietTurnEnd"] = json!(true);
        result["quietAnswer"] = json!(quiet_answer);
    }
    Ok(result)
}

/// Marks a finished turn as quiet on this computer when it lands while the user already has that
/// chat open and visible in a focused Ghostex window (GitHub #1312). Waits that need the user
/// (pending approvals, question cards, terminal bells) are left alone so they still alert.
pub(crate) fn quiet_viewed_turn_end(
    session: &Value,
    update: &mut crate::session_status::ActivityUpdate,
    client_presence: Option<&crate::client_presence::ClientPresence>,
) -> bool {
    let Some(presence) = client_presence else {
        return false;
    };
    if !crate::session_status::update_enters_turn_complete_attention(update)
        || update.activity.get("sessionChatPrompt").is_some()
        || session_chat_prompt_setting(session).is_some()
        || crate::session_approval::session_has_question(session)
    {
        return false;
    }
    let Some(project_id) = session.get("projectId").and_then(Value::as_str) else {
        return false;
    };
    let Some(session_id) = session.get("sessionId").and_then(Value::as_str) else {
        return false;
    };
    if !presence.is_session_viewed(project_id, session_id) {
        return false;
    }
    crate::session_status::mark_entered_turn_end_quiet_while_viewing(update);
    true
}

/// CDXC:SessionStatus 2026-10-27 WHY:
/// An approval answered with Escape in the terminal (every agent's permission prompt cancels on it: Claude's "Esc to cancel") ends through no hook, as the chat's own Deny does (CDXC:SessionChat 2026-09-25 in session_chat_interactive.rs), so the stored card, and with it the red waiting-for-approval dot, stayed until the next finished turn (seen live 2026-10-27, throwaway G0lnj). The Escape the terminal reports retires a stored approval card; a question card stays, since Escape in a question form can mean something else.
fn escape_denies_stored_approval(session: &Value, params: &Map<String, Value>) -> bool {
    read_text(params, "event").as_deref() == Some("escape")
        && session_chat_prompt_setting(session)
            .and_then(|stored| crate::session_chat::parse_stored_session_chat_prompt(&stored))
            .is_some_and(|prompt| {
                matches!(
                    prompt,
                    crate::session_chat::SessionChatInteractivePrompt::Approval { .. }
                )
            })
}

pub(crate) fn ingest_agent_hook_event(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
    home_dir: &Path,
) -> Result<Value, DomainStateError> {
    crate::acp::channel::invalidate_channel_state(&lifecycle.project_id, &lifecycle.session_id);
    ingest_agent_hook_event_with_presence(repository, lifecycle, params, home_dir, None)
}

pub(crate) fn ingest_agent_hook_event_with_presence(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
    home_dir: &Path,
    client_presence: Option<&crate::client_presence::ClientPresence>,
) -> Result<Value, DomainStateError> {
    let current = require_session(repository, lifecycle)?;
    if crate::agent_hooks::resolution::is_codex_subagent_transcript(
        read_text(params, "agentSessionPath").as_deref(),
    ) {
        return Ok(json!({
            "changed": false,
            "enteredAttention": false,
            "reason": "subagent-hook",
            "session": current,
        }));
    }
    // A Codex approval its own reviewer decides is no user approval: no card, no attention
    // (GitHub #597, session_chat_approval_call.rs `codex_reviewer_decides`).
    if crate::session_chat_approval_call::codex_reviewer_decides(params, &current) {
        return Ok(json!({
            "changed": false,
            "enteredAttention": false,
            "reason": "codex-auto-review",
            "session": current,
        }));
    }
    let hook_activity = normalize_agent_hook_event_activity(params)
        .filter(|_| !super::idle_compaction::start_keeps_unread(&current, params));
    // The agent's own hook, or the hook-free observer posting the same event for it.
    let _identity_source = crate::session_identity_log::identity_write_source(format!(
        "{}:{}",
        if params
            .get(crate::hookless_activity::OBSERVER_MARK)
            .and_then(Value::as_bool)
            == Some(true)
        {
            "hooklessObserver"
        } else {
            "hook"
        },
        read_text(params, "eventName").unwrap_or_else(|| "unknown".to_string())
    ));
    let observed_identity = resolve_session_identity(&IdentityInput {
        agent_id: None,
        agent_name: read_text(params, "agentName"),
        agent_session_id: read_text(params, "agentSessionId"),
        agent_session_path: read_text(params, "agentSessionPath"),
        runtime_settings: Map::new(),
        startup_text: None,
    });
    if launch_agent_mismatch(&current, observed_identity.agent_id.as_deref()) {
        let previous = normalize_agent_activity_value(
            object_field(&current, "runtimeSettings").get("agentActivity"),
            "idle",
        );
        return Ok(json!({
            "activity": previous,
            "changed": false,
            "enteredAttention": false,
            "previousActivity": previous.get("activity").and_then(Value::as_str).unwrap_or("idle"),
            "projection": project_session_title_projection(&current),
            "reason": "agent-hook-agent-mismatch",
            "session": current,
        }));
    }
    let (metadata_result, mut session) = apply_session_state_update(
        repository,
        lifecycle,
        params,
        SessionIdentityUpdateSource::Passive,
    )?;
    let conversation_id_held = metadata_result.get("reason").and_then(Value::as_str)
        == Some(DRAFT_AGENT_SWITCH_REASON)
        && read_text(params, "agentSessionId").is_some();
    let mut changed = metadata_result
        .get("changed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut reason = metadata_result
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("unchanged")
        .to_string();
    if reason == "passive-session-identity-conflict" {
        let previous = normalize_agent_activity_value(
            object_field(&current, "runtimeSettings").get("agentActivity"),
            "idle",
        );
        let mut result = object_from_value(json!({
            "activity": previous,
            "changed": false,
            "enteredAttention": false,
            "previousActivity": previous.get("activity").and_then(Value::as_str).unwrap_or("idle"),
            "projection": project_session_title_projection(&current),
            "reason": "passive-session-identity-conflict",
            "session": current,
        }));
        if let Some(conflict) = metadata_result.get("identityConflict").cloned() {
            result.insert("identityConflict".to_string(), conflict);
        }
        return Ok(Value::Object(result));
    }
    if let Some(restarted) =
        crate::session_chat_fleet_status::record_agent_start(repository, &session, params)?
    {
        session = restarted;
        changed = true;
    }
    let mut activity_update: Option<ActivityUpdate> = None;
    let mut quiet_turn_end = false;
    let mut quiet_answer = None;
    let mut session_chat_prompt_changed = false;
    let mut session_chat_activity_changed = false;
    let normalized_event = read_text(params, "eventName")
        .or_else(|| read_text(params, "rawEventName"))
        .unwrap_or_default();
    if normalized_event.eq_ignore_ascii_case("interrupt") {
        crate::program_status::note_program_status_interrupt(
            &lifecycle.project_id,
            &lifecycle.session_id,
        );
    }
    // The end of a `/clear` turn runs no model reply (program_status/command_turn.rs).
    if normalized_event.eq_ignore_ascii_case("SessionStart")
        && read_text(params, "hookSource")
            .or_else(|| read_text(params, "source"))
            .as_deref()
            == Some("clear")
    {
        crate::program_status::note_claude_cleared(&lifecycle.project_id, &lifecycle.session_id);
    }
    if normalize_agent_id(params.get("agentName").and_then(Value::as_str)).as_deref()
        == Some("antigravity")
    {
        let stop = normalized_event.eq_ignore_ascii_case("stop");
        if stop
            && params
                .get("terminationReason")
                .or_else(|| params.get("termination_reason"))
                .and_then(Value::as_str)
                .is_some_and(|reason| {
                    let lower = reason.to_ascii_lowercase();
                    lower.contains("cancel")
                        || lower.contains("interrupt")
                        || lower.contains("abort")
                })
        {
            crate::program_status::note_program_status_interrupt(
                &lifecycle.project_id,
                &lifecycle.session_id,
            );
        }
        crate::program_status::note_antigravity_background_wait(
            &lifecycle.project_id,
            &lifecycle.session_id,
            stop && crate::agent_hooks::event_mapping::antigravity_stop_awaits_background_work(
                &Value::Object(params.clone()),
            ),
        );
    }
    let mut activity_reason = if hook_activity.is_some() {
        "activity-unchanged".to_string()
    } else {
        "metadata-only".to_string()
    };
    if let Some(activity) = hook_activity {
        let now_ms = params
            .get("statusUpdatedAt")
            .and_then(Value::as_str)
            .and_then(parse_iso_ms)
            .unwrap_or_else(now_ms);
        let mut activity_params = params.clone();
        if activity == "attention" && is_turn_complete_hook_event(params) {
            activity_params.insert(
                "attentionSource".to_string(),
                json!(TURN_COMPLETE_ATTENTION_SOURCE),
            );
        }
        activity_params.insert("activity".to_string(), json!(activity));
        activity_params.insert(
            "nowMs".to_string(),
            Value::Number(serde_json::Number::from(now_ms)),
        );
        let mut update = compute_activity_update(&session, &activity_params, None);
        /*
        CDXC:SessionChat 2026-07-31:
        Session Chat interactive-prompt capture. compute_activity_update
        rebuilds agentActivity from a fixed struct, so the stored
        sessionChatPrompt must be explicitly re-attached (kept, replaced, or
        dropped) here or every activity write would erase it. The key is also
        in the persistable_agent_activity_snapshot whitelist so a prompt-only
        change forces a persist.
        */
        let session_chat_prompt_before = session_chat_prompt_setting(&session);
        let session_chat_prompt_after = next_session_chat_prompt_setting(
            session_chat_prompt_before.as_deref(),
            params,
            &activity,
        );
        let transcript_path = params
            .get("agentSessionPath")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                session
                    .pointer("/runtimeSettings/agentSessionPath")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        let session_chat_prompt_after = crate::session_chat_approval_call::settle_stored_approval(
            &lifecycle.project_id,
            &lifecycle.session_id,
            params,
            session_chat_prompt_after,
            transcript_path.as_deref(),
        );
        session_chat_prompt_changed =
            session_chat_prompt_before.as_deref() != session_chat_prompt_after.as_deref();
        if session_chat_prompt_changed {
            crate::session_chat_send::note_session_chat_prompt_card(
                &lifecycle.project_id,
                &lifecycle.session_id,
                session_chat_prompt_after.as_deref(),
            );
        }
        if let Some(prompt_json) = session_chat_prompt_after.as_deref() {
            if let Some(activity_object) = update.activity.as_object_mut() {
                activity_object.insert("sessionChatPrompt".to_string(), json!(prompt_json));
            }
        }
        if !is_stale_activity_event(&session, now_ms) {
            // A coordinator's turn that ends while its workers run is stored as seen
            // (CDXC:Notifications 2026-11-14 in coordinators/quiet_turn_end.rs).
            // The end of the turn Ghostex's own idle compaction started changes nothing the
            // user sees (CDXC:Notifications 2026-11-30 in agents/idle_compaction.rs).
            let compaction_turn_end =
                super::idle_compaction::quiet_compaction_turn_end(&session, &mut update);
            // A command's turn that ran no model reply (CDXC:Notifications 2026-12-05 in
            // agents/command_turns.rs).
            let no_model_turn_end = !compaction_turn_end
                && super::command_turns::quiet_no_model_turn_end(params, &mut update);
            let recovered = !compaction_turn_end
                && !no_model_turn_end
                && params.get(crate::hookless_activity::CODEX_TURN_FAILED_PARAM)
                    != Some(&Value::Bool(true))
                && crate::accounts::api_errors::turn_recovers_failure(&session, &update);
            quiet_turn_end = !compaction_turn_end
                && !no_model_turn_end
                && crate::coordinators::quiet_turn_end(repository, &session, &mut update);
            quiet_answer = quiet_turn_end
                .then(|| crate::coordinators::answers_user(repository, &session))
                .flatten();
            if !compaction_turn_end && !no_model_turn_end && !quiet_turn_end {
                quiet_viewed_turn_end(&session, &mut update, client_presence);
            }
            crate::coordinators::keep_answer_unread(&session, &mut update, client_presence);
            let next_activity_name = update
                .activity
                .get("activity")
                .and_then(Value::as_str)
                .unwrap_or("idle");
            session_chat_activity_changed = is_session_chat_working_activity(next_activity_name)
                != is_session_chat_working_activity(&update.previous_activity);
            let activity_changed = should_persist_activity_update(&session, &update);
            if activity_changed {
                let mut runtime_settings = object_field(&session, "runtimeSettings");
                if recovered {
                    crate::accounts::api_errors::clear_recovered_failure(&mut runtime_settings);
                }
                crate::coordinators::follow_unread_answer(&mut runtime_settings, &update);
                runtime_settings.insert("agentActivity".to_string(), update.activity.clone());
                if compaction_turn_end {
                    super::idle_compaction::forget_compaction_turn(&mut runtime_settings);
                }
                promote_draft_on_first_activity(
                    &session,
                    &mut runtime_settings,
                    update.last_active_at.as_deref(),
                );
                let mut session_update = lifecycle_update(lifecycle);
                session_update.insert(
                    "runtimeSettings".to_string(),
                    Value::Object(runtime_settings),
                );
                if let Some(last_active_at) = update.last_active_at.clone() {
                    session_update.insert("lastActiveAt".to_string(), json!(last_active_at));
                }
                session = repository.update_session(&session_update)?;
                changed = true;
            }
            activity_reason = if activity_changed {
                "activity-updated".to_string()
            } else {
                "activity-unchanged".to_string()
            };
            activity_update = Some(update);
        } else {
            activity_reason = "stale-activity-event".to_string();
            session_chat_activity_changed = false;
            /*
            CDXC:AgentScreenDetection 2026-09-03:
            Staleness orders ACTIVITY transitions: an event older than the
            last transition must not move the activity backwards. The card
            is not ordered by that clock — it is scoped to one tool call by
            next_session_chat_prompt_setting — so a question that arrives
            "stale" (its PreToolUse hook raced a subagent's hook or the
            question's own permission Notification, both of which bump
            lastChangedAt) is still the question the terminal is showing.
            Dropping it here left the chat with no card at all, because the
            hook is the only live source for a pending Claude question.
            Persist the prompt alone onto the stored activity object.
            */
            if session_chat_prompt_changed {
                let mut runtime_settings = object_field(&session, "runtimeSettings");
                let mut stored_activity = runtime_settings
                    .get("agentActivity")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if let Some(activity_object) = stored_activity.as_object_mut() {
                    match session_chat_prompt_after.as_deref() {
                        Some(prompt_json) => {
                            activity_object
                                .insert("sessionChatPrompt".to_string(), json!(prompt_json));
                        }
                        None => {
                            activity_object.remove("sessionChatPrompt");
                        }
                    }
                }
                runtime_settings.insert("agentActivity".to_string(), stored_activity);
                let mut session_update = lifecycle_update(lifecycle);
                session_update.insert(
                    "runtimeSettings".to_string(),
                    Value::Object(runtime_settings),
                );
                session = repository.update_session(&session_update)?;
                changed = true;
            }
        }
    }
    /*
    CDXC:Drafts 2026-08-28:
    The PRECISE half of draft promotion, and the reason the activity-based half
    above can stay conservative. `UserPromptSubmit` — or any hook carrying the
    prompt text itself — is positive evidence that the USER prompted this agent,
    which nothing a CLI does while starting up can produce. It runs outside the
    activity block on purpose: a prompt-submit hook often carries no status at
    all, so `hook_activity` is `None` and that block never executes.
    */
    if session_is_draft(&session) {
        let mut runtime_settings = object_field(&session, "runtimeSettings");
        if promote_draft_on_prompt_evidence(params, &mut runtime_settings) {
            let mut session_update = lifecycle_update(lifecycle);
            session_update.insert(
                "runtimeSettings".to_string(),
                Value::Object(runtime_settings),
            );
            session = repository.update_session(&session_update)?;
            changed = true;
        }
    }
    /*
    CDXC:AgentHooks 2026-06-22-08:31:
    Hook ingestion must mirror TypeScript's accepted-event reduction order: passive identity metadata, explicit activity, forced metadata-title reconciliation, then first-prompt auto-title claiming. Rejected passive conflicts stop before status, title, prompt, or presentation side effects can mutate the wrong session.
    */
    let reconciled = reconcile_agent_metadata_title(repository, lifecycle, home_dir, "pending")?;
    if let Some(reconciled_session) = reconciled.session {
        session = reconciled_session;
    }
    if reconciled.changed {
        changed = true;
    }
    let mut auto_title_claimed = false;
    if let Some(claimed_session) = claim_first_prompt_auto_title(
        repository,
        &session,
        read_text(params, "firstUserMessage"),
        is_explicit_user_prompt_submit_event(params),
    )? {
        session = claimed_session;
        changed = true;
        auto_title_claimed = true;
    }
    // CDXC:SessionTitles 2026-09-06 WHY:
    // The HTTP and sidecar schedulers dispatch on the claim reason. Adopting Codex's provisional title in this same hook must not hide a successful claim, leaving its persisted status running without a job and blocking later hooks from retrying.
    if auto_title_claimed {
        reason = "first-prompt-auto-title-claimed".to_string();
    } else if reconciled.changed {
        reason = reconciled.reason;
    } else if activity_reason != "metadata-only" {
        reason = activity_reason;
    }
    let mut result = Map::new();
    if let Some(update) = activity_update {
        result.insert("activity".to_string(), update.activity);
        result.insert(
            "enteredAttention".to_string(),
            Value::Bool(update.entered_attention),
        );
        result.insert(
            "previousActivity".to_string(),
            Value::String(update.previous_activity),
        );
    } else {
        result.insert("enteredAttention".to_string(), Value::Bool(false));
    }
    if quiet_turn_end {
        result.insert("quietTurnEnd".to_string(), Value::Bool(true));
        result.insert("quietAnswer".to_string(), json!(quiet_answer));
    }
    if conversation_id_held {
        result.insert(CONVERSATION_ID_HELD_KEY.to_string(), Value::Bool(true));
    }
    result.insert("changed".to_string(), Value::Bool(changed));
    result.insert(
        "projection".to_string(),
        project_session_title_projection(&session),
    );
    result.insert("reason".to_string(), Value::String(reason));
    result.insert(
        "sessionChatPromptChanged".to_string(),
        Value::Bool(session_chat_prompt_changed),
    );
    /*
    CDXC:SessionChat 2026-08-01:
    Session Chat's working indicator has no other source: the transcript can
    only ever SETTLE a spinner (a completed assistant row), never start one,
    because the first transcript row of a turn lands seconds after the agent
    starts. Reporting the working↔idle transition here lets the server push a
    sessionChatState frame on the chat channel, so every host gets the spinner
    and the Stop button without wiring its own activity prop. Only real
    transitions are reported — steady-state working events must not spam a
    frame every hook tick.
    */
    result.insert(
        "sessionChatActivityChanged".to_string(),
        Value::Bool(session_chat_activity_changed),
    );
    let agent_session_id = |session: &Value| {
        session
            .pointer("/runtimeSettings/agentSessionId")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let agent_session_id_changed = agent_session_id(&session).is_some()
        && agent_session_id(&session) != agent_session_id(&current);
    result.insert(
        "agentSessionIdChanged".to_string(),
        Value::Bool(agent_session_id_changed),
    );
    let context = coordinator_session_start_context(repository, lifecycle, params, &session)?;
    result.insert("session".to_string(), session);
    if let Some(context) = context {
        result.insert("additionalContext".to_string(), Value::String(context));
    }
    Ok(Value::Object(result))
}

/*
CDXC:Coordinators 2026-10-03 WHY:
ZCode has no system-prompt or config flag its launch command could carry, so a ZCode coordinator's
guide pointer rides the SessionStart hook: this endpoint answers the ingest with `additionalContext`
and the hook prints it for zcode to fold into context. Only a ZCode SessionStart on a session with
a coordinators row, of a thread, or any ZCode SessionStart while Marked handovers is Every session (its note
follows the pointer; agents/marked_handovers.rs), is answered, so every other hook response stays
unchanged. Every ZCode SessionStart also gets the Ghostex note while Tell agents about Ghostex is on
(agents/ghostex_note.rs). Since 2026-10-17 a new coordinator takes its role from the `ghostex-coordinator` skill
(coordinators/role.rs), so only coordinators made before then get the pointer; every coordinator
still gets the Marked handovers note unless Marked handovers is Off (CDXC:MarkedHandovers 2026-11-13).
CDXC:AgentGuide 2026-11-21 WHY:
An Antigravity CLI session started in Ghostex had no idea it ran in Ghostex: no note, and no skill
it could see (the `ghostex` skill is opt-in and `disable-model-invocation`, which agy honours like
Claude). agy has no system-prompt flag either, but its SessionStart hook can inject a system
message (`injectSteps`, agy 1.5.13; tested live: the message reaches the first turn, persists, and
a `--conversation` resume fires no second SessionStart). So Antigravity takes the note the way ZCode
does, through [`SESSION_START_NOTE_AGENTS`], and gets the same text a launch flag carries: the
Ghostex note, Marked handovers, and for an ordinary session the extensions' lines.
*/
/// Agents whose launch command cannot carry the Ghostex note (agents/marked_handovers.rs
/// `with_note_at`) but whose SessionStart hook adds its output to the agent's context, so the note
/// rides that hook instead. agent_hooks/notify_runtime.rs prints it in each one's shape.
///
/// CDXC:AgentGuide 2026-11-21 WHY: Kiro adds a successful `agentSpawn` hook's stdout to the
/// agent's context, and CodeBuddy and Qoder read SessionStart's `additionalContext` as Claude does
/// (each one's hooks docs). Kimi Code's SessionStart is observation-only, so Kimi is not here.
/// Qoder also fires SessionStart on `resume`, whose conversation already holds the note, so a
/// resume gets nothing, as a Claude coordinator's does.
pub(crate) const SESSION_START_NOTE_AGENTS: &[&str] =
    &["zcode", "antigravity", "kiro", "codebuddy", "qoder"];

/// Read-only `SessionStart` `additionalContext` lookup (standing role line, coordinator role
/// reminders, multi-repo note) without mutating session activity or lifecycle state. Used by
/// Native Claude's `acp-claude-session-start` hook (`/api/readSessionStartContext`) so `acp-host`
/// remains the sole owner of Native session activity.
pub(crate) fn read_session_start_context(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    agent_name: &str,
    hook_source: &str,
    session: &Value,
) -> Result<Option<String>, DomainStateError> {
    let mut params = Map::new();
    params.insert(
        "agentName".to_string(),
        Value::String(agent_name.to_string()),
    );
    params.insert(
        "eventName".to_string(),
        Value::String("SessionStart".to_string()),
    );
    if !hook_source.trim().is_empty() {
        params.insert(
            "hookSource".to_string(),
            Value::String(hook_source.trim().to_string()),
        );
    }
    coordinator_session_start_context_for_key(repository, project_id, session_id, &params, session)
}

pub(crate) const ACCEPTS_ADDITIONAL_CONTEXT: &str = "acceptsAdditionalContext";

fn coordinator_session_start_context(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
    session: &Value,
) -> Result<Option<String>, DomainStateError> {
    // Preparing context records the picture and time rules as delivered. Leave them due
    // for the first message when the reporter discards the reply. CLI hooks use the reply.
    if params
        .get(ACCEPTS_ADDITIONAL_CONTEXT)
        .and_then(Value::as_bool)
        == Some(false)
    {
        return Ok(None);
    }
    coordinator_session_start_context_for_key(
        repository,
        &lifecycle.project_id,
        &lifecycle.session_id,
        params,
        session,
    )
}

fn coordinator_session_start_context_for_key(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    params: &Map<String, Value>,
    session: &Value,
) -> Result<Option<String>, DomainStateError> {
    let agent = crate::agent_hooks::event_mapping::normalized_hook_agent_key(
        read_text(params, "agentName")
            .as_deref()
            .unwrap_or_default(),
    );
    let is_session_start = read_text(params, "eventName")
        .is_some_and(|event| event.eq_ignore_ascii_case("SessionStart"));
    let is_any_session_start = is_session_start
        || (agent == "kiro"
            && read_text(params, "eventName")
                .is_some_and(|event| event.eq_ignore_ascii_case("agentSpawn")));
    let session_runtime = session.get("runtimeSettings").and_then(Value::as_object);
    // Autopilot's supervisor works by its own playbook: the notes for chats tell it to put questions
    // to the user where nobody reads them (`autopilot::never_asks`).
    if crate::autopilot::never_asks(session) {
        return Ok(None);
    }
    // CDXC:MultiRepo 2026-11-27: an agent starting in a folder with several repos is told which
    // repos are there and to commit each one on its own (multi_repo/note.rs). A resume or fork
    // already holds it.
    // The line about the user's cloud boxes rides along (cloud_boxes/runs/guide.rs): it depends on
    // the project too, so it can't be in the note file every launch shares.
    let repos_note = (is_any_session_start
        && !cfg!(test)
        && !matches!(
            read_text(params, "hookSource").as_deref(),
            Some("resume" | "fork")
        ))
    .then(|| session.get("cwd").and_then(Value::as_str))
    .flatten()
    .and_then(|cwd| {
        let paths = crate::paths::get_gxserver_paths(None);
        let notes: Vec<String> = [
            crate::multi_repo::note::agent_note_for_cwd(cwd),
            crate::cloud_boxes::agent_note(&paths, std::path::Path::new(cwd)),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!notes.is_empty()).then(|| notes.join("\n\n"))
    });
    let load_workspace_instructions = |paths: &crate::paths::GxserverPaths| -> Option<String> {
        if cfg!(test) {
            return None;
        }
        let project = repository.get_project(project_id).ok().flatten()?;
        if crate::workspaces::session_skips_workspace_context(&project, session_runtime) {
            return None;
        }
        let (workspace_id, workspace_name) =
            crate::workspaces::project_workspace_info(repository.connection(), &project)
                .ok()
                .flatten()?;
        crate::workspaces::read_workspace_instructions_note(paths, &workspace_id, &workspace_name)
    };
    // A Claude or Codex session whose new conversation lost its earlier context gets its
    // coordinator role (coordinators/role.rs `coordinator_role_again`, GitHub #570) and/or its
    // per-session standing role line (agents/standing_role.rs, GitHub #678) back on SessionStart.
    // Codex also receives per-workspace instructions here (never inline on a shell command line).
    if matches!(agent.as_str(), "claude" | "codex") && is_session_start {
        let key = (project_id.to_string(), session_id.to_string());
        let skill_coordinator = crate::coordinators::coordinator_role_is_skill(session)
            && crate::coordinators::read_coordinator(repository.connection(), &key.0, &key.1)?
                .is_some();
        let source = read_text(params, "hookSource").unwrap_or_default();
        let coordinator_context = if skill_coordinator {
            crate::coordinators::coordinator_role_again(
                repository.connection(),
                &key,
                &agent,
                &source,
            )
        } else {
            None
        };
        let standing_role = crate::agents::standing_role::read_standing_role(
            repository.connection(),
            &key.0,
            &key.1,
        );
        let base_context = crate::agents::standing_role::session_start_context(
            coordinator_context.as_deref(),
            standing_role.as_ref().map(|record| record.role.as_str()),
            &source,
        );
        let codex_workspace_note =
            if agent == "codex" && !matches!(source.as_str(), "resume" | "fork") {
                let paths = crate::paths::get_gxserver_paths(None);
                load_workspace_instructions(&paths)
            } else {
                None
            };
        // A side chat whose conversation was compacted or cleared may have lost its first message's
        // note, while the summary still reads as its main session's role (CDXC:SideChats
        // 2026-12-13 in packages/gx-chat-core/src/composer/side_chat.rs).
        let side_chat_note = matches!(source.as_str(), "compact" | "clear")
            .then(|| crate::side_chats::parent_of(session))
            .flatten()
            .map(|parent| {
                ghostex_gx_chat_core::composer::side_chat::side_chat_note(
                    crate::side_chats::parent_role(repository.connection(), &key.0, &parent),
                )
            });
        // Whether pictures go in as they are (agents/picture_rule.rs): a resume or fork still holds it.
        let picture_line = (!matches!(source.as_str(), "resume" | "fork"))
            .then(|| {
                let paths = crate::paths::get_gxserver_paths(None);
                super::picture_rule::picture_line_at_start(repository.connection(), &paths, &key)
            })
            .flatten();
        // How to write times of day for the user (agents/time_rule.rs), kept by the same sources.
        let time_line = (!matches!(source.as_str(), "resume" | "fork"))
            .then(|| super::time_rule::time_line_at_start(repository.connection(), &key))
            .flatten();
        let combined = [
            side_chat_note.as_deref(),
            base_context.as_deref(),
            codex_workspace_note.as_deref(),
            repos_note.as_deref(),
            picture_line,
            time_line,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n\n");
        return Ok((!combined.is_empty()).then_some(combined));
    }
    let source = read_text(params, "hookSource").unwrap_or_default();
    let keeps_context = matches!(source.as_str(), "resume" | "fork");
    if !(SESSION_START_NOTE_AGENTS.contains(&agent.as_str()) && is_any_session_start)
        || keeps_context
    {
        return Ok(None);
    }
    let coordinator =
        crate::coordinators::read_coordinator(repository.connection(), project_id, session_id)?
            .is_some();
    let thread = crate::coordinators::read_thread(repository.connection(), project_id, session_id)?
        .is_some();
    let paths = crate::paths::get_gxserver_paths(None);
    // A GBot chat is a coordinator launch but replies in short plain text (gbots/playbook.md
    // "How you reply"), so it never takes the marked note (CDXC:GBots 2026-12-11).
    let gbot = super::is_gbot_chat(session.get("runtimeSettings").and_then(Value::as_object));
    let marked = if gbot {
        false
    } else if coordinator {
        super::coordinator_marks_replies(&paths)
    } else {
        thread || super::marked_handovers_enabled(&paths)
    };
    let legacy_coordinator =
        coordinator && !crate::coordinators::coordinator_role_is_skill(session);
    let workspace_instructions = load_workspace_instructions(&paths);
    let note_role = if thread && !coordinator {
        super::NoteRole::Thread
    } else {
        super::NoteRole::of_launch(coordinator)
    };
    let skips_permissions = match repository.get_project(project_id)? {
        Some(project) => super::own_terminal::saved_level_skips(
            &project,
            session,
            &super::read_agent_settings(repository.connection())?,
        ),
        None => false,
    };
    let note = super::note_text_with_workspace(
        &paths,
        marked,
        note_role,
        skips_permissions,
        workspace_instructions.as_deref(),
    );
    let standing_role = crate::agents::standing_role::read_standing_role(
        repository.connection(),
        project_id,
        session_id,
    )
    .map(|record| {
        if source == "compact" {
            let key = (project_id.to_string(), session_id.to_string());
            crate::agents::standing_role::note_hook_compaction(
                repository.connection(),
                &key,
                session,
            );
        }
        crate::agents::standing_role::session_start_note_for_other_agent(&record.role, &source)
    });
    let agy_tools_note =
        (agent == "antigravity" && crate::acp::session_is_acp(session)).then(|| {
            crate::ghostex_tools::antigravity_tools_note(crate::ghostex_tools::MCP_SERVER_NAME)
        });
    let parts = [
        legacy_coordinator.then_some(crate::coordinators::GUIDE_POINTER_COORDINATOR_INSTRUCTIONS),
        note.as_deref(),
        agy_tools_note.as_deref(),
        standing_role.as_deref(),
        repos_note.as_deref(),
    ];
    let context = parts.into_iter().flatten().collect::<Vec<_>>().join("\n\n");
    Ok((!context.is_empty()).then_some(context))
}

/// A working↔not-working flip is the only activity change the chat channel
/// cares about (attention/idle both read as "not working").
pub(crate) fn is_session_chat_working_activity(activity: &str) -> bool {
    activity == "working"
}

/// The stored Session Chat interactive prompt: a JSON string in the shared
/// `SessionChatInteractivePrompt` wire shape, kept under
/// `runtimeSettings.agentActivity.sessionChatPrompt`.
pub(crate) fn session_chat_prompt_setting(session: &Value) -> Option<String> {
    object_field(session, "runtimeSettings")
        .get("agentActivity")
        .and_then(Value::as_object)
        .and_then(|activity| activity.get("sessionChatPrompt"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/*
CDXC:SessionChat 2026-08-01:
Re-attach the stored Session Chat prompt to a freshly computed agentActivity
object. compute_activity_update rebuilds the object from the fixed
ActivityState struct, which does not know the key, so every non-hook activity
writer (terminal-title observation, explicit activity RPCs) must carry the
stored card forward — otherwise the very next title tick erases a
still-pending question card seconds after the PreToolUse hook stored it
(observed live 2026-08-01: an AskUserQuestion card never survived to a read).
Hook ingest must NOT use this: it re-derives the prompt per event
(replace / keep / clear via next_session_chat_prompt_setting). Lifecycle
resets (wake) also deliberately skip it — a woken session's card is stale.
*/
pub(crate) fn carry_session_chat_prompt(session: &Value, activity: &mut Value) {
    let Some(stored) = session_chat_prompt_setting(session) else {
        return;
    };
    if let Some(object) = activity.as_object_mut() {
        object
            .entry("sessionChatPrompt".to_string())
            .or_insert_with(|| json!(stored));
    }
}

/// Prompt disposition for one hook event: derive (AskUserQuestion-ish tool
/// input on a non-post-tool event, or PermissionRequest) → replace; the asking
/// call's own post-tool event / Stop / SessionEnd / idle transition → clear;
/// anything else — including post-tool events of OTHER tool calls, which a
/// background subagent keeps producing under the lead session's id — → keep.
/// See CDXC:AgentScreenDetection in session_chat_interactive.rs.
pub(crate) fn next_session_chat_prompt_setting(
    previous: Option<&str>,
    params: &Map<String, Value>,
    next_activity: &str,
) -> Option<String> {
    let event_name = params
        .get("eventName")
        .or_else(|| params.get("rawEventName"))
        .and_then(Value::as_str);
    let tool_name = params
        .get("toolName")
        .or_else(|| params.get("tool_name"))
        .and_then(Value::as_str);
    let tool_use_id = params
        .get("toolUseId")
        .or_else(|| params.get("tool_use_id"))
        .and_then(Value::as_str);
    let tool_input = params.get("toolInput").or_else(|| params.get("tool_input"));
    // OpenCode's hook-free observer sends the card it built from OpenCode's own approval or form
    // (`null` once none is open), since no hook payload names one (hookless_activity/opencode.rs).
    if params
        .get(crate::hookless_activity::OBSERVER_MARK)
        .and_then(Value::as_bool)
        == Some(true)
    {
        match params.get(crate::hookless_activity::OBSERVED_PROMPT) {
            Some(Value::String(prompt)) => return Some(prompt.clone()),
            Some(Value::Null) => return None,
            _ => {}
        }
    }
    let stored = previous.and_then(crate::session_chat::parse_stored_session_chat_prompt);
    if let Some(prompt) =
        crate::session_chat::derive_session_chat_prompt(tool_name, tool_input, event_name)
    {
        let approval_reason = params
            .get("approvalReason")
            .and_then(Value::as_str)
            .map(str::to_string);
        let prompt = prompt
            .with_tool_use_id(tool_use_id.map(str::to_string))
            .with_approval_reason(approval_reason);
        /*
        CDXC:SessionChat 2026-10-06 WHY:
        Claude Code follows an AskUserQuestion's PreToolUse (which carries the call's
        tool_use_id) with a PermissionRequest for the same call that carries none. Storing that
        one dropped the id, so every client saw the same question flip between two identities,
        which reset its card mid-answer and left nothing to tell a re-asked question from the
        answered one. The same prompt from an event without an id keeps the stored id.
        */
        let prompt = match stored.as_ref() {
            Some(stored)
                if prompt.tool_use_id().is_none()
                    && stored.clone().with_tool_use_id(None) == prompt =>
            {
                prompt.with_tool_use_id(stored.tool_use_id().map(str::to_string))
            }
            _ => prompt,
        };
        return serde_json::to_string(&prompt)
            .ok()
            .or_else(|| previous.map(str::to_string));
    }
    let clear = match stored.as_ref() {
        Some(stored) => crate::session_chat::session_chat_prompt_clear_decision(
            Some(stored),
            crate::session_chat::SessionChatPromptClearEvent {
                event_name,
                next_activity: Some(next_activity),
                tool_name,
                tool_use_id,
                idle_input_notification: params.get("notificationKind").and_then(Value::as_str)
                    == Some("idleInput"),
                tool_input,
            },
        ),
        // Unparsable stored text has no tool identity to scope on: the
        // tool-blind rule decides, so it cannot linger forever.
        None => {
            crate::session_chat::should_clear_session_chat_prompt(event_name, Some(next_activity))
        }
    };
    if clear {
        return None;
    }
    previous.map(str::to_string)
}

pub(crate) fn is_explicit_user_prompt_submit_event(params: &Map<String, Value>) -> bool {
    params
        .get("eventName")
        .or_else(|| params.get("rawEventName"))
        .and_then(Value::as_str)
        .is_some_and(|event_name| event_name.trim().eq_ignore_ascii_case("UserPromptSubmit"))
}

/// A hook event that names a completed turn (Codex's and Claude's `Stop`).
/// Attention entered from one is a finished answer waiting to be read, not a
/// question or approval prompt waiting to be answered.
pub(crate) fn is_turn_complete_hook_event(params: &Map<String, Value>) -> bool {
    params
        .get("eventName")
        .or_else(|| params.get("rawEventName"))
        .and_then(Value::as_str)
        .is_some_and(|event_name| event_name.trim().eq_ignore_ascii_case("Stop"))
}

pub(crate) fn claim_first_prompt_auto_title(
    repository: &DomainRepository<'_>,
    session: &Value,
    prompt: Option<String>,
    is_explicit_user_prompt_submit: bool,
) -> Result<Option<Value>, DomainStateError> {
    let decision = decide_first_prompt_auto_title_claim(
        session,
        prompt.as_deref(),
        false,
        is_explicit_user_prompt_submit,
    );
    if !decision.should_run {
        return Ok(None);
    };
    let Some(prompt) = prompt else {
        return Ok(None);
    };
    let mut runtime_settings = object_field(session, "runtimeSettings");
    /*
    CDXC:SessionFork 2026-07-11:
    A fork's initial `Fork: …` CLI rename is provisional, not the first-prompt
    generated name. Remove the defensive auto-title bit when the fork's first
    real prompt is claimed, while keeping the fork marker through the async
    job so its non-generic provisional title remains eligible.
    */
    runtime_settings.remove("autoTitleFromFirstPrompt");
    runtime_settings.remove("gxserverFirstPromptAutoTitleCancelledAt");
    runtime_settings.remove("gxserverFirstPromptAutoTitleCancelledPrompt");
    runtime_settings.remove("gxserverFirstPromptAutoTitleReason");
    runtime_settings.remove("gxserverManualTitleGenerationRequestedAt");
    runtime_settings.insert("firstUserMessage".to_string(), json!(prompt));
    runtime_settings.insert(
        "gxserverFirstPromptAutoTitleStatus".to_string(),
        json!("running"),
    );
    runtime_settings.insert(
        FIRST_PROMPT_AUTO_TITLE_ATTEMPT_ID_KEY.to_string(),
        json!(Uuid::new_v4().to_string()),
    );
    runtime_settings.insert(
        "gxserverFirstPromptAutoTitleStartedAt".to_string(),
        json!(now_iso()),
    );
    let lifecycle = LifecycleParams {
        project_id: read_text_value(session, "projectId")
            .ok_or_else(|| DomainStateError::corrupt_state("Session missing projectId."))?,
        session_id: read_text_value(session, "sessionId")
            .ok_or_else(|| DomainStateError::corrupt_state("Session missing sessionId."))?,
    };
    let mut update = lifecycle_update(&lifecycle);
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    repository.update_session(&update).map(Some)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FirstPromptAutoTitleClaimDecision {
    pub(crate) normalized_prompt: Option<String>,
    pub(crate) reason: String,
    pub(crate) should_run: bool,
    pub(crate) strategy: Option<&'static str>,
}

/*
CDXC:SessionTitles 2026-06-22-08:12:
Rust must match TypeScript gxserver's first-prompt claim boundary, not only the later background job. Claim only supported providers with generic titles and real user prompts, and skip meta and slash-command prompts without setting `running`.

CDXC:SessionTitles 2026-08-03:
Escape cancels one title-generation attempt, not every later submission of the
same prompt. A fresh explicit UserPromptSubmit may therefore re-arm identical
cancelled text, while passive sidecar, lifecycle, and later hook replays remain
blocked so cancellation cannot restart itself.
*/
pub(crate) fn decide_first_prompt_auto_title_claim(
    session: &Value,
    prompt: Option<&str>,
    allow_running: bool,
    is_explicit_user_prompt_submit: bool,
) -> FirstPromptAutoTitleClaimDecision {
    let runtime_settings = object_field(session, "runtimeSettings");
    let fork_first_prompt_rearmed = runtime_settings
        .get("forkFirstPromptAutoTitlePending")
        .and_then(Value::as_bool)
        == Some(true);
    let status = read_text_from_map(&runtime_settings, "gxserverFirstPromptAutoTitleStatus");
    let normalized_prompt = normalize_first_prompt_title_claim_prompt(prompt);
    let cancelled_prompt = normalize_first_prompt_title_claim_prompt(
        read_text_from_map(
            &runtime_settings,
            "gxserverFirstPromptAutoTitleCancelledPrompt",
        )
        .as_deref(),
    )
    .or_else(|| {
        normalize_first_prompt_title_claim_prompt(
            read_text_from_map(&runtime_settings, "firstUserMessage").as_deref(),
        )
    });
    let is_cancelled_retry_prompt = status.as_deref() == Some("cancelled")
        && normalized_prompt.is_some()
        && (normalized_prompt != cancelled_prompt || is_explicit_user_prompt_submit);
    if (status.as_deref() == Some("running") && !allow_running)
        || matches!(status.as_deref(), Some("applied" | "failed" | "skipped"))
        || (status.as_deref() == Some("cancelled") && !is_cancelled_retry_prompt)
    {
        return first_prompt_claim_decision(
            normalized_prompt,
            &format!("already-{}", status.unwrap_or_default()),
            false,
            None,
        );
    }
    if !fork_first_prompt_rearmed
        && runtime_settings
            .get("autoTitleFromFirstPrompt")
            .and_then(Value::as_bool)
            == Some(true)
    {
        return first_prompt_claim_decision(normalized_prompt, "alreadyAutoNamed", false, None);
    }
    let agent_name = first_prompt_claim_agent_name(session, &runtime_settings);
    let strategy = first_prompt_claim_strategy(agent_name.as_deref());
    if strategy.is_none() {
        return first_prompt_claim_decision(normalized_prompt, "unsupportedAgent", false, None);
    }
    let Some(normalized) = normalized_prompt.clone() else {
        return first_prompt_claim_decision(normalized_prompt, "emptyPrompt", false, strategy);
    };
    if is_first_prompt_claim_meta_prompt(&normalized) {
        return first_prompt_claim_decision(Some(normalized), "metaPrompt", false, strategy);
    }
    if is_first_prompt_claim_slash_command(prompt, &normalized) {
        return first_prompt_claim_decision(Some(normalized), "slashCommand", false, strategy);
    }
    if strategy == Some("agentAutoTitle") {
        // These agents own first-turn naming; metadata reconciliation adopts it.
        return first_prompt_claim_decision(Some(normalized), "agentAutoTitle", false, strategy);
    }
    let current_title = read_text_value(session, "title");
    // CDXC:SessionTitles 2026-09-03: a placeholder title is the
    // launcher's default, whatever its spelling, and never blocks the claim.
    let is_placeholder_title =
        read_text_from_map(&runtime_settings, "titleSource").as_deref() == Some("placeholder");
    if !fork_first_prompt_rearmed
        && !is_placeholder_title
        && !is_first_prompt_claim_generic_title(agent_name.as_deref(), current_title.as_deref())
    {
        return first_prompt_claim_decision(
            Some(normalized),
            "nonGenericCurrentTitle",
            false,
            strategy,
        );
    }
    first_prompt_claim_decision(Some(normalized), "eligible", true, strategy)
}

pub(crate) fn first_prompt_claim_decision(
    normalized_prompt: Option<String>,
    reason: &str,
    should_run: bool,
    strategy: Option<&'static str>,
) -> FirstPromptAutoTitleClaimDecision {
    FirstPromptAutoTitleClaimDecision {
        normalized_prompt,
        reason: reason.to_string(),
        should_run,
        strategy,
    }
}

pub(crate) fn first_prompt_claim_agent_name(
    session: &Value,
    runtime_settings: &Map<String, Value>,
) -> Option<String> {
    read_text_value(session, "agentId")
        .or_else(|| read_text_from_map(runtime_settings, "agentName"))
}

pub(crate) fn first_prompt_claim_strategy(agent_name: Option<&str>) -> Option<&'static str> {
    match normalize_first_prompt_claim_agent_name(agent_name).as_deref() {
        // CDXC:SessionTitles 2026-09-11 SEE-ALSO:
        // Keep Claude and Codex claim eligibility aligned with first_prompt_auto_title_strategy in server/title_generation/first_prompt_decision.rs so no running title job blocks terminal input.
        Some("claude" | "codex") => Some("agentAutoTitle"),
        // See first_prompt_auto_title_strategy: this agent names its own
        // sessions and the metadata sync adopts those names.
        Some("hermes-agent") => Some("agentAutoTitle"),
        // See first_prompt_auto_title_strategy: this agent names its own
        // conversations and the metadata sync adopts those names.
        Some("antigravity") => Some("agentAutoTitle"),
        Some("pi") => Some("generateTitleAndName"),
        // See first_prompt_auto_title_strategy: OMP names its own sessions.
        Some("omp") => Some("agentAutoTitle"),
        _ => None,
    }
}

pub(crate) fn normalize_first_prompt_claim_agent_name(value: Option<&str>) -> Option<String> {
    let normalized = value?.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "" => None,
        "openai codex" | "codex cli" => Some("codex".to_string()),
        "claude code" => Some("claude".to_string()),
        "hermes" | "hermes agent" | "hermes-agent" => Some("hermes-agent".to_string()),
        "π" => Some("pi".to_string()),
        other => Some(other.to_string()),
    }
}

pub(crate) fn is_first_prompt_claim_generic_title(
    agent_name: Option<&str>,
    title: Option<&str>,
) -> bool {
    let normalized_title = title
        .map(|value| {
            value
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    if normalized_title.is_empty() || is_shell_warning_title(&normalized_title) {
        return true;
    }
    let normalized_agent = normalize_first_prompt_claim_agent_name(agent_name);
    let generic = [
        "terminal",
        "terminal session",
        "agent",
        "agent session",
        "antigravity cli",
        "antigravity cli session",
        "claude",
        "claude code",
        "claude session",
        "codex",
        "codex cli",
        "codex session",
        "openai codex",
        "openai codex session",
        "pi",
        "\u{03c0}",
        "pi session",
    ];
    if generic.contains(&normalized_title.as_str()) {
        return true;
    }
    let Some(agent) = normalized_agent else {
        return false;
    };
    normalized_title == agent
        || normalized_title == format!("{agent} session")
        || normalized_title == format!("{agent} agent session")
}

pub(crate) fn normalize_first_prompt_title_claim_prompt(prompt: Option<&str>) -> Option<String> {
    let stripped_header = crate::coordinators::strip_agent_message_header(prompt?);
    let unwrapped = ghostex_gx_chat_core::transcript::page_change::plain_text(
        // Ghostex's own instructions never name a chat (gx-chat-core `internal_wake.rs`).
        &ghostex_gx_chat_core::transcript::internal_wake::shown_words(stripped_header),
    );
    let normalized = unwrapped.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return None;
    }
    let stripped = strip_first_prompt_title_claim_prefixes(normalized);
    let cleaned = stripped
        .trim()
        .trim_end_matches(['.', '?', '!', ':', ';', ','])
        .trim();
    Some(
        if cleaned.is_empty() {
            normalized
        } else {
            cleaned
        }
        .to_string(),
    )
}

pub(crate) fn strip_first_prompt_title_claim_prefixes(value: &str) -> &str {
    let mut stripped = value;
    loop {
        let lower = stripped.to_lowercase();
        let prefix = [
            "please ",
            "kindly ",
            "hey ",
            "hi ",
            "hello ",
            "can you ",
            "could you ",
            "would you ",
            "will you ",
            "can we ",
            "could we ",
            "would we ",
            "help me ",
            "i need you to ",
            "i need to ",
            "i need ",
            "how do i ",
            "how does ",
            "is there any way to ",
            "is there way to ",
        ]
        .into_iter()
        .find(|prefix| lower.starts_with(prefix));
        let Some(prefix) = prefix else {
            return stripped;
        };
        stripped = &stripped[prefix.len()..];
    }
}

/// A message Ghostex itself typed (Autopilot's rules, a coordinator's nudge, a heal): its lines open
/// with "Ghostex:".
///
/// CDXC:SessionTitles 2026-11-08 DECISION:
/// User, after "Ghostex: [Autopilot] your last…" became a GBots conversation's sidebar title: "bug pls fix". A Ghostex or Autopilot system message never names a session or conversation; titles come from the user's or the bot's real first message.
pub(crate) fn is_ghostex_system_message(text: &str) -> bool {
    text.trim_start().starts_with("Ghostex:")
}

pub(crate) fn is_first_prompt_claim_meta_prompt(prompt: &str) -> bool {
    is_ghostex_system_message(prompt)
        || prompt.starts_with("# AGENTS")
        || prompt.contains("tool_use_id")
        || [
            "<command",
            "<environment_context",
            "<ghostex-page-withdrawn",
            "<ghostex-system>",
            "<permissions instructions>",
            "<user_instructions>",
            "<INSTRUCTIONS>",
            "<collaboration_mode>",
            "<app-context>",
            "<turn_aborted>",
            "<ide_opened_file>",
            "<local-",
            "[Tool Result]",
            "Caveat:",
        ]
        .iter()
        .any(|prefix| prompt.starts_with(prefix))
}

pub(crate) fn is_first_prompt_claim_slash_command(
    raw_prompt: Option<&str>,
    normalized_prompt: &str,
) -> bool {
    if normalized_prompt.encode_utf16().count() > 50 {
        return false;
    }
    let Some(raw_prompt) = raw_prompt else {
        return false;
    };
    raw_prompt
        .split('\n')
        .any(is_first_prompt_claim_slash_command_line)
}

pub(crate) fn is_first_prompt_claim_slash_command_line(line: &str) -> bool {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let Some(rest) = trimmed.strip_prefix('/') else {
        return false;
    };
    let mut chars = rest.char_indices();
    let Some((_, first)) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    let mut consumed_bytes = first.len_utf8();
    for (index, ch) in chars {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            consumed_bytes = index + ch.len_utf8();
            continue;
        }
        consumed_bytes = index;
        break;
    }
    let suffix = &rest[consumed_bytes..];
    suffix
        .chars()
        .next()
        .map(|ch| {
            ch.is_whitespace()
                || matches!(
                    ch,
                    ')' | '.' | ',' | ':' | ';' | '!' | '?' | '\'' | '"' | '`'
                )
        })
        .unwrap_or(true)
}

pub(crate) fn should_persist_activity_update(session: &Value, update: &ActivityUpdate) -> bool {
    read_text_value(session, "lastActiveAt") != update.last_active_at
        || persistable_agent_activity_snapshot(
            object_field(session, "runtimeSettings").get("agentActivity"),
        ) != persistable_agent_activity_snapshot(Some(&update.activity))
}

pub(crate) fn persistable_agent_activity_snapshot(value: Option<&Value>) -> Value {
    let Some(activity) = value.and_then(Value::as_object) else {
        return json!({});
    };
    let mut snapshot = Map::new();
    for key in [
        "activity",
        "agentName",
        "attentionEventId",
        "attentionSource",
        "attentionSuppressedUntil",
        "hasSeenWorking",
        "isAcknowledged",
        "lastMeaningfulActivityAt",
        "lastTitle",
        "lastTitleChangeAt",
        // Session Chat interactive prompt (question/approval card JSON).
        // REQUIRED here: a key missing from this whitelist is invisible to
        // change detection, so should_persist_activity_update would return
        // false and the prompt would never reach disk.
        "sessionChatPrompt",
        "suppressedUntil",
        "userInterrupted",
        // The agent waits for the user (session_status/user_wait.rs).
        "waitsOnUser",
        "workingSource",
        "workingStartedAt",
        // The working stint is only background work after the turn ended (session_status).
        "backgroundOnlySince",
    ] {
        if let Some(value) = activity.get(key) {
            snapshot.insert(key.to_string(), value.clone());
        }
    }
    if activity.get("activity").and_then(Value::as_str) != Some("idle") {
        if let Some(value) = activity.get("lastChangedAt") {
            snapshot.insert("lastChangedAt".to_string(), value.clone());
        }
    }
    Value::Object(snapshot)
}

/// CDXC:Notifications 2026-09-15 SEE-ALSO:
/// Claude Stop must use the full background_tasks payload before activity is persisted or attention is emitted, matching the notify helper in server/src/agent_hooks/event_mapping.rs.
pub(crate) fn normalize_agent_hook_event_activity(params: &Map<String, Value>) -> Option<String> {
    let agent = normalize_agent_id(params.get("agentName").and_then(Value::as_str));
    let event = params
        .get("eventName")
        .or_else(|| params.get("rawEventName"));
    let mut hook_activity = if matches!(agent.as_deref(), Some("claude" | "openclaude" | "empryo"))
        && event
            .and_then(Value::as_str)
            .is_some_and(|event| event.trim().eq_ignore_ascii_case("stop"))
    {
        crate::agent_hooks::event_mapping::activity_for_hook_event(
            agent.as_deref().unwrap(),
            "Stop",
            &Value::Object(params.clone()),
        )
    } else if let Some(event @ ("stop" | "postToolUse" | "postToolUseFailure")) = event
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|_| agent.as_deref() == Some("cursor"))
    {
        // Cursor's stop says whether the turn finished or was aborted (`stopStatus`), and its
        // finished-tool reports can land after that stop.
        crate::agent_hooks::event_mapping::activity_for_hook_event(
            "cursor",
            event,
            &Value::Object(params.clone()),
        )
    } else if let Some(agent @ ("antigravity" | "omp")) = agent.as_deref() {
        // agy's stop keeps the turn working while background work will wake it again; agy's and
        // OMP's question tools wait for the user (CDXC:AgentHooks 2026-10-23 in event_mapping.rs).
        crate::agent_hooks::event_mapping::activity_for_hook_event(
            agent,
            event.and_then(Value::as_str).unwrap_or_default(),
            &Value::Object(params.clone()),
        )
        .or_else(|| {
            normalize_agent_hook_activity(params.get("status"), event, params.get("agentName"))
        })
    } else if agent.as_deref() == Some("grok")
        && event
            .and_then(Value::as_str)
            .is_some_and(|event| event.trim().eq_ignore_ascii_case("notification"))
    {
        // Grok's Notification needs its type: `idle_prompt` and `task_complete` change nothing
        // (CDXC:Notifications 2026-12-03 in event_mapping.rs). A notify hook too old to forward
        // the type leaves it unknown, which keeps the attention it always had.
        crate::agent_hooks::event_mapping::activity_for_hook_event(
            "grok",
            "Notification",
            &Value::Object(params.clone()),
        )
    } else if let Some(agent @ ("mastra" | "hermes-agent" | "copilot")) = agent.as_deref() {
        // These decide from the payload; Hermes needs the tool name, Copilot the notification type.
        crate::agent_hooks::event_mapping::activity_for_hook_event(
            agent,
            event.and_then(Value::as_str).unwrap_or_default(),
            &Value::Object(params.clone()),
        )
    } else {
        normalize_agent_hook_activity(params.get("status"), event, params.get("agentName"))
    };
    /*
    CDXC:SessionChat 2026-08-24:
    The notify hook tags Claude's 60s "waiting for your input" reminder with
    notificationKind=idleInput. That reminder is proof the CLI is idle at its
    prompt, not a completion or request for user action, so it must never enter
    attention. Genuine permission notifications are not tagged idleInput and
    retain their attention transition. Older notify binaries omit the tag and
    keep their existing behavior.
    */
    if hook_activity.as_deref() == Some("attention")
        && params.get("notificationKind").and_then(Value::as_str) == Some("idleInput")
    {
        hook_activity = Some("idle".to_string());
    }
    hook_activity
}

pub(crate) fn normalize_agent_hook_activity(
    status: Option<&Value>,
    event_name: Option<&Value>,
    agent_name: Option<&Value>,
) -> Option<String> {
    let normalized_agent = normalize_agent_id(agent_name.and_then(Value::as_str));
    let event = event_name
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let lower = event.to_ascii_lowercase();
    /*
    CDXC:AgentHooks 2026-08-27:
    Separator-stripped event name, so this table reads the same event under
    every provider's spelling (`post_tool_use`, `post-tool-use`,
    `message.part`) exactly like the notify hook's mapping does.
    */
    let compact = lower.replace(['_', '-', '.'], "");
    /*
    CDXC:AgentHooks 2026-08-27:
    Subagent and teammate lifecycle events describe a CHILD of the session, and
    PreCompact fires before the compaction is validated (an aborted compact
    emits it alone). Neither carries an activity signal for the lead pane, so
    they must not fall through to the sidecar status either — a stale posted
    status would move the session on a roster-only event.
    */
    if matches!(
        compact.as_str(),
        "subagentstart" | "subagentstop" | "teammateidle" | "precompact"
    ) {
        return None;
    }
    /*
    CDXC:AgentHooks 2026-06-22-08:31:
    Server-side hook ingestion must use provider event semantics before trusting
    sidecar status. Codex Stop is an authoritative completed-turn boundary, so
    it enters attention; SessionEnd still clears the session to idle. Keeping
    the event mapping here aligned with the hook helper prevents a later
    sidecar sync from erasing the attention transition.
    */
    // Freebuff's and DeepSeek Harness's events come from their saved chats
    // (server/src/freebuff_activity.rs, server/src/dsh_activity.rs) and finish turns the way Codex's
    // Stop does.
    if matches!(
        normalized_agent.as_deref(),
        Some("codex" | "freebuff" | "dsh")
    ) {
        if lower == "stop" {
            return Some("attention".to_string());
        }
        if matches!(lower.as_str(), "interrupt" | "sessionend" | "session-end") {
            return Some("idle".to_string());
        }
    }
    // Pi's, OMP's and Amp's Stop is a completed turn (CDXC:Notifications in
    // agent_hooks/event_mapping.rs); their dialogs need the user, and an Esc ends the run without
    // finishing it.
    if matches!(normalized_agent.as_deref(), Some("pi" | "omp" | "amp")) {
        match lower.as_str() {
            "stop" | "notification" => return Some("attention".to_string()),
            "interrupt" => return Some("idle".to_string()),
            _ => {}
        }
    }
    // OpenClaude ships Claude's hook contract verbatim and Empryo runs Claude-format hooks, so
    // both share every Claude rule here exactly as they do in the notify hook's mapping.
    if matches!(
        normalized_agent.as_deref(),
        Some("claude" | "openclaude" | "empryo")
    ) {
        /*
        CDXC:Notifications 2026-09-15 SEE-ALSO:
        The background-aware completion decision lives in server/src/agent_hooks/event_mapping.rs.
        normalize_agent_hook_event_activity handles Claude Stop with its full payload before reaching this payload-free mapping.
        */
        if lower == "stop" {
            return Some("attention".to_string());
        }
        if lower == "idle" {
            return Some("idle".to_string());
        }
        if matches!(
            lower.as_str(),
            "notification" | "notify" | "permissionrequest"
        ) {
            return Some("attention".to_string());
        }
        if matches!(
            lower.as_str(),
            "userpromptsubmit" | "prompt-submit" | "pretooluse" | "pre-tool-use"
        ) {
            return Some("working".to_string());
        }
        if matches!(lower.as_str(), "interrupt" | "sessionend" | "session-end") {
            return Some("idle".to_string());
        }
    }
    // Copilot's Stop is a finished turn; its Notification needs the payload
    // (CDXC:Notifications 2026-10-17 in agent_hooks/event_mapping.rs).
    if normalized_agent.as_deref() == Some("copilot") {
        match lower.as_str() {
            "stop" => return Some("attention".to_string()),
            "notification" => return None,
            _ => {}
        }
    }
    if matches!(
        normalized_agent.as_deref(),
        Some("copilot" | "codebuddy" | "droid" | "qoder")
    ) {
        if matches!(
            lower.as_str(),
            "stop" | "notification" | "sessionend" | "session-end"
        ) {
            return Some("idle".to_string());
        }
        if matches!(lower.as_str(), "pretooluse" | "pre-tool-use") {
            return Some("working".to_string());
        }
    }
    if normalized_agent.as_deref() == Some("antigravity") {
        if lower == "stop" {
            return Some("attention".to_string());
        }
        if matches!(
            lower.as_str(),
            "interrupt" | "turn-completion" | "sessionend" | "session-end"
        ) {
            return Some("idle".to_string());
        }
        if matches!(
            lower.as_str(),
            "preinvocation" | "pretooluse" | "posttooluse"
        ) {
            return Some("working".to_string());
        }
    }
    if matches!(
        lower.as_str(),
        "stop"
            | "agent-response"
            | "afteragent"
            | "afteragentresponse"
            | "agent.end"
            | "agent_end"
            | "on_complete"
            | "on_error"
            | "post_llm_call"
            | "turn-completion"
    ) {
        return Some("idle".to_string());
    }
    // Rovo Dev's permission request waits on the user (CDXC:Notifications 2026-12-21 in
    // agent_hooks/event_mapping.rs).
    if lower == "on_tool_permission" {
        return Some("attention".to_string());
    }
    if matches!(
        lower.as_str(),
        "post_approval_response"
            | "pretooluse"
            | "posttooluse"
            | "pre_tool_call"
            | "beforeagent"
            | "preinvocation"
            | "userpromptsubmit"
            | "agent.start"
            | "agent_start"
            | "beforeshellexecution"
            | "beforesubmitprompt"
    ) {
        return Some("working".to_string());
    }
    /*
    CDXC:AgentHooks 2026-08-27:
    The event names the hook installer registers today, mirrored from the notify
    hook's table so both layers move a session the same way. They sit ahead of
    the posted-status fallback because gxserver's own event semantics outrank a
    sidecar status.

    Three of that table's rules are deliberately NOT mirrored here: Copilot's
    ErrorOccurred (idle unless the payload says `recoverable`), Claude's
    PostCompact (idle only when `trigger` is manual) and SessionStart (idle
    unless it is Claude's compaction) all need the hook payload,
    which this function never receives. Leaving them unmapped lets the posted
    status — already derived from the full payload by the notify hook — decide.
    */
    if matches!(
        compact.as_str(),
        "aftertool"
            | "beforemcpexecution"
            | "beforetool"
            | "messagepart"
            | "postcompaction"
            | "postinvocation"
            | "posttoolusefailure"
            | "sessionbusy"
    ) {
        return Some("working".to_string());
    }
    if compact == "askuserquestion" {
        return Some("attention".to_string());
    }
    if matches!(
        compact.as_str(),
        "interrupt" | "sessionidle" | "stopfailure"
    ) {
        return Some("idle".to_string());
    }
    if let Some(status) = status
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "idle" | "working" | "attention"))
    {
        return Some(status.to_string());
    }
    if event.is_empty() {
        return None;
    }
    if agent_hook_event_matches(
        &event,
        &lower,
        &[
            "BeforeAgent",
            "PreInvocation",
            "PreToolUse",
            "UserPromptSubmit",
            "agent.start",
            "agent_start",
            "beforeShellExecution",
            "beforeSubmitPrompt",
            "on_session_reset",
            "on_session_start",
            "post_approval_response",
            "postToolUse",
            "pre_llm_call",
            "pre_tool_call",
            "preToolUse",
            "userPromptSubmit",
        ],
    ) {
        return Some("working".to_string());
    }
    if agent_hook_event_matches(
        &event,
        &lower,
        &[
            "Notification",
            "PermissionRequest",
            "message.updated",
            "permission.updated",
            "pre_approval_request",
            "session.updated",
        ],
    ) {
        return Some("attention".to_string());
    }
    if agent_hook_event_matches(
        &event,
        &lower,
        &[
            "AfterAgent",
            "SessionEnd",
            "Stop",
            "afterAgentResponse",
            "agent.end",
            "agent_end",
            "on_complete",
            "on_error",
            "on_session_end",
            "on_session_finalize",
            "release",
            "session.end",
            "session_shutdown",
            "turn-completion",
        ],
    ) {
        return Some("idle".to_string());
    }
    None
}

pub(crate) fn agent_hook_event_matches(
    event: &str,
    lower_event: &str,
    candidates: &[&str],
) -> bool {
    candidates
        .iter()
        .any(|candidate| event == *candidate || lower_event == *candidate)
}

pub(crate) fn default_activity(agent_id: Option<&str>, override_activity: Option<&str>) -> Value {
    let timestamp = now_iso();
    let initial_activity = override_activity.unwrap_or("idle");
    let mut activity = Map::new();
    activity.insert(
        "activity".to_string(),
        Value::String(initial_activity.to_string()),
    );
    if let Some(agent_id) = agent_id.and_then(|value| normalize_status_agent_name(Some(value))) {
        activity.insert("agentName".to_string(), Value::String(agent_id));
    }
    activity.insert("hasSeenWorking".to_string(), Value::Bool(false));
    activity.insert("isAcknowledged".to_string(), Value::Bool(true));
    activity.insert(
        "lastChangedAt".to_string(),
        Value::String(timestamp.clone()),
    );
    /*
    Creation IS a launch, so an idle-born session arms the same initial
    passive-signal suppression window the launch/resume/wake transitions do
    (ActivitySuppressionPolicy layer 1). Without it, Codex's startup spinner in
    the terminal title flipped a brand-new session to "working" before anything
    had happened, and the chat surface — empty transcript, known agent session
    — read that as "turn in flight, transcript not flushed" and replaced its
    welcome with the blank "Loading conversation…" hold until the spinner
    settled. A creation that starts "working" (a fork whose launch types its
    startup text, see `fork.rs`) keeps the
    expired stamp: its own titles must stay able to settle it back to idle.
    */
    activity.insert(
        "suppressedUntil".to_string(),
        Value::String(if initial_activity == "idle" {
            crate::session_status::iso_from_ms(
                now_ms() + crate::session_status::INITIAL_ACTIVITY_SUPPRESSION_MS,
            )
        } else {
            timestamp
        }),
    );
    Value::Object(activity)
}
