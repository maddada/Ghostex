//! Safe finished-chat archive sweep with owner-granted Chief scopes and reversible restore
//! (GitHub #1604).
//!
//! Keeps `sessions.lifecycleState = 'stopped'` so v11.2.1+ phones stay 100% compatible, while
//! stamping additive `runtimeSettings.archivedMeta` so every archived chat (including GBot
//! routine chats) remains searchable in Previous Sessions and restorable via
//! `/api/restorePreviousSession`.

use std::sync::Arc;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::grants::{find_matching_archive_grant, read_policy, ScopeGrantRecord};
use super::guards::inspect_session_protection;
use crate::coordinators::now_iso;
use crate::domain::{DomainRepository, DomainStateError};
use crate::ids::create_global_session_ref;
use crate::presentation::effective_lifecycle_state;
use crate::security::{Principal, SessionRole};
use crate::server::{
    dispatch_zmx_lifecycle_http_blocking, schedule_presentation_session_delta, AppState,
};
use crate::storage::open_gxserver_database;

/// Additive runtimeSettings key marking an archived session so `is_previous_session_history_candidate`
/// always keeps it searchable and restorable without breaking older clients.
pub const ARCHIVED_META_KEY: &str = "archivedMeta";

fn retention_until_iso(days: u32) -> String {
    (chrono::Utc::now() + chrono::Duration::days(days as i64))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn authorize_chat_archive(
    db: &Connection,
    caller: &Principal,
    category: &str,
    project_id: &str,
    bot_id: Option<&str>,
    opened_by: Option<&str>,
) -> (bool, Option<ScopeGrantRecord>, Option<String>) {
    if caller.is_users_own_caller() {
        return (true, None, None);
    }
    if matches!(
        caller,
        Principal::Session {
            role: SessionRole::Head,
            ..
        }
    ) {
        // Chief may always close GBot chats Chief itself opened.
        if opened_by == Some("chief") {
            return (true, None, None);
        }
        // Chief may NEVER archive user-opened GBot chats or GBot API chats under a sweep grant.
        if opened_by == Some("user")
            || opened_by.is_some_and(|o| o.starts_with("api:"))
            || category == "user_chat"
        {
            return (
                false,
                None,
                Some("Ghostex AI cannot archive user-opened chats or GBot API chats.".to_string()),
            );
        }
        let mut targets = vec![format!("project:{project_id}")];
        if let Some(bid) = bot_id {
            targets.push(format!("bot:{bid}"));
        }
        if let Some(grant) = find_matching_archive_grant(db, "chief", category, &targets) {
            return (true, Some(grant), None);
        }
        return (
            false,
            None,
            Some(format!(
                "No active owner archive grant for Ghostex AI on scope `{category}`. Ask the owner to run `ghostex cleanup grant --to chief --scope {category}`."
            )),
        );
    }
    (
        false,
        None,
        Some(
            "Only the owner or Ghostex AI with an owner-granted scope can archive chats."
                .to_string(),
        ),
    )
}

/// Previews which chats are eligible, held, or protected for an archive sweep (100% read-only).
pub(crate) fn preview_chat_archive_sweep(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    for name in ["bot", "botId", "scope", "projectId"] {
        if params
            .get(name)
            .is_some_and(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
        {
            return Err(DomainStateError::bad_request(format!(
                "Specify a nonempty {name} filter."
            )));
        }
    }
    if params.contains_key("botId") && params.contains_key("bot") {
        return Err(DomainStateError::bad_request(
            "Specify only one bot filter.",
        ));
    }
    let scope_filter = params
        .get("scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all")
        .map(str::to_ascii_lowercase);
    if scope_filter
        .as_deref()
        .is_some_and(|s| !super::grants::ALLOWED_SCOPE_KINDS.contains(&s))
    {
        return Err(DomainStateError::bad_request("Unknown chat archive scope."));
    }
    let project_filter = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let bot_filter = params
        .get("botId")
        .or_else(|| params.get("bot"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            crate::gbots::find_bot(db, raw)
                .ok()
                .flatten()
                .map(|b| b.bot_id)
                .unwrap_or_else(|| raw.to_string())
        });
    if params.get("chats").is_some_and(|a| {
        a.as_array().is_none_or(|a| {
            a.is_empty()
                || a.iter()
                    .any(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
        })
    }) {
        return Err(DomainStateError::bad_request(
            "Specify at least one chat or omit the list.",
        ));
    }
    let explicit_refs: Vec<String> = params
        .get("chats")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let policy = read_policy(db);
    let retention_until = retention_until_iso(policy.archived_chat_retention_days);
    let now = now_iso();
    let server_id = state.metadata.server_id.as_str();

    let sessions = repository.list_sessions_excluding_stopped(project_filter.as_deref())?;
    let mut eligible_items = Vec::new();
    let mut held_items = Vec::new();
    let mut protected_items = Vec::new();

    for session in &sessions {
        let pid = session
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let sid = session
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if pid.is_empty() || sid.is_empty() {
            continue;
        }
        let global_ref = create_global_session_ref(server_id, pid, sid);
        if !explicit_refs.is_empty()
            && !explicit_refs
                .iter()
                .any(|r| r == sid || r == &global_ref || r == &format!("{pid}:{sid}"))
        {
            continue;
        }
        let report = inspect_session_protection(state, db, repository, session, &now);
        if let Some(ref bot) = bot_filter {
            if report.bot_id.as_deref() != Some(bot.as_str()) {
                continue;
            }
        }
        if report.category == "user_chat" && explicit_refs.is_empty() {
            continue;
        }
        if let Some(ref scope) = scope_filter {
            if &report.category != scope {
                continue;
            }
        } else if explicit_refs.is_empty() && report.category == "user_chat" {
            // Default sweep focuses on team chats, GBot routine chats, and retired backups, never
            // sweeping arbitrary personal user chats unless explicitly named.
            continue;
        }

        let (authorized, matched_grant, auth_error) = authorize_chat_archive(
            db,
            caller,
            &report.category,
            pid,
            report.bot_id.as_deref(),
            report.opened_by.as_deref(),
        );
        let mut status = report.status.clone();
        let mut reasons = report.reasons.clone();
        if status == "eligible" && !authorized {
            status = "held".to_string();
            reasons = vec!["missingOwnerArchiveGrant".to_string()];
            if let Some(err) = auth_error {
                reasons.push(err);
            }
        }
        let title = session.get("title").and_then(Value::as_str).unwrap_or(sid);
        let row = json!({
            "projectId": pid,
            "sessionId": sid,
            "globalRef": global_ref,
            "title": title,
            "lifecycleState": effective_lifecycle_state(session),
            "category": report.category,
            "botId": report.bot_id,
            "openedBy": report.opened_by,
            "status": status,
            "reasons": reasons,
            "dependencies": report.dependencies,
            "authorized": authorized,
            "grantId": matched_grant.map(|g| g.grant_id),
            "recoverable": true,
            "retentionUntil": retention_until,
        });
        match status.as_str() {
            "eligible" => eligible_items.push(row),
            "held" => held_items.push(row),
            _ => protected_items.push(row),
        }
    }

    Ok(json!({
        "dryRun": true,
        "counts": {
            "eligible": eligible_items.len(),
            "held": held_items.len(),
            "protected": protected_items.len(),
        },
        "eligible": eligible_items,
        "held": held_items,
        "protected": protected_items,
        "retentionDays": policy.archived_chat_retention_days,
        "retentionUntil": retention_until,
    }))
}

/// Executes (when `apply == true`) or previews (default) archiving eligible chats, rechecking
/// live-dependency guards fresh on every single chat before closing and stamping `archivedMeta`.
pub(crate) async fn apply_chat_archive_sweep(
    state: &Arc<AppState>,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    if params.get("dryRun").is_some_and(|v| !v.is_boolean()) {
        return Err(DomainStateError::bad_request(
            "dryRun must be true or false.",
        ));
    }
    let apply = params.get("apply").and_then(Value::as_bool) == Some(true)
        && params.get("dryRun").and_then(Value::as_bool) != Some(true);

    let run_state = state.clone();
    let caller_owned = caller.clone();
    let params_owned = params.clone();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&run_state.paths)
            .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
        let repository = DomainRepository::new(&db, run_state.metadata.server_id.as_str());
        let preview =
            preview_chat_archive_sweep(&run_state, &db, &repository, &caller_owned, &params_owned)?;
        if !apply {
            return Ok(preview);
        }

        let policy = read_policy(&db);
        let retention_until = retention_until_iso(policy.archived_chat_retention_days);
        let now = now_iso();
        let archived_by = match &caller_owned {
            Principal::Session {
                project_id,
                session_id,
                role: SessionRole::Head,
            } => format!("chief:{project_id}:{session_id}"),
            Principal::Owner { device_id } => format!("owner:{device_id}"),
            Principal::Device { device_id } => format!("device:{device_id}"),
            Principal::LocalAgent => "owner:terminal".to_string(),
            other => other.kind().to_string(),
        };

        let candidates = preview
            .get("eligible")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut archived = Vec::new();
        let mut kept = Vec::new();
        let mut failed = Vec::new();

        for item in candidates {
            let pid = item
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let sid = item
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let category = item
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("finished_team_chats")
                .to_string();
            let grant_id = item
                .get("grantId")
                .and_then(Value::as_str)
                .map(str::to_string);

            // Fresh recheck immediately before archiving!
            let Some(fresh_session) = repository.get_session(&pid, &sid)? else {
                continue;
            };
            let fresh_guard =
                inspect_session_protection(&run_state, &db, &repository, &fresh_session, &now);
            let (authorized, fresh_grant, auth_err) = authorize_chat_archive(
                &db,
                &caller_owned,
                &fresh_guard.category,
                &pid,
                fresh_guard.bot_id.as_deref(),
                fresh_guard.opened_by.as_deref(),
            );
            if !fresh_guard.eligible
                || !authorized
                || category != fresh_guard.category
                || fresh_grant.as_ref().map(|g| &g.grant_id) != grant_id.as_ref()
            {
                let mut row = item;
                row["status"] = json!(if !authorized {
                    "held"
                } else {
                    &fresh_guard.status
                });
                row["reasons"] = json!(if !authorized {
                    vec![auth_err.unwrap_or_else(|| "missingOwnerArchiveGrant".to_string())]
                } else {
                    fresh_guard.reasons
                });
                kept.push(row);
                continue;
            }

            // Close via existing zmx lifecycle path (`lifecycleState = 'stopped'`) so v11.2.1+
            // phones and Previous Sessions treat it identically and can restore it cleanly.
            let mut kill_params = Map::new();
            kill_params.insert("projectId".to_string(), json!(pid));
            kill_params.insert("sessionId".to_string(), json!(sid));
            kill_params.insert("closeSource".to_string(), json!("cleanup.archive"));
            let outcome = dispatch_zmx_lifecycle_http_blocking(
                &run_state,
                "/api/killSession".to_string(),
                uuid::Uuid::new_v4().to_string(),
                kill_params,
            );
            if outcome.response.status().is_success() {
                // A denied lifecycle close must never label a live chat as archived.
                // Use the post-close settings so a concurrent edit is not overwritten.
                let Some(fresh_session) = repository.get_session(&pid, &sid)? else {
                    return Err(DomainStateError::not_found(
                        "Could not verify the closed chat.",
                    ));
                };
                if effective_lifecycle_state(&fresh_session) != "stopped" {
                    let mut row = item;
                    row["status"] = json!("failed");
                    row["reasons"] = json!(["closeNotConfirmed"]);
                    failed.push(row);
                    continue;
                }
                let mut runtime = fresh_session
                    .get("runtimeSettings")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                runtime.insert(
                    ARCHIVED_META_KEY.to_string(),
                    json!({
                        "archivedAt": now,
                        "archivedBy": archived_by,
                        "category": category,
                        "grantId": fresh_grant.map(|g| g.grant_id).or(grant_id),
                        "retentionUntil": retention_until,
                        "restorable": true,
                    }),
                );
                let mut upd = Map::new();
                upd.insert("projectId".into(), json!(pid));
                upd.insert("sessionId".into(), json!(sid));
                upd.insert("runtimeSettings".into(), Value::Object(runtime));
                repository.update_session(&upd)?;

                let _ =
                    schedule_presentation_session_delta(&run_state, &db, &repository, &pid, &sid);
                let mut done = item;
                done["status"] = json!("archived");
                done["archivedAt"] = json!(now);
                done["restoreCommand"] = json!(format!("ghostex cleanup restore {pid}:{sid}"));
                archived.push(done);
            } else {
                let mut err_row = item;
                err_row["status"] = json!("failed");
                err_row["reasons"] = json!(["closeLifecycleFailed"]);
                failed.push(err_row);
            }
        }

        let mut all_kept = preview
            .get("held")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        all_kept.extend(
            preview
                .get("protected")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        all_kept.extend(kept);

        Ok(json!({
            "dryRun": false,
            "counts": {
                "archived": archived.len(),
                "kept": all_kept.len(),
                "failed": failed.len(),
            },
            "archived": archived,
            "kept": all_kept,
            "failed": failed,
            "retentionUntil": retention_until,
        }))
    })
    .await
    .map_err(|err| DomainStateError {
        code: "internalError",
        message: format!("Chat archive sweep failed: {err}"),
    })?
}
