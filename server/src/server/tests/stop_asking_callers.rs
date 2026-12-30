//! Who may press "Stop asking in this chat" (`/api/stopAskingInChat`, stop_asking/), through the
//! whole HTTP entry, which settles who is calling: the user's own devices. No agent, no terminal
//! inside Ghostex, no other computer and no visitor.

use super::*;
use crate::auth::{hash_device_api_token, mint_device_api_token, DeviceTokenEntry};
use crate::security::SessionRole;
use ghostex_gx_protocol::collab_component::ShareScope;

const PATH: &str = "/api/stopAskingInChat";
const PANE: &str = "S1:P1:G1";

async fn press(
    state: &Arc<AppState>,
    token: &str,
    pane: Option<&str>,
    confirmed: bool,
) -> (StatusCode, Value) {
    let params = json!({
        "projectId": "P1", "sessionId": "G1", "toolUseId": "t1", "confirmed": confirmed,
    });
    let body = json!({ "protocolVersion": 1, "params": params });
    let mut request = rpc_request(PATH, token, body);
    if let Some(pane) = pane {
        request.headers_mut().insert(
            crate::audit::CALLER_SESSION_HEADER,
            pane.parse().expect("header value"),
        );
    }
    let response = handle_http_request(state.clone(), request)
        .await
        .expect("response");
    (response.status(), response_json(response).await)
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_users_own_devices_get_past_the_door() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    let state = test_app_state(paths);
    let (phone, lapsed) = (mint_device_api_token(), mint_device_api_token());
    let entry = |id: &str, expires_at_ms| DeviceTokenEntry {
        device_id: Some(id.to_string()),
        expires_at_ms,
    };
    state.device_api_tokens.replace_entries([
        (hash_device_api_token(&phone), entry("phone", None)),
        (hash_device_api_token(&lapsed), entry("old-phone", Some(1))),
    ]);
    let file = state.auth_token.clone();
    let sessions = &state.security.session_tokens;
    let app = sessions.mint_owner("desktop");

    // Let in: the chat does not exist here, which is the first thing the call finds out.
    for (who, token) in [
        ("the app", app.as_str()),
        ("a paired phone", phone.as_str()),
        ("a terminal outside Ghostex", file.as_str()),
    ] {
        let (status, body) = press(&state, token, None, true).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{who}: {body}");
        let (status, body) = press(&state, token, None, false).await;
        assert_ne!(status, StatusCode::NOT_FOUND, "{who} without the notice");
        assert_ne!(body["ok"], json!(true), "{who} without the notice: {body}");
    }

    let guest = format!("gxshare_{}", "b".repeat(43));
    crate::collab_shim::registry::set(vec![ShareScope {
        share_id: "share".into(),
        project_id: "P1".into(),
        session_id: "G1".into(),
        token: guest.clone(),
        viewer_ids: vec!["visitor".into()],
        images: Vec::new(),
    }]);
    let grant = rpc_request(
        "/api/issueComputerGrant",
        &file,
        json!({ "protocolVersion": 1, "params": {
            "serverId": "S6h", "name": "Laptop", "agentAccess": true, "rotate": false,
        } }),
    );
    let granted = response_json(
        handle_http_request(state.clone(), grant)
            .await
            .expect("response"),
    )
    .await;
    let peer = granted["result"]["peerToken"]
        .as_str()
        .expect("a peer token")
        .to_string();
    let role = |role: SessionRole| sessions.mint_session("P1", "G1", role);
    for (who, token, pane) in [
        ("the chat's own agent", role(SessionRole::Agent), None),
        ("a coordinator", role(SessionRole::Coordinator), None),
        ("a worker", role(SessionRole::Thread), None),
        ("a head", role(SessionRole::Head), None),
        ("the token file in a pane", file.clone(), Some(PANE)),
        ("another computer", peer, None),
        ("a visitor", guest, None),
        ("a phone whose pairing lapsed", lapsed, None),
        ("no token", String::new(), None),
    ] {
        let (status, body) = press(&state, &token, pane, true).await;
        assert!(
            status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED,
            "{who}: {status} {body}"
        );
    }
    crate::collab_shim::registry::clear();
    crate::connected_computers::tests::reset();
}
