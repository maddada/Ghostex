use super::*;

/*
CDXC:AgentScreenDetection 2026-07-29-12:00:
Every activity-suppression rule lives here so clients never re-implement or
partially mirror them. The policy has four layers:

1. Initial suppression (`suppressedUntil`, INITIAL_ACTIVITY_SUPPRESSION_MS):
   launch/resume/wake/agentDetected reset activity to idle and ignore
   passive (title-derived) signals for the window, so replayed terminal
   titles cannot resurrect stale working/attention. Explicit agent-hook
   activity intentionally bypasses this layer.
2. Attention suppression (`attentionSuppressedUntil`,
   ESCAPE_ATTENTION_SUPPRESSION_MS): a user Escape acknowledges the session
   and blocks attention (except bell/terminalError) for the window.
3. Attention promotion gate (MIN_WORKING_DURATION_BEFORE_ATTENTION_MS):
   passive working→attention promotion requires the working stint to have
   lasted the minimum duration, so spinner flickers cannot ring attention.
4. Meaningful-activity clock (`lastMeaningfulActivityAt`,
   MIN_MEANINGFUL_WORKING_DURATION_MS): sidebar recency ordering must not be
   bumped by short working blips (tiny commands, wake redraws). The clock
   advances only on attention entry and on working stints that persist past
   the minimum duration. `lastActiveAt` keeps its historical semantics (any
   working/attention entry) because auto-sleep and "Last Active" labels want
   raw activity; recency sorting reads `meaningfulActivityAt` instead.
*/
pub const INITIAL_ACTIVITY_SUPPRESSION_MS: i64 = 12_000;
pub const ESCAPE_ATTENTION_SUPPRESSION_MS: i64 = 5_000;
pub const MIN_WORKING_DURATION_BEFORE_ATTENTION_MS: i64 = 5_000;
pub const MIN_MEANINGFUL_WORKING_DURATION_MS: i64 = 10_000;
pub(super) const TITLE_ACTIVITY_WINDOW_MS: i64 = 1_000;
pub(super) const TITLE_ACTIVITY_HEARTBEAT_MS: i64 = 2_000;
pub(super) const SLOW_SPINNER_ACTIVITY_WINDOW_MS: i64 = 5_000;
/*
CDXC:Notifications 2026-09-04 WHY:
`attentionSource` distinguishes the attention a hook's Stop enters (a finished
turn waiting to be read) from every other attention (a permission, approval, or
question waiting to be answered, a bell, an "Action Required" title). The chat
prompt queue delivers into the first and must never deliver into the second,
and a passive idle title must not end the first: Claude paints its idle title
about a second after its Stop hook, which otherwise settled the fresh attention
straight back to idle. SEE-ALSO: server/src/agents/activity.rs (sets it),
server/src/session_chat_queue_runtime/scheduler.rs (reads it).
*/
pub const TURN_COMPLETE_ATTENTION_SOURCE: &str = "turnComplete";
/// Manual "Mark Unread" from the session menu (Q5425): sets the session's unseen attention dot
/// without raising a completion sound, system notification, push or bell row.
pub const MANUAL_UNREAD_ATTENTION_SOURCE: &str = "manualUnread";

pub(super) const CLAUDE_CODE_IDLE_MARKERS: &[char] = &['\u{2733}', '*'];
pub(super) const CLAUDE_CODE_WORKING_MARKERS: &[char] = &[
    '\u{2810}', '\u{2802}', '\u{00b7}', '\u{2736}', '\u{273b}', '\u{273d}', '\u{2738}', '\u{2739}',
    '\u{273a}', '\u{2737}', '\u{2734}', '\u{25d0}', '\u{25d1}', '\u{25d2}', '\u{25d3}',
];
pub(super) const CODEX_WORKING_MARKERS: &[char] = &[
    '\u{2838}', '\u{2834}', '\u{283c}', '\u{2827}', '\u{2826}', '\u{280f}', '\u{280b}', '\u{2807}',
    '\u{2819}', '\u{2839}',
];

#[derive(Debug)]
pub struct ActivityUpdate {
    pub activity: Value,
    pub entered_attention: bool,
    pub last_active_at: Option<String>,
    pub previous_activity: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ActivityState {
    pub(super) activity: String,
    pub(super) agent_name: Option<String>,
    pub(super) attention_event_id: Option<String>,
    pub(super) attention_source: Option<String>,
    pub(super) attention_suppressed_until: Option<String>,
    pub(super) has_seen_working: Option<bool>,
    pub(super) is_acknowledged: Option<bool>,
    pub(super) last_changed_at: Option<String>,
    pub(super) last_meaningful_activity_at: Option<String>,
    pub(super) last_title: Option<String>,
    pub(super) last_title_change_at: Option<String>,
    pub(super) suppressed_until: Option<String>,
    pub(super) working_source: Option<String>,
    pub(super) working_started_at: Option<String>,
    /// Since when this working state has been only background work the agent left running after
    /// its turn ended (`backgroundOnlySince`, see `turn_end_keeps_working`).
    pub(super) background_only_since: Option<String>,
    /// The user interrupted the current working turn (Escape in terminal or Stop / Interrupt from
    /// chat). Kept until a new turn starts so late Stop hooks, OSC 7501 `done` reports, abort
    /// bells, and title stops from the interrupted turn settle to idle instead of entering
    /// `attention` (`finished`).
    pub(super) user_interrupted: Option<bool>,
    /// The finished turn entered attention while the user was already viewing that chat in a
    /// focused Ghostex window (GitHub #1312). Kept only while `activity == "attention"`; cleared
    /// automatically when leaving attention or on a fresh attention entry.
    pub(super) quiet_while_viewing: Option<bool>,
    /// The agent said it waits for the user's permission or answer (user_wait.rs). Unlike the
    /// attention it came with, looking at the session does not clear it.
    pub(super) waits_on_user: Option<bool>,
}

impl ActivityState {
    pub(super) fn is_unacknowledged_turn_complete_attention(&self) -> bool {
        self.activity == "attention"
            && self.is_acknowledged != Some(true)
            && self.attention_source.as_deref() == Some(TURN_COMPLETE_ATTENTION_SOURCE)
    }

    pub(super) fn is_unacknowledged_manual_unread_attention(&self) -> bool {
        self.activity == "attention"
            && self.is_acknowledged != Some(true)
            && self.attention_source.as_deref() == Some(MANUAL_UNREAD_ATTENTION_SOURCE)
    }

    /// CDXC:SessionStatus 2026-10-31 WHY:
    /// An attention publishes the start of the stint it ended (`attention.workingStartedAt`). Only a state that is working now has a stint for it to end: an idle state's start belongs to an earlier, acknowledged or interrupted stint, and copied into the next bell, Stop or program attention it timed that turn from the earlier stint. Acknowledgements clear the start, but rows acknowledged before that rule still store it, so the attention takes the start only from a working state instead of trusting the stored field.
    /// SEE-ALSO: `attention_state` in server/src/presentation/session_attributes.rs.
    pub(super) fn ended_stint_start(&self) -> Option<String> {
        (self.activity == "working")
            .then(|| self.working_started_at.clone())
            .flatten()
    }
}

#[derive(Clone, Debug)]
pub(super) struct TitleStatusSignal {
    pub(super) agent_name: String,
    pub(super) state: String,
}

pub(super) struct ActivityInput {
    pub(super) activity: Option<String>,
    pub(super) agent_id: Option<String>,
    pub(super) attention_source: Option<String>,
    pub(super) event: Option<String>,
    pub(super) event_name: Option<String>,
    pub(super) now_iso: String,
    pub(super) now_ms: i64,
    pub(super) previous: ActivityState,
    pub(super) settled_title: Option<String>,
    pub(super) title: Option<String>,
    /// Activity derived from the session's OSC 7501 records (`programStatusActivity`).
    pub(super) program_status_activity: Option<String>,
    /// The event id of an attention the program's same report already
    /// announced (`reuseAttentionEventId`), so re-applying it does not notify again.
    pub(super) reuse_attention_event_id: Option<String>,
}

/*
CDXC:SessionStatus 2026-06-21-19:26:
Rust server must match TypeScript gxserver for working, idle, and attention transitions. Agent hooks are the authoritative explicit activity source, while title-derived spinner state is only trusted through the same suppression, stale-window, and same-title stop rules used by every existing Ghostex client.
*/
pub fn compute_activity_update(
    session: &Value,
    params: &Map<String, Value>,
    forced_event: Option<&str>,
) -> ActivityUpdate {
    let runtime_settings = object_field(session, "runtimeSettings");
    let fallback_activity = runtime_settings
        .get("activity")
        .and_then(Value::as_str)
        .filter(|value| matches!(*value, "working" | "attention"))
        .unwrap_or("idle");
    let previous =
        normalize_agent_activity_state(runtime_settings.get("agentActivity"), fallback_activity);
    let previous_activity = previous.activity.clone();
    let now_ms_value = params
        .get("nowMs")
        .and_then(Value::as_i64)
        .unwrap_or_else(now_ms);
    let event = forced_event
        .map(str::to_string)
        .or_else(|| read_text(params, "event"))
        .filter(|value| normalize_activity_event(Some(value.as_str())).is_some());
    let previous_state = previous.clone();
    let program_status_activity = read_text(params, "programStatusActivity")
        .filter(|value| matches!(value.as_str(), "idle" | "working" | "attention"));
    let event_name = read_text(params, "eventName").or_else(|| read_text(params, "rawEventName"));
    // An Escape says the user stopped this running turn, so its idle/done is not a finished turn.
    // Only record a program-status interrupt when the session was actually working, so pressing
    // Escape while idle or in a menu/shell never leaks into a later turn.
    if event.as_deref() == Some("escape") {
        if previous_state.activity == "working" {
            if let (Some(project_id), Some(session_id)) = (
                read_text_value(session, "projectId"),
                read_text_value(session, "sessionId"),
            ) {
                crate::program_status::note_program_status_interrupt(&project_id, &session_id);
            }
        }
    } else if event.as_deref() == Some("clearInterrupt")
        || is_new_turn_start_event(event_name.as_deref())
        || (params.get("activity").and_then(Value::as_str) == Some("working")
            && !is_post_tool_wind_down_event(event_name.as_deref()))
    {
        if let (Some(project_id), Some(session_id)) = (
            read_text_value(session, "projectId"),
            read_text_value(session, "sessionId"),
        ) {
            crate::program_status::clear_program_status_interrupt(&project_id, &session_id);
        }
    }
    // Restoring detection's own view when a program stops driving the session
    // (program_status/ingest.rs `hand_back_to_detection`).
    if let Some(restored) = params.get("restoreDetectionActivity") {
        let next = normalize_agent_activity_state(Some(restored), "idle");
        return activity_update_from(session, previous_state, next, now_ms_value);
    }
    let run_detection = |previous: ActivityState| -> ActivityState {
        let mut next = apply_agent_activity_transition(ActivityInput {
            activity: params
                .get("activity")
                .and_then(Value::as_str)
                .filter(|value| matches!(*value, "idle" | "working" | "attention"))
                .map(str::to_string),
            agent_id: read_text(params, "agentName")
                .or_else(|| session_status_agent_family(session))
                .or_else(|| previous.agent_name.clone()),
            attention_source: read_text(params, "attentionSource")
                .filter(|value| value == TURN_COMPLETE_ATTENTION_SOURCE),
            event: event.clone(),
            event_name: event_name.clone(),
            now_iso: iso_from_ms(now_ms_value),
            now_ms: now_ms_value,
            previous: previous.clone(),
            settled_title: read_text(params, "settledTitle"),
            title: read_text(params, "title"),
            program_status_activity: program_status_activity.clone(),
            reuse_attention_event_id: read_text(params, "reuseAttentionEventId"),
        });
        next.waits_on_user = next_waits_on_user(
            &previous,
            &next,
            params,
            event.as_deref(),
            event_name.as_deref(),
        );
        if next.activity == "working" && turn_end_keeps_working(params) {
            next.background_only_since = previous
                .background_only_since
                .clone()
                .filter(|_| previous.activity == "working")
                .or_else(|| Some(iso_from_ms(now_ms_value)));
        }
        if let Some(since) = previous
            .background_only_since
            .as_deref()
            .filter(|_| previous.activity == "working")
            .filter(|_| next.activity == "working" && next.background_only_since.is_none())
        {
            super::background_only_log::log_background_only_ended(
                session,
                params,
                since,
                next.working_source.as_deref(),
            );
        }
        /*
        Sessions that predate the meaningful-activity clock seed it from their
        durable lastActiveAt so recency sorting stays stable across the migration,
        but only when the transition already produced a persistable change: a
        seed-only difference must never turn a no-op event into a state rewrite.
        */
        let seed_recency = (previous.last_meaningful_activity_at.is_none()
            && !states_equal_ignoring_meaningful_clock(&previous, &next))
        .then(|| read_text_value(session, "lastActiveAt"))
        .flatten();
        apply_meaningful_activity_clock(
            &previous,
            next,
            seed_recency,
            event.as_deref(),
            now_ms_value,
        )
    };
    /*
    CDXC:SessionStatus 2026-10-15 WHY:
    While a program's report joins a session's status (while its reporter runs), detection keeps its own view of the session as a shadow state: every hook, title, bell, Escape and acknowledgement moves the shadow exactly as it would move the session, while the session shows the combined result. When the program stops joining the session (it exits or clears, its watch ends) the session takes the shadow, never a forced idle: forcing idle on a switch to Detection dropped a Claude thread that was mid-command to idle, Ghostex reported its turn finished, and the auto-sleep sweep slept it (its last activity was older than the 10-minute idle limit), killing the command.
    SEE-ALSO: server/src/program_status/ingest.rs (`hand_back_to_detection`, the shadow's start).
    */
    let in_charge = program_status_activity.is_none()
        && crate::program_status::program_status_combined_state(session).is_some();
    let mut detection_view: Option<ActivityState> = None;
    if in_charge {
        let shadow_previous = crate::program_status::program_status_detection_shadow(session)
            .map(|shadow| normalize_agent_activity_state(Some(&shadow), "idle"))
            .unwrap_or_else(|| previous_state.clone());
        let shadow_next = run_detection(shadow_previous);
        crate::program_status::set_program_status_detection_shadow(session, shadow_next.to_value());
        detection_view = Some(shadow_next);
    }
    /*
    CDXC:SessionStatus 2026-10-15 DECISION:
    User (Q120): under Combined, detection stays in charge and the program's report is one more signal; in a disagreement "the more urgent signal wins": while the program says blocked, detection cannot take the session out of attention (the program knows it waits on the user), and while the program says working, done or error, detection cannot set it idle (a finished turn stays until the user sees it; found when Claude's Notification hook cleared a reported done). Every other disagreement goes to detection's own view (its shadow), which keeps what only it knows (subagent fleets and compaction, applied when the session is presented). The user's acknowledgement and Escape always pass. Detection's own result is recorded for the mismatch log, which keeps only disagreements that outlast its settle window (program_status/mismatch.rs).
    */
    if program_status_activity.is_none()
        && !matches!(
            event.as_deref(),
            Some("acknowledge" | "escape" | "clearInterrupt" | "markUnread")
        )
    {
        if let (Some(program_state), Some(detected_state)) = (
            crate::program_status::program_status_combined_state(session),
            detection_view.as_ref(),
        ) {
            let detected = detected_state.activity.as_str();
            let title = read_text(params, "title")
                .or_else(|| read_text(params, "rawTitle"))
                .map(|title| title.chars().take(80).collect::<String>());
            crate::program_status::observe_detection_opinion(
                session,
                detected,
                serde_json::json!({
                    "kind": event.clone().or_else(|| params.get("activity").map(|_| "activity".to_string())),
                    "hookEvent": read_text(params, "eventName"),
                    "title": title,
                }),
            );
            // `done` and `error` protect a finished turn's attention against a late
            // `idle` (like Claude's 60s idle notification), never a stale `working`
            // state: if the program already reports `done`/`error` and detection
            // settles `idle` (such as a manual PostCompact), neither agrees the
            // session is working, so let `idle` clear `working`.
            let program_wins =
                crate::program_status::combined_program_wins(program_state, detected)
                    && !(matches!(program_state, "done" | "error")
                        && previous_state.activity == "working");
            if program_wins {
                return ActivityUpdate {
                    activity: previous_state.to_value(),
                    entered_attention: false,
                    last_active_at: read_text_value(session, "lastActiveAt"),
                    previous_activity,
                };
            }
            return activity_update_from(
                session,
                previous_state,
                detected_state.clone(),
                now_ms_value,
            );
        }
    }
    let activity = run_detection(previous_state.clone());
    activity_update_from(session, previous_state, activity, now_ms_value)
}

/// The update that moves the session from `previous` to `next`.
///
/// CDXC:SessionStatus 2026-11-05 WHY:
/// An attention that stays an attention keeps the event id it was entered with, as every transition does (`apply_agent_activity_transition`, `program_status_transition`): the Notifications row, the sound and the published attention all name the entering id. Detection's shadow and a restored detection view keep their own ids, so when a program reports a finished turn before the agent's Stop hook, the shadow enters attention with a second id; storing it broke the published attention's link to its row.
fn activity_update_from(
    session: &Value,
    previous: ActivityState,
    mut next: ActivityState,
    now_ms_value: i64,
) -> ActivityUpdate {
    if previous.user_interrupted == Some(true) && next.user_interrupted != Some(true) {
        if let (Some(project_id), Some(session_id)) = (
            read_text_value(session, "projectId"),
            read_text_value(session, "sessionId"),
        ) {
            crate::program_status::clear_program_status_interrupt(&project_id, &session_id);
        }
    }
    let previous_activity = previous.activity;
    let stays_in_attention = previous_activity == "attention" && next.activity == "attention";
    if stays_in_attention {
        if previous.attention_event_id.is_some() {
            next.attention_event_id = previous.attention_event_id;
        }
        next.quiet_while_viewing = previous.quiet_while_viewing;
    } else {
        next.quiet_while_viewing = None;
    }
    let manual_unread = next.attention_source.as_deref() == Some(MANUAL_UNREAD_ATTENTION_SOURCE);
    let next_activity = next.activity.as_str();
    let last_active_at = if !manual_unread && matches!(next_activity, "working" | "attention") {
        next.last_changed_at
            .clone()
            .or_else(|| Some(iso_from_ms(now_ms_value)))
    } else {
        read_text_value(session, "lastActiveAt")
    };
    ActivityUpdate {
        entered_attention: !manual_unread && !stays_in_attention && next_activity == "attention",
        activity: next.to_value(),
        last_active_at,
        previous_activity,
    }
}

pub fn normalize_agent_activity_value(value: Option<&Value>, fallback: &str) -> Value {
    normalize_agent_activity_state(value, fallback).to_value()
}

/// Whether the stored activity is an unacknowledged attention entered by a
/// hook's Stop: a finished turn waiting to be read, not a prompt to answer.
pub fn is_turn_complete_attention(value: Option<&Value>) -> bool {
    normalize_agent_activity_state(value, "idle").is_unacknowledged_turn_complete_attention()
}

/// Whether an activity endpoint's `result` is a finished turn: one that entered its turn-complete
/// attention, or a coordinator's that was stored as seen while its threads work (`quietTurnEnd`,
/// server/src/coordinators/quiet_turn_end.rs). For the observers that look at every turn end.
pub fn result_ended_turn(result: &Value) -> bool {
    let entered = result.get("enteredAttention").and_then(Value::as_bool) == Some(true)
        && result
            .pointer("/activity/attentionSource")
            .and_then(Value::as_str)
            == Some(TURN_COMPLETE_ATTENTION_SOURCE);
    entered || result.get("quietTurnEnd").and_then(Value::as_bool) == Some(true)
}

/// Whether `update` enters a finished turn (an unacknowledged turn-complete attention).
pub fn update_enters_turn_complete_attention(update: &ActivityUpdate) -> bool {
    update.entered_attention && is_turn_complete_attention(Some(&update.activity))
}

/// When the agent started the work a stored `agentActivity` is in, or ended with, in epoch ms.
pub(crate) fn working_started_ms(activity: Option<&Value>) -> Option<i64> {
    activity?
        .get("workingStartedAt")
        .and_then(Value::as_str)
        .and_then(parse_iso_ms)
}

/// Turns a finished turn `update` is entering into the state a user's acknowledgement leaves
/// (idle, seen), so it enters no attention: no dot, no Notifications row, sound or push. The
/// turn's end time stays its last change. Used for a coordinator's turn that ends while its threads
/// still work (`quiet_coordinator_turn_end` in server/src/coordinators/quiet_turn_end.rs).
pub fn settle_entered_turn_end_as_seen(update: &mut ActivityUpdate) {
    let mut state = normalize_agent_activity_state(Some(&update.activity), "idle");
    state.activity = "idle".to_string();
    state.attention_source = None;
    state.is_acknowledged = Some(true);
    state.working_started_at = None;
    state.quiet_while_viewing = None;
    state.waits_on_user = None;
    update.activity = state.to_value();
    update.entered_attention = false;
}

/// Marks a finished turn that entered attention while the user was already viewing that chat in a
/// focused Ghostex window (GitHub #1312), so presentation stamps `attention.alerts = false` (no
/// sound, system notification or unread bell badge) while keeping the turn's attention state and
/// phone-push path (`quietPhoneWhileActive`) intact.
pub fn mark_entered_turn_end_quiet_while_viewing(update: &mut ActivityUpdate) {
    if let Some(object) = update.activity.as_object_mut() {
        if object.get("activity").and_then(Value::as_str) == Some("attention") {
            object.insert("quietWhileViewing".to_string(), Value::Bool(true));
        }
    }
}

/*
CDXC:Coordinators 2026-11-13 WHY:
A Claude thread ("Status line follows computer", G2z88, 2026-11-12) ended its turn at 13:23 with "1 shell still running" in its footer. Its Stop listed that shell in `background_tasks`, which keeps the session working so it rings only once the work is done (CDXC:Notifications 2026-09-15 in agent_hooks/event_mapping.rs), and the coordinator's stall watch took that working for a turn still running: it typed "no new output from you for 8 minutes. Still working?" into an idle agent, which answered "Nothing is running and I'm not waiting on anything", and the coordinator's thread reports repeated it. The turn had ended; only a background job remained, which is not work for the watchdogs (CDXC:SessionStatus 2026-09-22 in presentation/session_attributes.rs: a background shell after the turn is not working). So a turn-end hook (Claude's, OpenClaude's or Empryo's Stop with background tasks, Antigravity's Stop or turn completion that background work will wake) that leaves the session working marks the stint `backgroundOnlySince`, and any other working event (a prompt, a tool call, the program's own working) clears it. Notifications and Auto Sleep keep reading the working state as before; the stall watches and the coordinator's thread state skip such a stint (`working_only_in_background`), and the idle watch (coordinators/idle_wait.rs) covers a thread that waits on a job.
*/
/// Whether the hook event behind `params` is a turn end that left the session working: the agent
/// ended its turn and only background work it started keeps the session working.
fn turn_end_keeps_working(params: &Map<String, Value>) -> bool {
    params.get("activity").and_then(Value::as_str) == Some("working")
        && ["eventName", "rawEventName"].iter().any(|key| {
            params
                .get(*key)
                .and_then(Value::as_str)
                .is_some_and(|event| {
                    let event = event.trim().to_ascii_lowercase().replace(['_', '-'], "");
                    matches!(event.as_str(), "stop" | "turncompletion")
                })
        })
}

/// Whether a stored `agentActivity` is working only through background work its agent left
/// running after its turn ended (`backgroundOnlySince`).
pub fn is_background_only_working(value: Option<&Value>) -> bool {
    let state = normalize_agent_activity_state(value, "idle");
    state.activity == "working" && state.background_only_since.is_some()
}

/*
CDXC:SessionStatus 2026-06-21-19:26:
Rust presentation must use the same effective activity projection as TypeScript gxserver: title-derived spinner working is allowed to expire on read without rewriting durable session state, and a timed presentation refresh emits the idle transition when no later terminal title arrives.
*/
/// Pre-resolved effective agent activity computed once per session projection so
/// `project_presentation_session_for_snapshot` avoids re-normalizing and re-allocating
/// `ActivityState::to_value()` JSON maps 6-8 times per session.
pub(crate) struct ResolvedSessionActivity {
    pub(crate) raw_is_working: bool,
    pub(crate) effective_activity: String,
    pub(crate) is_acknowledged: bool,
    pub(crate) last_changed_at: Option<String>,
    pub(crate) attention_source: Option<String>,
    pub(crate) attention_event_id: Option<String>,
    pub(crate) quiet_while_viewing: bool,
    pub(crate) working_started_at: Option<String>,
    pub(crate) background_only_since: Option<String>,
    pub(crate) meaningful_activity_at: Option<String>,
}

impl ResolvedSessionActivity {
    pub(crate) fn is_background_only_working(&self) -> bool {
        self.effective_activity == "working" && self.background_only_since.is_some()
    }

    pub(crate) fn effective_working_started_at(&self) -> Option<String> {
        (self.effective_activity == "working")
            .then(|| self.working_started_at.clone())
            .flatten()
    }
}

pub(crate) fn resolve_session_activity(
    value: Option<&Value>,
    now_ms_value: i64,
) -> ResolvedSessionActivity {
    let state = normalize_agent_activity_state(value, "idle");
    let raw_is_working = state.activity == "working";
    let stored_meaningful = state.last_meaningful_activity_at.clone();
    let effective = effective_agent_activity_state(state, now_ms_value);
    let meaningful_activity_at = if effective.activity == "working"
        && working_stint_is_meaningful(effective.working_started_at.as_deref(), now_ms_value)
    {
        Some(iso_from_ms(now_ms_value))
    } else {
        stored_meaningful
    };
    ResolvedSessionActivity {
        raw_is_working,
        effective_activity: effective.activity,
        is_acknowledged: effective.is_acknowledged == Some(true),
        last_changed_at: effective.last_changed_at,
        attention_source: effective.attention_source,
        attention_event_id: effective.attention_event_id,
        quiet_while_viewing: effective.quiet_while_viewing == Some(true),
        working_started_at: effective.working_started_at,
        background_only_since: effective.background_only_since,
        meaningful_activity_at,
    }
}

pub fn effective_agent_activity_value(
    value: Option<&Value>,
    fallback: &str,
    now_ms_value: i64,
) -> Value {
    effective_agent_activity_state(
        normalize_agent_activity_state(value, fallback),
        now_ms_value,
    )
    .to_value()
}

pub(super) fn agent_activity_stale_projection_delay_ms(
    value: Option<&Value>,
    now_ms_value: i64,
) -> Option<i64> {
    let state = normalize_agent_activity_state(value, "idle");
    if state.activity != "working"
        || state.working_source.as_deref() == Some("explicit")
        || !requires_observed_title_transitions(state.agent_name.as_deref())
    {
        return None;
    }
    let Some(last_title_change_ms) = state.last_title_change_at.as_deref().and_then(parse_iso_ms)
    else {
        return Some(0);
    };
    let title_delay_ms = 0.max(
        last_title_change_ms + get_title_activity_window_ms(state.agent_name.as_deref())
            - now_ms_value,
    );
    let Some(attention_suppressed_until) =
        active_attention_suppressed_until_ms(&state, now_ms_value)
    else {
        return Some(title_delay_ms);
    };
    Some(title_delay_ms.max(attention_suppressed_until - now_ms_value))
}

pub fn is_stale_activity_event(session: &Value, incoming_now_ms: i64) -> bool {
    let current_changed_at = object_field(session, "runtimeSettings")
        .get("agentActivity")
        .and_then(Value::as_object)
        .and_then(|activity| activity.get("lastChangedAt"))
        .and_then(Value::as_str)
        .and_then(parse_iso_ms);
    current_changed_at
        .map(|current| incoming_now_ms < current)
        .unwrap_or(false)
}

impl ActivityState {
    fn to_value(&self) -> Value {
        let mut output = Map::new();
        output.insert("activity".to_string(), Value::String(self.activity.clone()));
        insert_optional_string(&mut output, "agentName", self.agent_name.clone());
        insert_optional_string(
            &mut output,
            "attentionEventId",
            self.attention_event_id.clone(),
        );
        insert_optional_string(
            &mut output,
            "attentionSource",
            self.attention_source.clone(),
        );
        insert_optional_string(
            &mut output,
            "attentionSuppressedUntil",
            self.attention_suppressed_until.clone(),
        );
        if let Some(value) = self.has_seen_working {
            output.insert("hasSeenWorking".to_string(), Value::Bool(value));
        }
        if let Some(value) = self.is_acknowledged {
            output.insert("isAcknowledged".to_string(), Value::Bool(value));
        }
        insert_optional_string(&mut output, "lastChangedAt", self.last_changed_at.clone());
        insert_optional_string(
            &mut output,
            "lastMeaningfulActivityAt",
            self.last_meaningful_activity_at.clone(),
        );
        insert_optional_string(&mut output, "lastTitle", self.last_title.clone());
        insert_optional_string(
            &mut output,
            "lastTitleChangeAt",
            self.last_title_change_at.clone(),
        );
        insert_optional_string(
            &mut output,
            "suppressedUntil",
            self.suppressed_until.clone(),
        );
        insert_optional_string(&mut output, "workingSource", self.working_source.clone());
        insert_optional_string(
            &mut output,
            "workingStartedAt",
            self.working_started_at.clone(),
        );
        insert_optional_string(
            &mut output,
            "backgroundOnlySince",
            self.background_only_since.clone(),
        );
        if self.user_interrupted == Some(true) {
            output.insert("userInterrupted".to_string(), Value::Bool(true));
        }
        if self.activity == "attention" && self.quiet_while_viewing == Some(true) {
            output.insert("quietWhileViewing".to_string(), Value::Bool(true));
        }
        if self.waits_on_user == Some(true) {
            output.insert("waitsOnUser".to_string(), Value::Bool(true));
        }
        Value::Object(output)
    }
}

fn object_field(value: &Value, key: &str) -> Map<String, Value> {
    value
        .get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn read_text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .and_then(normalize_text_str)
}

fn read_text_value(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .and_then(normalize_text_str)
}

/// The session's agent id, or for a `custom-…` agent the CLI family its launch icon declares, so
/// a custom agent's titles are read by its own family's rules.
fn session_status_agent_family(session: &Value) -> Option<String> {
    let agent_id = read_text_value(session, "agentId")?;
    if let Some(family) = ghostex_gx_protocol::agent_presets::preset_agent_family(&agent_id) {
        return Some(family.to_string());
    }
    if !agent_id.starts_with("custom-") {
        return Some(agent_id);
    }
    read_text_from_map(&object_field(session, "launchSettings"), "icon")
        .and_then(|icon| crate::agents::default_agent_icon_to_id(&icon).map(str::to_string))
        .or(Some(agent_id))
}

pub(super) fn read_text_from_map(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .and_then(normalize_text_str)
}

pub(super) fn normalize_text_str(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn insert_optional_string(map: &mut Map<String, Value>, key: &str, value: Option<String>) {
    if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
        map.insert(key.to_string(), Value::String(value));
    }
}

pub(super) fn normalize_spaces(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_iso_ms(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|date| date.timestamp_millis())
}

pub fn iso_from_ms(value: i64) -> String {
    Utc.timestamp_millis_opt(value)
        .single()
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(super) fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}
