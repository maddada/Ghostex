use axum::http::StatusCode;
use serde_json::Value;

use super::{
    access::{may_use_agent_screen, may_use_screen},
    agent, approvals, leases, microphone,
    refusal::{EndpointReply, Refusal},
    start, status,
};
use crate::{
    domain::params::read_domain_rpc_params,
    protocol::rpc_success,
    remote_screen::{mic, snapshot, windows},
    security::Principal,
    server::{routed_json, AppState, RoutedResponse},
};

pub(crate) const REMOTE_SCREEN_START_ENDPOINT: &str = "/api/remoteScreenStart";
pub(crate) const REMOTE_SCREEN_STOP_ENDPOINT: &str = "/api/remoteScreenStop";
pub(crate) const REMOTE_SCREEN_LEAVE_ENDPOINT: &str = "/api/remoteScreenLeave";
pub(crate) const REMOTE_SCREEN_HEARTBEAT_ENDPOINT: &str = "/api/remoteScreenHeartbeat";
pub(crate) const REMOTE_SCREEN_LOCK_ENDPOINT: &str = "/api/remoteScreenLock";
pub(crate) const REMOTE_SCREEN_STATUS_ENDPOINT: &str = "/api/remoteScreenStatus";
pub(crate) const REMOTE_SCREEN_APPROVALS_ENDPOINT: &str = "/api/remoteScreenApprovals";
pub(crate) const REMOTE_SCREEN_APPROVE_ENDPOINT: &str = "/api/remoteScreenApprove";
pub(crate) const REMOTE_SCREEN_REVOKE_ENDPOINT: &str = "/api/remoteScreenRevoke";
pub(crate) const REMOTE_SCREEN_RESET_PORTAL_TOKEN_ENDPOINT: &str =
    "/api/remoteScreenResetPortalToken";
/// Opens or checks the floating permission guide on this Mac (its own Settings asks).
pub(crate) const REMOTE_SCREEN_ASK_PERMISSIONS_ENDPOINT: &str = "/api/remoteScreenAskPermissions";
/// Downloads the screen helper again after it failed (Settings' Try again).
pub(crate) const REMOTE_SCREEN_DOWNLOAD_HELPER_ENDPOINT: &str = "/api/remoteScreenDownloadHelper";
pub(crate) const REMOTE_SCREEN_DISPLAYS_ENDPOINT: &str = "/api/remoteScreenDisplays";
pub(crate) const REMOTE_SCREEN_SCREENSHOT_ENDPOINT: &str = "/api/remoteScreenScreenshot";
pub(crate) const REMOTE_SCREEN_WAIT_ENDPOINT: &str = "/api/remoteScreenWait";
pub(crate) const REMOTE_SCREEN_INPUT_ENDPOINT: &str = "/api/remoteScreenInput";

pub(crate) const REMOTE_SCREEN_ENDPOINTS: &[&str] = &[
    REMOTE_SCREEN_START_ENDPOINT,
    REMOTE_SCREEN_STOP_ENDPOINT,
    REMOTE_SCREEN_LEAVE_ENDPOINT,
    REMOTE_SCREEN_HEARTBEAT_ENDPOINT,
    REMOTE_SCREEN_LOCK_ENDPOINT,
    REMOTE_SCREEN_STATUS_ENDPOINT,
    REMOTE_SCREEN_APPROVALS_ENDPOINT,
    REMOTE_SCREEN_APPROVE_ENDPOINT,
    REMOTE_SCREEN_REVOKE_ENDPOINT,
    REMOTE_SCREEN_RESET_PORTAL_TOKEN_ENDPOINT,
    REMOTE_SCREEN_ASK_PERMISSIONS_ENDPOINT,
    REMOTE_SCREEN_DOWNLOAD_HELPER_ENDPOINT,
    mic::REMOTE_SCREEN_MIC_STATUS_ENDPOINT,
    mic::REMOTE_SCREEN_MIC_INSTALL_ENDPOINT,
    mic::REMOTE_SCREEN_MIC_RELOAD_ENDPOINT,
    mic::REMOTE_SCREEN_MIC_UNINSTALL_ENDPOINT,
    mic::REMOTE_SCREEN_MIC_MUTE_ENDPOINT,
    snapshot::REMOTE_SCREEN_SNAPSHOT_ENDPOINT,
    windows::REMOTE_SCREEN_WINDOWS_ENDPOINT,
    REMOTE_SCREEN_DISPLAYS_ENDPOINT,
    REMOTE_SCREEN_SCREENSHOT_ENDPOINT,
    REMOTE_SCREEN_WAIT_ENDPOINT,
    REMOTE_SCREEN_INPUT_ENDPOINT,
];

pub(crate) async fn handle_remote_screen_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let outcome =
        dispatch_remote_screen_http(state, caller, &endpoint_path, &request_id, body).await;
    match outcome {
        Ok(EndpointReply::Ok(result)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Ok(EndpointReply::Accepted(result)) => routed_json(
            Some(endpoint_path),
            StatusCode::ACCEPTED,
            rpc_success(request_id, result),
        ),
        Ok(EndpointReply::Raw(response)) => response,
        Err(refusal) => refusal.into_response(endpoint_path, request_id),
    }
}

async fn dispatch_remote_screen_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    request_id: &str,
    body: &Value,
) -> Result<EndpointReply, Refusal> {
    let is_agent_route = matches!(
        endpoint_path,
        REMOTE_SCREEN_DISPLAYS_ENDPOINT
            | REMOTE_SCREEN_SCREENSHOT_ENDPOINT
            | REMOTE_SCREEN_WAIT_ENDPOINT
            | REMOTE_SCREEN_INPUT_ENDPOINT
            | windows::REMOTE_SCREEN_WINDOWS_ENDPOINT
    );
    if is_agent_route {
        if !may_use_agent_screen(caller) {
            return Err(Refusal::forbidden(
                "forbidden",
                "This caller cannot access the computer's screen.",
            ));
        }
    } else if !may_use_screen(caller) {
        return Err(Refusal::forbidden(
            "forbidden",
            "Only your own apps and paired phones can open this computer's screen.",
        ));
    }
    let params =
        read_domain_rpc_params(body).map_err(|error| Refusal::bad_request(error.message))?;

    match endpoint_path {
        REMOTE_SCREEN_STATUS_ENDPOINT => status::handle_status(state).await.map(EndpointReply::Ok),
        mic::REMOTE_SCREEN_MIC_STATUS_ENDPOINT => microphone::handle_mic_status(state)
            .await
            .map(EndpointReply::Ok),
        mic::REMOTE_SCREEN_MIC_INSTALL_ENDPOINT => microphone::handle_mic_driver_action(
            state,
            caller,
            microphone::MicDriverAction::Install,
        )
        .await
        .map(EndpointReply::Ok),
        mic::REMOTE_SCREEN_MIC_RELOAD_ENDPOINT => {
            microphone::handle_mic_driver_action(state, caller, microphone::MicDriverAction::Reload)
                .await
                .map(EndpointReply::Ok)
        }
        mic::REMOTE_SCREEN_MIC_UNINSTALL_ENDPOINT => microphone::handle_mic_driver_action(
            state,
            caller,
            microphone::MicDriverAction::Uninstall,
        )
        .await
        .map(EndpointReply::Ok),
        mic::REMOTE_SCREEN_MIC_MUTE_ENDPOINT => {
            microphone::handle_mic_mute(state, caller, &params).map(EndpointReply::Ok)
        }
        REMOTE_SCREEN_ASK_PERMISSIONS_ENDPOINT => {
            status::handle_ask_permissions(state, caller, &params)
                .await
                .map(EndpointReply::Ok)
        }
        REMOTE_SCREEN_DOWNLOAD_HELPER_ENDPOINT => {
            status::handle_download_helper(state, caller).map(EndpointReply::Ok)
        }
        snapshot::REMOTE_SCREEN_SNAPSHOT_ENDPOINT => Ok(EndpointReply::Raw(
            snapshot::handle_snapshot_http(
                state,
                caller,
                endpoint_path.to_string(),
                request_id.to_string(),
                &params,
            )
            .await,
        )),
        windows::REMOTE_SCREEN_WINDOWS_ENDPOINT => {
            agent::handle_windows(state, caller, endpoint_path, request_id, &params)
                .await
                .map(EndpointReply::Raw)
        }
        REMOTE_SCREEN_STOP_ENDPOINT => leases::handle_stop_or_leave(state, caller, &params, true)
            .await
            .map(EndpointReply::Ok),
        REMOTE_SCREEN_LEAVE_ENDPOINT => leases::handle_stop_or_leave(state, caller, &params, false)
            .await
            .map(EndpointReply::Ok),
        REMOTE_SCREEN_HEARTBEAT_ENDPOINT => {
            leases::handle_heartbeat(state, caller, &params).map(EndpointReply::Ok)
        }
        REMOTE_SCREEN_LOCK_ENDPOINT => leases::handle_lock(state, caller, &params)
            .await
            .map(EndpointReply::Ok),
        REMOTE_SCREEN_APPROVALS_ENDPOINT => {
            approvals::handle_approvals(state, caller).map(EndpointReply::Ok)
        }
        REMOTE_SCREEN_APPROVE_ENDPOINT => {
            approvals::handle_approve(state, caller, &params).map(EndpointReply::Ok)
        }
        REMOTE_SCREEN_REVOKE_ENDPOINT => {
            approvals::handle_revoke(state, caller, &params).map(EndpointReply::Ok)
        }
        REMOTE_SCREEN_RESET_PORTAL_TOKEN_ENDPOINT => {
            approvals::handle_reset_portal_token(state, caller).map(EndpointReply::Ok)
        }
        REMOTE_SCREEN_DISPLAYS_ENDPOINT => agent::handle_displays(state, caller, &params)
            .await
            .map(EndpointReply::Ok),
        REMOTE_SCREEN_SCREENSHOT_ENDPOINT => agent::handle_screenshot(state, caller, &params)
            .await
            .map(EndpointReply::Ok),
        REMOTE_SCREEN_WAIT_ENDPOINT => agent::handle_wait(state, &params)
            .await
            .map(EndpointReply::Ok),
        REMOTE_SCREEN_INPUT_ENDPOINT => agent::handle_input(state, caller, params)
            .await
            .map(EndpointReply::Ok),
        REMOTE_SCREEN_START_ENDPOINT => start::handle_start(state, caller, &params).await,
        _ => Err(Refusal::not_found("Unknown remote screen call.")),
    }
}
