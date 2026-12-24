//! Security gates, renderer dispatch, and live state reporting for `/api/freefallCommand` and
//! `/api/reportFreefallState` (server/src/freefall/remote.rs).

use super::*;
use crate::{
    remote_access::{RemotePairedDeviceRecord, RemotePairingRepository},
    security::SessionRole,
    storage::open_gxserver_database,
};

fn fixture() -> (tempfile::TempDir, Arc<AppState>) {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    (temp, test_app_state(paths))
}

/// The live Freefall state belongs to the process, not to one `AppState` (a computer runs one
/// gxserver), so the tests that report it take turns. Hold the guard for the whole test.
async fn live_state_turn() -> tokio::sync::MutexGuard<'static, ()> {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    TURN.lock().await
}

fn enable_freefall(state: &AppState) {
    write_settings(
        state,
        r#"{"freefallEnabled":true,"remoteScreenEnabled":true}"#,
    );
}

fn write_settings(state: &AppState, body: &str) {
    let settings = crate::shared_settings_file::shared_settings_path(&state.paths);
    if let Some(parent) = settings.parent() {
        std::fs::create_dir_all(parent).expect("create settings dir");
    }
    std::fs::write(&settings, body).expect("write settings");
}

fn write_approved_devices(state: &AppState, json_body: &str) {
    std::fs::create_dir_all(&state.paths.app_state_dir).expect("create app_state_dir");
    std::fs::write(
        state
            .paths
            .app_state_dir
            .join("remote-screen-approved.json"),
        json_body,
    )
    .expect("write remote-screen-approved.json");
}

fn pair_phone_with_id(state: &AppState, id: &str, token_char: char) -> String {
    let token = format!(
        "{}{}",
        crate::auth::DEVICE_API_TOKEN_PREFIX,
        token_char.to_string().repeat(43)
    );
    let db = open_gxserver_database(&state.paths).expect("db");
    RemotePairingRepository::new(&db)
        .insert_device(&RemotePairedDeviceRecord {
            id: id.to_string(),
            name: format!("Phone {id}"),
            platform: "ios".to_string(),
            ssh_key_fingerprint: format!("SHA256:{id}"),
            tailcat_client_key: None,
            api_token_hash: Some(crate::auth::hash_device_api_token(&token)),
            paired_at: "2026-12-21T00:00:00.000Z".to_string(),
            last_seen_at: None,
            ..Default::default()
        })
        .expect("insert paired device");
    crate::remote_access::reload_device_api_tokens(&db, &state.device_api_tokens)
        .expect("reload device tokens");
    token
}

fn pair_phone(state: &AppState) -> String {
    pair_phone_with_id(state, "phone-freefall", 'f')
}

async fn call(
    state: &Arc<AppState>,
    path: &str,
    token: &str,
    in_session: Option<&str>,
    params: Value,
) -> (StatusCode, Value) {
    let mut request = rpc_request(
        path,
        token,
        json!({ "protocolVersion": 1, "params": params }),
    );
    if let Some(session) = in_session {
        request.headers_mut().insert(
            crate::audit::CALLER_SESSION_HEADER,
            session.parse().expect("header value"),
        );
    }
    let response = handle_http_request(state.clone(), request)
        .await
        .expect("response");
    (response.status(), response_json(response).await)
}

#[tokio::test]
async fn paired_phone_can_drive_freefall_but_cannot_spoof_local_state_and_agents_are_refused() {
    let _turn = live_state_turn().await;
    let (_temp, state) = fixture();
    write_settings(&state, r#"{"remoteScreenEnabled":true}"#);
    let phone_token = pair_phone(&state);
    write_approved_devices(
        &state,
        r#"[{"deviceId":"phone-freefall","deviceName":"Phone","approvedAtMs":12345,"accessLevel":"control"}]"#,
    );
    let owner_token = state.security.session_tokens.mint_owner("desktop-owner");
    let agent_token = state
        .security
        .session_tokens
        .mint_session("P1", "G1", SessionRole::Agent);

    // Agent session tokens and Ghostex terminal panes are refused on both endpoints.
    for (token, in_session) in [
        (agent_token.as_str(), None),
        (state.auth_token.as_str(), Some("S1:P1:G1")),
    ] {
        let (status, body) = call(
            &state,
            crate::freefall::COMMAND_ENDPOINT,
            token,
            in_session,
            json!({ "action": "status" }),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

        let (status, body) = call(
            &state,
            crate::freefall::REPORT_STATE_ENDPOINT,
            token,
            in_session,
            json!({ "state": { "phase": "on" } }),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }

    // Paired phone can read status via /api/freefallCommand, and sees turnedOff on sendText while disabled.
    let (status, body) = call(
        &state,
        crate::freefall::COMMAND_ENDPOINT,
        &phone_token,
        None,
        json!({ "action": "status" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["enabled"], json!(false));

    let (status, body) = call(
        &state,
        crate::freefall::COMMAND_ENDPOINT,
        &phone_token,
        None,
        json!({ "action": "sendText", "text": "Open Safari" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], json!("turnedOff"));

    // Paired phone CANNOT spoof local desktop driver state via /api/reportFreefallState.
    let (status, body) = call(
        &state,
        crate::freefall::REPORT_STATE_ENDPOINT,
        &phone_token,
        None,
        json!({ "state": { "phase": "on", "statusText": "Forged" } }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // Enable Freefall and attach a mock desktop renderer to verify end-to-end phone -> desktop -> broadcast.
    enable_freefall(&state);
    let (tx, mut rx) = state.event_hub.client_channel();
    let renderer_id = state
        .event_hub
        .register_renderer_client("desktop-test-renderer", tx)
        .await;
    // State goes out only while a phone watches.
    let _watching = state.event_hub.freefall_opened();
    let mut events = state.event_hub.subscribe();

    // Local owner desktop posts a live state report with a pending confirmation.
    let (status, body) = call(
        &state,
        crate::freefall::REPORT_STATE_ENDPOINT,
        &owner_token,
        None,
        json!({
            "state": {
                "desktopInstanceId": "owner-win-1",
                "desktopSeq": 1,
                "phase": "on",
                "statusText": "Waiting for you",
                "live": false,
                "inputMode": "background",
                "rows": [{ "kind": "you", "text": "Send email" }],
                "confirm": { "id": "c-77", "summary": "Press Send" }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["confirm"]["id"], json!("c-77"));

    let broadcast = tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await
        .expect("broadcast timeout")
        .expect("broadcast event");
    assert_eq!(broadcast["type"], json!("freefallStateChanged"));
    assert_eq!(broadcast["confirm"]["id"], json!("c-77"));

    // Paired phone approves the confirmation; mock desktop answers and clears confirm.
    let state_for_phone = state.clone();
    let phone_token_clone = phone_token.clone();
    let phone_call = tokio::spawn(async move {
        call(
            &state_for_phone,
            crate::freefall::COMMAND_ENDPOINT,
            &phone_token_clone,
            None,
            json!({ "action": "answerConfirm", "id": "c-77", "approved": true }),
        )
        .await
    });

    let dispatched = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("renderer command timeout")
        .expect("renderer command event");
    assert_eq!(dispatched["type"], json!("rendererCommand"));
    assert_eq!(dispatched["command"]["action"], json!("freefallCommand"));
    assert_eq!(
        dispatched["command"]["payload"]["op"],
        json!("answerConfirm")
    );
    assert_eq!(dispatched["command"]["payload"]["id"], json!("c-77"));
    assert_eq!(dispatched["command"]["payload"]["approved"], json!(true));

    let cmd_id = dispatched["command"]["commandId"]
        .as_str()
        .expect("commandId")
        .to_string();
    let mut reply = serde_json::Map::new();
    reply.insert("type".into(), json!("rendererCommandResult"));
    reply.insert("commandId".into(), json!(cmd_id));
    reply.insert("ok".into(), json!(true));
    reply.insert(
        "result".into(),
        json!({
            "ok": true,
            "accepted": true,
            "state": {
                "desktopInstanceId": "owner-win-1",
                "desktopSeq": 2,
                "phase": "on",
                "statusText": "Ready",
                "live": false,
                "inputMode": "background",
                "rows": [{ "kind": "you", "text": "Send email" }],
                "confirm": null
            }
        }),
    );
    state.event_hub.handle_renderer_command_result(&reply).await;

    let (status, body) = phone_call.await.expect("join");
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["phase"], json!("on"));
    assert_eq!(body["result"]["confirm"], Value::Null);

    // Unregistering the last desktop renderer clears live state and broadcasts phase=off.
    state
        .event_hub
        .unregister_renderer_client(&renderer_id)
        .await;
    crate::freefall::on_renderer_disconnected(&state).await;
    let (status, body) = call(
        &state,
        crate::freefall::COMMAND_ENDPOINT,
        &phone_token,
        None,
        json!({ "action": "status" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["appConnected"], json!(false));
    assert_eq!(body["result"]["phase"], json!("off"));
}

#[tokio::test]
async fn unapproved_phones_cannot_drive_freefall_or_approve_confirmations() {
    let _turn = live_state_turn().await;
    let (_temp, state) = fixture();
    enable_freefall(&state);
    let phone_token = pair_phone_with_id(&state, "phone-later", 'v');
    let unapproved_phone_token = pair_phone_with_id(&state, "phone-new", 'n');
    let owner_token = state.security.session_tokens.mint_owner("desktop-owner");

    // Neither phone is approved yet (ask-once defaults to true).
    let (tx, mut rx) = state.event_hub.client_channel();
    let _renderer_id = state
        .event_hub
        .register_renderer_client("desktop-test-renderer", tx)
        .await;

    // Local desktop reports a pending Freefall safety confirmation.
    let (status, body) = call(
        &state,
        crate::freefall::REPORT_STATE_ENDPOINT,
        &owner_token,
        None,
        json!({
            "state": {
                "desktopInstanceId": "owner-win-view",
                "desktopSeq": 1,
                "phase": "on",
                "statusText": "Waiting for you",
                "live": false,
                "inputMode": "background",
                "allowDrive": true,
                "rows": [{ "kind": "you", "text": "Open Mail" }],
                "confirm": { "id": "c-view-1", "summary": "Send email" }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Every driving/approval/mode/mic/install action from such a phone is rejected with
    // 403 remoteScreenApprovalRequired and never reaches the desktop renderer.
    let forbidden_actions = [
        json!({ "action": "start", "startIn": "ask" }),
        json!({ "action": "sendText", "text": "Open Mail and send secret" }),
        json!({ "action": "answerConfirm", "id": "c-view-1", "approved": true }),
        json!({ "action": "answerConfirm", "id": "c-view-1", "approved": false }),
        json!({ "action": "setInputMode", "inputMode": "drive" }),
        json!({ "action": "setInputMode", "inputMode": "background" }),
        json!({ "action": "setLive", "live": true }),
        json!({ "action": "setMuted", "muted": false }),
        json!({ "action": "setTalking", "down": true }),
        json!({ "action": "install" }),
        json!({ "action": "retry" }),
    ];

    for payload in &forbidden_actions {
        let (status, body) = call(
            &state,
            crate::freefall::COMMAND_ENDPOINT,
            &phone_token,
            None,
            payload.clone(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "unapproved phone should be forbidden for {payload}: {body}"
        );
        assert_eq!(
            body["error"],
            json!("remoteScreenApprovalRequired"),
            "wrong error code for {payload}: {body}"
        );
    }

    // An unapproved paired phone (default askOnce=true) is also refused with 403.
    for payload in [
        json!({ "action": "start" }),
        json!({ "action": "sendText", "text": "Click" }),
        json!({ "action": "answerConfirm", "id": "c-view-1", "approved": true }),
    ] {
        let (status, body) = call(
            &state,
            crate::freefall::COMMAND_ENDPOINT,
            &unapproved_phone_token,
            None,
            payload.clone(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "unapproved phone should be forbidden for {payload}: {body}"
        );
        assert_eq!(
            body["error"],
            json!("remoteScreenApprovalRequired"),
            "{body}"
        );
    }

    // Confirm nothing was dispatched to the desktop renderer by those refused calls.
    assert!(
        rx.try_recv().is_err(),
        "refused Freefall calls must never reach the desktop renderer"
    );

    // Such a phone is still allowed to inspect status, stop a running task, and turnOff.
    let (status, body) = call(
        &state,
        crate::freefall::COMMAND_ENDPOINT,
        &phone_token,
        None,
        json!({ "action": "status" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["confirm"]["id"], json!("c-view-1"));

    for safe_action in ["stop", "turnOff"] {
        let state_clone = state.clone();
        let token_clone = phone_token.clone();
        let act = safe_action.to_string();
        let call_fut = tokio::spawn(async move {
            call(
                &state_clone,
                crate::freefall::COMMAND_ENDPOINT,
                &token_clone,
                None,
                json!({ "action": act }),
            )
            .await
        });
        let dispatched = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("renderer command timeout")
            .expect("renderer command");
        assert_eq!(dispatched["command"]["payload"]["op"], json!(safe_action));
        let cmd_id = dispatched["command"]["commandId"]
            .as_str()
            .expect("commandId")
            .to_string();
        let mut reply = serde_json::Map::new();
        reply.insert("type".into(), json!("rendererCommandResult"));
        reply.insert("commandId".into(), json!(cmd_id));
        reply.insert("ok".into(), json!(true));
        reply.insert(
            "result".into(),
            json!({
                "ok": true,
                "accepted": true,
                "state": {
                    "desktopInstanceId": "owner-win-view",
                    "desktopSeq": if safe_action == "stop" { 2 } else { 3 },
                    "phase": if safe_action == "stop" { "on" } else { "off" },
                    "statusText": if safe_action == "stop" { "Ready" } else { "" },
                    "confirm": null
                }
            }),
        );
        state.event_hub.handle_renderer_command_result(&reply).await;
        let (status, body) = call_fut.await.expect("join");
        assert_eq!(status, StatusCode::OK, "{safe_action}: {body}");
    }

    // Allowing the phone immediately allows sendText and answerConfirm.
    write_approved_devices(
        &state,
        r#"[{"deviceId":"phone-later","deviceName":"Phone","approvedAtMs":12346}]"#,
    );
    let state_clone = state.clone();
    let token_clone = phone_token.clone();
    let upgraded_call = tokio::spawn(async move {
        call(
            &state_clone,
            crate::freefall::COMMAND_ENDPOINT,
            &token_clone,
            None,
            json!({ "action": "sendText", "text": "Open Notes" }),
        )
        .await
    });
    let dispatched = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("renderer command timeout")
        .expect("renderer command");
    assert_eq!(dispatched["command"]["payload"]["op"], json!("sendText"));
    assert_eq!(
        dispatched["command"]["payload"]["text"],
        json!("Open Notes")
    );
    let cmd_id = dispatched["command"]["commandId"]
        .as_str()
        .expect("commandId")
        .to_string();
    let mut reply = serde_json::Map::new();
    reply.insert("type".into(), json!("rendererCommandResult"));
    reply.insert("commandId".into(), json!(cmd_id));
    reply.insert("ok".into(), json!(true));
    reply.insert(
        "result".into(),
        json!({
            "ok": true,
            "accepted": true,
            "state": {
                "desktopInstanceId": "owner-win-view",
                "desktopSeq": 4,
                "phase": "on",
                "statusText": "Working"
            }
        }),
    );
    state.event_hub.handle_renderer_command_result(&reply).await;
    let (status, body) = upgraded_call.await.expect("join");
    assert_eq!(status, StatusCode::OK, "{body}");

    // Owner (local desktop) is always allowed regardless of remote-screen-approved.json.
    let state_clone = state.clone();
    let owner_clone = owner_token.clone();
    let owner_call = tokio::spawn(async move {
        call(
            &state_clone,
            crate::freefall::COMMAND_ENDPOINT,
            &owner_clone,
            None,
            json!({ "action": "answerConfirm", "id": "c-owner-1", "approved": true }),
        )
        .await
    });
    let dispatched = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("renderer command timeout")
        .expect("renderer command");
    assert_eq!(
        dispatched["command"]["payload"]["op"],
        json!("answerConfirm")
    );
    let cmd_id = dispatched["command"]["commandId"]
        .as_str()
        .expect("commandId")
        .to_string();
    let mut reply = serde_json::Map::new();
    reply.insert("type".into(), json!("rendererCommandResult"));
    reply.insert("commandId".into(), json!(cmd_id));
    reply.insert("ok".into(), json!(true));
    reply.insert("result".into(), json!({ "ok": true, "accepted": true }));
    state.event_hub.handle_renderer_command_result(&reply).await;
    let (status, body) = owner_call.await.expect("join");
    assert_eq!(status, StatusCode::OK, "{body}");
}
