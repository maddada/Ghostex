//! Who may set or remove a Linear API key or a workspace's Jira sign-in
//! (`tracker_sign_in_refused` in server/security_gates.rs): you, never an agent.

use super::*;
use crate::{
    remote_access::{RemotePairedDeviceRecord, RemotePairingRepository},
    security::SessionRole,
    storage::open_gxserver_database,
    work_mode::{store_jira_credential, store_linear_api_key, JiraCredential, LinearKeyScope},
    workspaces::DEFAULT_WORKSPACE_ID,
};

const LINEAR_KEY: &str = "lin_api_gate_test_key";
const JIRA_TOKEN: &str = "jira-gate-test-token";
const SIGN_IN_ROUTES: [&str; 2] = ["/api/setLinearApiKey", "/api/setJiraSignIn"];

fn fixture() -> (tempfile::TempDir, Arc<AppState>) {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    (temp, test_app_state(paths))
}

/// Saves a Linear key and the default workspace's Jira sign-in, as a signed-in computer has them.
fn sign_in(state: &AppState) {
    store_linear_api_key(&state.paths, LinearKeyScope::Shared, Some(LINEAR_KEY))
        .expect("store the Linear key");
    let jira = JiraCredential::new("acme.atlassian.net", "me@acme.com", JIRA_TOKEN)
        .expect("a Jira credential");
    store_jira_credential(&state.paths, DEFAULT_WORKSPACE_ID, Some(&jira))
        .expect("store the Jira sign-in");
}

fn saved(state: &AppState) -> String {
    std::fs::read_to_string(state.paths.auth_dir.join("work-mode-credentials.json"))
        .unwrap_or_default()
}

/// A paired phone with its own API token, as `/api/pairDevice` stores it.
fn pair_phone(state: &AppState) -> String {
    let token = format!("{}{}", crate::auth::DEVICE_API_TOKEN_PREFIX, "p".repeat(43));
    let db = open_gxserver_database(&state.paths).expect("db");
    RemotePairingRepository::new(&db)
        .insert_device(&RemotePairedDeviceRecord {
            id: "phone-one".to_string(),
            name: "Phone".to_string(),
            platform: "ios".to_string(),
            ssh_key_fingerprint: "SHA256:phone-one".to_string(),
            tailcat_client_key: None,
            api_token_hash: Some(crate::auth::hash_device_api_token(&token)),
            paired_at: "2026-11-07T10:00:00.000Z".to_string(),
            last_seen_at: None,
            ..Default::default()
        })
        .expect("insert paired device");
    crate::remote_access::reload_device_api_tokens(&db, &state.device_api_tokens)
        .expect("reload device tokens");
    token
}

/// One call through the whole HTTP entry (which settles who is calling), naming the session it
/// runs in when `in_session` is set, as the CLI does inside a Ghostex pane.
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

/// What sets (for a refused caller, who never reaches the handler) and what removes a sign-in.
fn set_params(path: &str) -> Value {
    match path {
        "/api/setLinearApiKey" => json!({ "apiKey": "lin_api_from_an_agent" }),
        _ => json!({ "site": "other.atlassian.net", "email": "a@b.co", "apiToken": "agent-token" }),
    }
}

fn clear_params(path: &str) -> Value {
    match path {
        "/api/setLinearApiKey" => json!({}),
        _ => json!({ "clear": true }),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_can_neither_set_nor_remove_a_tracker_sign_in() {
    let (_temp, state) = fixture();
    sign_in(&state);
    let agent = state
        .security
        .session_tokens
        .mint_session("P1", "G1", SessionRole::Agent);
    let token_file = state.auth_token.clone();
    let before = saved(&state);
    assert!(before.contains(LINEAR_KEY) && before.contains(JIRA_TOKEN));

    for path in SIGN_IN_ROUTES {
        for (who, token, in_session) in [
            ("an agent's session token", agent.as_str(), None),
            (
                "the token file inside a session",
                token_file.as_str(),
                Some("S1:P1:G1"),
            ),
        ] {
            for params in [set_params(path), clear_params(path)] {
                let (status, body) = call(&state, path, token, in_session, params).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{who} on {path}: {body}");
                assert_eq!(body["error"], "forbidden", "{who} on {path}");
                let message = body["message"].as_str().unwrap_or_default();
                assert!(
                    message.contains("Settings > Workspaces")
                        && message.contains("terminal outside Ghostex"),
                    "{who} on {path} is told where to set it: {message}"
                );
            }
        }
    }
    assert_eq!(saved(&state), before, "a refused call changes nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn you_can_remove_a_tracker_sign_in_from_your_own_devices() {
    let (_temp, state) = fixture();
    let phone = pair_phone(&state);
    let owner = state.security.session_tokens.mint_owner("test-desktop");
    let token_file = state.auth_token.clone();

    for (who, token) in [
        ("a paired phone", phone.as_str()),
        ("the owner session", owner.as_str()),
        ("the token file outside a session", token_file.as_str()),
    ] {
        sign_in(&state);
        // Past the gate, the handler itself refuses a site that is not Jira Cloud.
        let (status, body) = call(
            &state,
            "/api/setJiraSignIn",
            token,
            None,
            json!({ "site": "evil.com", "email": "a@b.co", "apiToken": "x" }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{who}: {body}");
        for path in SIGN_IN_ROUTES {
            let (status, body) = call(&state, path, token, None, clear_params(path)).await;
            assert_eq!(status, StatusCode::OK, "{who} on {path}: {body}");
            assert_eq!(body["result"]["configured"], false, "{who} on {path}");
        }
        let after = saved(&state);
        assert!(
            !after.contains(LINEAR_KEY) && !after.contains(JIRA_TOKEN),
            "{who} removed both"
        );
    }
}
