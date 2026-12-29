//! Close After Done: a session the user armed closes once it has shown Done for three minutes.
//! This file holds the armed set (the `metadata` table), the countdown state (memory), the rule
//! and the presentation fields; `server/close_after_done_runtime.rs` runs the clock and closes.
//!
//! CDXC:Sessions 2026-09-25 DECISION:
//! User (question 1, answer 1A): auto-sleep and Close After Done run in gxserver, always, with the same settings. The runtime's timer (`close-after-done.ts`) ran only while the app window was open and only for the sessions that one app armed; the daemon now owns the armed set, so a phone or the CLI (`ghostex close-after-done`) arms the same timer and it fires with the app closed.
//!
//! CDXC:Sessions 2026-12-24 DECISION:
//! User, told that an armed session closed three minutes after its agent asked for permission: "fix this". A session that waits for the user's permission, or for an answer to a question, is not Done: it is never closed, and a countdown that already runs stops. A finished turn the user has not read yet still counts as Done.
//!
//! CDXC:Sessions 2026-09-25 WHY:
//! The numbers are the runtime's: a session is Done while a finished turn asks for attention, or while it is not working and has an agent identity, unless it waits for the user (the 2026-12-24 decision); the countdown starts when it becomes Done, starts over whenever it stops being Done, and the close is the ordinary `/api/transitionSession` close. The armed set survives a daemon restart (the runtime kept it in client storage); a running countdown does not, and starts over, as the runtime's did after an app restart. Presentation carries `closeAfterDone: true` (the phone already paints it) and `closeAfterDoneDeadlineAt` while the countdown runs.
//!
//! SEE-ALSO: server/src/server/close_after_done_runtime.rs,
//! packages/gx-core/src/sidebar_view/armed_actions.rs (the row and chat countdowns),
//! apps/desktop/src/app/gx_store/terminal_lifecycle/close_after_done.rs (the desktop's toggle).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use chrono::{SecondsFormat, TimeZone, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};

/// How long Done must stay visible before the session closes (`GPUI_CLOSE_AFTER_DONE_DELAY_MS`).
pub const CLOSE_AFTER_DONE_DELAY_MS: i64 = 180_000;

const ARMED_METADATA_KEY: &str = "closeAfterDoneSessions";

type SessionKey = (String, String);

/// Running countdowns: the deadline of each armed session that is Done right now.
fn deadlines() -> &'static Mutex<BTreeMap<SessionKey, i64>> {
    static DEADLINES: OnceLock<Mutex<BTreeMap<SessionKey, i64>>> = OnceLock::new();
    DEADLINES.get_or_init(|| Mutex::new(BTreeMap::new()))
}

static DEADLINES_GEN: AtomicU64 = AtomicU64::new(1);

/// Monotonic in-process generation bumped whenever running Close After Done countdown deadlines
/// change in memory.
pub(crate) fn deadlines_generation() -> u64 {
    DEADLINES_GEN.load(Ordering::Acquire)
}

fn sql_error(error: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite Close After Done error: {error}"),
    }
}

/// The armed sessions.
pub fn read_armed(db: &Connection) -> Result<BTreeSet<SessionKey>, DomainStateError> {
    let stored = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [ARMED_METADATA_KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sql_error)?;
    Ok(stored
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| {
            let project_id = entry.get("projectId")?.as_str()?;
            let session_id = entry.get("sessionId")?.as_str()?;
            Some((project_id.to_string(), session_id.to_string()))
        })
        .collect())
}

fn write_armed(db: &Connection, armed: &BTreeSet<SessionKey>) -> Result<(), DomainStateError> {
    let value = Value::Array(
        armed
            .iter()
            .map(|(project_id, session_id)| {
                json!({ "projectId": project_id, "sessionId": session_id })
            })
            .collect(),
    );
    db.execute(
        r#"
        INSERT INTO metadata (key, value, updatedAt)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
        "#,
        rusqlite::params![
            ARMED_METADATA_KEY,
            value.to_string(),
            Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// `/api/toggleCloseAfterDone`: `{ projectId, sessionId, armed? }`. Without `armed` it toggles.
/// Answers `{ armed, projectId, sessionId }`.
///
/// `arm_refusal` is what a call that would arm it is told instead (the Close After Done Staff pick
/// is off, CDXC:DelayedSend 2026-11-28 in delayed_actions_feature.rs); disarming always works.
pub fn toggle(
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    arm_refusal: Option<String>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return Err(DomainStateError::bad_request(
            "toggleCloseAfterDone requires projectId and sessionId.",
        ));
    };
    let is_terminal = repository
        .get_session(&project_id, &session_id)?
        .is_some_and(|session| {
            matches!(
                session.get("kind").and_then(Value::as_str),
                Some("terminal" | "agent")
            )
        });
    if !is_terminal {
        return Err(DomainStateError::not_found(
            "Close After Done works only on chats and terminals.",
        ));
    }
    let key = (project_id.clone(), session_id.clone());
    let mut armed = read_armed(db)?;
    let arm = params
        .get("armed")
        .and_then(Value::as_bool)
        .unwrap_or(!armed.contains(&key));
    if let Some(refusal) = arm_refusal.filter(|_| arm) {
        return Err(DomainStateError::bad_request(refusal));
    }
    if arm && is_orchestrator(db, &key) {
        return Err(DomainStateError::bad_request(ORCHESTRATOR_REFUSAL));
    }
    if arm {
        armed.insert(key.clone());
    } else {
        armed.remove(&key);
        clear_deadline(&key);
    }
    write_armed(db, &armed)?;
    Ok(json!({ "armed": arm, "projectId": project_id, "sessionId": session_id }))
}

/// Why an orchestrator cannot be armed, as the API, the CLI and the app's toast say it.
pub const ORCHESTRATOR_REFUSAL: &str =
    "Close After Done is not available for a coordinator: it stays open to follow its threads.";

/// Whether this session is an orchestrator, which never takes Close After Done.
///
/// CDXC:Sessions 2026-10-21 DECISION:
/// User: "don't allow setting \"close after done\" on coordinator thread". An orchestrator cannot be armed for Close After Done (the API and `ghostex close-after-done` refuse it with a plain error, and the clock disarms one that was armed before this rule or before it became an orchestrator); every menu hides the row for it. Its threads keep the option.
/// SEE-ALSO: packages/gx-core/src/sidebar_menu/capabilities.rs, packages/gx-chat-core/src/composer/host_actions.rs, apps/desktop/src/app/render/terminal_agent_action_bar.rs, apps/mobile/app/src/screens/sessions-screen/sidebar-menus.ts.
pub fn is_orchestrator(db: &Connection, key: &SessionKey) -> bool {
    crate::coordinators::read_coordinator(db, &key.0, &key.1)
        .ok()
        .flatten()
        .is_some()
}

/// Forgets an armed session (it closed, or it is gone).
pub fn disarm(db: &Connection, key: &SessionKey) -> Result<(), DomainStateError> {
    let mut armed = read_armed(db)?;
    clear_deadline(key);
    if armed.remove(key) {
        write_armed(db, &armed)?;
    }
    Ok(())
}

fn clear_deadline(key: &SessionKey) {
    if let Ok(mut deadlines) = deadlines().lock() {
        if deadlines.remove(key).is_some() {
            DEADLINES_GEN.fetch_add(1, Ordering::AcqRel);
        }
    }
}

/// `isGpuiCloseAfterDonePresentationSessionDone`, over a presentation session. It reads any
/// attention as Done, so its caller asks `session_approval::session_waits_on_user` as well.
pub fn is_done(presentation_session: &Value) -> bool {
    let activity = presentation_session.get("activity").and_then(Value::as_str);
    if activity == Some("attention") {
        return true;
    }
    activity != Some("working")
        && [
            "agentSessionId",
            "agentSessionPath",
            "agentName",
            "agentId",
            "agentIcon",
        ]
        .iter()
        .any(|key| {
            presentation_session
                .get(*key)
                .and_then(Value::as_str)
                .is_some_and(|value| !value.trim().is_empty())
        })
}

/// What one clock tick decided for one armed session.
#[derive(Debug, PartialEq, Eq)]
pub enum CountdownStep {
    /// Nothing changed.
    Unchanged,
    /// A countdown started or was taken back: publish the session so clients redraw it.
    Changed,
    /// The countdown ran out while the session is still Done: close it.
    Close,
}

/// Advances one armed session's countdown (`refreshCloseAfterDoneTimer`, `completeCloseAfterDoneTimer`).
pub fn step(key: &SessionKey, done: bool, now_ms: i64) -> CountdownStep {
    let Ok(mut deadlines) = deadlines().lock() else {
        return CountdownStep::Unchanged;
    };
    match (done, deadlines.get(key).copied()) {
        (false, None) => CountdownStep::Unchanged,
        (false, Some(_)) => {
            deadlines.remove(key);
            DEADLINES_GEN.fetch_add(1, Ordering::AcqRel);
            CountdownStep::Changed
        }
        (true, None) => {
            deadlines.insert(key.clone(), now_ms + CLOSE_AFTER_DONE_DELAY_MS);
            DEADLINES_GEN.fetch_add(1, Ordering::AcqRel);
            CountdownStep::Changed
        }
        (true, Some(deadline)) if now_ms >= deadline => CountdownStep::Close,
        (true, Some(_)) => CountdownStep::Unchanged,
    }
}

/// Adds `closeAfterDone` (and `closeAfterDoneDeadlineAt` while a countdown runs) to every armed
/// session of a snapshot's `sessions` array.
pub fn insert_close_after_done_presentation_payload(snapshot: &mut Value, db: &Connection) {
    let Ok(armed) = read_armed(db) else {
        return;
    };
    if armed.is_empty() {
        return;
    }
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    for session in sessions {
        insert_projection(session, &armed);
    }
}

/// The same fields on one presentation session (a delta).
pub fn insert_close_after_done_session_projection(session: &mut Value, db: &Connection) {
    if let Ok(armed) = read_armed(db) {
        insert_projection(session, &armed);
    }
}

pub(crate) fn apply_close_after_done_to_session(session: &mut Value, armed: &BTreeSet<SessionKey>) {
    if !armed.is_empty() {
        insert_projection(session, armed);
    }
}

fn insert_projection(session: &mut Value, armed: &BTreeSet<SessionKey>) {
    let Some(object) = session.as_object_mut() else {
        return;
    };
    let key = (
        object
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        object
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    );
    if !armed.contains(&key) {
        return;
    }
    object.insert("closeAfterDone".to_string(), Value::Bool(true));
    let deadline = deadlines()
        .lock()
        .ok()
        .and_then(|deadlines| deadlines.get(&key).copied());
    if let Some(deadline_ms) = deadline {
        if let Some(deadline) = Utc.timestamp_millis_opt(deadline_ms).single() {
            object.insert(
                "closeAfterDoneDeadlineAt".to_string(),
                Value::String(deadline.to_rfc3339_opts(SecondsFormat::Millis, true)),
            );
        }
    }
}
