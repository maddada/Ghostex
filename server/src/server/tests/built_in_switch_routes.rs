//! Who may turn a computer's CLIProxyAPI switch on or off through `/api/machineExtensions`
//! (`ghostex extensions builtin`, CDXC:Extensions 2026-12-03 in machine_extensions.rs): you, from
//! your own terminal here or from a computer connected to this one; never an agent.

use super::*;
use crate::{machine_extensions::RELAYED_FROM_USER_HEADER, security::SessionRole};

const SWITCH: &str = "cliProxyApiEnabled";
const PANE: &str = "S1:P1:G1";

fn temp_state(server_id: &str) -> (tempfile::TempDir, Arc<AppState>) {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    (temp, test_app_state_for(paths, server_id))
}

/// Serves `state` on a loopback port the way gxserver does, and returns its address.
async fn serve(state: Arc<AppState>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let app = axum::Router::new().fallback_service(tower::service_fn(move |request| {
        handle_http_request(state.clone(), request)
    }));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", address.port())
}

/// What the settings file says of the switch (`None` while it was never saved).
fn switch(state: &AppState) -> Option<bool> {
    crate::shared_settings_file::read_shared_settings(&state.paths)
        .and_then(|settings| settings.get(SWITCH).and_then(Value::as_bool))
}

/// One call through the whole HTTP entry (which settles who is calling), naming the session it
/// runs in when `in_session` is set, as the CLI does inside a Ghostex pane, and carrying `header`.
async fn call(
    state: &Arc<AppState>,
    path: &str,
    token: &str,
    in_session: Option<&str>,
    header: Option<&'static str>,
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
    if let Some(header) = header {
        request
            .headers_mut()
            .insert(header, "1".parse().expect("header value"));
    }
    let response = handle_http_request(state.clone(), request)
        .await
        .expect("response");
    (response.status(), response_json(response).await)
}

fn set(on: bool) -> Value {
    json!({ "action": "set", "id": "cliProxyApi", "on": on })
}

fn on_in(body: &Value) -> Option<bool> {
    body["result"]["switches"]
        .as_array()?
        .iter()
        .find(|switch| switch["id"] == "cliProxyApi")?["on"]
        .as_bool()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_can_read_the_switch_but_not_turn_it_on() {
    let (_temp, state) = temp_state("S3a");
    let agent = state
        .security
        .session_tokens
        .mint_session("P1", "G1", SessionRole::Agent);
    let token_file = state.auth_token.clone();
    let path = crate::machine_extensions::MACHINE_EXTENSIONS_ENDPOINT;

    for (who, token, in_session) in [
        ("an agent's session token", agent.as_str(), None),
        (
            "the token file inside a Ghostex pane",
            token_file.as_str(),
            Some(PANE),
        ),
    ] {
        let (status, body) = call(&state, path, token, in_session, None, set(true)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
        assert_eq!(body["error"], "forbidden", "{who}");
        let message = body["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("ghostex extensions builtin") && message.contains("over SSH"),
            "{who} is told how the user turns it on: {message}"
        );
        // A mark in the body is never taken from the caller.
        let mut forged = set(true);
        forged["relayedFromUser"] = json!(true);
        let (status, _) = call(&state, path, token, in_session, None, forged).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who} with a forged mark");
        // Nor is the relay's header from anyone but a connected computer.
        let (status, _) = call(
            &state,
            path,
            token,
            in_session,
            Some(RELAYED_FROM_USER_HEADER),
            set(true),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who} with the relay header");

        let (status, body) = call(
            &state,
            path,
            token,
            in_session,
            None,
            json!({ "action": "status" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{who} reads it: {body}");
        assert_eq!(on_in(&body), Some(false), "{who}");
    }
    assert_eq!(switch(&state), None, "a refused call saves nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn you_turn_it_on_and_off_from_your_own_terminal_or_app() {
    let (_temp, state) = temp_state("S3b");
    let owner = state.security.session_tokens.mint_owner("test-desktop");
    let token_file = state.auth_token.clone();
    let path = crate::machine_extensions::MACHINE_EXTENSIONS_ENDPOINT;

    for (who, token) in [
        (
            "the token file outside a session (your terminal, SSH)",
            token_file.as_str(),
        ),
        ("the owner session (your app)", owner.as_str()),
    ] {
        let (status, body) = call(&state, path, token, None, None, set(true)).await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
        assert_eq!(on_in(&body), Some(true), "{who}");
        assert_eq!(switch(&state), Some(true), "{who} turned it on");
        assert!(
            crate::accounts::hub::enabled(&state.paths),
            "{who}: hubs see it on"
        );

        let (status, body) = call(&state, path, token, None, None, set(false)).await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
        assert_eq!(on_in(&body), Some(false), "{who}");
        assert_eq!(switch(&state), Some(false), "{who} turned it off");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_refusal_names_the_command_that_turns_it_on() {
    let (_temp, state) = temp_state("S3c");
    let (status, body) = call(
        &state,
        "/api/agentAccounts",
        &state.auth_token.clone(),
        None,
        None,
        json!({ "operation": "hubRemove", "hubId": "nope" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("CLIProxyAPI is turned off")
            && message.contains("ghostex extensions builtin cliproxyapi on")
            && message.contains("--computer"),
        "{message}"
    );
}

/// `ghostex extensions builtin cliproxyapi on --computer <name>`: the call goes through this
/// computer's relay, which vouches for the user here and for no one else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connected_computer_turns_it_on_only_for_the_user_there() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_remote_dir, remote) = temp_state("S5w");
    let (_local_dir, local) = temp_state("S6h");
    let remote_url = serve(remote.clone()).await;
    let (status, granted) = call(
        &remote,
        "/api/issueComputerGrant",
        &remote.auth_token.clone(),
        None,
        None,
        json!({ "serverId": "S6h", "name": "Laptop", "agentAccess": true, "rotate": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{granted}");
    let peer_token = granted["result"]["peerToken"]
        .as_str()
        .expect("a token")
        .to_string();
    let (status, registered) = call(
        &local,
        "/api/registerConnectedComputer",
        &local.auth_token.clone(),
        None,
        None,
        json!({ "serverId": "S5w", "name": "Warchief", "baseUrl": remote_url, "token": peer_token }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{registered}");

    let relayed = "/api/computers/S5w/relay/api/machineExtensions";
    let agent = local
        .security
        .session_tokens
        .mint_session("P1", "G1", SessionRole::Agent);
    let token_file = local.auth_token.clone();

    // Anyone the relay lets through reads the switches there.
    let (status, body) = call(
        &local,
        relayed,
        agent.as_str(),
        None,
        None,
        json!({ "action": "status" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(on_in(&body), Some(false));

    // An agent here, or the token file in a Ghostex pane here, can't change one there.
    for (who, token, in_session) in [
        ("an agent's session token", agent.as_str(), None),
        (
            "the token file inside a Ghostex pane",
            token_file.as_str(),
            Some(PANE),
        ),
    ] {
        let (status, body) = call(&local, relayed, token, in_session, None, set(true)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
        assert_eq!(switch(&remote), None, "{who} changed nothing there");
    }

    // The grant alone, without the relay's word for the user, changes nothing either.
    let (status, body) = call(
        &remote,
        "/api/machineExtensions",
        &peer_token,
        None,
        None,
        set(true),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(switch(&remote), None);

    // You, in your own terminal here, turn it on and off there.
    let (status, body) = call(&local, relayed, &token_file, None, None, set(true)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(on_in(&body), Some(true));
    assert_eq!(switch(&remote), Some(true), "on there");
    assert_eq!(switch(&local), None, "and not here");
    let (status, body) = call(&local, relayed, &token_file, None, None, set(false)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(switch(&remote), Some(false), "off there");
}

#[test]
fn the_relay_vouches_only_for_the_users_own_switch_calls() {
    let path = crate::machine_extensions::MACHINE_EXTENSIONS_ENDPOINT;
    let header = crate::connected_computers::relayed_user_header;
    let agent = crate::security::Principal::Session {
        project_id: "P1".into(),
        session_id: "G1".into(),
        role: SessionRole::Agent,
    };
    assert_eq!(
        header(path, &crate::security::Principal::LocalAgent, false),
        Some(RELAYED_FROM_USER_HEADER)
    );
    assert_eq!(header(path, &agent, false), None);
    assert_eq!(
        header(
            "/api/listProjects",
            &crate::security::Principal::LocalAgent,
            false
        ),
        None
    );
    assert_eq!(
        header("/api/sendSessionChatMessage", &agent, true),
        Some(crate::session_chat_send::sender_mark::RELAYED_USER_SEND_HEADER)
    );
}
