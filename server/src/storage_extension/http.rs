//! The Storage page's calls (`/api/storage*`, packages/gx-protocol/src/storage_component.rs), also
//! reachable through another computer's relay (connected_computers/scope.rs), and Storage's ops on
//! `/api/extensionComponents` (collab_shim/http.rs passes `name: "storage"` here).
//!
//! - `/api/storageState` `{install?}` → `StorageState`; `install: true` starts the scanner's install
//!   (how another computer's Storage page installs it here through the relay).
//! - `/api/storageScan` `{root?, fresh?}` → `StorageScanReply` (root defaults to the home folder).
//! - `/api/storageGhostexSpace` `{refresh?, livePages?}` → `GhostexSpace`.
//! - `/api/storageRemove` `StorageRemoveRequest` → `RemoveResult`.
//! - `/api/storageCleanUp` `CleanUpRequest` → `CleanUpReply`.
//!
//! Your own devices (this computer's app, web build and CLI, a desktop connected to it, a paired
//! phone) never ask: the Storage page confirms its own deletes. A removal, a real cleanup or a
//! scanner install from anyone else (another computer's relay, an agent's session token) needs the
//! owner's signed approval (`storageFromAnotherComputer`, CDXC:Storage 2026-12-16 in
//! packages/gx-protocol/src/approval.rs); the caller repeats its call with `approvalId`.

use std::sync::Arc;

use axum::http::StatusCode;
use ghostex_gx_protocol::approval::{SensitiveAction, APPROVAL_ID_PARAM};
use ghostex_gx_protocol::storage_component::{
    CleanUpRequest, StorageRemoveRequest, StorageState, STORAGE_CLEAN_UP_ENDPOINT,
    STORAGE_COMPONENT, STORAGE_GHOSTEX_SPACE_ENDPOINT, STORAGE_REMOVE_ENDPOINT,
    STORAGE_SCAN_ENDPOINT, STORAGE_STATE_ENDPOINT,
};
use serde_json::{json, Map, Value};

use crate::domain::read_domain_rpc_params;
use crate::protocol::{rpc_error, rpc_success};
use crate::security::{ActionRequest, PresenceGrant, Principal};
use crate::server::{routed_json, AppState, RoutedResponse};

pub(crate) const STORAGE_ENDPOINTS: &[&str] = &[
    STORAGE_STATE_ENDPOINT,
    STORAGE_SCAN_ENDPOINT,
    STORAGE_GHOSTEX_SPACE_ENDPOINT,
    STORAGE_REMOVE_ENDPOINT,
    STORAGE_CLEAN_UP_ENDPOINT,
];

fn ok(path: String, request_id: String, result: Value) -> RoutedResponse {
    routed_json(Some(path), StatusCode::OK, rpc_success(request_id, result))
}

fn fail(
    path: String,
    request_id: String,
    status: StatusCode,
    code: &str,
    message: impl Into<String>,
) -> RoutedResponse {
    routed_json(
        Some(path),
        status,
        rpc_error(code, message.into(), Some(request_id)),
    )
}

fn to_value(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// This computer's Storage state.
fn state_value() -> StorageState {
    let installed = super::install::installed();
    let (phase, phase_detail) = super::install::phase_name();
    let home = super::volume::home();
    StorageState {
        installed: installed.is_some(),
        installable: super::install::installable(),
        version: installed.map(|installed| installed.version),
        phase: phase.to_string(),
        phase_detail,
        volume: super::volume::volume_of(&home),
        home: home.display().to_string(),
        platform: super::volume::platform(),
    }
}

/// The approval gate for a change `caller` asks for: none for your own devices (`None`), else the
/// owner's signed approval bound to the call's exact params.
fn gate(
    state: &AppState,
    caller: &Principal,
    path: &str,
    request_id: &str,
    body: &Value,
    params: &Map<String, Value>,
    summary: String,
    detail: String,
) -> Result<Option<(PresenceGrant, SensitiveAction)>, RoutedResponse> {
    if caller.is_owner_device() {
        return Ok(None);
    }
    let mut bound = params.clone();
    bound.remove(APPROVAL_ID_PARAM);
    let action = SensitiveAction::StorageFromAnotherComputer;
    let request = ActionRequest::new(action.clone(), summary)
        .target(STORAGE_COMPONENT)
        .detail(detail)
        .params(Value::Object(bound));
    crate::server::require_owner_presence(state, caller, request, body, path, request_id)
        .map(|grant| Some((grant, action)))
}

fn performed(
    state: &AppState,
    caller: &Principal,
    grant: Option<(PresenceGrant, SensitiveAction)>,
    ok: bool,
) {
    if let Some((grant, _)) = grant {
        crate::collab_shim::http::performed(state, caller, &grant, ok);
    }
}

/// Starts the scanner's install: Collab's gate for your own devices (`installExtensionComponent`),
/// the owner's signed approval for anyone else.
fn install(
    state: &Arc<AppState>,
    caller: &Principal,
    path: &str,
    request_id: &str,
    body: &Value,
    params: &Map<String, Value>,
) -> Result<(), RoutedResponse> {
    if super::install::installed().is_some() {
        return Ok(());
    }
    let refuse = |message: String| {
        fail(
            path.to_string(),
            request_id.to_string(),
            StatusCode::CONFLICT,
            "notInstallable",
            message,
        )
    };
    if !super::install::installable() {
        return Err(refuse(
            "This build of Ghostex has no disk scanner to install.".to_string(),
        ));
    }
    let summary = "Install Ghostex Storage".to_string();
    let detail = "Storage shows what fills this computer's disk and clears what Ghostex left behind. Ghostex downloads its disk scanner to turn it on.".to_string();
    let grant = if caller.is_owner_device() {
        let mut bound = params.clone();
        bound.remove(APPROVAL_ID_PARAM);
        let request = ActionRequest::new(SensitiveAction::InstallExtensionComponent, summary)
            .target(STORAGE_COMPONENT)
            .detail(detail)
            .params(Value::Object(bound));
        let grant =
            crate::server::require_owner_presence(state, caller, request, body, path, request_id)?;
        Some((grant, SensitiveAction::InstallExtensionComponent))
    } else {
        gate(
            state, caller, path, request_id, body, params, summary, detail,
        )?
    };
    let (done_state, done_caller) = (state.clone(), caller.clone());
    super::install::start_install(Box::new(move |ok| {
        performed(&done_state, &done_caller, grant, ok)
    }))
    .map_err(refuse)
}

pub(crate) async fn handle_storage_http(
    state: &Arc<AppState>,
    caller: &Principal,
    path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = read_domain_rpc_params(body).unwrap_or_default();
    let flag = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
    match path.as_str() {
        STORAGE_STATE_ENDPOINT => {
            if flag("install") {
                if let Err(response) = install(state, caller, &path, &request_id, body, &params) {
                    return response;
                }
            }
            ok(path, request_id, to_value(state_value()))
        }
        STORAGE_SCAN_ENDPOINT => {
            let root = params
                .get("root")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|root| !root.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| super::volume::home().display().to_string());
            if !std::path::Path::new(&root).is_absolute() {
                return fail(
                    path,
                    request_id,
                    StatusCode::BAD_REQUEST,
                    "badRequest",
                    "root must be an absolute path.",
                );
            }
            let reply = super::scan::start_or_join(state, root, flag("fresh"));
            ok(path, request_id, to_value(reply))
        }
        STORAGE_GHOSTEX_SPACE_ENDPOINT => {
            let space = super::space::read(state, flag("refresh"), flag("livePages")).await;
            ok(path, request_id, to_value(space))
        }
        STORAGE_REMOVE_ENDPOINT => {
            let request: StorageRemoveRequest =
                match serde_json::from_value(Value::Object(params.clone())) {
                    Ok(request) => request,
                    Err(error) => {
                        return fail(
                            path,
                            request_id,
                            StatusCode::BAD_REQUEST,
                            "badRequest",
                            format!("Unreadable request: {error}"),
                        )
                    }
                };
            if request.paths.is_empty() {
                return ok(
                    path,
                    request_id,
                    to_value(ghostex_gx_protocol::storage_component::RemoveResult::default()),
                );
            }
            let count = request.paths.len();
            let grant = match gate(
                state,
                caller,
                &path,
                &request_id,
                body,
                &params,
                format!(
                    "Delete {count} {} on {}",
                    match (
                        request
                            .paths
                            .iter()
                            .any(|path| super::space::is_live_pages(path)),
                        count
                    ) {
                        (true, 1) => "project's Live pages",
                        (true, _) => "Storage items, Live pages among them,",
                        (false, 1) => "folder",
                        (false, _) => "folders",
                    },
                    crate::connected_computers::this_computer_name()
                ),
                format!(
                    "Storage asks to delete: {}",
                    request
                        .paths
                        .iter()
                        .take(5)
                        .map(|path| super::space::path_in_words(state, path))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ) {
                Ok(grant) => grant,
                Err(response) => return response,
            };
            let result = match request.root {
                Some(root) => {
                    super::remove::remove_marked(state, root, request.paths, request.mode).await
                }
                // Ghostex space items are deleted for good, whatever the mode (Q1694).
                None => Ok(super::remove::remove_space_items(state, &request.paths).await),
            };
            match result {
                Ok(result) => {
                    performed(state, caller, grant, true);
                    ok(path, request_id, to_value(result))
                }
                Err(message) => {
                    performed(state, caller, grant, false);
                    fail(path, request_id, StatusCode::CONFLICT, "refused", message)
                }
            }
        }
        STORAGE_CLEAN_UP_ENDPOINT => {
            let request: CleanUpRequest =
                serde_json::from_value(Value::Object(params.clone())).unwrap_or_default();
            let grant = if request.dry_run {
                None
            } else {
                match gate(
                    state,
                    caller,
                    &path,
                    &request_id,
                    body,
                    &params,
                    format!(
                        "Clean up {}",
                        crate::connected_computers::this_computer_name()
                    ),
                    "Storage asks to delete what Ghostex left behind: merged or idle worktrees, build output, test copies or agent temp files.".to_string(),
                ) {
                    Ok(grant) => grant,
                    Err(response) => return response,
                }
            };
            let reply = super::cleanup::clean_up(state, request).await;
            performed(state, caller, grant, true);
            ok(path, request_id, to_value(reply))
        }
        _ => fail(
            path,
            request_id,
            StatusCode::NOT_FOUND,
            "notFound",
            "Unknown Storage call.",
        ),
    }
}

/// Storage's `/api/extensionComponents` ops: `install`, `update`, `uninstall` (never asks).
pub(crate) async fn extension_component_op(
    state: &Arc<AppState>,
    caller: &Principal,
    op: &str,
    path: String,
    request_id: String,
    body: &Value,
    params: &Map<String, Value>,
) -> RoutedResponse {
    let answer = match op {
        "install" => match install(state, caller, &path, &request_id, body, params) {
            Ok(()) => Ok(()),
            Err(response) => return response,
        },
        "update" => super::install::start_update(),
        "uninstall" => {
            let state = state.clone();
            tokio::task::spawn_blocking(move || super::install::uninstall(&state))
                .await
                .unwrap_or_else(|_| Err("Uninstalling Storage stopped.".to_string()))
        }
        other => {
            return fail(
                path,
                request_id,
                StatusCode::BAD_REQUEST,
                "badRequest",
                format!("Unknown op {other}."),
            )
        }
    };
    match answer {
        Ok(()) => ok(
            path,
            request_id,
            json!({ "component": super::install::item() }),
        ),
        Err(message) => fail(
            path,
            request_id,
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("{op}Failed"),
            message,
        ),
    }
}
