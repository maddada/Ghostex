use serde_json::{json, Map, Value};

use crate::session_status::effective_agent_activity_value;

use super::*;

pub(crate) const DEFAULT_TERMINAL_SESSION_TITLE: &str = "Terminal Session";
pub(crate) const TERMINAL_TITLE_MARKER: &str = "\u{2217}";
pub(crate) const UNSYNCED_TITLE_LABEL: &str = "(Unsynced title)";

/// How long a renamed agent session shows the name the user typed while its agent CLI confirms it.
pub(crate) const SESSION_RENAME_CONFIRM_WINDOW_MS: i64 = 8_000;

/// CDXC:SessionTitles 2026-10-12 DECISION:
/// User: "when i rename a session please apply the name optimistically for 8 seconds while the cli itself updates the name but if you don't get confirmation then show the name shake and then the user can rename again and he should see the new name he set there and be able to send it again". gxserver owns the rule so the desktop, the web build, the phone and the CLI all show the same name: a user rename still waiting for the agent's own metadata is the session's title for up to 8 seconds from the request; `schedule_session_rename_confirmation` then either confirms it or marks it `failed`, and a failed attempt is published as `renameFailedTitle`/`renameFailedAt` (the shake and the Rename prefill) until the next rename or a late confirmation.
/// SEE-ALSO: server/src/server/title_generation/rename_confirmation.rs, `PresentationSession.rename_failed_title` in packages/gx-protocol/src/presentation.rs, packages/shared/gxserver-protocol-presentation.ts.
pub(crate) fn pending_session_rename_title(session: &Value, now: i64) -> Option<String> {
    if read_runtime_text(session, "pendingAgentTitleRequestStatus").as_deref() != Some("pending")
        || read_runtime_text(session, "pendingAgentTitleRequestTitleSource").as_deref()
            == Some("placeholder")
    {
        return None;
    }
    let requested_at = read_runtime_text(session, "pendingAgentTitleRequestRequestedAt")
        .and_then(|value| parse_iso_ms(&value))?;
    let elapsed = now - requested_at;
    if !(0..SESSION_RENAME_CONFIRM_WINDOW_MS).contains(&elapsed) {
        return None;
    }
    read_runtime_text(session, "pendingAgentTitleRequestTitle")
}

/// The name of a user rename the agent never confirmed, and when it was given up on.
pub(crate) fn failed_session_rename(session: &Value) -> Option<(String, String)> {
    if read_runtime_text(session, "pendingAgentTitleRequestStatus").as_deref() != Some("failed") {
        return None;
    }
    Some((
        read_runtime_text(session, "pendingAgentTitleRequestTitle")?,
        read_runtime_text(session, "pendingAgentTitleRequestFailedAt")?,
    ))
}

pub(crate) fn project_session_title(session: &Value) -> Map<String, Value> {
    let pending_title = pending_session_rename_title(session, now_ms());
    let is_pending_rename = pending_title.is_some();
    let title = pending_title
        .or_else(|| string_field(session, "title"))
        .unwrap_or_else(|| DEFAULT_TERMINAL_SESSION_TITLE.to_string());
    // A rename the user is waiting on is a user title, not the new session's placeholder.
    let title_source = if is_pending_rename {
        "user".to_string()
    } else {
        session_title_source(session, &title)
    };
    let is_placeholder = title_source == "placeholder";
    let agent_id = string_field(session, "agentId");
    let mut primary_candidate = session_card_primary_title(&title, agent_id.as_deref());
    if title_source == "placeholder" && crate::agents::provisional_fork_title(session).is_none() {
        let family = crate::agents::session_agent_family_id(&Value::Null, session);
        if matches!(family.as_deref(), Some("claude" | "codex")) {
            primary_candidate = Some(crate::agents::create_agent_session_default_title(
                None,
                family.as_deref(),
            ));
        }
    }
    let trusted_resume_title = trusted_resume_title(&title, &title_source);
    let primary_title = primary_candidate;
    let terminal_title: Option<String> = None;
    let is_primary_terminal = trusted_resume_title.is_some();
    let display_title = format_display_session_title(
        is_primary_terminal,
        primary_title.as_deref(),
        terminal_title.as_deref(),
        &title,
        false,
    );
    let display_title_tooltip = format_display_session_title(
        is_primary_terminal,
        primary_title.as_deref(),
        terminal_title.as_deref(),
        &title,
        true,
    );
    let mut output = Map::new();
    output.insert("displayTitle".to_string(), Value::String(display_title));
    output.insert(
        "displayTitleTooltip".to_string(),
        Value::String(display_title_tooltip),
    );
    output.insert(
        "isPrimaryTitleTerminalTitle".to_string(),
        Value::Bool(is_primary_terminal),
    );
    output.insert(
        "isTemporaryTitle".to_string(),
        Value::Bool(title_source == "placeholder" || is_temporary_session_title(&title)),
    );
    insert_optional_string(&mut output, "primaryTitle", primary_title);
    insert_optional_string(&mut output, "terminalTitle", terminal_title);
    output.insert("title".to_string(), Value::String(title));
    output.insert("titleSource".to_string(), Value::String(title_source));
    insert_optional_string(&mut output, "trustedResumeTitle", trusted_resume_title);
    if is_placeholder {
        if let Some(words) = crate::agents::first_prompt_display_title(session) {
            show_message_words_as_title(&mut output, words);
        }
    }
    if let Some((failed_title, failed_at)) = failed_session_rename(session) {
        output.insert("renameFailedTitle".to_string(), Value::String(failed_title));
        output.insert("renameFailedAt".to_string(), Value::String(failed_at));
    }
    output
}

pub fn project_session_title_projection(session: &Value) -> Value {
    Value::Object(project_session_title(session))
}

pub(crate) fn presentation_actions(session: &Value, activity: &str) -> Value {
    presentation_actions_from(
        effective_lifecycle_state_str(session),
        provider_session_state_str(session),
        activity,
    )
}

pub(crate) fn presentation_actions_from(
    lifecycle: &str,
    provider_session_state: &str,
    activity: &str,
) -> Value {
    /*
    CDXC:RepoStructure 2026-06-15-18:06:
    Phase 5 adds real zmx session I/O endpoints, so sidebar read/send/focus/sleep actions must require a confirmed provider route. A running domain row with providerState=unknown stays attachable but must not advertise live I/O until probe/start proves zmx exists.
    */
    let provider_exists = provider_session_state == "exists";
    let is_running = lifecycle == "running";
    let is_sleeping = lifecycle == "sleeping";
    let is_stopped = lifecycle == "stopped";
    let can_attach =
        provider_exists || (is_running && provider_session_state == "unknown") || is_sleeping;
    let can_interact = provider_exists && !is_sleeping && !is_stopped;
    json!({
        "acknowledgeAttention": activity == "attention",
        "attach": can_attach,
        "focus": can_interact,
        "kill": !is_stopped,
        "readText": can_interact,
        "sendMessage": can_interact,
        "sendText": can_interact,
        "sleep": can_interact,
        "wake": is_sleeping,
    })
}

pub(crate) fn presentation_activity_from(
    session: &Value,
    lifecycle: &str,
    resolved: &crate::session_status::ResolvedSessionActivity,
    has_waiting_card: bool,
    has_fleet: bool,
    has_compacting: bool,
) -> &'static str {
    let running = lifecycle == "running";
    if running && has_waiting_card {
        return "attention";
    }
    if running && (has_fleet || has_compacting) {
        return "working";
    }
    match resolved.effective_activity.as_str() {
        "attention" => "attention",
        "working" => "working",
        _ => "idle",
    }
}

pub(crate) fn presentation_activity(session: &Value, generated_at: &str) -> String {
    let lifecycle = effective_lifecycle_state_str(session);
    let running = lifecycle == "running";
    // CDXC:Connectors 2026-10-16 DECISION:
    // User (Q7): while Ghostex's connector card waits in a session, the session turns "waiting on you" in the sidebar. The agent is inside the tool call (its title still spins), so the card, not the stored activity, decides it, and the session is working again as soon as the card is answered.
    if running
        && (crate::connectors::waiting_connector_card(session).is_some()
            || crate::media::waiting_media_card(session).is_some())
    {
        return "attention".to_string();
    }
    // CDXC:SessionStatus 2026-09-28 DECISION:
    // User: a Claude Code or Codex thread with active subagents must stay working everywhere, including the sidebar and chat (2026-09-06), and a Hermes one too ("when delegating tasks doesn't show working").
    if running && crate::session_chat_compacting::session_chat_fleet_detected_at(session).is_some()
    {
        return "working".to_string();
    }
    if running
        && crate::session_chat_compacting::session_chat_compacting_detected_at(session).is_some()
    {
        // A whole live-screen capture is stronger evidence than a stale hook
        // or title state: the CLI is actively compacting, not waiting for an
        // answer left over from the preceding turn.
        return "working".to_string();
    }
    let generated_at_ms = parse_iso_ms(generated_at).unwrap_or_else(now_ms);
    let raw_activity = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("agentActivity"));
    let effective = effective_agent_activity_value(raw_activity, "idle", generated_at_ms);
    let activity = effective
        .as_object()
        .and_then(|activity| activity.get("activity"))
        .and_then(Value::as_str);
    // CDXC:SessionStatus 2026-09-22 DECISION:
    // User: a background shell or monitor still running after the turn is NOT working. It is published separately as `backgroundWorkDetectedAt` and the sidebar draws it as a grey dot; the hook status (attention, working, idle) is untouched by it. This supersedes the 2026-09-06 rule that a running monitor meant working; subagents (the fleet marker above) still do.
    match activity {
        Some("attention" | "working") => activity.unwrap().to_string(),
        _ => "idle".to_string(),
    }
}

/// Whether the session's `working` (`presentation_activity`) is only background work its agent
/// left running after its turn ended: a shell or monitor, or Antigravity's background task. A
/// subagent fleet or a compaction is work, so such a session is not this. The stall watches and the
/// coordinator's thread state read it as idle (CDXC:Coordinators 2026-11-13 in
/// session_status/model.rs).
pub(crate) fn working_only_in_background(session: &Value, generated_at: &str) -> bool {
    if presentation_activity(session, generated_at) != "working"
        || crate::session_chat_compacting::session_chat_fleet_detected_at(session).is_some()
        || crate::session_chat_compacting::session_chat_compacting_detected_at(session).is_some()
    {
        return false;
    }
    let generated_at_ms = parse_iso_ms(generated_at).unwrap_or_else(now_ms);
    let raw_activity = session.pointer("/runtimeSettings/agentActivity");
    let effective = effective_agent_activity_value(raw_activity, "idle", generated_at_ms);
    crate::session_status::is_background_only_working(Some(&effective))
}

/// The session's attention; its `kind` is `finished` only for a turn-complete attention while
/// `turn_end_waits_on_user` is false.
///
/// CDXC:SessionStatus 2026-10-31 WHY:
/// `kind` tells a finished turn from one that waits on the user without parsing text. A turn-complete attention is `finished` only while nothing waits on the user: no unanswered async question or open question form, no approval, no stored chat prompt and no connector card. Everything else (a bell, a prompt, a Stop landing on a still-standing prompt) is `needsInput`. The questions count also on a sleeping or stopped session, whose `pendingQuestionCount` (the pink dot and Auto Sleep's input) stays 0, because a turn that left questions unanswered did not finish for the user. It is decided from the live session each time, so it is not the Notifications row's kind: a bell row stays `bell`, and answering the last question of a turn-complete attention turns it `finished`. `workingStartedAt` is the start of the working stint this attention ended, so a client can show how long the turn took; the status state machine copies it only when the attention is entered from working (`ended_stint_start` in server/src/session_status/model.rs), so an attention entered from idle, such as a bell or Stop after an acknowledgement, has none. The top-level `workingStartedAt` still means a stint that is working now.
/// SEE-ALSO: `AttentionState` in packages/gx-protocol/src/presentation.rs, packages/shared/gxserver-protocol-presentation.ts, `insert_attention_notification_id` in server/src/presentation/payload_inserts.rs (adds `notificationId`).
pub(crate) fn attention_state(session: &Value, generated_at: &str) -> Value {
    attention_state_with_local_lookups(session, generated_at, true)
}

pub(crate) fn attention_state_with_local_lookups(
    session: &Value,
    generated_at: &str,
    allow_local_lookups: bool,
) -> Value {
    let generated_at_ms = parse_iso_ms(generated_at).unwrap_or_else(now_ms);
    let raw_activity = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("agentActivity"));
    let resolved = crate::session_status::resolve_session_activity(raw_activity, generated_at_ms);
    let card = crate::connectors::waiting_connector_card(session)
        .or_else(|| crate::media::waiting_media_card(session));
    attention_state_from(session, generated_at, &resolved, card, allow_local_lookups).0
}

/// Returns `(attention_value, handover_uncached)` where `handover_uncached` is true when a
/// finished attention missed `handover_asks` cache (so incremental snapshots re-check after
/// `MISS_RETRY`).
pub(crate) fn attention_state_from(
    session: &Value,
    generated_at: &str,
    resolved: &crate::session_status::ResolvedSessionActivity,
    card: Option<String>,
    allow_local_lookups: bool,
) -> (Value, bool) {
    let mut output = Map::new();
    // A waiting connector card is its own attention: never acknowledged, one event (and one
    // sound) per card.
    output.insert(
        "acknowledged".to_string(),
        Value::Bool(card.is_none() && resolved.is_acknowledged),
    );
    insert_optional_string(&mut output, "enteredAt", resolved.last_changed_at.clone());
    let attention_source = resolved.attention_source.as_deref();
    let manual_unread =
        attention_source == Some(crate::session_status::MANUAL_UNREAD_ATTENTION_SOURCE);
    let finished = !turn_end_waits_on_user(session, generated_at)
        && matches!(
            attention_source,
            Some(
                crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE
                    | crate::session_status::MANUAL_UNREAD_ATTENTION_SOURCE
            )
        );
    output.insert(
        "kind".to_string(),
        Value::String(if finished { "finished" } else { "needsInput" }.to_string()),
    );
    let quiet_while_viewing = finished && resolved.quiet_while_viewing;
    if manual_unread || quiet_while_viewing {
        output.insert("alerts".to_string(), Value::Bool(false));
    }
    // A finished turn whose handover ends with Blocked or Needs you still waits on the user, for
    // the Needs you only alerts (gx-core `attention::AttentionAlerts`).
    let finished_event = resolved
        .attention_event_id
        .as_deref()
        .or(resolved.last_changed_at.as_deref())
        .filter(|event| !event.trim().is_empty());
    let mut handover_uncached = false;
    if allow_local_lookups {
        let session_id = session
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(event) = finished_event.filter(|_| finished) {
            if super::handover_asks::handover_needs_you(session, event) {
                output.insert("handoverNeedsYou".to_string(), Value::Bool(true));
            }
            if !super::handover_asks::is_cached(session_id, event) {
                handover_uncached = true;
            }
        }
        let is_turn_complete =
            attention_source == Some(crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE);
        if let Some(event) = finished_event.filter(|_| {
            is_turn_complete
                && card.is_none()
                && !crate::session_approval::session_awaits_reported_approval(session, generated_at)
        }) {
            if let Some(preview) = super::handover_asks::reply_preview(session, event) {
                output.insert("replyPreview".to_string(), Value::String(preview));
            }
            if !super::handover_asks::is_cached(session_id, event) {
                handover_uncached = true;
            }
        }
    }
    // A connector card can put an idle session in attention; its stored start belongs to an
    // acknowledged stint, so only a working or attention state lends its start
    // (`ended_stint_start` in server/src/session_status/model.rs).
    insert_optional_string(
        &mut output,
        "workingStartedAt",
        matches!(
            resolved.effective_activity.as_str(),
            "working" | "attention"
        )
        .then(|| resolved.working_started_at.clone())
        .flatten(),
    );
    insert_optional_string(
        &mut output,
        "eventId",
        card.or_else(|| {
            resolved
                .attention_event_id
                .clone()
                .or_else(|| resolved.last_changed_at.clone())
        }),
    );
    (Value::Object(output), handover_uncached)
}

/// Whether a turn-complete attention of `session` waits on the user, the rule `attention.kind`
/// uses: unanswered async questions or open question forms (counted in every lifecycle state,
/// unlike the published `pendingQuestionCount`), an approval, a stored chat prompt or a waiting
/// connector card. Push notifications keep the committed feed row's kind instead.
pub(crate) fn turn_end_waits_on_user(session: &Value, generated_at: &str) -> bool {
    crate::session_chat_async_questions::pending_question_count(session)
        + crate::session_chat_open_questions::open_question_count(session)
        + crate::session_needs_you::open_count(session)
        > 0
        || crate::session_approval::session_awaits_reported_approval(session, generated_at)
        || crate::connectors::waiting_connector_card(session).is_some()
        || crate::media::waiting_media_card(session).is_some()
        || crate::agents::session_chat_prompt_setting(session).is_some()
}

pub(crate) fn should_include_presentation_session(session: &Value) -> bool {
    is_active(session)
        || session.get("isPinned").and_then(Value::as_bool) == Some(true)
        || session.get("isParked").and_then(Value::as_bool) == Some(true)
        || is_favorite(session)
        || session_tag_is_truthy(session)
}

pub(crate) fn is_active(session: &Value) -> bool {
    matches!(
        effective_lifecycle_state_str(session),
        "running" | "sleeping"
    )
}

pub(crate) fn effective_lifecycle_state_str(session: &Value) -> &str {
    let lifecycle = session
        .get("lifecycleState")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if lifecycle == "stopped" {
        return "stopped";
    }
    let provider_state = provider_session_state_str(session);
    if provider_state == "exists" {
        return "running";
    }
    if provider_state == "missing" && lifecycle == "running" {
        return "sleeping";
    }
    lifecycle
}

pub(crate) fn effective_lifecycle_state(session: &Value) -> String {
    effective_lifecycle_state_str(session).to_string()
}

/// The lifecycle a list shows the user: `effective_lifecycle_state`, except that a Native chat
/// whose idle agent Ghostex stopped reads `running`, like any idle chat.
///
/// CDXC:SessionSleep 2026-11-27 DECISION: User: "I really want users to not worry about "sleeping"", and Coordinator follow-up: make the leftover "sleeping"/"asleep" text for released Native chats follow the same rule. For display only (side chats, fork branches); what acts on a session keeps reading `effective_lifecycle_state`.
/// SEE-ALSO: server/src/session_native_release.rs.
pub(crate) fn shown_lifecycle_state(session: &Value) -> String {
    let lifecycle = effective_lifecycle_state_str(session);
    if lifecycle == "sleeping" && crate::acp::session_is_non_cli(session) {
        return "running".to_string();
    }
    lifecycle.to_string()
}

pub(crate) fn provider_exists(session: &Value) -> bool {
    provider_session_state_str(session) == "exists"
}

pub(crate) fn provider_session_state_str(session: &Value) -> &'static str {
    let persistence_provider = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("sessionPersistenceProvider"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            session
                .get("providerState")
                .and_then(Value::as_object)
                .and_then(|settings| settings.get("provider"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
        });
    if persistence_provider == Some("off") {
        return "persistence-disabled";
    }
    match session
        .get("providerState")
        .and_then(Value::as_object)
        .and_then(|provider| provider.get("lifecycleState"))
        .and_then(Value::as_str)
    {
        Some("exists") => "exists",
        Some("missing") => "missing",
        Some("unknown") => "unknown",
        _ => "unknown",
    }
}

pub(crate) fn provider_session_state(session: &Value) -> String {
    provider_session_state_str(session).to_string()
}

pub(crate) fn title_observation_state(session: &Value) -> Option<Value> {
    let observation = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("zmxTitleObservation"))
        .and_then(Value::as_object)?;
    let status = match observation.get("status").and_then(Value::as_str) {
        Some("active" | "failed" | "retrying" | "starting") => {
            observation.get("status").cloned().unwrap_or(Value::Null)
        }
        _ => return None,
    };
    let mut output = Map::new();
    if let Some(failure_count) = observation
        .get("failureCount")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| value.floor() as i64)
    {
        output.insert(
            "failureCount".to_string(),
            Value::Number(serde_json::Number::from(failure_count)),
        );
    }
    insert_optional_observation_text(&mut output, observation, "lastFailedAt");
    insert_optional_observation_text(&mut output, observation, "lastObservedAt");
    insert_optional_observation_text(&mut output, observation, "lastStartedAt");
    insert_optional_observation_text(&mut output, observation, "nextRetryAt");
    output.insert("status".to_string(), status);
    Some(Value::Object(output))
}

pub(crate) fn insert_optional_observation_text(
    output: &mut Map<String, Value>,
    observation: &Map<String, Value>,
    key: &str,
) {
    if let Some(value) = observation
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        output.insert(key.to_string(), Value::String(value.to_string()));
    }
}

pub(crate) fn build_session_tooltip(project: &Value, session: &Value, title: &str) -> String {
    let mut parts = Vec::new();
    if !title.is_empty() {
        parts.push(title.to_string());
    }
    parts.extend(
        [
            string_field(project, "name"),
            string_field(session, "cwd"),
            string_field(session, "agentId"),
            string_field(session, "commandId"),
        ]
        .into_iter()
        .flatten()
        .filter(|value| !value.is_empty()),
    );
    parts.join(" - ")
}

pub(crate) fn snapshot_subtitle(project: &Value, session: &Value) -> Option<String> {
    let value = match session.get("cwd") {
        Some(value) if !value.is_null() => Some(value),
        _ => project.get("path"),
    }?;
    value
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(crate) fn session_tag_is_truthy(session: &Value) -> bool {
    session.get("sessionTag").map(js_truthy).unwrap_or(false)
}

pub(crate) fn js_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().map(|value| value != 0.0).unwrap_or(true),
        Value::String(value) => !value.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

pub(crate) fn insert_optional_js_truthy_value(
    map: &mut Map<String, Value>,
    key: &str,
    value: Option<Value>,
) {
    if let Some(value) = value.filter(js_truthy) {
        map.insert(key.to_string(), value);
    }
}

pub(crate) fn is_favorite(session: &Value) -> bool {
    string_field(session, "sessionTag").as_deref() == Some("favorite")
        || session.get("isFavorite").and_then(Value::as_bool) == Some(true)
}

pub(crate) fn effective_session_tag_for_filter(session: &Value) -> Option<String> {
    if let Some(tag) = string_field(session, "sessionTag").filter(|tag| !tag.is_empty()) {
        return Some(tag);
    }
    if session.get("isFavorite").and_then(Value::as_bool) == Some(true) {
        return Some("favorite".to_string());
    }
    None
}

pub(crate) fn session_matches_tag_filters(session: &Value, tags: &[&str]) -> bool {
    if tags.is_empty() {
        return true;
    }
    match effective_session_tag_for_filter(session) {
        Some(tag) => tags.iter().any(|expected| *expected == tag),
        None => tags.contains(&"untagged"),
    }
}

pub(crate) fn project_sort_key(project: &Value) -> String {
    let pin_rank = if project.get("isPinned").and_then(Value::as_bool) == Some(true) {
        "0"
    } else if project.get("isFavorite").and_then(Value::as_bool) == Some(true) {
        "1"
    } else {
        "2"
    };
    format!(
        "{}:{}:{}",
        pin_rank,
        string_field(project, "name")
            .unwrap_or_default()
            .to_lowercase(),
        string_field(project, "projectId").unwrap_or_default()
    )
}

pub(crate) fn session_sort_key(session: &Value) -> String {
    let active_rank = if is_active(session) { "0" } else { "1" };
    let pin_rank = if session.get("isPinned").and_then(Value::as_bool) == Some(true) {
        "0"
    } else if session.get("isParked").and_then(Value::as_bool) == Some(true) {
        "3"
    } else if is_favorite(session) {
        "1"
    } else {
        "2"
    };
    let sidebar_order = session
        .get("sidebarOrder")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| format!("{:012}", value.floor() as i64))
        .unwrap_or_else(|| "z".to_string());
    format!(
        "{}:{}:{}:{}:{}",
        sidebar_order,
        active_rank,
        pin_rank,
        last_active_at(session),
        string_field(session, "sessionId").unwrap_or_default()
    )
}

pub(crate) fn last_active_at(session: &Value) -> String {
    string_field(session, "lastActiveAt")
        .or_else(|| string_field(session, "createdAt"))
        .unwrap_or_default()
}
