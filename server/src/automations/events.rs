//! Event triggers: an automation whose schedule is `{"kind":"event", ...}` runs when something
//! happens instead of on a clock. The listening automations sit in an in-memory index the
//! scheduler refreshes; the places that see an event (a session's activity change, the session
//! links pass, `ghostex automation-fire`) push it here, and the scheduler starts the run.
//!
//! CDXC:Automations 2026-12-11 DECISION:
//! User picked "Event-driven triggers" on the GBots vs coordinator threads page (W291): "has to be implemented as part of automations in ghostex and has to be able to be used by coordinator and regular sessions in ghostex". So the trigger is a schedule kind of every automation, not a GBot feature: a new session (local or worktree), an existing session (thread mode, how a coordinator or any session is woken) and a GBot routine all start from it. Events: a session finishes a turn, a session needs input, a PR or merge request linked to a session changes, or a script or CI step fires it (`ghostex automation-fire`).
//!
//! CDXC:Automations 2026-12-11 WHY:
//! Events come in bursts (ten threads finishing at once, a PR's checks and review landing together), so they never start a run each: they wait here, are folded into one run that lists them all, and a run starts no sooner than the trigger's cooldown after the last one (5 minutes by default, 1 at least, 15 for a GBot routine like its clock routines) and never while one is still going. A session never wakes the automation through its own run's session or the thread it delivers to, Ghostex's own background sessions and GBot chats never count as a session event, and the waiting events are memory only: a restart drops them, as it starts over a PR's last-seen state.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, RwLock};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};

use super::*;

pub(crate) const EVENT_SESSION_FINISHED: &str = "sessionFinished";
pub(crate) const EVENT_SESSION_NEEDS_INPUT: &str = "sessionNeedsInput";
pub(crate) const EVENT_PULL_REQUEST_CHANGED: &str = "pullRequestChanged";
pub(crate) const EVENT_SIGNAL: &str = "signal";
const EVENTS: [&str; 4] = [
    EVENT_SESSION_FINISHED,
    EVENT_SESSION_NEEDS_INPUT,
    EVENT_PULL_REQUEST_CHANGED,
    EVENT_SIGNAL,
];

const DEFAULT_COOLDOWN_MINUTES: i64 = 5;
const MAX_COOLDOWN_MINUTES: i64 = 24 * 60;
/// Events kept per automation while it waits; older ones are counted, not listed.
const MAX_PENDING_EVENTS: usize = 20;
/// Events listed in a run's prompt.
const LISTED_EVENTS: usize = 10;
const DETAIL_MAX_CHARS: usize = 2_000;
const REPLY_EXCERPT_CHARS: usize = 300;

pub(super) fn is_event_schedule(schedule: &Value) -> bool {
    schedule.get("kind").and_then(Value::as_str) == Some("event")
}

/// `{"kind":"event","event":…,"sessionId"?,"sessionProjectId"?,"allProjects"?,"cooldownMinutes"?}`.
pub(super) fn normalize_event_schedule(
    schedule: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let event = read_value_text(schedule, "event").ok_or_else(|| {
        DomainStateError::bad_request(format!(
            "An event trigger needs \"event\": one of {}.",
            EVENTS.join(", ")
        ))
    })?;
    if !EVENTS.contains(&event.as_str()) {
        return Err(DomainStateError::bad_request(format!(
            "Unknown trigger event \"{event}\". Use one of {}.",
            EVENTS.join(", ")
        )));
    }
    let cooldown = match schedule.get("cooldownMinutes") {
        None | Some(Value::Null) => DEFAULT_COOLDOWN_MINUTES,
        Some(value) => value
            .as_i64()
            .filter(|minutes| (1..=MAX_COOLDOWN_MINUTES).contains(minutes))
            .ok_or_else(|| {
                DomainStateError::bad_request(
                    "cooldownMinutes must be a whole number of minutes from 1 to 1440.",
                )
            })?,
    };
    let mut normalized = json!({ "kind": "event", "event": event, "cooldownMinutes": cooldown });
    let session_event = matches!(
        event.as_str(),
        EVENT_SESSION_FINISHED | EVENT_SESSION_NEEDS_INPUT
    );
    if session_event {
        if let Some(session_id) = read_value_text(schedule, "sessionId") {
            normalized["sessionId"] = json!(session_id);
            if let Some(project_id) = read_value_text(schedule, "sessionProjectId") {
                normalized["sessionProjectId"] = json!(project_id);
            }
        }
    }
    if event != EVENT_SIGNAL
        && normalized.get("sessionId").is_none()
        && schedule.get("allProjects").and_then(Value::as_bool) == Some(true)
    {
        normalized["allProjects"] = json!(true);
    }
    Ok(normalized)
}

/// The trigger in words, for the Automations list, the CLI and a GBot's routine card.
pub(super) fn event_sentence(schedule: &Value) -> String {
    let text = |key: &str| schedule.get(key).and_then(Value::as_str);
    let all = schedule.get("allProjects").and_then(Value::as_bool) == Some(true);
    let which = match (text("sessionId"), all) {
        (Some(session_id), _) => format!("session {session_id}"),
        (None, true) => "a session in any project".to_string(),
        (None, false) => "a session in this project".to_string(),
    };
    match text("event").unwrap_or_default() {
        EVENT_SESSION_FINISHED => format!("When {which} finishes a turn"),
        EVENT_SESSION_NEEDS_INPUT => format!("When {which} needs input"),
        EVENT_PULL_REQUEST_CHANGED if all => "When a linked PR changes, in any project".to_string(),
        EVENT_PULL_REQUEST_CHANGED => "When a PR linked to this project changes".to_string(),
        EVENT_SIGNAL => "When a script or CI step fires it".to_string(),
        _ => "On an event Ghostex can't read".to_string(),
    }
}

/// How long a trigger waits after its last run; a GBot routine waits at least its 15 minutes.
fn cooldown_ms(automation: &AutomationDefinitionRecord) -> i64 {
    let minutes = automation
        .schedule
        .get("cooldownMinutes")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_COOLDOWN_MINUTES)
        .clamp(1, MAX_COOLDOWN_MINUTES);
    let ms = minutes * 60_000;
    if automation.owner_bot_id.is_some() {
        ms.max(ROUTINE_MIN_GAP_MS)
    } else {
        ms
    }
}

/// One automation that listens for an event.
#[derive(Clone, Debug)]
struct Listener {
    automation_id: String,
    project_id: String,
    event: String,
    session: Option<(String, String)>,
    all_projects: bool,
    /// The session a thread-mode automation delivers to: never its own trigger.
    thread_session_id: Option<String>,
}

impl Listener {
    fn hears_session(&self, project_id: &str, session_id: &str) -> bool {
        if self.thread_session_id.as_deref() == Some(session_id) {
            return false;
        }
        match &self.session {
            Some((watched_project, watched_session)) => {
                watched_session == session_id && watched_project == project_id
            }
            None => self.all_projects || self.project_id == project_id,
        }
    }
}

static LISTENERS: LazyLock<RwLock<Vec<Listener>>> = LazyLock::new(Default::default);

#[derive(Clone, Debug)]
struct PendingEvent {
    detail: String,
    /// The session the event came from, checked against the automation's own runs.
    session: Option<(String, String)>,
}

#[derive(Default)]
struct Pending {
    events: Vec<PendingEvent>,
    dropped: usize,
}

static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> = LazyLock::new(Default::default);

/// Wakes the scheduler loop as soon as an event waits (runtime.rs), so a run starts within
/// seconds instead of on the next 30-second tick.
pub(super) static EVENT_KICK: LazyLock<tokio::sync::Notify> =
    LazyLock::new(tokio::sync::Notify::new);

/// Rebuilds the index of listening automations from the database.
pub(super) fn refresh_event_listeners(db: &Connection) -> Result<(), DomainStateError> {
    let mut statement = db
        .prepare(
            "SELECT automationId, projectId, scheduleJson, executionModeJson FROM automations \
             WHERE enabled = 1",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(sql_error)?;
    let mut listeners = Vec::new();
    for row in rows {
        let (automation_id, project_id, schedule, mode) = row.map_err(sql_error)?;
        let schedule = serde_json::from_str::<Value>(&schedule).unwrap_or(Value::Null);
        if !is_event_schedule(&schedule) {
            continue;
        }
        let text = |key: &str| {
            schedule
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let mode = serde_json::from_str::<Value>(&mode).unwrap_or(Value::Null);
        let thread_session_id = (mode.get("kind").and_then(Value::as_str) == Some("thread"))
            .then(|| mode.get("sessionId").and_then(Value::as_str))
            .flatten()
            .map(str::to_string);
        listeners.push(Listener {
            session: text("sessionId").map(|session_id| {
                (
                    text("sessionProjectId").unwrap_or_else(|| project_id.clone()),
                    session_id,
                )
            }),
            all_projects: schedule.get("allProjects").and_then(Value::as_bool) == Some(true),
            event: text("event").unwrap_or_default(),
            automation_id,
            project_id,
            thread_session_id,
        });
    }
    if let Ok(mut current) = LISTENERS.write() {
        *current = listeners;
    }
    Ok(())
}

fn listeners_for(event: &str) -> Vec<Listener> {
    LISTENERS
        .read()
        .map(|listeners| {
            listeners
                .iter()
                .filter(|listener| listener.event == event)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// True when some enabled automation listens for linked PR changes in `project_id`.
pub(crate) fn listens_for_pull_requests(project_id: &str) -> bool {
    listeners_for(EVENT_PULL_REQUEST_CHANGED)
        .iter()
        .any(|listener| listener.all_projects || listener.project_id == project_id)
}

fn push_event(automation_id: &str, event: PendingEvent) {
    let Ok(mut pending) = PENDING.lock() else {
        return;
    };
    let entry = pending.entry(automation_id.to_string()).or_default();
    if entry.events.len() >= MAX_PENDING_EVENTS {
        entry.events.remove(0);
        entry.dropped += 1;
    }
    entry.events.push(event);
    drop(pending);
    EVENT_KICK.notify_one();
}

fn session_ids(session: &Value) -> Option<(&str, &str)> {
    Some((
        session.get("projectId")?.as_str()?,
        session.get("sessionId")?.as_str()?,
    ))
}

fn session_label(session: &Value, project_id: &str, session_id: &str) -> String {
    let title = session
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty());
    match title {
        Some(title) => format!("Session \"{title}\" ({project_id}:{session_id})"),
        None => format!("Session {project_id}:{session_id}"),
    }
}

fn excerpt(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    format!("{cut}…")
}

/// A session's activity changed (notification_feed/producer.rs sees every change). Finishing a
/// turn is `working` to anything else but a non-turn-end attention; needing input is entering
/// attention for anything but a finished turn.
pub(crate) fn observe_session_activity(
    previous: &str,
    next: &str,
    activity: &Map<String, Value>,
    session: &Value,
    bell: bool,
) {
    if LISTENERS
        .read()
        .map(|listeners| listeners.is_empty())
        .unwrap_or(true)
    {
        return;
    }
    let turn_end = activity
        .get("attentionSource")
        .and_then(Value::as_str)
        .or_else(|| {
            session
                .pointer("/runtimeSettings/agentActivity/attentionSource")
                .and_then(Value::as_str)
        })
        == Some(crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE);
    let event = if previous == "working" && next != "working" && (next != "attention" || turn_end) {
        EVENT_SESSION_FINISHED
    } else if next == "attention" && previous != "attention" && !turn_end && !bell {
        EVENT_SESSION_NEEDS_INPUT
    } else {
        return;
    };
    let Some((project_id, session_id)) = session_ids(session) else {
        return;
    };
    // GBot chats (runtimeSettings.gbot, server/src/gbots/session.rs `CHAT_KEY`) are bots at work,
    // not sessions anyone watches.
    if session.pointer("/runtimeSettings/gbot/botId").is_some() {
        return;
    }
    let listeners = listeners_for(event)
        .into_iter()
        .filter(|listener| listener.hears_session(project_id, session_id))
        .collect::<Vec<_>>();
    if listeners.is_empty() {
        return;
    }
    let label = session_label(session, project_id, session_id);
    let detail = if event == EVENT_SESSION_FINISHED {
        match crate::notification_feed::body::last_assistant_message_text(session) {
            Some(reply) => format!(
                "{label} finished a turn. Its last reply: \"{}\"",
                excerpt(&reply, REPLY_EXCERPT_CHARS)
            ),
            None => format!("{label} finished a turn."),
        }
    } else {
        format!("{label} is waiting for input.")
    };
    for listener in listeners {
        push_event(
            &listener.automation_id,
            PendingEvent {
                detail: detail.clone(),
                session: Some((project_id.to_string(), session_id.to_string())),
            },
        );
    }
}

/// A PR or merge request linked to a session in `project_id` changed (server/session_links_watch.rs).
pub(crate) fn observe_pull_request_change(project_id: &str, detail: String) {
    for listener in listeners_for(EVENT_PULL_REQUEST_CHANGED) {
        if listener.all_projects || listener.project_id == project_id {
            push_event(
                &listener.automation_id,
                PendingEvent {
                    detail: detail.clone(),
                    session: None,
                },
            );
        }
    }
}

/// `/api/fireAutomationEvent` (`ghostex automation-fire`): a script, CI step or agent on this
/// computer fires a `signal` trigger, with an optional note the run reads.
pub(super) fn fire_signal(
    db: &Connection,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let automation_id = read_param_text(params, "automationId")
        .ok_or_else(|| DomainStateError::bad_request("automationId is required."))?;
    let automation = read_automation_by_id(db, &automation_id)?
        .ok_or_else(|| DomainStateError::not_found("Automation not found."))?;
    if automation.schedule.get("event").and_then(Value::as_str) != Some(EVENT_SIGNAL)
        || !is_event_schedule(&automation.schedule)
    {
        return Err(DomainStateError::bad_request(format!(
            "\"{}\" runs {}, not when fired. Give it the trigger {{\"kind\":\"event\",\"event\":\"signal\"}}, or use automation-run-now to run it once.",
            automation.name,
            super::schedule_sentence(&automation.schedule).to_lowercase()
        )));
    }
    if !automation.enabled {
        return Err(DomainStateError::bad_request(format!(
            "\"{}\" is paused. Turn it on first.",
            automation.name
        )));
    }
    let note = read_param_text(params, "detail")
        .map(|text| text.chars().take(DETAIL_MAX_CHARS).collect::<String>());
    let source = read_param_text(params, "source").unwrap_or_else(|| "a script".to_string());
    let detail = match note {
        Some(note) => format!("Fired by {source}: {note}"),
        None => format!("Fired by {source}."),
    };
    push_event(
        &automation.id,
        PendingEvent {
            detail,
            session: None,
        },
    );
    Ok(json!({
        "fired": true,
        "automationId": automation.id,
        "name": automation.name,
        "cooldownMinutes": cooldown_ms(&automation) / 60_000,
    }))
}

/// The sessions this automation's own runs started, which never trigger it.
fn own_run_sessions(db: &Connection, automation_id: &str) -> HashSet<String> {
    let Ok(mut statement) = db.prepare(
        "SELECT sessionId FROM automation_runs WHERE automationId = ?1 AND sessionId IS NOT NULL",
    ) else {
        return HashSet::new();
    };
    statement
        .query_map([automation_id], |row| row.get::<_, String>(0))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

fn last_run_ms(db: &Connection, automation_id: &str) -> Option<i64> {
    let at: Option<String> = db
        .query_row(
            "SELECT MAX(createdAt) FROM automation_runs WHERE automationId = ?1",
            params![automation_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten();
    chrono::DateTime::parse_from_rfc3339(&at?)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn event_prompt_section(events: &[PendingEvent], dropped: usize) -> String {
    let mut lines = vec!["This run was started by its event trigger. What happened:".to_string()];
    let listed = events.len().saturating_sub(LISTED_EVENTS);
    for event in &events[listed..] {
        lines.push(format!("- {}", event.detail));
    }
    let more = listed + dropped;
    if more > 0 {
        lines.push(format!(
            "- and {} earlier",
            ghostex_gx_protocol::plural(more as u64, "event", "events")
        ));
    }
    if events.iter().any(|event| event.session.is_some()) {
        lines.push(
            "Read a session's chat with `ghostex read-session-chat <projectId:sessionId>`."
                .to_string(),
        );
    }
    lines.join("\n")
}

impl AutomationRuntime {
    /// Starts a run for every automation with waiting events whose cooldown has passed and that
    /// has no run going. Called from the scheduler loop on each tick and on each kick.
    pub(super) fn drain_event_triggers(
        &self,
        repository: &DomainRepository<'_>,
        db: &Connection,
    ) -> Result<(), DomainStateError> {
        let waiting = PENDING
            .lock()
            .map(|pending| pending.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        let now_ms = chrono::Utc::now().timestamp_millis();
        for automation_id in waiting {
            let automation = read_automation_by_id(db, &automation_id)?
                .filter(|automation| automation.enabled && is_event_schedule(&automation.schedule));
            let Some(mut automation) = automation else {
                if let Ok(mut pending) = PENDING.lock() {
                    pending.remove(&automation_id);
                }
                continue;
            };
            let own = own_run_sessions(db, &automation.id);
            let keep = |event: &PendingEvent| match &event.session {
                Some((project_id, session_id)) => {
                    !own.contains(session_id)
                        && !repository
                            .get_session(project_id, session_id)
                            .ok()
                            .flatten()
                            .is_some_and(|session| {
                                crate::worker_alerts::is_background_session_for_paths(
                                    &self.paths,
                                    repository,
                                    &session,
                                )
                            })
                }
                None => true,
            };
            let ready = !has_active_run(db, &automation.id)?
                && last_run_ms(db, &automation.id)
                    .is_none_or(|last| now_ms - last >= cooldown_ms(&automation));
            let taken = {
                let Ok(mut pending) = PENDING.lock() else {
                    continue;
                };
                let Some(entry) = pending.get_mut(&automation_id) else {
                    continue;
                };
                entry.events.retain(|event| keep(event));
                if entry.events.is_empty() {
                    pending.remove(&automation_id);
                    continue;
                }
                if !ready {
                    continue;
                }
                pending.remove(&automation_id)
            };
            let Some(taken) = taken else {
                continue;
            };
            automation.prompt = format!(
                "{}\n\n{}",
                automation.prompt,
                event_prompt_section(&taken.events, taken.dropped)
            );
            if automation.owner_bot_id.is_some() || automation.precheck.is_some() {
                let _ = self.routine_due(repository, db, &automation);
            } else {
                let _ = queue_automation_run(self, repository, db, &automation);
            }
        }
        Ok(())
    }
}
