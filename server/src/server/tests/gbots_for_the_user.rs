//! A GBot's level above Ask first and its place on another computer are given by the user: in the
//! app, on a paired phone and in a terminal outside Ghostex (`Asker` in gbots/endpoint.rs), and so
//! are a move, a GBot's API key and an imported team file (`check_users_step` there). A terminal
//! inside Ghostex adds and edits GBots, and is told where the user does the rest.

use super::connected_computers_routes::{register, temp_state};
use super::*;

const PANE: &str = "S1:P1:G1";
const STUDIO: &str = "Sgb2";

/// A computer nobody paired a phone or an app with, with GBots on and one other computer.
async fn computer(server_id: &str) -> (tempfile::TempDir, Arc<AppState>) {
    let (temp, state) = temp_state(server_id);
    let settings = crate::shared_settings_file::shared_settings_path(&state.paths);
    std::fs::create_dir_all(settings.parent().expect("settings folder")).expect("settings folder");
    std::fs::write(settings, json!({ "gbotsEnabled": true }).to_string()).expect("settings");
    register(
        &state,
        json!({ "serverId": STUDIO, "name": "Studio", "baseUrl": "http://127.0.0.1:9", "token": "studio" }),
    )
    .await;
    assert!(!state.security.has_owner_device());
    (temp, state)
}

/// One GBots call through the whole HTTP entry, which settles who is calling. `pane`: the session
/// the CLI names in every Ghostex terminal.
async fn gbots(
    state: &Arc<AppState>,
    token: &str,
    pane: Option<&str>,
    params: Value,
) -> (StatusCode, Value) {
    let body = json!({ "protocolVersion": 1, "params": params });
    let mut request = rpc_request("/api/gbots", token, body);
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

/// Adds a GBot and answers its id.
async fn add(state: &Arc<AppState>, pane: Option<&str>, name: &str) -> String {
    let params = json!({ "op": "create", "name": name, "agentId": "claude" });
    let (status, body) = gbots(state, &state.auth_token, pane, params).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["result"]["bot"]["botId"].as_str();
    id.expect("botId").to_string()
}

fn level(bot: &str, level: &str) -> Value {
    json!({ "op": "edit", "bot": bot, "approval": level })
}

fn place(bot: &str, computer: &str) -> Value {
    json!({ "op": "computerSet", "bot": bot, "computer": computer })
}

/// The GBot's level and where its chats run, as saved.
async fn saved(state: &Arc<AppState>, bot: &str) -> (String, String) {
    let ask = json!({ "op": "computer", "bot": bot });
    let (status, body) = gbots(state, &state.auth_token, None, ask).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let text = |at: &str| {
        let text = body["result"].pointer(at).and_then(Value::as_str);
        text.unwrap_or_else(|| panic!("{at} in {body}")).to_string()
    };
    (text("/bot/approval"), text("/computer/computer"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_inside_ghostex_adds_and_edits_gbots_and_gives_them_no_more() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_temp, state) = computer("Sgb1").await;
    let bot = add(&state, Some(PANE), "Ledger").await;
    let before = saved(&state, &bot).await;
    for params in [
        level(&bot, "full"),
        level(&bot, "follow"),
        place(&bot, STUDIO),
        json!({ "op": "create", "name": "Scout", "agentId": "claude", "approval": "full" }),
    ] {
        let (status, body) = gbots(&state, &state.auth_token, Some(PANE), params.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{params}: {body}");
        let message = body["message"].as_str().unwrap_or_default();
        assert!(message.starts_with("Only you can"), "{params}: {body}");
        assert_eq!(saved(&state, &bot).await, before, "{params}");
    }
    for params in [
        json!({ "op": "edit", "bot": bot, "title": "Bookkeeper" }),
        level(&bot, "ask"),
        place(&bot, "this"),
    ] {
        let (status, body) = gbots(&state, &state.auth_token, Some(PANE), params.clone()).await;
        assert_eq!(status, StatusCode::OK, "{params}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_gives_a_gbot_a_level_and_another_computer() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_temp, state) = computer("Sgb1").await;
    let bot = add(&state, None, "Ledger").await;
    let app = state.security.session_tokens.mint_owner("test-desktop");
    for (who, token) in [
        ("a terminal outside Ghostex", state.auth_token.clone()),
        ("the app", app),
    ] {
        for params in [level(&bot, "full"), place(&bot, STUDIO)] {
            let (status, body) = gbots(&state, &token, None, params.clone()).await;
            assert_eq!(status, StatusCode::OK, "{who}, {params}: {body}");
        }
        let (approval, computer) = saved(&state, &bot).await;
        assert_eq!(approval, "full", "{who}");
        assert!(computer.contains(STUDIO), "{who}: {computer}");
        for params in [level(&bot, "ask"), place(&bot, "this")] {
            let (status, body) = gbots(&state, &token, None, params.clone()).await;
            assert_eq!(status, StatusCode::OK, "{who}, {params}: {body}");
        }
    }
}

/// Each step the user alone takes, in an order the user can go through: the last ones turn the API
/// off again.
fn users_steps(bot: &str, team: &Value) -> Vec<Value> {
    let api = |op: &str| json!({ "op": op, "bot": bot, "keyNonce": "once", "on": true });
    vec![
        json!({ "op": "mainPickLater" }),
        json!({ "op": "mainMoveLater" }),
        json!({ "op": "mainMoveCancel" }),
        json!({ "op": "mainMoveSeen" }),
        json!({ "op": "teamImport", "file": team }),
        api("apiOn"),
        api("apiShareMemory"),
        api("apiNewKey"),
        api("apiOff"),
    ]
}

/// What those steps change: the API's state, how many GBots there are, the main computer, its cards
/// and the move.
async fn standing(state: &Arc<AppState>, bot: &str) -> Value {
    let ask = |params: Value| gbots(state, &state.auth_token, None, params);
    let (status, api) = ask(json!({ "op": "api", "bot": bot })).await;
    assert_eq!(status, StatusCode::OK, "{api}");
    let (status, list) = ask(json!({ "op": "list" })).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let (status, main) = ask(json!({ "op": "main" })).await;
    assert_eq!(status, StatusCode::OK, "{main}");
    let count = list["result"]["bots"].as_array().map(Vec::len);
    let main = ["main", "needsPick", "move", "done"].map(|part| main["result"][part].clone());
    json!([api["result"]["api"], count, main])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_an_api_key_and_a_team_file_are_the_users_too() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_temp, state) = computer("Sgb1").await;
    let bot = add(&state, None, "Ledger").await;
    let export = json!({ "op": "teamExport" });
    let (status, body) = gbots(&state, &state.auth_token, Some(PANE), export).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let team = body["result"]["file"].clone();
    assert!(team.is_object(), "{body}");

    let before = standing(&state, &bot).await;
    let role = crate::security::SessionRole::Agent;
    let agent = state.security.session_tokens.mint_session("P1", "G1", role);
    let mut refused = users_steps(&bot, &team);
    refused.push(json!({ "op": "mainMove" }));
    refused.push(json!({ "op": "mainPick", "serverId": STUDIO }));
    for (token, pane) in [(state.auth_token.clone(), Some(PANE)), (agent, None)] {
        for params in &refused {
            let (status, body) = gbots(&state, &token, pane, params.clone()).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{pane:?}, {params}: {body}");
            let message = body["message"].as_str().unwrap_or_default();
            assert!(message.contains("outside Ghostex"), "{params}: {body}");
            assert_eq!(standing(&state, &bot).await, before, "{pane:?}, {params}");
        }
    }
    let logged = crate::audit::live_log().read_recent(2000);
    let logged = logged.iter().find(|entry| {
        entry.action == "gbots.ownerOnly" && entry.target.as_deref() == Some("mainPick")
    });
    assert_eq!(logged.expect("an entry").outcome, "refused");

    let app = state.security.session_tokens.mint_owner("test-desktop");
    for token in [state.auth_token.clone(), app] {
        for params in users_steps(&bot, &team) {
            let (status, body) = gbots(&state, &token, None, params.clone()).await;
            assert_eq!(status, StatusCode::OK, "{params}: {body}");
        }
        // Allowed, and told what is missing.
        let (status, body) = gbots(&state, &token, None, json!({ "op": "mainMove" })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
}
