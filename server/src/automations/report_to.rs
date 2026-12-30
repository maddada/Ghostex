//! Universal Automation **Report to** routing, smart defaults, last-picked memory, closed-target
//! cascade fallbacks, and run-settled delivery (GitHub #1459, Q1068 to Q1072).
//!
//! CDXC:Automations 2026-12-09 DECISION (GitHub #1459, user picks on Live page `b3e0ceec`):
//! - Four destinations: `user` ("Just me (sidebar)"), `chief` ("Ghostex AI"),
//!   `projectCoordinator` (dynamic project main coordinator), and `session` (specific chat).
//! - Created by an agent (`Principal::Session`) without explicit `reportTo`: defaults to the
//!   creating chat, except short-lived worker threads default up to their parent coordinator
//!   (`Q1068 = parent-coord-for-workers`). Pass `--report-to self` to pin the worker explicitly.
//! - Created by the user (UI / non-session) without explicit `reportTo`: remembers last picked
//!   kind (`chief`, `projectCoordinator`, `user`) globally across projects, and remembers a
//!   specific `session` only inside its own project (`Q1069 = remember-kind-global-specific-local`).
//!   First time (no saved pick): project's main coordinator if present, else `user`.
//! - Existing automations (`reportToJson IS NULL`) stay on `user` (`Q1072 = keep-existing-direct`),
//!   and editing an automation without sending `reportTo` (e.g. an older v11.2.1+ phone) preserves
//!   its saved `reportToJson`.
//! - Closed/deleted targets fall back cleanly (`session -> projectCoordinator -> chief -> user`)
//!   with a one-line notice (`Q1070 = cascade-fallback`). Sleeping targets wake/queue normally.
//! - `no_findings` stays silent; findings/errors/needs_attention wake and report to the target
//!   chat and mark the automation run read so no duplicate OS alert fires. Newly launched run
//!   sessions carry `runtimeSettings.automationReportsTo` so `worker_alerts` mutes finished-turn
//!   notifications and `needs-you add` / `ghostex show` publish real pings onto the target chat
//!   (`Q1071`).

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::security::Principal;
use crate::server::AppState;

use super::records::patch_run_read;
use super::runtime::{AutomationDefinitionRecord, AutomationRunRecord};
use super::values::now_iso;

/// Key stored inside a newly created automation run session's `runtimeSettingsJson` when the
/// automation reports to an agent chat (read by `worker_alerts`, `session_needs_you`, and
/// `visual_pages/publish`).
pub(crate) const AUTOMATION_REPORTS_TO_KEY: &str = "automationReportsTo";

const LAST_REPORT_TO_GLOBAL_KEY: &str = "automationLastReportTo";
const LAST_REPORT_TO_PROJECT_PREFIX: &str = "automationLastReportTo:";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum AutomationReportTo {
    User,
    Chief,
    ProjectCoordinator,
    Session {
        #[serde(rename = "projectId")]
        project_id: String,
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
}

impl AutomationReportTo {
    pub(super) fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({ "kind": "user" }))
    }

    pub(super) fn from_value(value: &Value) -> Option<Self> {
        serde_json::from_value(value.clone()).ok()
    }
}

/// Live target stored on an automation run session's `runtimeSettings.automationReportsTo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AutomationReportTarget {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) automation_id: String,
    pub(crate) automation_name: String,
    pub(crate) target_title: String,
}

/// Reads `runtimeSettings.automationReportsTo` from a session JSON record, if present and valid.
pub(crate) fn automation_reports_to_of(session: &Value) -> Option<AutomationReportTarget> {
    let obj = session
        .pointer(&format!("/runtimeSettings/{AUTOMATION_REPORTS_TO_KEY}"))
        .and_then(Value::as_object)?;
    let text = |key: &str| {
        obj.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    Some(AutomationReportTarget {
        project_id: text("projectId")?,
        session_id: text("sessionId")?,
        automation_id: text("automationId").unwrap_or_default(),
        automation_name: text("automationName").unwrap_or_else(|| "Automation".to_string()),
        target_title: text("targetTitle").unwrap_or_default(),
    })
}

/// Lists automations whose explicit `reportTo` targets the specific session `(project_id, session_id)`.
pub(crate) fn list_automations_reporting_to_session(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Vec<(String, String)>, DomainStateError> {
    let mut stmt = db
        .prepare("SELECT automationId, name, reportToJson FROM automations WHERE reportToJson IS NOT NULL ORDER BY name, automationId")
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let mut matches = Vec::new();
    for row in rows {
        let (id, name, raw) =
            row.map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        let Some(raw) = raw else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<AutomationReportTo>(&raw) else {
            continue;
        };
        if let AutomationReportTo::Session {
            project_id: target_pid,
            session_id: target_sid,
            ..
        } = parsed
        {
            if target_pid == project_id && target_sid == session_id {
                matches.push((id, name));
            }
        }
    }
    Ok(matches)
}

/// Repoints every automation whose explicit `reportTo` targets `from` (`kind: "session"`) onto
/// `to` inside the caller's existing SQLite transaction, returning the moved `(id, name)` pairs.
pub(crate) fn repoint_automations_reporting_to_session(
    db: &Connection,
    from: (&str, &str),
    to: (&str, &str),
    to_title: Option<&str>,
) -> Result<Vec<(String, String)>, DomainStateError> {
    if from == to {
        return Ok(Vec::new());
    }
    let mut stmt = db
        .prepare("SELECT automationId, name, reportToJson FROM automations WHERE reportToJson IS NOT NULL ORDER BY name, automationId")
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let rows: Vec<(String, String, Option<String>)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    drop(stmt);
    let now = now_iso();
    let mut moved = Vec::new();
    for (id, name, raw) in rows {
        let Some(raw) = raw else {
            continue;
        };
        let Ok(AutomationReportTo::Session {
            project_id,
            session_id,
            title,
        }) = serde_json::from_str::<AutomationReportTo>(&raw)
        else {
            continue;
        };
        if project_id != from.0 || session_id != from.1 {
            continue;
        }
        let updated = AutomationReportTo::Session {
            project_id: to.0.to_string(),
            session_id: to.1.to_string(),
            title: to_title
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .or(title),
        };
        let payload = serde_json::to_string(&updated)
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        db.execute(
            "UPDATE automations SET reportToJson = ?2, updatedAt = ?3 WHERE automationId = ?1",
            params![id, payload, now],
        )
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        moved.push((id, name));
    }
    Ok(moved)
}

/// Returns whether `(project_id, session_id)` exists, is not closed, and has no cleaned-up
/// worktree refusal (sleeping sessions count as live because queueing a prompt wakes them).
pub(crate) fn live_session_title(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> Option<String> {
    let session = repository.get_session(project_id, session_id).ok()??;
    let lifecycle = crate::presentation::effective_lifecycle_state(&session);
    if matches!(lifecycle.as_str(), "stopped" | "missing") {
        return None;
    }
    if crate::work_mode::cleaned_thread_wake_refusal(&session).is_some() {
        return None;
    }
    let title = session
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(session_id)
        .to_string();
    Some(title)
}

fn live_chief(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Option<(String, String, String)> {
    let record = crate::chief::read_record(db)?;
    let (pid, sid) = record.key();
    let title = live_session_title(repository, &pid, &sid)?;
    Some((pid, sid, title))
}

fn live_project_coordinator(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> Option<(String, String, String)> {
    let (pid, sid) = crate::coordinators::main_coordinator_of(db, repository, project_id)?;
    let title = live_session_title(repository, &pid, &sid)?;
    Some((pid, sid, title))
}

/// Parses an explicit `reportTo` field (structured JSON object OR CLI shorthand string such as
/// `"chief"`, `"project"`, `"user"`, `"self"`, `"S1u:P:G"`, `"P:G"`, or `"G6vgz"`).
pub(super) fn parse_explicit_report_to(
    raw: Option<&Value>,
    default_project_id: &str,
    caller: &Principal,
) -> Result<Option<AutomationReportTo>, DomainStateError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    if let Some(text) = raw.as_str() {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        return match trimmed.to_ascii_lowercase().as_str() {
            "user" | "me" | "direct" | "sidebar" => Ok(Some(AutomationReportTo::User)),
            "chief" | "ghostex-ai" | "ghostex_ai" | "ghostexai" | "ai" | "wide" => {
                Ok(Some(AutomationReportTo::Chief))
            }
            "project"
            | "projectcoordinator"
            | "project-coordinator"
            | "project_coordinator"
            | "coordinator"
            | "main" => Ok(Some(AutomationReportTo::ProjectCoordinator)),
            "self" => match caller {
                Principal::Session {
                    project_id,
                    session_id,
                    ..
                } => Ok(Some(AutomationReportTo::Session {
                    project_id: project_id.clone(),
                    session_id: session_id.clone(),
                    title: None,
                })),
                _ => Err(DomainStateError::bad_request(
                    "reportTo \"self\" can only be used from inside an agent session.",
                )),
            },
            _ => {
                if let (Some(pid), Some(sid)) =
                    crate::agent_hooks::probing::parse_global_session_ref(trimmed)
                {
                    return Ok(Some(AutomationReportTo::Session {
                        project_id: pid,
                        session_id: sid,
                        title: None,
                    }));
                }
                if let Some((pid, sid)) = trimmed.split_once(':') {
                    let (pid, sid) = (pid.trim(), sid.trim());
                    if !pid.is_empty() && !sid.is_empty() && !sid.contains(':') {
                        return Ok(Some(AutomationReportTo::Session {
                            project_id: pid.to_string(),
                            session_id: sid.to_string(),
                            title: None,
                        }));
                    }
                }
                Ok(Some(AutomationReportTo::Session {
                    project_id: default_project_id.to_string(),
                    session_id: trimmed.to_string(),
                    title: None,
                }))
            }
        };
    }
    let Some(obj) = raw.as_object() else {
        return Err(DomainStateError::bad_request(
            "reportTo must be an object ({kind}) or string (chief, project, user, self, or a session ref).",
        ));
    };
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    match kind {
        "user" => Ok(Some(AutomationReportTo::User)),
        "chief" => Ok(Some(AutomationReportTo::Chief)),
        "projectCoordinator" | "project" => Ok(Some(AutomationReportTo::ProjectCoordinator)),
        "session" => {
            let session_id = obj
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| {
                    DomainStateError::bad_request(
                        "reportTo with kind \"session\" requires a non-empty sessionId.",
                    )
                })?
                .to_string();
            let project_id = obj
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .unwrap_or(default_project_id)
                .to_string();
            let title = obj
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string);
            Ok(Some(AutomationReportTo::Session {
                project_id,
                session_id,
                title,
            }))
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown reportTo kind \"{other}\". Use user, chief, projectCoordinator, or session."
        ))),
    }
}

fn read_meta_report_to(db: &Connection, key: &str) -> Option<AutomationReportTo> {
    let raw: String = db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .ok()
        .flatten()?;
    serde_json::from_str(&raw).ok()
}

fn write_meta_report_to(db: &Connection, key: &str, value: Option<&AutomationReportTo>) {
    let _ = match value {
        Some(target) => {
            if let Ok(encoded) = serde_json::to_string(target) {
                db.execute(
                    "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
                    params![key, encoded, now_iso()],
                )
            } else {
                return;
            }
        }
        None => db.execute("DELETE FROM metadata WHERE key = ?1", [key]),
    };
}

fn project_memory_key(project_id: &str) -> String {
    format!("{LAST_REPORT_TO_PROJECT_PREFIX}{project_id}")
}

/// Saves the user's explicit UI pick (`Q1069 = remember-kind-global-specific-local`):
/// - `chief`, `projectCoordinator`, `user`: stored globally, clearing this project's specific-chat override.
/// - `session`: stored for `project_id` only so other projects do not inherit another repo's chat.
fn remember_ui_report_to(db: &Connection, project_id: &str, target: &AutomationReportTo) {
    let proj_key = project_memory_key(project_id);
    match target {
        AutomationReportTo::User
        | AutomationReportTo::Chief
        | AutomationReportTo::ProjectCoordinator => {
            write_meta_report_to(db, LAST_REPORT_TO_GLOBAL_KEY, Some(target));
            write_meta_report_to(db, &proj_key, None);
        }
        AutomationReportTo::Session { .. } => {
            write_meta_report_to(db, &proj_key, Some(target));
        }
    }
}

/// Returns `(default_target, source)` for a new automation created in the UI for `project_id`,
/// where `source` is `"remembered"`, `"projectCoordinator"`, or `"user"`.
pub(super) fn default_ui_report_to(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> (AutomationReportTo, &'static str) {
    if let Some(AutomationReportTo::Session {
        project_id: spid,
        session_id: ssid,
        ..
    }) = read_meta_report_to(db, &project_memory_key(project_id))
    {
        if let Some(title) = live_session_title(repository, &spid, &ssid) {
            return (
                AutomationReportTo::Session {
                    project_id: spid,
                    session_id: ssid,
                    title: Some(title),
                },
                "remembered",
            );
        }
    }
    if let Some(global) = read_meta_report_to(db, LAST_REPORT_TO_GLOBAL_KEY) {
        match global {
            AutomationReportTo::Chief => {
                if live_chief(db, repository).is_some() {
                    return (AutomationReportTo::Chief, "remembered");
                }
            }
            AutomationReportTo::ProjectCoordinator => {
                if live_project_coordinator(db, repository, project_id).is_some() {
                    return (AutomationReportTo::ProjectCoordinator, "remembered");
                }
                return (AutomationReportTo::User, "user");
            }
            AutomationReportTo::User => {
                return (AutomationReportTo::User, "remembered");
            }
            AutomationReportTo::Session { .. } => {}
        }
    }
    if live_project_coordinator(db, repository, project_id).is_some() {
        (AutomationReportTo::ProjectCoordinator, "projectCoordinator")
    } else {
        (AutomationReportTo::User, "user")
    }
}

/// Computes `reportTo` when saving an automation:
/// 1. Explicit `reportTo` wins (and updates UI last-picked memory for non-session callers).
/// 2. Omitted on an update to an existing automation preserves its stored `reportTo` (safe for
///    older v11.2.1+ phones).
/// 3. Omitted on a new automation:
///    - Agent (`Principal::Session`): temporary worker thread defaults to parent coordinator
///      (`Q1068`), Ghostex AI defaults to `chief`, coordinator/standalone chat defaults to itself.
///    - UI / Owner / Device / LocalAgent: uses `default_ui_report_to`.
pub(super) fn resolve_report_to_on_save(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    is_existing: bool,
    existing: Option<&Value>,
    explicit: Option<AutomationReportTo>,
    caller: &Principal,
) -> Option<Value> {
    if let Some(mut target) = explicit {
        if let AutomationReportTo::Session {
            project_id: ref spid,
            session_id: ref ssid,
            ref mut title,
        } = target
        {
            if title.is_none() {
                *title = live_session_title(repository, spid, ssid);
            }
        }
        if !matches!(caller, Principal::Session { .. }) {
            remember_ui_report_to(db, project_id, &target);
        }
        return Some(target.to_value());
    }
    if is_existing {
        return existing.cloned();
    }
    let chosen = match caller {
        Principal::Session {
            project_id: cpid,
            session_id: csid,
            ..
        } => {
            if let Ok(Some(thread)) = crate::coordinators::read_thread(db, cpid, csid) {
                let (coord_pid, coord_sid) = thread.coordinator_key();
                if crate::chief::read_record(db)
                    .is_some_and(|r| r.key() == (coord_pid.clone(), coord_sid.clone()))
                {
                    AutomationReportTo::Chief
                } else if live_project_coordinator(db, repository, project_id)
                    .is_some_and(|(mpid, msid, _)| mpid == coord_pid && msid == coord_sid)
                {
                    AutomationReportTo::ProjectCoordinator
                } else {
                    let title = live_session_title(repository, &coord_pid, &coord_sid);
                    AutomationReportTo::Session {
                        project_id: coord_pid,
                        session_id: coord_sid,
                        title,
                    }
                }
            } else if crate::chief::read_record(db)
                .is_some_and(|r| r.key() == (cpid.clone(), csid.clone()))
            {
                AutomationReportTo::Chief
            } else {
                let title = live_session_title(repository, cpid, csid);
                AutomationReportTo::Session {
                    project_id: cpid.clone(),
                    session_id: csid.clone(),
                    title,
                }
            }
        }
        _ => default_ui_report_to(db, repository, project_id).0,
    };
    Some(chosen.to_value())
}

/// Additive metadata embedded in `/api/readAutomationState` so Desktop, Web, and Phone render the
/// exact same Report-to picker and "Remembered from last time" hint.
pub(super) fn report_to_state_fields(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> (Value, &'static str, Value) {
    let (default_target, source) = default_ui_report_to(db, repository, project_id);
    let chief = live_chief(db, repository)
        .map(|(pid, sid, title)| json!({ "projectId": pid, "sessionId": sid, "title": title }));
    let project_coord = live_project_coordinator(db, repository, project_id)
        .map(|(pid, sid, title)| json!({ "projectId": pid, "sessionId": sid, "title": title }));
    let options = json!({
        "chief": chief,
        "projectCoordinator": project_coord,
    });
    (default_target.to_value(), source, options)
}

pub(super) enum ResolvedDeliveryTarget {
    User {
        fallback_note: Option<String>,
    },
    Session {
        project_id: String,
        session_id: String,
        title: String,
        fallback_note: Option<String>,
    },
}

/// Resolves an automation's `reportTo` to a concrete live target using the cascade fallback chain
/// (`session -> projectCoordinator -> chief -> user`, `Q1070 = cascade-fallback`).
pub(super) fn resolve_delivery_target(
    db: &Connection,
    repository: &DomainRepository<'_>,
    automation_project_id: &str,
    report_to: Option<&Value>,
) -> ResolvedDeliveryTarget {
    let parsed = report_to
        .and_then(AutomationReportTo::from_value)
        .unwrap_or(AutomationReportTo::User);
    match parsed {
        AutomationReportTo::User => ResolvedDeliveryTarget::User {
            fallback_note: None,
        },
        AutomationReportTo::Chief => {
            if let Some((pid, sid, title)) = live_chief(db, repository) {
                ResolvedDeliveryTarget::Session {
                    project_id: pid,
                    session_id: sid,
                    title,
                    fallback_note: None,
                }
            } else {
                ResolvedDeliveryTarget::User {
                    fallback_note: Some(
                        "Note: Ghostex AI chat was closed or not set up; shown here instead."
                            .to_string(),
                    ),
                }
            }
        }
        AutomationReportTo::ProjectCoordinator => {
            if let Some((pid, sid, title)) =
                live_project_coordinator(db, repository, automation_project_id)
            {
                ResolvedDeliveryTarget::Session {
                    project_id: pid,
                    session_id: sid,
                    title,
                    fallback_note: None,
                }
            } else if let Some((pid, sid, title)) = live_chief(db, repository) {
                ResolvedDeliveryTarget::Session {
                    project_id: pid,
                    session_id: sid,
                    title,
                    fallback_note: Some(
                        "Note: this project's coordinator was closed; delivered to Ghostex AI instead."
                            .to_string(),
                    ),
                }
            } else {
                ResolvedDeliveryTarget::User {
                    fallback_note: Some(
                        "Note: this project's coordinator was closed; shown here instead."
                            .to_string(),
                    ),
                }
            }
        }
        AutomationReportTo::Session {
            project_id,
            session_id,
            title,
        } => {
            if let Some(live_title) = live_session_title(repository, &project_id, &session_id) {
                return ResolvedDeliveryTarget::Session {
                    project_id,
                    session_id,
                    title: live_title,
                    fallback_note: None,
                };
            }
            let label = title.unwrap_or_else(|| session_id.clone());
            if let Some((pid, sid, c_title)) =
                live_project_coordinator(db, repository, automation_project_id)
            {
                if pid != project_id || sid != session_id {
                    return ResolvedDeliveryTarget::Session {
                        project_id: pid,
                        session_id: sid,
                        title: c_title,
                        fallback_note: Some(format!(
                            "Note: original Report-to chat \"{label}\" was closed; delivered to project coordinator instead."
                        )),
                    };
                }
            }
            if let Some((pid, sid, c_title)) = live_chief(db, repository) {
                if pid != project_id || sid != session_id {
                    return ResolvedDeliveryTarget::Session {
                        project_id: pid,
                        session_id: sid,
                        title: c_title,
                        fallback_note: Some(format!(
                            "Note: original Report-to chat \"{label}\" was closed; delivered to Ghostex AI instead."
                        )),
                    };
                }
            }
            ResolvedDeliveryTarget::User {
                fallback_note: Some(format!(
                    "Note: original Report-to chat \"{label}\" was closed; shown here instead."
                )),
            }
        }
    }
}

/// Builds the `runtimeSettings.automationReportsTo` JSON object for a newly launched automation
/// run session when the automation reports to a live agent chat (`None` for `user` or GBot routines).
pub(super) fn launch_report_to_metadata(
    db: &Connection,
    repository: &DomainRepository<'_>,
    automation: &AutomationDefinitionRecord,
) -> Option<(Value, String)> {
    if automation.owner_bot_id.is_some() {
        return None;
    }
    match resolve_delivery_target(
        db,
        repository,
        &automation.project_id,
        automation.report_to.as_ref(),
    ) {
        ResolvedDeliveryTarget::Session {
            project_id,
            session_id,
            title,
            ..
        } => Some((
            json!({
                "projectId": project_id,
                "sessionId": session_id,
                "automationId": automation.id,
                "automationName": automation.name,
                "targetTitle": title,
            }),
            title,
        )),
        ResolvedDeliveryTarget::User { .. } => None,
    }
}

/// Delivers a settled non-GBot automation run's summary to its configured `reportTo` target
/// (`Q1070`, `Q1071`):
/// - `no_findings` stays completely silent.
/// - `findings`, `needs_attention`, and `failed` queue a short message onto the resolved target
///   chat and mark the run read so no duplicate Automation Inbox alert lingers.
/// - If every agent target in the cascade was closed, prepends the fallback notice onto the run
///   record and leaves it unread for the user in the sidebar.
pub(super) fn deliver_automation_report(
    app: &AppState,
    db: &Connection,
    automation: &AutomationDefinitionRecord,
    run: &AutomationRunRecord,
) {
    if automation.owner_bot_id.is_some() {
        return;
    }
    if automation.report_to.is_none()
        || automation
            .report_to
            .as_ref()
            .and_then(AutomationReportTo::from_value)
            == Some(AutomationReportTo::User)
    {
        return;
    }
    let what = match run.status.as_str() {
        "findings" => "found something",
        "needs_attention" => "needs attention",
        "failed" => "failed",
        _ => return,
    };
    let repository = DomainRepository::new(db, app.metadata.server_id.as_str());
    match resolve_delivery_target(
        db,
        &repository,
        &automation.project_id,
        automation.report_to.as_ref(),
    ) {
        ResolvedDeliveryTarget::User { fallback_note } => {
            if let Some(note) = fallback_note {
                prepend_fallback_note(db, run, &note);
            }
        }
        ResolvedDeliveryTarget::Session {
            project_id: target_pid,
            session_id: target_sid,
            fallback_note,
            ..
        } => {
            // Avoid echoing back into the exact same session when a thread automation runs directly
            // inside its own Report-to chat.
            let run_session_project = run.session_id.as_deref().and_then(|sid| {
                db.query_row(
                    "SELECT projectId FROM sessions WHERE sessionId = ?1",
                    [sid],
                    |row| row.get::<_, String>(0),
                )
                .ok()
            });
            if run.session_id.as_deref() == Some(target_sid.as_str())
                && run_session_project.as_deref() == Some(target_pid.as_str())
            {
                let _ = patch_run_read(db, &run.project_id, &run.id);
                return;
            }
            let summary_raw = run
                .findings_summary
                .as_deref()
                .or(run.error_message.as_deref())
                .unwrap_or_default()
                .trim();
            let summary: String = summary_raw.chars().take(4_000).collect();
            let mut message = format!("Ghostex automation: \"{}\" {what}.", automation.name);
            if let Some(note) = fallback_note {
                message.push('\n');
                message.push_str(&note);
            }
            if !summary.is_empty() {
                message.push_str("\n\n");
                message.push_str(&summary);
            }
            if let (Some(rpid), Some(rsid)) = (run_session_project, run.session_id.as_deref()) {
                let run_ref =
                    crate::ids::create_global_session_ref(&app.metadata.server_id, &rpid, rsid);
                message.push_str(&format!(
                    "\n\nIts chat: {run_ref} (`ghostex read-session-chat {run_ref}`)."
                ));
            }
            message.push_str(&format!(
                "\nAutomation {}: tell the user only what needs them (if a user decision is needed and not already pinged, open a real ping with `ghostex needs-you add`).",
                automation.id
            ));
            if crate::server::queue_session_chat_prompt(
                app,
                &target_pid,
                &target_sid,
                &message,
                false,
            )
            .is_ok()
            {
                let _ = patch_run_read(db, &run.project_id, &run.id);
            }
        }
    }
}

fn prepend_fallback_note(db: &Connection, run: &AutomationRunRecord, note: &str) {
    let existing = run
        .findings_summary
        .as_deref()
        .or(run.error_message.as_deref())
        .unwrap_or_default()
        .trim();
    if existing.starts_with(note) {
        return;
    }
    let updated = if existing.is_empty() {
        note.to_string()
    } else {
        format!("{note}\n\n{existing}")
    };
    let column = if run.findings_summary.is_some() {
        "findingsSummary"
    } else {
        "errorMessage"
    };
    let _ = db.execute(
        &format!(
            "UPDATE automation_runs SET {column} = ?3, isUnread = 1, updatedAt = ?4 \
             WHERE projectId = ?1 AND runId = ?2"
        ),
        params![run.project_id, run.id, updated, now_iso()],
    );
}
