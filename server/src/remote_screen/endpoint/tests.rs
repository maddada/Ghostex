use axum::http::StatusCode;
use ghostex_gx_protocol::remote_screen::RemoteScreenAccessLevel;
use serde_json::{json, Map, Value};

use super::{
    start::{parse_requested_access, resolve_take_control},
    *,
};
use crate::{
    remote_screen::{approvals, gate, helper, mic, snapshot, windows},
    security::Principal,
    server::AppState,
};

#[test]
fn resolve_take_control_keeps_legacy_13_10_clients_taking_control() {
    // Legacy 13.10.0 phone sends neither `accessLevel` nor `takeControl` -> takes control.
    let legacy: Map<String, Value> = serde_json::from_value(json!({
        "maxPixels": 2073600,
        "deviceName": "Old Phone",
        "waitForApproval": true
    }))
    .unwrap();
    assert!(resolve_take_control(&legacy, None));

    // Explicit `takeControl: false` (modern phone / desktop initial join) does not steal control.
    let modern_join: Map<String, Value> = serde_json::from_value(json!({
        "maxPixels": 2073600,
        "takeControl": false
    }))
    .unwrap();
    assert!(!resolve_take_control(&modern_join, None));

    // Explicit `accessLevel: "view"` or `viewOnly: true` never steals control.
    let view_only: Map<String, Value> = serde_json::from_value(json!({
        "accessLevel": "view"
    }))
    .unwrap();
    assert!(!resolve_take_control(
        &view_only,
        Some(RemoteScreenAccessLevel::View)
    ));

    // Explicit `takeControl: true` steals control.
    let explicit_take: Map<String, Value> = serde_json::from_value(json!({
        "accessLevel": "control",
        "takeControl": true
    }))
    .unwrap();
    assert!(resolve_take_control(
        &explicit_take,
        Some(RemoteScreenAccessLevel::Control)
    ));
}

#[test]
fn parse_requested_access_handles_additive_and_legacy_params() {
    let empty = Map::new();
    assert_eq!(parse_requested_access(&empty).unwrap(), None);

    let mut view = Map::new();
    view.insert("accessLevel".into(), Value::from("view"));
    assert_eq!(
        parse_requested_access(&view).unwrap(),
        Some(RemoteScreenAccessLevel::View)
    );

    let mut legacy = Map::new();
    legacy.insert("viewOnly".into(), Value::Bool(true));
    assert_eq!(
        parse_requested_access(&legacy).unwrap(),
        Some(RemoteScreenAccessLevel::View)
    );

    let mut conflict = Map::new();
    conflict.insert("accessLevel".into(), Value::from("control"));
    conflict.insert("viewOnly".into(), Value::Bool(true));
    assert!(parse_requested_access(&conflict).is_err());

    let mut bad = Map::new();
    bad.insert("accessLevel".into(), Value::from("admin"));
    assert!(parse_requested_access(&bad).is_err());
}

async fn call_endpoint(
    state: &AppState,
    caller: &Principal,
    endpoint: &str,
    params: Value,
) -> (StatusCode, Value) {
    let resp = handle_remote_screen_http(
        state,
        caller,
        endpoint.to_string(),
        "req-1".to_string(),
        &json!({ "params": params }),
    )
    .await;
    let status = resp.response.status();
    let bytes = axum::body::to_bytes(resp.response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    (status, body)
}

#[tokio::test]
async fn endpoint_enforces_owner_only_access_updates_and_view_only_gates() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&paths),
        r#"{"remoteScreenEnabled":true,"remoteScreenAskOnce":true}"#,
    )
    .unwrap();
    let state = crate::server::tests::helpers::test_app_state(paths);
    let owner = Principal::Owner {
        device_id: "owner-mac".into(),
    };
    let local_agent = Principal::LocalAgent;
    let phone = Principal::Device {
        device_id: "phone-test-1".into(),
    };

    // 1. Unapproved phone asking with waitForApproval=false gets 202 pendingApproval with requestedAccessLevel.
    let (st, body) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({ "deviceName": "Test Phone", "accessLevel": "control", "waitForApproval": false }),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{body}");
    let approval_id = body["result"]["approvalId"].as_str().unwrap().to_string();
    assert_eq!(body["result"]["requestedAccessLevel"], "control");

    // 2. LocalAgent and Device MUST NOT approve or update accessLevel.
    let (st, _) = call_endpoint(
        &state,
        &local_agent,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "approvalId": approval_id, "decision": "always", "accessLevel": "control" }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "approvalId": approval_id, "decision": "always" }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 3. Owner answers Always allow narrowed to "view".
    let (st, body) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "approvalId": approval_id, "decision": "always", "accessLevel": "view" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["accessLevel"], "view");

    // 4. View-only phone cannot lock or switch displays.
    let (st, body) = call_endpoint(&state, &phone, REMOTE_SCREEN_LOCK_ENDPOINT, json!({})).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], "remoteScreenViewOnly");

    let (st, body) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_DISPLAYS_ENDPOINT,
        json!({ "id": 2 }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], "remoteScreenViewOnly");

    // 5. View-only phone explicitly requesting "control" triggers a new upgrade prompt.
    let (st, body) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({ "deviceName": "Test Phone", "accessLevel": "control", "waitForApproval": false }),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{body}");
    let upgrade_id = body["result"]["approvalId"].as_str().unwrap().to_string();
    assert_eq!(body["result"]["requestedAccessLevel"], "control");
    approvals::remove_pending(&upgrade_id);

    // 6. Owner updates stored device access directly via /api/remoteScreenApprove { deviceId, accessLevel }.
    let (st, body) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "deviceId": "phone-test-1", "accessLevel": "control" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["updated"], true);
    assert_eq!(body["result"]["device"]["accessLevel"], "control");

    // 7. View-only phone cannot lock via `/api/remoteScreenStop { lock: true }` either.
    let (st, _) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "deviceId": "phone-test-1", "accessLevel": "view" }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Downgrade phone back to view as owner, then verify lock: true on stop/leave is denied.
    let (st, _) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "deviceId": "phone-test-1", "accessLevel": "view" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, body) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_STOP_ENDPOINT,
        json!({ "lock": true }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["lockStatus"], "denied");
    assert_eq!(body["result"]["locked"], false);

    // 8. LocalAgent still cannot update device access.
    let (st, _) = call_endpoint(
        &state,
        &local_agent,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "deviceId": "phone-test-1", "accessLevel": "control" }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 9. Remote devices can read mic driver status, but CANNOT install or uninstall drivers.
    let (st, body) = call_endpoint(
        &state,
        &phone,
        mic::REMOTE_SCREEN_MIC_STATUS_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(body["result"]["platform"].is_string());

    let (st, _) = call_endpoint(
        &state,
        &phone,
        mic::REMOTE_SCREEN_MIC_INSTALL_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = call_endpoint(
        &state,
        &phone,
        mic::REMOTE_SCREEN_MIC_RELOAD_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = call_endpoint(
        &state,
        &phone,
        mic::REMOTE_SCREEN_MIC_UNINSTALL_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Local agents (token-file callers) MUST NOT be able to trigger root driver install/reload/uninstall prompts.
    let (st, _) = call_endpoint(
        &state,
        &Principal::LocalAgent,
        mic::REMOTE_SCREEN_MIC_INSTALL_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = call_endpoint(
        &state,
        &Principal::LocalAgent,
        mic::REMOTE_SCREEN_MIC_RELOAD_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = call_endpoint(
        &state,
        &Principal::LocalAgent,
        mic::REMOTE_SCREEN_MIC_UNINSTALL_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Session-only mic mute is host-only (Device -> 403; Owner with no active session -> 404).
    let (st, _) = call_endpoint(
        &state,
        &phone,
        mic::REMOTE_SCREEN_MIC_MUTE_ENDPOINT,
        json!({ "muted": false }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call_endpoint(
        &state,
        &owner,
        mic::REMOTE_SCREEN_MIC_MUTE_ENDPOINT,
        json!({ "muted": true }),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // LocalAgent reading the token file cannot trigger macOS
    // root admin install/uninstall prompts.
    let local_agent = Principal::LocalAgent;
    let (st, _) = call_endpoint(
        &state,
        &local_agent,
        mic::REMOTE_SCREEN_MIC_INSTALL_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call_endpoint(
        &state,
        &local_agent,
        mic::REMOTE_SCREEN_MIC_UNINSTALL_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 9b. View-only device cannot switch windows, and Session agents cannot call snapshot.
    let (st, body) = call_endpoint(
        &state,
        &phone,
        windows::REMOTE_SCREEN_WINDOWS_ENDPOINT,
        json!({ "windowId": 42 }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], "remoteScreenViewOnly");

    let agent_session = Principal::Session {
        project_id: "P1".into(),
        session_id: "S1".into(),
        role: crate::security::SessionRole::Agent,
    };
    let (st, _) = call_endpoint(
        &state,
        &agent_session,
        snapshot::REMOTE_SCREEN_SNAPSHOT_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Even a control-authorized device calling leave { lock: true } when
    // no session/lease is active must skip locking (never lock the Mac on an already-ended
    // screen), while a view-only device still receives denied (checked at step 7 above).
    let (st, _) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "deviceId": "phone-test-1", "accessLevel": "control" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, leave_body) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_LEAVE_ENDPOINT,
        json!({ "leaseId": "already-gone", "lock": true }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{leave_body}");
    assert_eq!(leave_body["result"]["left"], false);
    assert_eq!(leave_body["result"]["lockStatus"], "skipped");

    // 10. Revoke clears the device, and status_json deserializes cleanly into gx-protocol.
    let (st, body) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_REVOKE_ENDPOINT,
        json!({ "deviceId": "phone-test-1" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["removed"], true);

    let wire = status_json(&state);
    // The phone says held input is let go only when the computer says it does (proxy.rs).
    assert_eq!(wire["inputReleaseAfterMs"], json!(3000));
    assert!(wire.get("macosVersion").is_some());
    assert!(wire.get("persistentContentCapture").is_some());
    // The phone's locked card names Keep the screen from locking only while it is off.
    assert_eq!(wire["keepsScreenUnlocked"], json!(false));
    let parsed: ghostex_gx_protocol::remote_screen::RemoteScreenStatus =
        serde_json::from_value(wire).expect("status_json must parse as RemoteScreenStatus");
    assert!(parsed.enabled);
    assert_eq!(
        parsed.idle_timeout_secs,
        Some(gate::DEFAULT_IDLE_TIMEOUT_SECS)
    );
    assert!(!parsed.clipboard_enabled);
    assert!(!parsed.mic_enabled);
    assert!(parsed.mic_driver.is_some());
    assert!(!parsed.lock_on_end_enabled);
    assert_eq!(
        parsed.notification_target_mode.as_deref(),
        Some("windowOnly")
    );
    assert!(!parsed.window_scope_locked);
}

#[cfg(unix)]
#[tokio::test]
async fn displays_switch_starts_and_upgrades_writable_helper_while_list_stays_read_only() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let log_file = temp.path().join("display-launches.jsonl");
    if std::env::var_os("GX_TEST_DISPLAY_SWITCH_CHILD").is_none() {
        let stub = temp.path().join("fake-screen-displays");
        std::fs::write(
                &stub,
                r#"#!/usr/bin/python3
import http.server, json, os, sys
argv = sys.argv[1:]
port = int(next(a.split('=')[1] for a in argv if a.startswith('--port=')))
read_only = '--read-only=true' in argv
locked = '--allow-display-switch=false' in argv
with open(os.environ['GX_TEST_LAUNCH_LOG'], 'a') as f:
    f.write(json.dumps(argv) + '\n')
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_GET(self):
        if self.path == '/displays':
            body = json.dumps({"selected": 1, "available": [{"id": 1, "name": "Main"}, {"id": 2, "name": "Side"}]}).encode()
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(200)
            self.end_headers()
    def do_POST(self):
        length = int(self.headers.get('Content-Length', '0'))
        raw = self.rfile.read(length) if length > 0 else b'{}'
        if self.path == '/displays':
            if read_only:
                msg = b'view-only session cannot switch displays'
                self.send_response(403)
                self.send_header('Content-Length', str(len(msg)))
                self.end_headers()
                self.wfile.write(msg)
                return
            if locked:
                body = json.dumps({"ok": False, "error": "scopeUpgradeRequired"}).encode()
                self.send_response(403)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Length', str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            req = json.loads(raw.decode() or '{}')
            body = json.dumps({"ok": True, "selected": req.get("id", 1)}).encode()
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(200)
        self.end_headers()
http.server.HTTPServer(('127.0.0.1', port), H).serve_forever()
"#,
            )
            .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GHOSTEX_HOME", temp.path())
                .env("GHOSTEX_SCREEN_HELPER", &stub)
                .env("GX_TEST_LAUNCH_LOG", &log_file)
                .env("GX_TEST_DISPLAY_SWITCH_CHILD", "1")
                .arg("--exact")
                .arg("remote_screen::endpoint::tests::displays_switch_starts_and_upgrades_writable_helper_while_list_stays_read_only")
                .arg("--nocapture")
                .output()
                .unwrap();
        assert!(
            out.status.success(),
            "child test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }

    let paths = crate::paths::get_gxserver_paths(Some(
        std::env::var_os("GHOSTEX_HOME")
            .map(std::path::PathBuf::from)
            .unwrap(),
    ));
    let launch_log = std::path::PathBuf::from(std::env::var_os("GX_TEST_LAUNCH_LOG").unwrap());
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&paths),
        r#"{"remoteScreenEnabled":true,"remoteScreenAgentAccess":true}"#,
    )
    .unwrap();
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let owner = Principal::Owner {
        device_id: "owner-mac".into(),
    };
    let agent = Principal::Session {
        project_id: "P1".into(),
        session_id: "S1".into(),
        role: crate::security::SessionRole::Agent,
    };

    let read_launches = || -> Vec<Vec<String>> {
        std::fs::read_to_string(&launch_log)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    };

    // 1. Listing displays on a cold start stays read-only and reports agentActive for the host bar.
    let (st, body) =
        call_endpoint(&state, &owner, REMOTE_SCREEN_DISPLAYS_ENDPOINT, json!({})).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["selected"], 1);
    let launches = read_launches();
    assert_eq!(launches.len(), 1);
    assert!(launches[0].contains(&"--read-only=true".to_string()));

    // While an agent helper runs with no human viewers, status exposes agentActive=true so
    // the desktop keeps the shared bar and Stop sharing visible, while running/viewers stay empty.
    let st_read_only = status_json(&state);
    let parsed_ro: ghostex_gx_protocol::remote_screen::RemoteScreenStatus =
        serde_json::from_value(st_read_only).unwrap();
    assert!(!parsed_ro.running);
    assert!(parsed_ro.viewers.is_empty());
    assert_eq!(parsed_ro.viewer_count, 0);
    assert!(parsed_ro.agent_active);
    assert!(!parsed_ro.agent_controlling);

    // 2. Switching displays upgrades the warm read-only helper to writable and succeeds.
    let (st, body) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_DISPLAYS_ENDPOINT,
        json!({ "id": 2 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["selected"], 2);
    let launches = read_launches();
    assert_eq!(launches.len(), 2);
    assert!(launches[1].contains(&"--read-only=false".to_string()));
    let parsed_ctrl: ghostex_gx_protocol::remote_screen::RemoteScreenStatus =
        serde_json::from_value(status_json(&state)).unwrap();
    assert!(!parsed_ctrl.running);
    assert!(parsed_ctrl.agent_active);
    assert!(parsed_ctrl.agent_controlling);

    // Owner clicking Stop sharing on the bar stops the agent helper and clears agentActive.
    let (st, _) = call_endpoint(&state, &owner, REMOTE_SCREEN_STOP_ENDPOINT, json!({})).await;
    assert_eq!(st, StatusCode::OK);
    let parsed_stopped: ghostex_gx_protocol::remote_screen::RemoteScreenStatus =
        serde_json::from_value(status_json(&state)).unwrap();
    assert!(!parsed_stopped.agent_active);
    assert!(!parsed_stopped.agent_controlling);

    // 3. Cold-start display switch from an agent starts a writable helper directly and succeeds.
    let (st, body) = call_endpoint(
        &state,
        &agent,
        REMOTE_SCREEN_DISPLAYS_ENDPOINT,
        json!({ "id": 2 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["selected"], 2);
    let launches = read_launches();
    assert_eq!(launches.len(), 3);
    assert!(launches[2].contains(&"--read-only=false".to_string()));
    assert!(helper::stop());

    // 4. Locked single-window view-only session still refuses display switch without upgrading.
    let _join = helper::start_viewer(
        &paths,
        helper::StartOptions {
            granted_access_level: RemoteScreenAccessLevel::View,
            want_control: false,
            take_control: false,
            is_device_principal: true,
            file_transfers: false,
            sound: false,
            clipboard_setting: Some(false),
            mic: false,
            idle_timeout: std::time::Duration::from_secs(90),
            display: None,
            window_id: Some(77),
            lock_window_scope: true,
            max_pixels: Some(1_280_000),
            viewer_device_id: Some("phone-locked".into()),
            viewer_name: Some("Phone".into()),
            replace_lease_id: None,
        },
        None,
        0,
    )
    .await
    .unwrap();
    let (st, body) = call_endpoint(
        &state,
        &agent,
        REMOTE_SCREEN_DISPLAYS_ENDPOINT,
        json!({ "id": 2 }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], "remoteScreenScopeLocked");
    assert_eq!(read_launches().len(), 4);
    assert!(helper::stop());

    // 5. Allow-once live lease keeps permission across same-session Save data / window switch
    // restarts without re-prompting the Mac, and never widens View -> Control or works after stop.
    let phone_once = Principal::Device {
        device_id: "phone-once-1".into(),
    };
    let other_phone = Principal::Device {
        device_id: "phone-other-2".into(),
    };
    assert!(approvals::approved_device(&paths, "phone-once-1").is_none());

    // 5a. Admitted once with Control (simulating Allow once -> live Control lease, not in approved_devices).
    let join_ctrl = helper::start_viewer(
        &paths,
        helper::StartOptions {
            granted_access_level: RemoteScreenAccessLevel::Control,
            want_control: true,
            take_control: true,
            is_device_principal: true,
            file_transfers: true,
            sound: false,
            clipboard_setting: Some(false),
            mic: false,
            idle_timeout: std::time::Duration::from_secs(90),
            display: None,
            window_id: Some(5),
            lock_window_scope: true,
            max_pixels: Some(1920 * 1080),
            viewer_device_id: Some("phone-once-1".into()),
            viewer_name: Some("Phone Once".into()),
            replace_lease_id: None,
        },
        None,
        0,
    )
    .await
    .unwrap();
    // Save data resize with live leaseId succeeds immediately without Mac approval.
    let (st, resized) = call_endpoint(
        &state,
        &phone_once,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Phone Once",
            "accessLevel": "control",
            "takeControl": true,
            "leaseId": join_ctrl.control.lease_id,
            "windowId": 5,
            "lockWindowScope": true,
            "maxPixels": 1280 * 720,
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resized}");
    assert_eq!(resized["result"]["grantedAccessLevel"], "control");
    assert_eq!(resized["result"]["hasControl"], true);
    let next_lease_id = resized["result"]["leaseId"].as_str().unwrap().to_string();

    // Switching to another window with the updated leaseId also succeeds without re-prompting.
    let (st, switched) = call_endpoint(
        &state,
        &phone_once,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Phone Once",
            "accessLevel": "control",
            "takeControl": true,
            "leaseId": next_lease_id,
            "windowId": 6,
            "lockWindowScope": true,
            "maxPixels": 1280 * 720,
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{switched}");
    assert_eq!(switched["result"]["windowId"], 6);
    assert_eq!(switched["result"]["grantedAccessLevel"], "control");
    let switched_lease_id = switched["result"]["leaseId"].as_str().unwrap().to_string();

    // A different device cannot borrow phone-once-1's leaseId.
    let (st, other_body) = call_endpoint(
        &state,
        &other_phone,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Other Phone",
            "accessLevel": "control",
            "takeControl": false,
            "leaseId": switched_lease_id,
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{other_body}");
    approvals::remove_pending(other_body["result"]["approvalId"].as_str().unwrap());
    assert!(helper::stop());

    // Once the session ends, phone-once-1 must ask the Mac again.
    let (st, after_stop) = call_endpoint(
        &state,
        &phone_once,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Phone Once",
            "accessLevel": "control",
            "takeControl": false,
            "leaseId": switched_lease_id,
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{after_stop}");
    approvals::remove_pending(after_stop["result"]["approvalId"].as_str().unwrap());

    // 5b. Admitted once with View only: Save data / window switch keeps View with no prompt,
    // while asking for Control MUST still prompt the Mac (never widens).
    let join_view = helper::start_viewer(
        &paths,
        helper::StartOptions {
            granted_access_level: RemoteScreenAccessLevel::View,
            want_control: false,
            take_control: false,
            is_device_principal: true,
            file_transfers: false,
            sound: false,
            clipboard_setting: Some(false),
            mic: false,
            idle_timeout: std::time::Duration::from_secs(90),
            display: None,
            window_id: Some(5),
            lock_window_scope: true,
            max_pixels: Some(1920 * 1080),
            viewer_device_id: Some("phone-once-1".into()),
            viewer_name: Some("Phone Once".into()),
            replace_lease_id: None,
        },
        None,
        0,
    )
    .await
    .unwrap();
    let (st, view_resized) = call_endpoint(
        &state,
        &phone_once,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Phone Once",
            "accessLevel": "view",
            "takeControl": false,
            "leaseId": join_view.control.lease_id,
            "windowId": 5,
            "lockWindowScope": true,
            "maxPixels": 1280 * 720,
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{view_resized}");
    assert_eq!(view_resized["result"]["grantedAccessLevel"], "view");
    assert_eq!(view_resized["result"]["hasControl"], false);
    let view_lease_2 = view_resized["result"]["leaseId"]
        .as_str()
        .unwrap()
        .to_string();

    // Trying to widen View -> Control MUST still ask the Mac owner.
    let (st, widen_body) = call_endpoint(
        &state,
        &phone_once,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Phone Once",
            "accessLevel": "control",
            "takeControl": true,
            "leaseId": view_lease_2,
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{widen_body}");
    assert_eq!(widen_body["result"]["requestedAccessLevel"], "control");
    approvals::remove_pending(widen_body["result"]["approvalId"].as_str().unwrap());
    assert!(helper::stop());
}

#[cfg(unix)]
#[tokio::test]
async fn locked_host_refuses_snapshot_windows_screenshot_input_and_confirms_lock_receipts() {
    if std::env::var_os("GX_TEST_LOCKED_CALLERS_CHILD").is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GX_TEST_LOCKED_CALLERS_CHILD", "1")
                .env("GX_TEST_SCREEN_LOCKED", "1")
                .arg("--exact")
                .arg("remote_screen::endpoint::tests::locked_host_refuses_snapshot_windows_screenshot_input_and_confirms_lock_receipts")
                .arg("--nocapture")
                .output()
                .unwrap();
        assert!(
            out.status.success(),
            "child test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }

    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    std::fs::write(
            crate::shared_settings_file::shared_settings_path(&paths),
            r#"{"remoteScreenEnabled":true,"remoteScreenAgentAccess":true,"remoteScreenLockOnEnd":true}"#,
        )
        .unwrap();
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let owner = Principal::Owner {
        device_id: "owner-mac".into(),
    };
    let phone = Principal::Device {
        device_id: "phone-ctrl-lock".into(),
    };
    let _lease_guard = helper::install_test_device_lease(
        &paths,
        "phone-ctrl-lock",
        RemoteScreenAccessLevel::Control,
    );

    // 1. Status reports locked: true.
    let status = status_json(&state);
    assert_eq!(status["locked"], true);

    // 2. Heartbeat reports locked: true.
    let (st, hb) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_HEARTBEAT_ENDPOINT,
        json!({ "leaseId": "test-lease-1" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{hb}");
    assert_eq!(hb["result"]["locked"], true);

    // 3. Switch entry reports locked: true and ready: false.
    let mut entry_params = Map::new();
    entry_params.insert("action".into(), json!("entry"));
    let entry = crate::remote_screen::switch::dispatch(&state, &phone, &entry_params)
        .await
        .unwrap();
    assert_eq!(entry["locked"], true);
    assert_eq!(entry["ready"], false);

    // 4. Snapshot and windows listing are refused with 423 remoteScreenLocked (no PNG leaked).
    let (st, snap) = call_endpoint(
        &state,
        &owner,
        snapshot::REMOTE_SCREEN_SNAPSHOT_ENDPOINT,
        json!({ "windowId": 77 }),
    )
    .await;
    assert_eq!(st, StatusCode::LOCKED, "{snap}");
    assert_eq!(snap["error"], "remoteScreenLocked");

    let (st, wins) = call_endpoint(
        &state,
        &owner,
        windows::REMOTE_SCREEN_WINDOWS_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::LOCKED, "{wins}");
    assert_eq!(wins["error"], "remoteScreenLocked");

    // 5. Agent screenshot and input are refused with 423 remoteScreenLocked.
    let (st, shot) =
        call_endpoint(&state, &owner, REMOTE_SCREEN_SCREENSHOT_ENDPOINT, json!({})).await;
    assert_eq!(st, StatusCode::LOCKED, "{shot}");
    assert_eq!(shot["error"], "remoteScreenLocked");

    let (st, inp) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_INPUT_ENDPOINT,
        json!({ "actions": [] }),
    )
    .await;
    assert_eq!(st, StatusCode::LOCKED, "{inp}");
    assert_eq!(inp["error"], "remoteScreenLocked");

    // 6. Direct /api/remoteScreenLock confirms alreadyLocked without re-triggering OS lock.
    let (st, lock_resp) =
        call_endpoint(&state, &phone, REMOTE_SCREEN_LOCK_ENDPOINT, json!({})).await;
    assert_eq!(st, StatusCode::OK, "{lock_resp}");
    assert_eq!(lock_resp["result"]["lockStatus"], "alreadyLocked");
    assert_eq!(lock_resp["result"]["locked"], true);

    // 7. Lock-on-end via /api/remoteScreenLeave { lock: true } confirms alreadyLocked receipt.
    let (st, leave_resp) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_LEAVE_ENDPOINT,
        json!({ "leaseId": "test-lease-1", "lock": true }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{leave_resp}");
    assert_eq!(leave_resp["result"]["left"], true);
    assert_eq!(leave_resp["result"]["lockStatus"], "alreadyLocked");
    assert_eq!(leave_resp["result"]["locked"], true);
}

#[cfg(unix)]
#[tokio::test]
async fn sharing_epoch_fences_off_on_across_all_approval_and_grant_paths() {
    // Isolate process-global `PENDING` and `RUNNING` statics from parallel tests at epoch 0.
    if std::env::var_os("GX_TEST_SHARING_EPOCH_CHILD").is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GX_TEST_SHARING_EPOCH_CHILD", "1")
                .arg("--exact")
                .arg("remote_screen::endpoint::tests::sharing_epoch_fences_off_on_across_all_approval_and_grant_paths")
                .arg("--nocapture")
                .output()
                .unwrap();
        assert!(
            out.status.success(),
            "child test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }

    let _unlocked = crate::remote_screen::lock::set_test_locked_override(false);
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    let settings_path = crate::shared_settings_file::shared_settings_path(&paths);

    let save_sharing = |on: bool| {
        let body = json!({
            "remoteScreenEnabled": on,
            "remoteScreenAgentAccess": true,
            "remoteScreenFileTransfer": true,
            "remoteScreenMic": true,
        });
        ghostex_paths::settings_file::save(
            &settings_path,
            serde_json::to_vec(&body).unwrap().as_slice(),
        )
        .unwrap();
    };
    let cycle_off_on = || -> u64 {
        save_sharing(false);
        save_sharing(true);
        approvals::generation(&paths)
    };

    save_sharing(true);
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let owner = Principal::Owner {
        device_id: "owner-mac".into(),
    };
    let phone = Principal::Device {
        device_id: "phone-epoch-1".into(),
    };
    let allow_once_phone = Principal::Device {
        device_id: "phone-once-epoch".into(),
    };
    let agent = Principal::Session {
        project_id: "P1".into(),
        session_id: "S1".into(),
        role: crate::security::SessionRole::Agent,
    };

    // 1. Upstream path + desktop request card: off/on between request and answer invalidates
    // stale sharingEpoch answers and rejects malformed sharingEpoch, while legacy omission on
    // a current-epoch request keeps working.
    let epoch0 = status_json(&state)["sharingEpoch"].as_u64().unwrap();
    let (st, req0) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Epoch Phone",
            "accessLevel": "control",
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{req0}");
    let approval_id0 = req0["result"]["approvalId"].as_str().unwrap().to_string();
    assert_eq!(req0["result"]["sharingEpoch"].as_u64(), Some(epoch0));

    // Malformed sharingEpoch -> 400 badRequest (never downgraded to legacy omission).
    let (st, bad) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({
            "approvalId": approval_id0,
            "decision": "always",
            "sharingEpoch": "stale"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}");
    assert_eq!(bad["error"], "badRequest");

    // Switch sharing OFF then ON -> epoch advances; old card answer MUST NOT count.
    let epoch1 = cycle_off_on();
    assert_eq!(epoch1, epoch0 + 1);
    let (st, stale_ans) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({
            "approvalId": approval_id0,
            "decision": "always",
            "accessLevel": "control",
            "sharingEpoch": epoch0
        }),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{stale_ans}");
    assert!(approvals::approved_device(&paths, "phone-epoch-1").is_none());

    // Legacy client omitting sharingEpoch on a fresh epoch1 request still works (View grant).
    let (st, req1) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Epoch Phone",
            "accessLevel": "control",
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{req1}");
    let approval_id1 = req1["result"]["approvalId"].as_str().unwrap().to_string();
    let (st, legacy_ok) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({
            "approvalId": approval_id1,
            "decision": "always",
            "accessLevel": "view"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_ok}");
    assert_eq!(
        approvals::approved_device(&paths, "phone-epoch-1")
            .unwrap()
            .access_level,
        RemoteScreenAccessLevel::View
    );

    // 2. Settings access-level change (`deviceId` + `accessLevel`) obeys sharingEpoch.
    let epoch2 = cycle_off_on();
    assert_eq!(epoch2, epoch1 + 1);
    let (st, stale_upgrade) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({
            "deviceId": "phone-epoch-1",
            "accessLevel": "control",
            "sharingEpoch": epoch1
        }),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{stale_upgrade}");
    assert_eq!(
        approvals::approved_device(&paths, "phone-epoch-1")
            .unwrap()
            .access_level,
        RemoteScreenAccessLevel::View
    );
    let (st, fresh_upgrade) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({
            "deviceId": "phone-epoch-1",
            "accessLevel": "control",
            "sharingEpoch": epoch2
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{fresh_upgrade}");
    assert_eq!(
        approvals::approved_device(&paths, "phone-epoch-1")
            .unwrap()
            .access_level,
        RemoteScreenAccessLevel::Control
    );
    // Omitting sharingEpoch (cleared while Settings refreshes after toggle) also works.
    let (st, omitted_epoch_change) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "deviceId": "phone-epoch-1", "accessLevel": "view" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{omitted_epoch_change}");
    let (st, restore_control) = call_endpoint(
        &state,
        &owner,
        REMOTE_SCREEN_APPROVE_ENDPOINT,
        json!({ "deviceId": "phone-epoch-1", "accessLevel": "control" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{restore_control}");

    // 3. "Allow once" live lease, Take control, Snapshot, Single window, File transfer
    // ticket, and Microphone mute: a lease minted in epoch2 must NOT survive an off/on cycle
    // to epoch3 even without a watcher tick.
    let _lease_guard = helper::install_test_device_lease(
        &paths,
        "phone-once-epoch",
        RemoteScreenAccessLevel::Control,
    );
    assert_eq!(
        helper::live_lease_granted_access("phone-once-epoch", "test-lease-1"),
        Some(RemoteScreenAccessLevel::Control)
    );
    assert!(
        windows::authorize_screen_caller(&paths, &allow_once_phone, false, Some(epoch2)).is_ok()
    );

    let epoch3 = cycle_off_on();
    assert_eq!(epoch3, epoch2 + 1);

    // 3a. "Allow once" lease is purged across off/on (cannot bypass ask-once on restart).
    assert_eq!(
        helper::live_lease_granted_access("phone-once-epoch", "test-lease-1"),
        None
    );
    let (st, stale_start) = call_endpoint(
        &state,
        &allow_once_phone,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Once Phone",
            "leaseId": "test-lease-1",
            "sharingEpoch": epoch2,
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{stale_start}");
    assert_eq!(stale_start["error"], "remoteScreenOff");

    let (st, legacy_once_restart) = call_endpoint(
        &state,
        &allow_once_phone,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({
            "deviceName": "Once Phone",
            "leaseId": "test-lease-1",
            "waitForApproval": false
        }),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{legacy_once_restart}");
    approvals::remove_pending(
        legacy_once_restart["result"]["approvalId"]
            .as_str()
            .unwrap(),
    );

    // 3b. File transfer & WebSocket proxy ticket from epoch2 is invalidated after off/on.
    {
        let _g = helper::install_test_device_lease(
            &paths,
            "phone-once-epoch",
            RemoteScreenAccessLevel::Control,
        );
        let _epoch4 = cycle_off_on();
        assert!(helper::resolve_ticket("test-ticket-1").is_none());
    }

    // 3c. Take control: stale sharingEpoch -> 403 remoteScreenOff; legacy omission on a
    // pre-off/on lease -> 404 notFound because the lease was pruned on epoch change.
    let epoch4 = approvals::generation(&paths);
    let _ctrl_guard = helper::install_test_device_lease(
        &paths,
        "phone-once-epoch",
        RemoteScreenAccessLevel::Control,
    );
    let epoch5 = cycle_off_on();
    assert_eq!(epoch5, epoch4 + 1);
    let (st, stale_ctrl) = call_endpoint(
        &state,
        &allow_once_phone,
        REMOTE_SCREEN_CONTROL_ENDPOINT,
        json!({ "action": "acquire", "leaseId": "test-lease-1", "sharingEpoch": epoch4 }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{stale_ctrl}");
    assert_eq!(stale_ctrl["error"], "remoteScreenOff");

    let (st, legacy_stale_ctrl) = call_endpoint(
        &state,
        &allow_once_phone,
        REMOTE_SCREEN_CONTROL_ENDPOINT,
        json!({ "action": "acquire", "leaseId": "test-lease-1" }),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{legacy_stale_ctrl}");

    // 3d. Snapshot & Single window: stale epoch -> 403 remoteScreenOff; Allow-once phone
    // omitting epoch after off/on -> 403 remoteScreenApprovalRequired; approved legacy phone
    // omitting epoch -> authorized.
    let _snap_guard = helper::install_test_device_lease(
        &paths,
        "phone-once-epoch",
        RemoteScreenAccessLevel::Control,
    );
    let epoch6 = cycle_off_on();
    assert_eq!(epoch6, epoch5 + 1);
    let (st, stale_snap) = call_endpoint(
        &state,
        &owner,
        snapshot::REMOTE_SCREEN_SNAPSHOT_ENDPOINT,
        json!({ "windowId": 1, "sharingEpoch": epoch5 }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{stale_snap}");
    assert_eq!(stale_snap["error"], "remoteScreenOff");

    let (st, once_snap) = call_endpoint(
        &state,
        &allow_once_phone,
        snapshot::REMOTE_SCREEN_SNAPSHOT_ENDPOINT,
        json!({ "windowId": 1 }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{once_snap}");
    assert_eq!(once_snap["error"], "remoteScreenApprovalRequired");

    let (st, stale_win) = call_endpoint(
        &state,
        &owner,
        windows::REMOTE_SCREEN_WINDOWS_ENDPOINT,
        json!({ "windowId": 1, "sharingEpoch": epoch5 }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{stale_win}");
    assert_eq!(stale_win["error"], "remoteScreenOff");

    let (st, once_win) = call_endpoint(
        &state,
        &allow_once_phone,
        windows::REMOTE_SCREEN_WINDOWS_ENDPOINT,
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{once_win}");
    assert_eq!(once_win["error"], "remoteScreenApprovalRequired");

    // Legacy approved phone omitting sharingEpoch stays authorized at current epoch6.
    assert_eq!(
        windows::authorize_screen_caller(&paths, &phone, false, None).unwrap(),
        epoch6
    );

    // 3e. Microphone mute: stale epoch -> 403 remoteScreenOff; omitting epoch after off/on
    // -> 404 notFound (stale session pruned).
    let _mic_guard = helper::install_test_device_lease(
        &paths,
        "phone-once-epoch",
        RemoteScreenAccessLevel::Control,
    );
    let epoch7 = cycle_off_on();
    assert_eq!(epoch7, epoch6 + 1);
    let (st, stale_mic) = call_endpoint(
        &state,
        &owner,
        mic::REMOTE_SCREEN_MIC_MUTE_ENDPOINT,
        json!({ "muted": false, "sharingEpoch": epoch6 }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{stale_mic}");
    assert_eq!(stale_mic["error"], "remoteScreenOff");

    let (st, pruned_mic) = call_endpoint(
        &state,
        &owner,
        mic::REMOTE_SCREEN_MIC_MUTE_ENDPOINT,
        json!({ "muted": false }),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{pruned_mic}");

    // 3f. Agent access (screenshot, wait, input, displays): stale epoch6 rejected with
    // 403 remoteScreenOff, malformed rejected with 400 badRequest.
    for (ep, payload) in [
        (
            REMOTE_SCREEN_SCREENSHOT_ENDPOINT,
            json!({ "sharingEpoch": epoch6 }),
        ),
        (
            REMOTE_SCREEN_WAIT_ENDPOINT,
            json!({ "sharingEpoch": epoch6 }),
        ),
        (
            REMOTE_SCREEN_INPUT_ENDPOINT,
            json!({ "actions": [], "sharingEpoch": epoch6 }),
        ),
        (
            REMOTE_SCREEN_DISPLAYS_ENDPOINT,
            json!({ "sharingEpoch": epoch6 }),
        ),
    ] {
        let (st, resp) = call_endpoint(&state, &agent, ep, payload).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{ep}: {resp}");
        assert_eq!(resp["error"], "remoteScreenOff", "{ep}: {resp}");
    }
    let (st, bad_agent) = call_endpoint(
        &state,
        &agent,
        REMOTE_SCREEN_SCREENSHOT_ENDPOINT,
        json!({ "sharingEpoch": -1 }),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_agent}");
    assert_eq!(bad_agent["error"], "badRequest");
}

#[cfg(unix)]
#[tokio::test]
async fn new_start_and_data_refused_while_files_unreadable_while_open_heartbeat_survives_hiccup() {
    use std::os::unix::fs::PermissionsExt as _;

    if std::env::var_os("GX_TEST_UNREADABLE_START_CHILD").is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GX_TEST_UNREADABLE_START_CHILD", "1")
                .arg("--exact")
                .arg("remote_screen::endpoint::tests::new_start_and_data_refused_while_files_unreadable_while_open_heartbeat_survives_hiccup")
                .output()
                .unwrap();
        assert!(
            out.status.success(),
            "child unreadable-start test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }

    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
    let offs_path = state
        .paths
        .app_config_dir
        .join("native-sidebar-settings.json.offs");
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#).unwrap();
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":false}"#)
        .unwrap();
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#).unwrap();

    let owner = Principal::Owner {
        device_id: "mac-owner".into(),
    };
    let phone = Principal::Device {
        device_id: "phone-always-1".into(),
    };

    // Approve the phone as Always allow so it needs no prompt to start.
    let (st, pending) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({ "deviceName": "Phone", "accessLevel": "control", "waitForApproval": false }),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{pending}");
    let approval_id = pending["result"]["approvalId"].as_str().unwrap();
    let (st, _) = call_endpoint(
            &state,
            &owner,
            REMOTE_SCREEN_APPROVE_ENDPOINT,
            json!({ "approvalId": approval_id, "decision": "always", "accessLevel": "control", "sharingEpoch": 1 }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // Warm healthy read, then switch sharing OFF and make BOTH files unreadable while no
    // session is open.
    assert_eq!(
        approvals::check_sharing_strict(&state.paths, Some(1)),
        Ok(1)
    );
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":false}"#)
        .unwrap();
    std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
    std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o000)).unwrap();

    // A new start (with or without sharingEpoch), window list, snapshot, and agent screenshot
    // MUST all be refused while the files are unreadable.
    for (ep, body) in [
        (
            REMOTE_SCREEN_START_ENDPOINT,
            json!({ "deviceName": "Phone", "accessLevel": "control" }),
        ),
        (
            REMOTE_SCREEN_START_ENDPOINT,
            json!({ "deviceName": "Phone", "accessLevel": "control", "sharingEpoch": 1 }),
        ),
        (windows::REMOTE_SCREEN_WINDOWS_ENDPOINT, json!({})),
        (
            snapshot::REMOTE_SCREEN_SNAPSHOT_ENDPOINT,
            json!({ "displayId": 1 }),
        ),
        (REMOTE_SCREEN_SCREENSHOT_ENDPOINT, json!({})),
        (
            REMOTE_SCREEN_HEARTBEAT_ENDPOINT,
            json!({ "sharingEpoch": 1 }),
        ),
    ] {
        let (st, resp) = call_endpoint(&state, &phone, ep, body).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{ep} must refuse when files are unreadable and no session is open: {resp}"
        );
        assert_eq!(resp["error"], "remoteScreenOff", "{ep}: {resp}");
    }

    // Restore files, turn sharing back ON (epoch 2), and install an already-open session.
    std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#).unwrap();
    assert_eq!(
        approvals::check_sharing_strict(&state.paths, Some(2)),
        Ok(2)
    );
    let _open = helper::install_test_device_lease(
        &state.paths,
        "phone-always-1",
        RemoteScreenAccessLevel::Control,
    );

    // During a brief settings read hiccup while the session IS open, the open session's
    // heartbeat (both new phone with `sharingEpoch: 2` and legacy phone omitting it) still
    // succeeds, while a stale-epoch heartbeat (`sharingEpoch: 1`) is rejected without
    // resetting the grace clock, and a new start is still refused.
    std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let (st, hb_ok) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_HEARTBEAT_ENDPOINT,
        json!({ "leaseId": "test-lease-1", "sharingEpoch": 2 }),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "open-session heartbeat should survive hiccup: {hb_ok}"
    );

    let (st, hb_legacy) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_HEARTBEAT_ENDPOINT,
        json!({ "leaseId": "test-lease-1" }),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "legacy open-session heartbeat should survive hiccup: {hb_legacy}"
    );

    let (st, hb_stale) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_HEARTBEAT_ENDPOINT,
        json!({ "leaseId": "test-lease-1", "sharingEpoch": 1 }),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{hb_stale}");

    let (st, start_refused) = call_endpoint(
        &state,
        &phone,
        REMOTE_SCREEN_START_ENDPOINT,
        json!({ "deviceName": "Phone", "accessLevel": "control", "sharingEpoch": 2 }),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "new start must stay refused during hiccup: {start_refused}"
    );

    std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
}
