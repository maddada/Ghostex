use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::logging::{GxserverLogInput, LogLevel};
use crate::server::AppState;
use crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE;
use crate::storage::open_gxserver_database_with_busy_timeout;

use super::api::broadcast_notification_feed_changed;
use super::body::last_assistant_message_words;
use super::store::{
    bounded_notification_body, insert_notification_feed_row, mark_event_notifications_read,
    mark_session_notifications_read, notification_agent_icon, NewNotificationFeedRow,
    NOTIFICATION_FEED_KIND_BELL, NOTIFICATION_FEED_KIND_FINISHED,
    NOTIFICATION_FEED_KIND_NEEDS_INPUT,
};

pub(super) const OBSERVER_BUSY_TIMEOUT: Duration = Duration::from_millis(2_000);

/// Feed rows are written from the one place every attention transition already passes through, after the endpoint's own transaction committed.
/// Entering attention writes a row; leaving attention reads the session's rows, preserving deferrals on automatic transitions.
/// CDXC:Notifications 2026-09-14 DECISION:
/// User: clearing a session's attention from the sidebar or another acknowledgement action also marks its notification read.
/// Explicit acknowledgement and Escape read even deferred rows and rows whose stored activity already settled before the client acknowledged them.
/// Never fails the request: every error is logged and swallowed.
pub(crate) fn observe_agent_activity_result(
    state: &AppState,
    endpoint_path: &str,
    params: &Map<String, Value>,
    result: &Value,
) {
    if !matches!(
        endpoint_path,
        "/api/ingestAgentHookEvent" | "/api/ingestTerminalTitleEvent" | "/api/updateAgentActivity"
    ) {
        return;
    }
    let Some(previous) = result.get("previousActivity").and_then(Value::as_str) else {
        return;
    };
    let Some(activity) = result.get("activity").and_then(Value::as_object) else {
        return;
    };
    let next = activity
        .get("activity")
        .and_then(Value::as_str)
        .unwrap_or("idle");
    // A GBot's chat that finished a turn adds a line to the bot's daily log.
    if let Some(session) = result.get("session") {
        crate::gbots::observe_gbot_activity(&state.paths, previous, next, activity, session);
        // ...and, once it stays quiet, a reflection that saves what it learned (gbots/memory/reflect.rs).
        crate::gbots::observe_gbot_reflection(state, previous, next, activity, session);
        // Automations with an event trigger (server/src/automations/events.rs).
        crate::automations::observe_session_activity(
            previous,
            next,
            activity,
            session,
            params.get("event").and_then(Value::as_str) == Some("bell"),
        );
    }
    // A thread's finished turn stored as already seen (Workers Off, Q3241 in
    // server/src/worker_alerts.rs) has no row; a phone whose own Workers choice is on still hears.
    if result.get("quietTurnEnd").and_then(Value::as_bool) == Some(true) {
        if let Some(session) = result.get("session") {
            announce_quiet_thread_report(state, session);
            if let Some(found) = result.get("quietAnswer").and_then(Value::as_str) {
                list_quiet_answer(state, session, found == "words");
            }
        }
    }
    let entered_attention = result.get("enteredAttention").and_then(Value::as_bool) == Some(true);
    if let Some(session) = result.get("session").filter(|_| {
        entered_attention || result.get("quietTurnEnd").and_then(Value::as_bool) == Some(true)
    }) {
        super::stuck_worker::look_after_turn_end(state, session);
    }
    if let Some(session) = result.get("session") {
        let bell = params.get("event").and_then(Value::as_str) == Some("bell");
        crate::outside_apps::observe_activity(
            state,
            previous,
            next,
            session,
            entered_attention,
            bell,
        );
    }
    // An unread chat Ghostex is compacting on its own keeps its row unread
    // (CDXC:Notifications 2026-11-30 in server/src/agents/idle_compaction.rs).
    let left_attention = previous == "attention"
        && next != "attention"
        && !result.get("session").is_some_and(|session| {
            crate::agents::idle_compaction::compaction_turn_keeps_unread(session, previous, next)
                || crate::coordinators::report_turn_keeps_unread(session, previous, next)
        });
    let explicitly_acknowledged = endpoint_path == "/api/updateAgentActivity"
        && matches!(
            params.get("event").and_then(Value::as_str),
            Some("acknowledge" | "escape")
        )
        && next != "attention"
        && activity.get("isAcknowledged").and_then(Value::as_bool) == Some(true);
    if let Some(event) = result
        .get("session")
        .and_then(|session| crate::coordinators::seen_with_turn_end(session, previous, next))
    {
        read_event_rows(state, event);
    }
    if !entered_attention && !left_attention && !explicitly_acknowledged {
        return;
    }
    let Some(session) = result
        .get("session")
        .filter(|session| !crate::flow_agent::is_flow_chat(session))
    else {
        return;
    };
    let Some(session_id) = session
        .get("sessionId")
        .and_then(Value::as_str)
        .or_else(|| params.get("sessionId").and_then(Value::as_str))
    else {
        return;
    };
    let Some(project_id) = session
        .get("projectId")
        .and_then(Value::as_str)
        .or_else(|| params.get("projectId").and_then(Value::as_str))
    else {
        return;
    };
    let outcome = if entered_attention {
        if let (Some(event_id), Some(message)) = (
            activity.get("attentionEventId").and_then(Value::as_str),
            params
                .get("lastAssistantMessage")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty()),
        ) {
            // A closing "ok" to a thread's report is not what this turn has to say.
            let answer = crate::coordinators::is_quiet_ack_text(message)
                .then(|| super::body::answer_before_ack(session))
                .flatten();
            crate::presentation::handover_asks::remember_hook_reply(
                session_id,
                event_id,
                answer.as_deref().unwrap_or(message),
            );
        }
        record_attention_row(state, session, project_id, session_id, activity, params)
    } else {
        record_attention_left(state, session_id, explicitly_acknowledged)
    };
    match outcome {
        Ok(changed) => {
            if changed {
                broadcast_notification_feed_changed(state);
            }
        }
        Err(error) => {
            let _ = state.logger.log(GxserverLogInput {
                level: LogLevel::Warn,
                event: "notificationFeed.observeFailed".to_string(),
                server_id: Some(state.metadata.server_id.clone()),
                request_id: None,
                client: None,
                duration_ms: None,
                error: Some(error.message.clone()),
                details: Some(json!({
                    "enteredAttention": entered_attention,
                    "sessionId": session_id,
                })),
            });
        }
    }
}

/// What a needs-input row says when the attention is an approval card a PermissionRequest hook
/// stored (the sidebar's red dot, CDXC:SessionStatus 2026-10-27 in server/src/session_approval.rs),
/// so the list names what waits for the user instead of quoting the agent's last message.
fn approval_body(activity: &Map<String, Value>) -> Option<String> {
    use crate::session_chat_interactive::{
        parse_stored_session_chat_prompt, SessionChatInteractivePrompt,
    };
    let visible = ghostex_gx_chat_core::questions::approval_text::plain_visible;
    let stored = activity.get("sessionChatPrompt").and_then(Value::as_str)?;
    match parse_stored_session_chat_prompt(stored)? {
        SessionChatInteractivePrompt::Approval { tool, summary, .. } => Some(match summary {
            // The row is a plain line, so the command's hidden characters are written out
            // (packages/gx-chat-core/src/questions/approval_text.rs).
            Some(summary) if !summary.trim().is_empty() => {
                format!(
                    "Waiting for your approval: {}: {}",
                    visible(&tool),
                    visible(summary.trim())
                )
            }
            _ => format!("Waiting for your approval: {}", visible(&tool)),
        }),
        // A safety check stopped Claude (model_switch_question.rs): the card's own title.
        prompt @ SessionChatInteractivePrompt::Question { .. } => {
            crate::model_switch_question::card_title(&prompt).map(str::to_string)
        }
    }
}

/// Names the menu Claude drew in a terminal after a safety check in that chat's newest
/// notification, or writes one when only the turn's end was announced. BLOCKING.
pub(crate) fn name_safety_check_menu(
    state: &AppState,
    session: &Value,
) -> Result<bool, DomainStateError> {
    const TITLE: &str = crate::model_switch_question::TERMINAL_MENU_TITLE;
    let field = |key: &str| session.get(key).and_then(Value::as_str);
    let activity = session.pointer("/runtimeSettings/agentActivity");
    let (Some(project_id), Some(session_id), Some(activity)) = (
        field("projectId"),
        field("sessionId"),
        activity.and_then(Value::as_object),
    ) else {
        return Ok(false);
    };
    let db = open_gxserver_database_with_busy_timeout(&state.paths, OBSERVER_BUSY_TIMEOUT)
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
    let changed = match super::store::newest_unread_row(&db, session_id)? {
        Some((_, _, body)) if body == TITLE => return Ok(false),
        Some((id, kind, _)) if kind == NOTIFICATION_FEED_KIND_NEEDS_INPUT => {
            super::store::set_row_body(&db, &id, TITLE)?;
            true
        }
        _ => {
            let mut params = Map::new();
            params.insert(
                crate::model_switch_question::TERMINAL_MENU_PARAM.to_string(),
                json!(true),
            );
            record_attention_row(state, session, project_id, session_id, activity, &params)?
        }
    };
    if changed {
        broadcast_notification_feed_changed(state);
    }
    Ok(changed)
}

fn record_attention_row(
    state: &AppState,
    session: &Value,
    project_id: &str,
    session_id: &str,
    activity: &Map<String, Value>,
    params: &Map<String, Value>,
) -> Result<bool, DomainStateError> {
    let attention_source = activity.get("attentionSource").and_then(Value::as_str);
    let event = params.get("event").and_then(Value::as_str);
    let kind = if params.contains_key(crate::model_switch_question::TERMINAL_MENU_PARAM) {
        NOTIFICATION_FEED_KIND_NEEDS_INPUT
    } else if attention_source == Some(TURN_COMPLETE_ATTENTION_SOURCE) {
        NOTIFICATION_FEED_KIND_FINISHED
    } else if event == Some("bell") {
        NOTIFICATION_FEED_KIND_BELL
    } else {
        NOTIFICATION_FEED_KIND_NEEDS_INPUT
    };
    let body = match kind {
        NOTIFICATION_FEED_KIND_BELL => "Terminal bell".to_string(),
        NOTIFICATION_FEED_KIND_FINISHED => last_assistant_message_words(session)
            .map(|text| bounded_notification_body(&text))
            .unwrap_or_else(|| "Finished a turn".to_string()),
        // The menu Claude draws in a terminal after a safety check (model_switch_question.rs).
        _ if params.contains_key(crate::model_switch_question::TERMINAL_MENU_PARAM) => {
            crate::model_switch_question::TERMINAL_MENU_TITLE.to_string()
        }
        _ => approval_body(activity)
            .or_else(|| last_assistant_message_words(session))
            .map(|text| bounded_notification_body(&text))
            .unwrap_or_else(|| "Waiting for your input".to_string()),
    };
    let db = open_gxserver_database_with_busy_timeout(&state.paths, OBSERVER_BUSY_TIMEOUT)
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    if crate::autopilot::never_asks(session) {
        return Ok(false);
    }
    // CDXC:Notifications 2026-12-06 DECISION (W282, server/src/worker_alerts.rs
    // `is_background_session`): Ghostex's own background sessions (the Autopilot supervisor and
    // agent-started `ghostex help ask` helpers) never write a Finished row or send a push on turn
    // end, regardless of `Alert me for` or `Workers`. Needs-input waits, approvals and bells still
    // notify.
    if kind == NOTIFICATION_FEED_KIND_FINISHED
        && crate::worker_alerts::is_background_session_for_paths(&state.paths, &repository, session)
    {
        return Ok(false);
    }
    // CDXC:Coordinators 2026-12-23 DECISION (Q1129 `one-place-no-auto-mirror`):
    // Drop bare coordinator quiet-ack (`ok` / `okay` / `noted` / `got it`) turn-end rows from
    // `notification_feed` even if the transcript flush raced `quiet_coordinator_turn_end`.
    if kind == NOTIFICATION_FEED_KIND_FINISHED
        && crate::coordinators::is_quiet_ack_text(&body)
        && crate::coordinators::read_coordinator(&db, project_id, session_id)
            .ok()
            .flatten()
            .is_some()
    {
        return Ok(false);
    }
    // CDXC:Notifications 2026-11-14 (server/src/worker_alerts.rs): a coordinator's thread's own
    // news (its finished turn, Q3241; its question card, Q3244) is the coordinator's: no row while
    // Workers is Off, and its push follows the phone's Workers choice (with worker questions also
    // following Questions when the phone turns on Include worker questions). What only the user
    // can do in it (an approval, a permission, a bell) is the user's, and opens the coordinator
    // (Q3243).
    // CDXC:Notifications 2026-12-06 DECISION (server/src/worker_alerts.rs `is_worker_session`):
    // Finished rows are suppressed for every worker thread (local open, local resolved, and
    // threads started by a coordinator on another computer via `remoteCoordinatorThreadOf` /
    // `coordinatorThread`).
    let needs_input_alert_kind = (kind == NOTIFICATION_FEED_KIND_NEEDS_INPUT)
        .then(|| crate::push::classify_needs_input(session));
    let coordinator = crate::worker_alerts::worker_coordinator(&db, project_id, session_id);
    let is_thread = coordinator.is_some() || crate::worker_alerts::is_worker_session(&db, session);
    let worker_news = (is_thread && kind == NOTIFICATION_FEED_KIND_FINISHED)
        || (coordinator.is_some()
            && needs_input_alert_kind == Some(crate::push::message::AlertKind::Question));
    let worker_alert_kind = if kind == NOTIFICATION_FEED_KIND_FINISHED {
        crate::push::message::AlertKind::ThreadReport
    } else {
        crate::push::message::AlertKind::Question
    };
    let workers = crate::worker_alerts::worker_alerts();
    if worker_news && !workers.rows() {
        crate::push::announce_worker_event(state, &repository, session, worker_alert_kind);
        return Ok(false);
    }
    let (title, subtitle) = session_row_heading(&repository, project_id, session)?;
    let row = insert_notification_feed_row(
        &db,
        NewNotificationFeedRow {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            kind,
            title,
            subtitle,
            body,
            agent_name: notification_agent_icon(session),
            attention_event_id: activity
                .get("attentionEventId")
                .and_then(Value::as_str)
                .map(str::to_string),
        },
    )?;
    // Additive screenTarget metadata: recorded before push announce so both the authenticated
    // feed overlay and the privacy-safe push payload pick it up.
    super::screen_target::record_from_attention_with_db(
        &state.paths,
        Some(&db),
        session,
        &row,
        activity,
        params,
    );
    // CDXC:Notifications 2026-11-08: the row is the bell's either way; an attention the rule says
    // does not alert (a thread's finished turn, a coordinator's with nothing for the user, an
    // approval Autopilot answers) is written already read and goes to no phone, so the bell, the
    // phone and the computer's sound agree (packages/gx-core/src/alert_rule.rs).
    // CDXC:Notifications 2026-12-02: phone pushes also follow this computer's `Alert me for`
    // setting (`attentionAlertsFor`), because the phone's own `attentionAlertsFor` does not reach
    // gxserver; the bell still keeps every finished row unread. Ghostex background sessions'
    // finished turns are already dropped above and marked `AlertRole::Background` in the alert
    // rule (CDXC:Notifications 2026-12-06).
    let verdict =
        attention_row_alert_verdict(state, &db, &repository, session, project_id, session_id);
    if worker_news {
        // Workers Silent keeps the row unread without the sound; Sound alerts like any session.
        if !verdict.bell_alerts && workers != crate::worker_alerts::WorkerAlerts::Silent {
            if let Some(id) = row.get("id").and_then(Value::as_str) {
                super::store::mark_notification_feed_row_read(&db, id)?;
            }
        }
        crate::push::announce_feed_row_as(
            state,
            &repository,
            session,
            &row,
            worker_alert_kind,
            crate::push::PushRoute::worker(),
        );
    } else {
        if !verdict.bell_alerts {
            if let Some(id) = row.get("id").and_then(Value::as_str) {
                super::store::mark_notification_feed_row_read(&db, id)?;
            }
        }
        if verdict.push_alerts {
            match coordinator.as_ref() {
                Some((_, coordinator_session_id)) => {
                    let alert_kind = match kind {
                        NOTIFICATION_FEED_KIND_FINISHED => {
                            crate::push::message::AlertKind::Finished
                        }
                        NOTIFICATION_FEED_KIND_NEEDS_INPUT => needs_input_alert_kind
                            .unwrap_or(crate::push::message::AlertKind::NeedsInput),
                        _ => crate::push::message::AlertKind::NeedsInput,
                    };
                    if kind != NOTIFICATION_FEED_KIND_BELL {
                        crate::push::announce_feed_row_as(
                            state,
                            &repository,
                            session,
                            &row,
                            alert_kind,
                            crate::push::PushRoute::opens(coordinator_session_id),
                        );
                    }
                }
                None => match needs_input_alert_kind {
                    Some(alert_kind) => crate::push::announce_feed_row_as(
                        state,
                        &repository,
                        session,
                        &row,
                        alert_kind,
                        crate::push::PushRoute::default(),
                    ),
                    None => crate::push::announce_feed_row(state, &repository, session, &row),
                },
            }
        }
    }
    Ok(true)
}

/// The phone's thread report for a thread's finished turn stored as already seen, which writes no
/// row (CDXC:Notifications 2026-11-14, Q3241 in server/src/worker_alerts.rs).
fn announce_quiet_thread_report(state: &AppState, session: &Value) {
    let Ok(db) = open_gxserver_database_with_busy_timeout(&state.paths, OBSERVER_BUSY_TIMEOUT)
    else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    if crate::worker_alerts::is_background_session_for_paths(&state.paths, &repository, session) {
        return;
    }
    if !crate::worker_alerts::is_worker_session(&db, session) {
        return;
    }
    crate::push::announce_worker_event(
        state,
        &repository,
        session,
        crate::push::message::AlertKind::ThreadReport,
    );
}

/// A coordinator's answer to the user's own message while its workers run alerts nobody
/// (CDXC:Notifications 2026-12-31 in coordinators/quiet_turn_end.rs): it is a row in the bell's
/// list, written already read, so no dot, number, sound or push says it, on any client. Without
/// `readable` the transcript still ends at an older answer, which the row must not repeat.
fn list_quiet_answer(state: &AppState, session: &Value, readable: bool) {
    let Ok(db) = open_gxserver_database_with_busy_timeout(&state.paths, OBSERVER_BUSY_TIMEOUT)
    else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let words = readable
        .then(|| last_assistant_message_words(session))
        .flatten();
    let body = bounded_notification_body(&words.map_or_else(
        || "Ended a turn. Its answer is in the chat.".to_string(),
        |words| format!("Answered you: {words}"),
    ));
    let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let project_id = text("projectId");
    let Ok((title, subtitle)) = session_row_heading(&repository, project_id, session) else {
        return;
    };
    let listed = db.unchecked_transaction().is_ok_and(|transaction| {
        // The same words again take the place of the row that said them.
        let _ = transaction.execute(
            "DELETE FROM notification_feed WHERE sessionId = ?1 AND kind = ?2 AND body = ?3 AND readAt IS NOT NULL",
            rusqlite::params![
                text("sessionId"),
                super::store::NOTIFICATION_FEED_KIND_CUSTOM,
                body
            ],
        );
        super::store::insert_row_superseding_nothing(
            &transaction,
            NewNotificationFeedRow {
                project_id: project_id.to_string(),
                session_id: text("sessionId").to_string(),
                kind: super::store::NOTIFICATION_FEED_KIND_CUSTOM,
                title,
                subtitle,
                body: body.clone(),
                agent_name: notification_agent_icon(session),
                attention_event_id: None,
            },
        )
        .ok()
        .and_then(|row| row["id"].as_str().map(str::to_string))
        .is_some_and(|id| super::store::mark_notification_feed_row_read(&transaction, &id).is_ok())
            && transaction.commit().is_ok()
    });
    if listed {
        broadcast_notification_feed_changed(state);
    }
}

struct RowAlertVerdict {
    /// Whether this attention alerts at `AttentionAlerts::All` (same as `attention.alerts` on
    /// presentation snapshots; controls whether the bell row stays unread).
    bell_alerts: bool,
    /// Whether this row should push to paired phones (applies this computer's `attentionAlertsFor`).
    push_alerts: bool,
}

/// The same verdict the presentation stamps on this attention (`attention.alerts`), plus the
/// narrowed verdict for phone pushes, read from the live session the endpoint just stored.
fn attention_row_alert_verdict(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    session: &Value,
    project_id: &str,
    session_id: &str,
) -> RowAlertVerdict {
    let now = crate::presentation::now_iso();
    let mut attention = crate::presentation::attention_state(session, &now);
    let role = crate::presentation::recorded_alert_role(
        db,
        repository,
        &state.paths,
        session,
        project_id,
        session_id,
    );
    // For a coordinator, Needs you only reads whether the turn put something new on its board for
    // the user (CDXC:Notifications 2026-11-13 in coordinators/work.rs `raised_for_user_since`); a
    // turn that ended while its threads work never gets here (2026-11-14, quiet_turn_end.rs).
    if role == ghostex_gx_core::alert_rule::AlertRole::Coordinator {
        crate::coordinators::set_coordinator_turn_needs_you(
            &mut attention,
            db,
            &(project_id.to_string(), session_id.to_string()),
        );
    }
    let awaiting_approval =
        crate::session_approval::session_awaits_reported_approval(session, &now);
    let has_question = crate::session_approval::session_has_question(session);
    let rule_bell_alerts = crate::presentation::attention_state_alerts(
        role,
        &attention,
        awaiting_approval,
        has_question,
        project_id,
        session_id,
    );
    if !rule_bell_alerts {
        return RowAlertVerdict {
            bell_alerts: false,
            push_alerts: false,
        };
    }
    // A finished reply that landed while the user was there, viewing that chat in a focused Ghostex
    // window (`quietWhileViewing` -> `attention.alerts == false`) writes its bell row already read
    // so it does not light the bell or dock badge, while phone pushes still go through
    // `push/runtime.rs`'s `quietPhoneWhileActive` 2-minute interaction gate (so walking away with
    // the window left focused still notifies the phone after 2 minutes).
    let quiet_while_viewing = attention.get("alerts") == Some(&Value::Bool(false));
    let bell_alerts = !quiet_while_viewing;
    let alerts_for = crate::presentation::computer_attention_alerts_for(&state.paths);
    let push_alerts = crate::presentation::attention_state_alerts_for(
        role,
        &attention,
        awaiting_approval,
        has_question,
        project_id,
        session_id,
        alerts_for,
    );
    RowAlertVerdict {
        bell_alerts,
        push_alerts,
    }
}

/// A session row's title (the session's title) and subtitle (its project's name).
pub(super) fn session_row_heading(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session: &Value,
) -> Result<(String, String), DomainStateError> {
    let subtitle = repository
        .get_project(project_id)?
        .and_then(|project| {
            project
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let title = session
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Chat")
        .to_string();
    Ok((title, subtitle))
}

/// Marks the rows of one finished turn read.
pub(crate) fn read_event_rows(state: &AppState, event_id: &str) {
    let changed = open_gxserver_database_with_busy_timeout(&state.paths, OBSERVER_BUSY_TIMEOUT)
        .ok()
        .and_then(|db| mark_event_notifications_read(&db, event_id).ok());
    if changed.is_some_and(|changed| changed > 0) {
        broadcast_notification_feed_changed(state);
    }
}

fn record_attention_left(
    state: &AppState,
    session_id: &str,
    include_deferred: bool,
) -> Result<bool, DomainStateError> {
    super::screen_target::clear_ephemeral_for_session(session_id);
    let db = open_gxserver_database_with_busy_timeout(&state.paths, OBSERVER_BUSY_TIMEOUT)
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
    let changed = mark_session_notifications_read(&db, session_id, include_deferred)?;
    Ok(changed > 0)
}
