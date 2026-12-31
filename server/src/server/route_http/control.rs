//! Server routes: the authenticated health read, client events, logs, Tailcat, remote access, extensions, feedback, and the stop / stop-all control plane.

use axum::http::StatusCode;
use serde_json::json;

use crate::{
    extensions::handle_extensions_http,
    feedback::{
        handle_feedback_brief_http, handle_feedback_http, handle_start_feedback_agent_http,
        FEEDBACK_BRIEF_ENDPOINT, FEEDBACK_COMMENT_ENDPOINT,
    },
    protocol::rpc_success,
    remote_access::handle_remote_access_http,
    tailcat::handle_tailcat_http,
};

use super::*;

pub(super) async fn route_control_http(
    request: RouteHttpRequest,
) -> Result<RoutedResponse, RouteHttpRequest> {
    let RouteHttpRequest {
        state,
        endpoint,
        request_id,
        body_json,
        token_extension_id,
        caller,
    } = request;
    Ok(match endpoint.path.as_str() {
        "/api/health/server" => routed_json(
            Some(endpoint.path),
            StatusCode::OK,
            create_authenticated_health(&state),
        ),
        crate::connected_computers::probe::ENDPOINT => {
            crate::connected_computers::probe::answer(&caller, &state, request_id, &body_json).await
        }
        crate::connected_computers::agent_trial::ENDPOINT => {
            // Only a fresh confirmation from the same direct user principal may start a turn.
            if body_json["params"]["confirmedAgentTrial"].as_str()
                != Some(state.metadata.server_id.as_str())
                || !crate::connected_computers::agent_trial::consume(
                    &caller,
                    &body_json["params"]["confirmation"],
                )
            {
                return Ok(crate::connected_computers::peer_refusal(
                    "forbidden",
                    "Confirm on the connected owner device.".into(),
                    request_id,
                ));
            }
            let result = crate::connected_computers::agent_trial::once().await;
            routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, json!({"trialResult":result})),
            )
        }
        crate::connected_computers::checks::ENDPOINT => {
            if !caller.is_users_own_caller() {
                return Ok(crate::connected_computers::peer_refusal(
                    "forbidden",
                    "Only your own devices can check connections.".into(),
                    request_id,
                ));
            }
            match crate::connected_computers::checks::report(
                state.clone(),
                body_json["params"]["check"] == true,
            )
            .await
            {
                Ok(mut report) => {
                    if report["checked"] == true && body_json["params"]["offerTrial"] == true {
                        if let Some(key) = crate::connected_computers::agent_trial::offer(&caller) {
                            report["agentTrial"] = json!(true);
                            report["confirmation"] = json!(key);
                        }
                    }
                    routed_json(
                        Some(endpoint.path),
                        StatusCode::OK,
                        rpc_success(request_id, report),
                    )
                }
                Err(message) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::bad_request(message),
                ),
            }
        }
        crate::tray::TRAY_STATUS_ENDPOINT => {
            if !caller.is_owner_device() {
                return Ok(domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::bad_request("Only this computer's own apps can read it."),
                ));
            }
            match crate::tray::tray_status(&state).await {
                Ok(status) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, status),
                ),
                Err(message) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError {
                        code: "internalError",
                        message,
                    },
                ),
            }
        }
        crate::tray::TRAY_SHOW_SESSION_ENDPOINT => {
            if !caller.is_owner_device() {
                return Ok(domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::bad_request("Only this computer's own apps can ask for it."),
                ));
            }
            let params = match crate::domain::read_domain_rpc_params(&body_json) {
                Ok(params) => serde_json::Value::Object(params),
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            match crate::tray::tray_show_session(&state, &params).await {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(message) => domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError::bad_request(message),
                ),
            }
        }
        super::shared_settings_watch::READ_SHARED_SETTINGS_ENDPOINT => {
            super::shared_settings_watch::handle_read_shared_settings_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
            )
        }
        "/api/recordClientEvent" => {
            handle_record_client_event_http(&caller, endpoint.path, request_id, &body_json)
        }
        crate::achievements::ACHIEVEMENTS_ENDPOINT => {
            let answered = match crate::domain::read_domain_rpc_params(&body_json) {
                Err(error) => Err(error),
                Ok(params) => {
                    let paths = state.paths.clone();
                    crate::server::blocking_section(move || {
                        crate::achievements::handle_achievements_http(&paths, &params)
                    })
                    .await
                }
            };
            match answered {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        super::telemetry_http::TELEMETRY_PREVIEW_ENDPOINT => {
            handle_telemetry_preview_http(&state, &caller, endpoint.path, request_id).await
        }
        // Reads and filters the support log file: off the async workers.
        "/api/queryLogs" => {
            crate::server::blocking_section(move || {
                handle_query_logs_http(&state, endpoint.path, request_id, &body_json)
            })
            .await
        }
        "/api/draftFeedback"
        | "/api/sendFeedback"
        | FEEDBACK_COMMENT_ENDPOINT
        | crate::feedback::FEEDBACK_WAITING_ENDPOINT => {
            handle_feedback_http(
                state.paths.app_state_dir.clone(),
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::agent_memory::AGENT_MEMORY_ENDPOINT => {
            match crate::domain::read_domain_rpc_params(&body_json) {
                Err(error) => domain_error_response(endpoint.path, request_id, error),
                Ok(params) => match crate::agent_memory::dispatch(&state, &caller, &params).await {
                    Ok(result) => routed_json(
                        Some(endpoint.path),
                        StatusCode::OK,
                        rpc_success(request_id, result),
                    ),
                    Err(error) => domain_error_response(endpoint.path, request_id, error),
                },
            }
        }
        crate::machine_extensions::MACHINE_EXTENSIONS_ENDPOINT => {
            match crate::domain::read_domain_rpc_params(&body_json) {
                Err(error) => domain_error_response(endpoint.path, request_id, error),
                Ok(params) => {
                    match crate::machine_extensions::dispatch(&state, &caller, &params).await {
                        Ok(result) => routed_json(
                            Some(endpoint.path),
                            StatusCode::OK,
                            rpc_success(request_id, result),
                        ),
                        Err(error) => domain_error_response(endpoint.path, request_id, error),
                    }
                }
            }
        }
        crate::accounts::hub::setup::ENDPOINT => {
            match crate::domain::read_domain_rpc_params(&body_json) {
                Err(error) => domain_error_response(endpoint.path, request_id, error),
                Ok(params) => {
                    match crate::accounts::hub::setup::dispatch(&state, &caller, &params).await {
                        Ok(result) => routed_json(
                            Some(endpoint.path),
                            StatusCode::OK,
                            rpc_success(request_id, result),
                        ),
                        Err(error) => domain_error_response(endpoint.path, request_id, error),
                    }
                }
            }
        }
        ghostex_gx_protocol::mac_permissions::MAC_PERMISSIONS_ENDPOINT => {
            match crate::domain::read_domain_rpc_params(&body_json) {
                Err(error) => domain_error_response(endpoint.path, request_id, error),
                Ok(params) => {
                    match crate::mac_permissions::dispatch(&state, &caller, &params).await {
                        Ok(result) => routed_json(
                            Some(endpoint.path),
                            StatusCode::OK,
                            rpc_success(request_id, result),
                        ),
                        Err(error) => domain_error_response(endpoint.path, request_id, error),
                    }
                }
            }
        }
        crate::remote_screen::REMOTE_SCREEN_SWITCH_ENDPOINT => {
            match crate::domain::read_domain_rpc_params(&body_json) {
                Err(error) => domain_error_response(endpoint.path, request_id, error),
                Ok(params) => {
                    match crate::remote_screen::remote_screen_switch(&state, &caller, &params).await
                    {
                        Ok(result) => routed_json(
                            Some(endpoint.path),
                            StatusCode::OK,
                            rpc_success(request_id, result),
                        ),
                        Err(error) => domain_error_response(endpoint.path, request_id, error),
                    }
                }
            }
        }
        crate::chief::CHIEF_ENDPOINT => {
            crate::chief::handle_chief_http(&state, &caller, endpoint.path, request_id, &body_json)
                .await
        }
        crate::flow_agent::FLOW_AGENT_ENDPOINT => {
            crate::flow_agent::handle_flow_agent_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::coordinators::joined_main::JOINED_MAIN_ENDPOINT => {
            let asked = state.clone();
            let answer = tokio::task::spawn_blocking(move || {
                let params = crate::domain::read_domain_rpc_params(&body_json)?;
                crate::coordinators::joined_main::read_joined_mains(&asked, &params)
            })
            .await
            .unwrap_or_else(|error| {
                Err(crate::domain::DomainStateError::corrupt_state(
                    error.to_string(),
                ))
            });
            match answer {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        crate::cloud_boxes::box_link::BOX_LINK_ENDPOINT => {
            match crate::domain::read_domain_rpc_params(&body_json) {
                Err(error) => domain_error_response(endpoint.path, request_id, error),
                Ok(params) => {
                    match crate::cloud_boxes::box_link::answer(state.paths.clone(), params).await {
                        Ok(result) => routed_json(
                            Some(endpoint.path),
                            StatusCode::OK,
                            rpc_success(request_id, result),
                        ),
                        Err(error) => domain_error_response(endpoint.path, request_id, error),
                    }
                }
            }
        }
        "/api/startFeedbackAgent" => {
            handle_start_feedback_agent_http(&state, endpoint.path, request_id, &body_json).await
        }
        crate::feedback::FEEDBACK_AGENT_OPTIONS_ENDPOINT => {
            crate::feedback::handle_feedback_agent_options_http(&state, endpoint.path, request_id)
                .await
        }
        FEEDBACK_BRIEF_ENDPOINT => {
            handle_feedback_brief_http(&state, endpoint.path, request_id, &body_json)
        }
        crate::security_upgrade::SECURITY_UPGRADE_NOTICE_ENDPOINT => {
            crate::security_upgrade::handle_http(
                &state.paths,
                &crate::remote_access::waiting_devices(
                    &state.remote_pairing_runtime,
                    &state.security,
                ),
                endpoint.path,
                request_id,
                &body_json,
            )
        }
        crate::tailcat::helper_notice::EASY_CONNECT_HELPER_NOTICE_ENDPOINT => {
            crate::tailcat::helper_notice::handle_http(
                &state.paths,
                endpoint.path,
                request_id,
                &body_json,
            )
        }
        crate::audit::SECURITY_LOG_ENDPOINT => {
            crate::audit::handle_security_log_http(endpoint.path, request_id, &body_json).await
        }
        "/api/tailcatStatus" | "/api/updateTailcatState" | "/api/installTailcat" => {
            handle_tailcat_http(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/remoteAccessStatus"
        | "/api/enableSshAccess"
        | "/api/remotePairingCode"
        | "/api/pairedDevices"
        | "/api/readDevicesShape"
        | "/api/removePairedDevice"
        | "/api/pairDevice"
        | "/api/pairOverSsh"
        | "/api/pairingStatus"
        | "/api/cancelPairing"
        | "/api/renewDeviceToken"
        | "/api/pairComputer"
        | "/api/computerPairingStatus"
        | "/api/cancelComputerPairing"
        | crate::remote_access::connect_back::SIGN_CONNECT_BACK_ENDPOINT
        | "/api/signManagerEnroll"
        | crate::remote_access::connect_back::CONNECT_BACK_ENDPOINT
        | crate::remote_access::connect_back::OWNER_CONNECT_BACK_ENDPOINT
        | "/api/pairedDeviceSeen"
        | "/api/easyConnectAddresses"
        | crate::remote_access::EASY_CONNECT_CLIENT_KEY_ENDPOINT
        | crate::remote_access::COMPUTER_EASY_CONNECT_KEYS_ENDPOINT
        | crate::remote_access::server_links::SERVER_LINK_ENDPOINT
        | crate::remote_access::server_links::SERVER_LINKS_ENDPOINT
        | crate::remote_access::server_link_back::APPROVE_SERVER_LINK_BACK_ENDPOINT
        | crate::remote_access::computer_link_keys::EASY_CONNECT_LINK_KEY_ENDPOINT => {
            handle_remote_access_http(&state, &caller, endpoint.path, request_id, &body_json).await
        }
        path if crate::storage_extension::STORAGE_ENDPOINTS.contains(&path) => {
            crate::storage_extension::handle_storage_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        path if super::COLLAB_ENDPOINTS.contains(&path) => {
            super::handle_collab_http(&state, &caller, endpoint.path, request_id, &body_json).await
        }
        crate::visual_pages::SEND_PAGE_TO_CLAUDE_ENDPOINT => {
            crate::visual_pages::handle_send_page_to_claude_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::outside_apps::OUTSIDE_APP_CALL_ENDPOINT => {
            crate::outside_apps::handle_outside_app_call_http(
                state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::outside_apps::OUTSIDE_APPS_ENDPOINT => {
            crate::outside_apps::handle_outside_apps_http(
                state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        path if crate::sharing::SHARING_ENDPOINTS.contains(&path) => {
            crate::sharing::handle_sharing_http(
                state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        path if super::AUTOPILOT_ENDPOINTS.contains(&path) => {
            super::handle_autopilot_http(&state, &caller, endpoint.path, request_id, &body_json)
                .await
        }
        super::AGENT_DEFAULT_MODEL_MENU_ENDPOINT => {
            super::handle_agent_default_model_menu_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        super::TITLE_AGENT_MENU_ENDPOINT => {
            super::handle_title_agent_menu_http(&state, endpoint.path, request_id, &body_json).await
        }
        crate::languages::LANGUAGES_ENDPOINT => {
            crate::languages::handle_http(endpoint.path, request_id, &body_json).await
        }
        path if crate::remote_screen::REMOTE_SCREEN_ENDPOINTS.contains(&path) => {
            crate::remote_screen::handle_remote_screen_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::docs_site::DOCS_ENDPOINT => {
            crate::docs_site::handle_http(&state.paths, endpoint.path, request_id, &body_json).await
        }
        crate::boosts::BOOSTS_ENDPOINT => {
            super::handle_boosts_http(&state, endpoint.path, request_id, &body_json).await
        }
        path if crate::settings_sync::SETTINGS_SYNC_ENDPOINTS.contains(&path) => {
            let caller_is_user = caller.is_users_own_caller();
            let stops = (path == crate::settings_sync::STOP_ENDPOINT)
                .then(|| (state.clone(), request_id.clone()));
            let answer = crate::server::blocking_section(move || {
                crate::settings_sync::handle_settings_sync_http(
                    &state,
                    caller_is_user,
                    endpoint.path,
                    request_id,
                    &body_json,
                )
            })
            .await;
            match stops {
                Some((state, request_id)) => {
                    crate::settings_sync::once_the_app_has_it(state, request_id, answer).await
                }
                None => answer,
            }
        }
        path if crate::connected_computers::HELD_SEND_ENDPOINTS.contains(&path) => {
            crate::connected_computers::handle_held_sends_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
                caller.is_users_own_caller(),
            )
        }
        path if crate::connected_computers::CONNECTED_COMPUTER_ENDPOINTS.contains(&path) => {
            crate::connected_computers::handle_connected_computers_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
        }
        crate::phone_net_log::ENDPOINT => {
            crate::phone_net_log::handle_phone_net_log_http(&state, &caller, request_id, &body_json)
                .await
        }
        crate::agent_controls::AGENT_CONTROLS_ENDPOINT => {
            crate::agent_controls::handle_agent_controls_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        path if crate::computer_icon::COMPUTER_ICON_ENDPOINTS.contains(&path) => {
            crate::computer_icon::handle_computer_icon_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/appUpdateStatus"
        | "/api/appUpdateCheck"
        | "/api/appUpdateInstall"
        | "/api/appUpdateSetAuto"
        | "/api/appUpdateReady" => {
            crate::app_update::handle_app_update_http(&state, endpoint.path, request_id, &body_json)
                .await
        }
        "/api/updates" => {
            crate::updates::handle_updates_http(&state, endpoint.path, request_id, &body_json).await
        }
        crate::shown_commands::OPEN_SHOWN_COMMAND_TERMINAL_ENDPOINT => {
            crate::shown_commands::handle_open_shown_command_terminal_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/listExtensions"
        | "/api/extensionsCatalog"
        | "/api/extensionStoreContent"
        | "/api/installExtension"
        | "/api/uninstallExtension"
        | "/api/updateExtensionState"
        | "/api/startExtension"
        | "/api/stopExtension"
        | "/api/extensionStatus"
        | "/api/extensionBadge" => {
            handle_extensions_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
                token_extension_id,
            )
            .await
        }
        crate::extensions::open_view::OPEN_EXTENSION_VIEW_ENDPOINT => {
            crate::extensions::open_view::handle_open_extension_view_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::extensions::ext_api::PAGE_TOKEN_RPC_ENDPOINT => {
            crate::extensions::ext_api::handle_page_token_rpc(
                state.clone(),
                &caller,
                endpoint.path,
                request_id,
                body_json,
            )
            .await
        }
        crate::extensions::script::routes::ACTION_RPC_ENDPOINT
        | crate::extensions::script::routes::SLOT_MESSAGE_RPC_ENDPOINT
        | crate::extensions::script::routes::SLOT_PAGE_RPC_ENDPOINT => {
            crate::extensions::script::routes::handle_chat_extension_rpc(
                state.clone(),
                &caller,
                endpoint.path,
                request_id,
                body_json,
            )
            .await
        }
        crate::extensions::script::LOGS_RPC_ENDPOINT
        | crate::extensions::script::DEV_RPC_ENDPOINT => {
            crate::extensions::script::handle_script_cli_rpc(
                state.clone(),
                &caller,
                endpoint.path,
                request_id,
                body_json,
            )
            .await
        }
        crate::extensions::ext_api::PANEL_ACTION_RPC_ENDPOINT => {
            crate::extensions::ext_api::handle_panel_action_rpc(
                state.clone(),
                &caller,
                endpoint.path,
                request_id,
                body_json,
            )
            .await
        }
        "/api/control/stop" => {
            broadcast_server_stopping(&state);
            let response = routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, json!({})),
            );
            let _ = state.shutdown_tx.send(());
            response
        }
        "/api/control/stopAll" => {
            broadcast_server_stopping(&state);
            /*
            CDXC:SessionSleep 2026-08-28:
            Kill the tracked zmx sessions BEFORE answering and before the
            shutdown broadcast, so the reported counts are real and the kills
            cannot race the control plane's own teardown. The kill loop runs
            zmx subprocesses per session, so it leaves the async executor.
            */
            let stop_all_state = state.clone();
            let counts = tokio::task::spawn_blocking(move || {
                zmx_http::kill_all_tracked_zmx_sessions(&stop_all_state)
            })
            .await
            .unwrap_or(zmx_http::ZmxStopAllCounts {
                attempted: 0,
                failed: 0,
                killed: 0,
                skipped: 0,
            });
            // An isolated profile leaves no LaunchAgent behind (CDXC:ServerDaemon 2026-11-06 in macos_login_recovery.rs).
            #[cfg(target_os = "macos")]
            if let Ok(port) = crate::config::read_selected_local_api_port() {
                if crate::server::macos_login_recovery::is_isolated_profile(port) {
                    if let Err(error) = crate::server::macos_login_recovery::uninstall(port) {
                        eprintln!("remove gxserver login-session recovery agent failed: {error:#}");
                    }
                    if let Err(error) =
                        crate::server::macos_login_recovery::remove_isolated_gxserver_plist(port)
                    {
                        eprintln!("remove isolated gxserver LaunchAgent plist failed: {error:#}");
                    }
                }
            }
            let response = routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(
                    request_id,
                    json!({
                        "attemptedSessions": counts.attempted,
                        "failedSessions": counts.failed,
                        "killedSessions": counts.killed,
                        "skippedSessions": counts.skipped,
                    }),
                ),
            );
            let _ = state.shutdown_tx.send(());
            response
        }
        _ => {
            return Err(RouteHttpRequest {
                state,
                endpoint,
                request_id,
                body_json,
                token_extension_id,
                caller,
            })
        }
    })
}
