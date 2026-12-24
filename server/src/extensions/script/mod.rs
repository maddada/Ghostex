//! Script extensions (`"kind": "script"`): JavaScript gxserver runs in QuickJS, one engine per
//! extension on its own thread, adding actions to the chat box and HTML slots above it.
//!
//! The extension never draws: it describes actions and slots (`chatExtensions` in the presentation
//! snapshot, `chatExtensionsChanged` events), and each client draws them. Why it is QuickJS in
//! gxserver and never the desktop app: CDXC:Extensions 2026-12-09 DECISION in
//! packages/gx-protocol/src/chat_extension.rs.
//!
//! - `manifest.rs`: what a script manifest may declare, checked on install.
//! - `engine.rs` + `prelude.js`: the QuickJS runtime, its limits and the `ghostex` module.
//! - `host.rs`: the running engines, rendered slots and dev folders.
//! - `service.rs`: requests, renders, events, `ghostex extensions dev`, and publishing.
//! - `routes.rs` + `bridge.js`: the chat routes and the slot page bridge.
//! - `quick.rs`: `ctx.ai.quick` on the Quick tasks model.
//! - `logs.rs`: each extension's console, for `ghostex extensions logs`.

pub(crate) mod engine;
pub(crate) mod host;
pub(crate) mod logs;
pub(crate) mod manifest;
pub(crate) mod quick;
mod refusals;
pub(crate) mod routes;
pub(crate) mod service;

pub(crate) use host::ScriptHost;
pub(crate) use manifest::{validate_script_payload, validate_script_shape};

/// `ghostex extensions logs <id>` (`/api/extensionLogs`).
pub(crate) const LOGS_RPC_ENDPOINT: &str = "/api/extensionLogs";
/// `ghostex extensions dev <folder>` (`/api/devExtension`).
pub(crate) const DEV_RPC_ENDPOINT: &str = "/api/devExtension";

/// The CLI's doors: your own apps and terminal; a dev folder only from your own terminal.
///
/// CDXC:Extensions 2026-12-09 WHY:
/// A folder run with `ghostex extensions dev` gets every permission its manifest declares without the install consent (the owner runs their own code), so an agent's session (its token, or the token file named for a session) may not start one: it could otherwise read every chat (`chat.read`) or rewrite drafts without the user ever agreeing. Installs keep their consent rule (store.rs `store_entry_for_install`).
pub(crate) async fn handle_script_cli_rpc(
    state: std::sync::Arc<crate::server::AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: serde_json::Value,
) -> crate::server::RoutedResponse {
    use axum::http::StatusCode;
    use serde_json::{json, Value};
    let error_response = |status: StatusCode, code: &'static str, message: String| {
        crate::server::routed_json(
            Some(endpoint_path.clone()),
            status,
            crate::protocol::rpc_error(code, message, Some(request_id.clone())),
        )
    };
    if !caller.is_owner_device() {
        return error_response(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Only you run extension folders and read their logs.".to_string(),
        );
    }
    if endpoint_path == DEV_RPC_ENDPOINT && !caller.is_users_own_caller() {
        return error_response(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Run `ghostex extensions dev` from your own terminal, not from an agent.".to_string(),
        );
    }
    let params = match crate::domain::read_domain_rpc_params(&body) {
        Ok(params) => params,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, "badRequest", error.message),
    };
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let outcome = if endpoint_path == LOGS_RPC_ENDPOINT {
        match text("id") {
            Some(id) => Ok(json!({
                "id": id,
                "lines": state.extension_registry.scripts().logs.read(&id),
            })),
            None => Err(crate::extensions::ExtensionError::bad_request(
                "Name the extension.",
            )),
        }
    } else {
        let state = state.clone();
        let stop = text("stop");
        let folder = text("folder");
        tokio::task::spawn_blocking(move || match (stop, folder) {
            (Some(id), _) => service::stop_dev_folder(&state, &id),
            (None, Some(folder)) => service::run_dev_folder(&state, &folder),
            (None, None) => Err(crate::extensions::ExtensionError::bad_request(
                "Give the extension's folder.",
            )),
        })
        .await
        .unwrap_or_else(|error| {
            Err(crate::extensions::ExtensionError::internal(format!(
                "Extension task failed: {error}"
            )))
        })
    };
    match outcome {
        Ok(result) => crate::server::routed_json(
            Some(endpoint_path.clone()),
            StatusCode::OK,
            crate::protocol::rpc_success(request_id.clone(), result),
        ),
        Err(error) => error_response(
            match error.code {
                "badRequest" => StatusCode::BAD_REQUEST,
                "notFound" => StatusCode::NOT_FOUND,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            },
            error.code,
            error.message,
        ),
    }
}
