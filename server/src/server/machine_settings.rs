//! `/api/machineSettings`: a few of this computer's own settings, read and changed by the user's
//! Settings window on another computer (Settings > Permissions with this computer picked,
//! apps/desktop/src/app/window/settings_modal/tabs/permissions.rs). Only the keys in
//! [`MACHINE_SETTINGS_KEYS`] cross, and a change passes the same check every API write passes
//! (settings_agent_writable.rs): the permission level may be lowered from here, never raised, and
//! the switches that only turn on with Touch ID on this computer (folder trust, Never stop for
//! approvals, Skip permissions) stay refused.
//!
//! CDXC:Permissions 2026-12-19 DECISION:
//! User (issue #1814, Q1932 "picker=all", and W664 "Permissions must never be raised remotely without the same presence check"): Settings > Permissions gets the computer picker. Another computer's level may be lowered from here, and raising it stays on that computer or its paired phone, where Touch ID, Windows Hello or Face ID is asked first, so it is never weaker than before.
//! SEE-ALSO: apps/desktop/src/app/remote_conn/settings_rpc.rs, server/src/settings_agent_writable.rs.
use axum::http::StatusCode;
use serde_json::{Map, Value};

use super::http_infra::routed_json;
use super::zmx_http::save_settings_patch;
use super::{AppState, RoutedResponse};
use crate::protocol::{rpc_error, rpc_success_of};
use crate::security::Principal;
use ghostex_settings_catalog::folder_trust::{
    TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING, TRUST_PROJECT_FOLDERS_SETTING,
};
use ghostex_settings_catalog::never_stop::{NEVER_STOP_CONFIRMED_SETTING, NEVER_STOP_SETTING};
use ghostex_settings_catalog::permission_level::{ACCEPT_ALL_SETTING, LEVEL_KEYS};

pub(crate) const MACHINE_SETTINGS_ENDPOINT: &str = "/api/machineSettings";

/// The settings another computer's Settings window reads and changes here.
fn allowed(key: &str) -> bool {
    LEVEL_KEYS.contains(&key)
        || [
            ACCEPT_ALL_SETTING,
            TRUST_PROJECT_FOLDERS_SETTING,
            TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING,
            NEVER_STOP_SETTING,
            NEVER_STOP_CONFIRMED_SETTING,
            "agentPagesOpenWithoutAsking",
        ]
        .contains(&key)
}

fn error(
    endpoint_path: String,
    request_id: String,
    status: StatusCode,
    code: &str,
    message: String,
) -> RoutedResponse {
    routed_json(
        Some(endpoint_path),
        status,
        rpc_error(code, message, Some(request_id)),
    )
}

/// `{ op: "read" }` answers `{ values }` (the allowed keys this computer has saved);
/// `{ op: "set", patch }` saves a patch of allowed keys and answers `{ values }`.
pub(crate) async fn handle_machine_settings_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    if !caller.is_users_own_caller() {
        return error(
            endpoint_path,
            request_id,
            StatusCode::FORBIDDEN,
            "forbidden",
            "Only your own Ghostex can read or change these settings.".into(),
        );
    }
    let params = body
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let op = params.get("op").and_then(Value::as_str).unwrap_or("read");
    if op == "set" {
        let Some(patch) = params.get("patch").and_then(Value::as_object).cloned() else {
            return error(
                endpoint_path,
                request_id,
                StatusCode::BAD_REQUEST,
                "badRequest",
                "patch is an object.".into(),
            );
        };
        if patch.is_empty() || patch.keys().any(|key| !allowed(key)) {
            return error(
                endpoint_path,
                request_id,
                StatusCode::BAD_REQUEST,
                "badRequest",
                "Only the Permissions settings can be changed from another computer.".into(),
            );
        }
        // The same check every API write passes; never as a paired phone, so the level is never
        // raised from another computer.
        let refused = crate::settings_agent_writable::refused_keys_for_caller(&patch, true, false);
        if !refused.is_empty() {
            let message = crate::settings_agent_writable::refusal_message(&refused, patch.len());
            return error(
                endpoint_path,
                request_id,
                StatusCode::FORBIDDEN,
                "forbidden",
                message,
            );
        }
        let mut payload = Map::new();
        payload.insert("patch".into(), Value::Object(patch));
        payload.insert(
            "source".into(),
            Value::String("settings:otherComputer".into()),
        );
        if let Err(failed) = save_settings_patch(state, payload, 10_000).await {
            return error(
                endpoint_path,
                request_id,
                failed.status,
                &failed.code,
                failed.message,
            );
        }
    } else if op != "read" {
        return error(
            endpoint_path,
            request_id,
            StatusCode::BAD_REQUEST,
            "badRequest",
            "op is read or set.".into(),
        );
    }
    let settings = crate::shared_settings_file::read_shared_settings(&state.paths);
    let values: Map<String, Value> = settings
        .as_ref()
        .and_then(Value::as_object)
        .map(|settings| {
            settings
                .iter()
                .filter(|(key, _)| allowed(key))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default();
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success_of(request_id, serde_json::json!({ "values": values })),
    )
}
