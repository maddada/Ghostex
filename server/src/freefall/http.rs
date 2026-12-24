//! Freefall's routes. `/api/readFreefall` says whether it is on, installed and which keys are
//! saved (never a key); `/api/installFreefall` starts the install; `/api/startFreefall` starts the
//! brain and answers what the desktop's driver needs; `/api/stopFreefall` stops the brain;
//! `/api/setFreefallKey` saves or removes an Anthropic, Gemini or OpenRouter key (the OpenAI key is
//! the Voice agent's, `/api/setVoiceAgentKey`); `/api/freefallCommand` lets the user's own devices
//! watch and drive Freefall remotely; `/api/reportFreefallState` accepts live state snapshots from
//! this computer's desktop app. Install, start, remote commands and keys are the user's alone
//! (`owner_only`, server/security_gates.rs): an agent may not make Freefall click on the screen.

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::brain::{self, Launch};
use super::install::Client;
use super::keys::{self, Vendor};
use super::{cua_driver, feature, install, remote};
use crate::domain::{read_domain_rpc_params, DomainStateError};
use crate::protocol::{rpc_error, rpc_success};
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

fn failure(code: &'static str, message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code,
        message: message.into(),
    }
}

fn remote_error_status(code: &str) -> StatusCode {
    match code {
        "invalidParams" | "badRequest" => StatusCode::BAD_REQUEST,
        "forbidden" | "driveNotAllowed" | "remoteScreenApprovalRequired" | "remoteScreenOff" => {
            StatusCode::FORBIDDEN
        }
        "turnedOff" | "notInstalled" | "notRunning" | "missingKey" | "confirmExpired"
        | "confirmMismatch" => StatusCode::CONFLICT,
        "dependencyUnavailable" => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub(crate) async fn handle_freefall_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let is_remote_route = matches!(
        endpoint_path.as_str(),
        super::COMMAND_ENDPOINT | super::REPORT_STATE_ENDPOINT
    );
    let result = match endpoint_path.as_str() {
        super::COMMAND_ENDPOINT => remote::handle_command(state, caller, body).await,
        super::REPORT_STATE_ENDPOINT => remote::handle_report_state(state, caller, body).await,
        _ => {
            let paths = state.paths.clone();
            let path = endpoint_path.clone();
            let body_clone = body.clone();
            let client = Client::of_request(body);
            let result = tokio::task::spawn_blocking(move || route(&paths, &path, &body_clone))
                .await
                .unwrap_or_else(|error| Err(failure("internalError", error.to_string())));
            if result.is_ok() {
                if endpoint_path == super::STOP_ENDPOINT {
                    remote::note_server_state_changed(state, client, true).await;
                } else if endpoint_path == super::INSTALL_ENDPOINT {
                    remote::note_server_state_changed(state, client, false).await;
                }
            }
            result
        }
    };
    match result {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) if is_remote_route => routed_json(
            Some(endpoint_path),
            remote_error_status(error.code),
            rpc_error(error.code, error.message, Some(request_id)),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// The server-owned Freefall fields shared by `/api/readFreefall` and `/api/freefallCommand`.
pub(super) fn read_server_facts(paths: &crate::paths::GxserverPaths, client: Client) -> Value {
    let mut keys_view = serde_json::Map::new();
    for vendor in Vendor::ALL {
        keys_view.insert(vendor.id().to_string(), keys::key_view(paths, vendor));
    }
    keys_view.insert(
        "openai".to_string(),
        json!({"configured": crate::voice_agent::openai_api_key_saved(paths), "sharedWith": "voiceAgent"}),
    );
    json!({
        "enabled": feature::freefall_on(paths),
        "supported": feature::platform_supported(),
        "install": install::client_view(paths, client),
        "keys": keys_view,
        "brain": brain::client_view(),
        "cuaDriver": cua_driver::view(paths),
    })
}

fn route(
    paths: &crate::paths::GxserverPaths,
    endpoint_path: &str,
    body: &Value,
) -> Result<Value, DomainStateError> {
    let client = Client::of_request(body);
    match endpoint_path {
        super::READ_ENDPOINT => Ok(read_server_facts(paths, client)),
        super::STOP_ENDPOINT => {
            brain::stop();
            Ok(read_server_facts(paths, client))
        }
        super::SET_KEY_ENDPOINT => set_key(paths, body),
        super::INSTALL_ENDPOINT => {
            if !feature::freefall_on(paths) {
                return Err(failure("turnedOff", feature::off_message()));
            }
            install::start(paths, client).map_err(|message| failure("installFailed", message))?;
            Ok(read_server_facts(paths, client))
        }
        super::START_ENDPOINT => start(paths, client),
        _ => Err(failure("notFound", "Unknown Freefall route.")),
    }
}

fn start(paths: &crate::paths::GxserverPaths, client: Client) -> Result<Value, DomainStateError> {
    if !feature::freefall_on(paths) {
        return Err(failure("turnedOff", feature::off_message()));
    }
    if !install::installed(paths, client) {
        return Err(failure(
            "notInstalled",
            "Freefall isn't installed yet. Install it from the Freefall panel or Settings > Extensions > Freefall.",
        ));
    }
    let settings = crate::shared_settings_file::read_shared_settings(paths).unwrap_or(Value::Null);
    let launch = Launch::read(&settings).map_err(|message| failure("badSettings", message))?;
    let brain = brain::ensure(paths, &launch).map_err(|message| failure("startFailed", message))?;
    let live_key_missing = brain::live_key_missing(paths, &launch);
    let text = |key: &str| {
        settings
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let allow_drive = settings
        .get(brain::ALLOW_DRIVE_SETTING)
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // Keep to one app is Private mode, which the Linux build can't capture yet.
    let target_app = if client == Client::Linux {
        None
    } else {
        text(brain::TARGET_APP_SETTING)
    };
    let input_mode = match text(brain::INPUT_MODE_SETTING) {
        Some("dry-run") => "dry-run",
        Some("drive") if allow_drive => "drive",
        // Linux has no Background yet (it acts inside one app, and window-only capture is not in
        // the fork's Linux build), so it shows what it would do instead.
        _ if client == Client::Linux => "dry-run",
        // Windows' Background acts inside one app through UI Automation and window messages, so
        // it needs Keep to one app; without one it shows what it would do.
        _ if client == Client::Windows && target_app.is_none() => "dry-run",
        _ => "background",
    };
    Ok(json!({
        "brainUrl": brain.url,
        "ownerToken": brain.owner_token,
        "driverPath": install::driver_path(paths, client).display().to_string(),
        "model": launch.model,
        "liveModel": launch.live_model,
        "inputMode": input_mode,
        "allowDrive": allow_drive,
        "startIn": if text(brain::START_IN_SETTING) == Some("ask") { "ask" } else { "live" },
        "liveKeyMissing": live_key_missing,
        "targetApp": target_app,
    }))
}

fn set_key(paths: &crate::paths::GxserverPaths, body: &Value) -> Result<Value, DomainStateError> {
    let params = read_domain_rpc_params(body)?;
    let vendor = params
        .get("vendor")
        .and_then(Value::as_str)
        .and_then(Vendor::from_id)
        .ok_or_else(|| {
            failure(
                "invalidParams",
                "vendor must be anthropic, gemini or openrouter.",
            )
        })?;
    let key = params
        .get("apiKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if key.is_empty() {
        keys::write_key(paths, vendor, None)
            .map_err(|message| failure("internalError", message))?;
    } else if let Some(reference) = crate::secret_providers::typed_reference(paths, key) {
        let reference = reference.map_err(|message| failure("invalidParams", message))?;
        crate::secret_providers::resolve(paths, &reference)
            .map_err(|message| failure("badKey", message))?;
        keys::write_reference(paths, vendor, &reference)
            .map_err(|message| failure("internalError", message))?;
    } else {
        if key.len() > 8192 || key.chars().any(char::is_whitespace) {
            return Err(failure(
                "invalidParams",
                "That does not look like an API key.",
            ));
        }
        keys::write_key(paths, vendor, Some(key))
            .map_err(|message| failure("internalError", message))?;
    }
    Ok(json!({"vendor": vendor.id(), "key": keys::key_view(paths, vendor)}))
}
