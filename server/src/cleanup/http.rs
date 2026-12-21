//! HTTP handlers for `/api/cleanup` and `/api/cleanupGrants` (GitHub #1604).

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::archive::{apply_chat_archive_sweep, preview_chat_archive_sweep};
use super::disk_preview::preview_disk_cleanup;
use super::grants::{create_grant, list_grants, read_policy, revoke_grant, write_policy};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::{Principal, SessionRole};
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::storage::open_gxserver_database;

pub(crate) const CLEANUP_ENDPOINT: &str = "/api/cleanup";
pub(crate) const CLEANUP_GRANTS_ENDPOINT: &str = "/api/cleanupGrants";

pub(crate) async fn handle_cleanup_grants_http(
    state: &Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    if !caller.is_users_own_caller() {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "forbidden",
                message: "Only the owner can manage archive grants.".into(),
            },
        );
    }
    let params = match read_domain_rpc_params(body) {
        Ok(p) => p,
        Err(err) => return domain_error_response(endpoint_path, request_id, err),
    };
    let op = params
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("list")
        .trim()
        .to_string();
    let run_state = state.clone();
    let caller_owned = caller.clone();
    let res = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&run_state.paths)
            .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
        match op.as_str() {
            "list" => {
                let active_only = params
                    .get("activeOnly")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let grants: Vec<Value> = list_grants(&db, active_only)?
                    .into_iter()
                    .map(|g| g.to_json())
                    .collect();
                Ok(json!({ "grants": grants }))
            }
            "grant" => {
                let grant = create_grant(&db, &caller_owned, &params)?;
                Ok(json!({ "grant": grant.to_json() }))
            }
            "revoke" => {
                let gid = params
                    .get("grantId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| DomainStateError::bad_request("Pass grantId to revoke."))?;
                let revoked = revoke_grant(&db, &caller_owned, gid)?;
                Ok(json!({ "grantId": gid, "revoked": revoked }))
            }
            other => Err(DomainStateError::bad_request(format!(
                "Unknown cleanupGrants op `{other}`. Use list, grant, or revoke."
            ))),
        }
    })
    .await;

    match res {
        Ok(Ok(val)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, val),
        ),
        Ok(Err(err)) => domain_error_response(endpoint_path, request_id, err),
        Err(err) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("Cleanup grants task failed: {err}"),
            },
        ),
    }
}

pub(crate) async fn handle_cleanup_http(
    state: &Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(p) => p,
        Err(err) => return domain_error_response(endpoint_path, request_id, err),
    };
    let mut params = params;
    let op = params
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("preview")
        .trim()
        .to_string();

    if !caller.is_users_own_caller()
        && !matches!(
            caller,
            Principal::Session {
                role: SessionRole::Head,
                ..
            }
        )
        && !(op == "preview"
            && matches!(
                caller,
                Principal::Peer { .. }
                    | Principal::Session {
                        role: SessionRole::Coordinator,
                        ..
                    }
            ))
    {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "forbidden",
                message: "Archive management requires the owner or Chief.".into(),
            },
        );
    }
    if let Principal::Session {
        role: SessionRole::Coordinator,
        project_id,
        ..
    } = caller
    {
        if params
            .get("projectId")
            .is_some_and(|v| v.as_str() != Some(project_id.as_str()))
            || params
                .get("kind")
                .is_some_and(|v| v.as_str() != Some("chats"))
        {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "forbidden",
                    message: "A coordinator can preview chats only in its own project.".into(),
                },
            );
        }
        params.insert("kind".into(), json!("chats"));
        params.insert("projectId".into(), json!(project_id));
    }
    if op == "archiveChats" {
        return match apply_chat_archive_sweep(state, caller, &params).await {
            Ok(val) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, val),
            ),
            Err(err) => domain_error_response(endpoint_path, request_id, err),
        };
    }

    if op == "restoreChat" {
        let allowed = caller.is_users_own_caller();
        if !allowed {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "forbidden",
                    message: "Only the owner can restore archived chats via /api/cleanup."
                        .to_string(),
                },
            );
        }
        return crate::server::handle_restore_previous_session_http(
            state,
            caller,
            endpoint_path,
            request_id,
            body.clone(),
        )
        .await;
    }

    let run_state = state.clone();
    let caller_owned = caller.clone();
    let res = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&run_state.paths)
            .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
        let repository = DomainRepository::new(&db, run_state.metadata.server_id.as_str());
        match op.as_str() {
            "preview" => {
                let preview_allowed = match &caller_owned {
                    Principal::Owner { .. } | Principal::Device { .. } => true,
                    Principal::LocalAgent => caller_owned.is_users_own_caller(),
                    Principal::Session {
                        role: SessionRole::Head | SessionRole::Coordinator,
                        ..
                    } => true,
                    Principal::Peer { server_id, .. } => {
                        crate::connected_computers::owner_issued(server_id)
                    }
                    _ => false,
                };
                if !preview_allowed {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only the owner, Chief, a coordinator, or an owner-connected computer may run cleanup preview.".to_string(),
                    });
                }
                let kind = params
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("all")
                    .trim()
                    .to_ascii_lowercase();
                let chats = if kind == "all" || kind == "chats" {
                    Some(preview_chat_archive_sweep(
                        &run_state,
                        &db,
                        &repository,
                        &caller_owned,
                        &params,
                    )?)
                } else {
                    None
                };
                let disk = if kind == "all" || kind == "disk" {
                    Some(preview_disk_cleanup(&run_state, &db, &repository, &params)?)
                } else {
                    None
                };
                Ok(json!({
                    "dryRun": true,
                    "kind": kind,
                    "chats": chats,
                    "disk": disk,
                }))
            }
            "policy" => {
                let has_updates = params.contains_key("archivedChatRetentionDays")
                    || params.contains_key("backupRetentionDays")
                    || params.contains_key("scratchRetentionDays")
                    || params.contains_key("cacheRetentionDays")
                    || params.contains_key("autoCleanupCategories");
                let policy = if has_updates {
                    write_policy(&db, &caller_owned, &params)?
                } else {
                    read_policy(&db)
                };
                Ok(json!({ "policy": policy }))
            }
            other => Err(DomainStateError::bad_request(format!(
                "Unknown cleanup op `{other}`. Use preview, archiveChats, restoreChat, or policy."
            ))),
        }
    })
    .await;

    match res {
        Ok(Ok(val)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, val),
        ),
        Ok(Err(err)) => domain_error_response(endpoint_path, request_id, err),
        Err(err) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("Cleanup task failed: {err}"),
            },
        ),
    }
}
