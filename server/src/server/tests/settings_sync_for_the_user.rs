//! Turning on Sync and picking a main computer is done by the user (settings_sync/for_the_user.rs):
//! in the app, on a paired phone and in a terminal outside Ghostex. An agent, and a terminal inside
//! Ghostex, get a sentence saying so. Turning off is open to all.

use super::settings_sync_follow_main::{existing, follow, seen, Computer};
use super::*;
use crate::remote_access::{RemotePairedDeviceRecord, RemotePairingRepository};
use crate::security::SessionRole;

const SWITCH: &str = "syncEverythingElse";
const COPY: &str = "chatCopyOnSelect";
const SAVE: &str = "/api/dispatchRendererCommand";
const TURN_ON: &str = "/api/turnOnSettingsSync";
const PICK: &str = "/api/setSettingsSyncPrimary";
const OFFER: &str = "/api/answerSettingsSyncOffer";
const REMOVE: &str = "/api/removeSettingsSyncComputer";
const ADD_BACK: &str = "/api/restoreSettingsSyncComputer";
const UNDO: &str = "/api/undoSettingsSyncChange";

struct Caller {
    name: &'static str,
    token: String,
    /// The session the call says it runs in, as the CLI does in every Ghostex terminal.
    pane: Option<&'static str>,
}

fn agents(state: &AppState) -> [Caller; 2] {
    let tokens = &state.security.session_tokens;
    [
        Caller {
            name: "an agent's own token",
            token: tokens.mint_session("P1", "G1", SessionRole::Agent),
            pane: None,
        },
        Caller {
            name: "a terminal inside Ghostex",
            token: state.auth_token.clone(),
            pane: Some("S1:P1:G1"),
        },
    ]
}

fn users(state: &AppState) -> [Caller; 3] {
    [
        Caller {
            name: "a terminal outside Ghostex",
            token: state.auth_token.clone(),
            pane: None,
        },
        the_app(state),
        Caller {
            name: "a paired phone",
            token: pair_phone(state),
            pane: None,
        },
    ]
}

fn the_app(state: &AppState) -> Caller {
    Caller {
        name: "the app",
        token: state.security.session_tokens.mint_owner("test-desktop"),
        pane: None,
    }
}

fn pair_phone(state: &AppState) -> String {
    let token = format!("{}{}", crate::auth::DEVICE_API_TOKEN_PREFIX, "p".repeat(43));
    let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
    RemotePairingRepository::new(&db)
        .insert_device(&RemotePairedDeviceRecord {
            id: "phone-one".to_string(),
            name: "Phone".to_string(),
            platform: "ios".to_string(),
            ssh_key_fingerprint: "SHA256:phone-one".to_string(),
            api_token_hash: Some(crate::auth::hash_device_api_token(&token)),
            paired_at: "2026-11-07T10:00:00.000Z".to_string(),
            ..Default::default()
        })
        .expect("insert paired device");
    crate::remote_access::reload_device_api_tokens(&db, &state.device_api_tokens)
        .expect("reload device tokens");
    token
}

/// One call through the whole HTTP entry, which settles who is calling. It says that what it
/// changes was seen (`seen`), which makes no agent the user.
async fn call(
    state: &Arc<AppState>,
    caller: &Caller,
    path: &str,
    mut params: Value,
) -> (StatusCode, Value) {
    if path != SAVE {
        params["seen"] = seen(state, path, &params).await;
    }
    let body = json!({ "protocolVersion": 1, "params": params });
    let mut request = rpc_request(path, &caller.token, body);
    if let Some(pane) = caller.pane {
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

/// `ghostex settings set`, `reset` and `import`, with the app open to save it.
async fn save(computer: &mut Computer, caller: &Caller, patch: Value) -> (StatusCode, Value) {
    let state = computer.state.clone();
    let params = json!({ "action": "updateSettingsPatch", "payload": { "patch": patch } });
    let (answer, ()) = tokio::join!(call(&state, caller, SAVE, params), computer.app_saves());
    answer
}

/// The call is refused, and says both ways that work.
fn refused(caller: &Caller, (status, body): (StatusCode, Value)) -> String {
    assert_eq!(status, StatusCode::FORBIDDEN, "{}: {body}", caller.name);
    assert_eq!(body["error"], "forbidden", "{}", caller.name);
    let message = body["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("Settings > Sync"), "{message}");
    message
}

fn taken(caller: &Caller, (status, body): (StatusCode, Value)) {
    assert_eq!(status, StatusCode::OK, "{}: {body}", caller.name);
}

async fn syncs(computer: &Computer, switch: &str) -> bool {
    let status = computer.call("/api/readSettingsSync", json!({})).await;
    let categories = status["categories"].as_array().expect("categories");
    categories
        .iter()
        .find(|category| category["settingKey"] == switch)
        .expect("the switch")["enabled"]
        == json!(true)
}

async fn main_and_laptop() -> (Computer, Computer) {
    let mut main = Computer::new("S1a", existing(json!({ SWITCH: false }))).await;
    let mut laptop = Computer::new("S2b", existing(json!({ SWITCH: false }))).await;
    follow(&mut main, &mut laptop).await;
    (main, laptop)
}

#[tokio::test(flavor = "multi_thread")]
async fn with_a_main_computer_the_user_turns_sync_on_in_a_saved_setting() {
    let (mut main, _laptop) = main_and_laptop().await;
    let before = main.settings();
    for agent in agents(&main.state) {
        let alone = refused(
            &agent,
            save(&mut main, &agent, json!({ SWITCH: true })).await,
        );
        assert!(alone.contains("a terminal outside Ghostex"), "{alone}");
        assert!(!alone.contains("Nothing in this request"), "{alone}");
        // `ghostex settings reset` on a switch whose default is on, and a cleared one.
        refused(
            &agent,
            save(&mut main, &agent, json!({ "syncSpaces": true })).await,
        );
        refused(
            &agent,
            save(&mut main, &agent, json!({ "syncSpaces": null })).await,
        );
        // With another setting beside it, neither is saved, and the answer says so.
        let both = json!({ SWITCH: true, COPY: before[COPY] != json!(true) });
        let both = refused(&agent, save(&mut main, &agent, both).await);
        assert!(
            both.contains("Nothing in this request was saved."),
            "{both}"
        );
        assert_eq!(main.settings(), before, "{}", agent.name);
        taken(
            &agent,
            save(&mut main, &agent, json!({ SWITCH: false })).await,
        );
    }
    for user in users(&main.state) {
        taken(&user, save(&mut main, &user, json!({ SWITCH: true })).await);
        assert_eq!(main.settings()[SWITCH], json!(true), "{}", user.name);
        taken(
            &user,
            save(&mut main, &user, json!({ SWITCH: false })).await,
        );
    }

    // On already, it changes nothing for anyone; an agent turns it off, and not on again.
    let user = the_app(&main.state);
    taken(
        &user,
        call(&main.state, &user, TURN_ON, json!({ "switches": [SWITCH] })).await,
    );
    main.app_saves().await;
    let [agent, _] = agents(&main.state);
    taken(
        &agent,
        save(&mut main, &agent, json!({ SWITCH: true })).await,
    );
    taken(
        &agent,
        save(&mut main, &agent, json!({ SWITCH: false })).await,
    );
    refused(
        &agent,
        save(&mut main, &agent, json!({ SWITCH: true })).await,
    );
}

/// `ghostex settings set` says at once that the switch stays off, and saves nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_switch_stays_off_until_its_changes_were_seen() {
    let own = |copy: bool| existing(json!({ SWITCH: false, COPY: copy }));
    let mut main = Computer::new("S1a", own(true)).await;
    let mut laptop = Computer::new("S2b", own(false)).await;
    follow(&mut main, &mut laptop).await;
    let before = main.settings();
    for user in users(&main.state) {
        for (patch, more) in [
            (json!({ SWITCH: true }), false),
            (json!({ SWITCH: true, "completionSound": "arcade" }), true),
        ] {
            let (status, body) = save(&mut main, &user, patch).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{}: {body}", user.name);
            let message = body["message"].as_str().unwrap_or_default();
            assert!(message.starts_with("Sync wasn't turned on"), "{message}");
            assert!(message.contains("Settings > Sync"), "{message}");
            assert_eq!(message.contains("Nothing in this request"), more);
            assert_eq!(main.settings(), before, "{}", user.name);
        }
        taken(
            &user,
            save(&mut main, &user, json!({ SWITCH: false })).await,
        );
    }
    assert!(!syncs(&main, SWITCH).await);

    // Seen and turned on, saving it again starts nothing.
    let user = the_app(&main.state);
    let turn_on = json!({ "switches": [SWITCH] });
    taken(&user, call(&main.state, &user, TURN_ON, turn_on).await);
    main.app_saves().await;
    taken(&user, save(&mut main, &user, json!({ SWITCH: true })).await);
    assert!(syncs(&main, SWITCH).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_main_computer_an_agent_turns_sync_on_too() {
    let mut one = Computer::new("S1a", existing(json!({}))).await;
    for agent in agents(&one.state) {
        for on in [true, false] {
            taken(
                &agent,
                save(&mut one, &agent, json!({ "syncAppearance": on })).await,
            );
            assert_eq!(
                one.settings()["syncAppearance"],
                json!(on),
                "{}",
                agent.name
            );
        }
        let switches = json!({ "switches": ["syncAppearance"] });
        taken(&agent, call(&one.state, &agent, TURN_ON, switches).await);
        one.app_saves().await;
        assert_eq!(one.settings()["syncAppearance"], json!(true));
        taken(
            &agent,
            save(&mut one, &agent, json!({ "syncAppearance": false })).await,
        );
    }
}

/// Agents and Agent defaults could bring accept-all from another computer, so an older gate answers
/// an agent's own token first, with or without a main computer.
#[tokio::test(flavor = "multi_thread")]
async fn the_switches_that_could_bring_accept_all_name_the_page_too() {
    let mut alone = Computer::new("S1a", existing(json!({}))).await;
    let [agent, _] = agents(&alone.state);
    for switch in ["syncAgents", "syncAgentDefaults"] {
        let on = save(&mut alone, &agent, json!({ switch: true })).await;
        let message = refused(&agent, on);
        assert!(message.contains("Sync wasn't turned on"), "{message}");
    }
    let both = json!({ "syncAgents": true, "agentAcceptAllEnabled": true });
    let (status, body) = save(&mut alone, &agent, both).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("accept-all"), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_turns_sync_on_and_picks_the_main_computer_in_the_sync_calls() {
    let (main, laptop) = main_and_laptop().await;
    let turn_on = json!({ "switches": [SWITCH] });
    let pick = json!({ "serverId": "S2b" });
    for agent in agents(&main.state) {
        refused(
            &agent,
            call(&main.state, &agent, TURN_ON, turn_on.clone()).await,
        );
        refused(&agent, call(&main.state, &agent, PICK, pick.clone()).await);
        refused(
            &agent,
            call(&main.state, &agent, OFFER, json!({ "accept": true })).await,
        );
        taken(
            &agent,
            call(&main.state, &agent, OFFER, json!({ "accept": false })).await,
        );
        assert!(!syncs(&main, SWITCH).await, "{}", agent.name);
        let status = main.call("/api/readSettingsSync", json!({})).await;
        assert_eq!(status["primary"]["serverId"], "S1a", "{}", agent.name);
    }
    let agents_there = agents(&laptop.state);
    for agent in &agents_there {
        // Taking the main computer out stays open; it comes back only by the user.
        taken(
            agent,
            call(&laptop.state, agent, REMOVE, json!({ "serverId": "S1a" })).await,
        );
        refused(
            agent,
            call(&laptop.state, agent, ADD_BACK, json!({ "serverId": "S1a" })).await,
        );
    }
    for user in users(&laptop.state) {
        taken(
            &user,
            call(&laptop.state, &user, REMOVE, json!({ "serverId": "S1a" })).await,
        );
        taken(
            &user,
            call(&laptop.state, &user, ADD_BACK, json!({ "serverId": "S1a" })).await,
        );
    }
    let user = the_app(&main.state);
    // Another computer of the group comes back from any terminal, as before; an agent's own token
    // adds none back (security_gates.rs).
    let [agent, terminal] = agents(&main.state);
    taken(&user, call(&main.state, &user, REMOVE, pick.clone()).await);
    refused(
        &agent,
        call(&main.state, &agent, ADD_BACK, pick.clone()).await,
    );
    taken(
        &terminal,
        call(&main.state, &terminal, ADD_BACK, pick.clone()).await,
    );

    taken(
        &user,
        call(&main.state, &user, TURN_ON, turn_on.clone()).await,
    );
    assert!(syncs(&main, SWITCH).await, "{}", user.name);
    let off = json!({ "serverId": null });
    taken(&agent, call(&main.state, &agent, PICK, off).await);
    // The first pick is the user's too.
    refused(&agent, call(&main.state, &agent, PICK, pick.clone()).await);
    taken(
        &user,
        call(&main.state, &user, PICK, json!({ "serverId": "S1a" })).await,
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_picks_the_main_computer_in_gbots_too() {
    let settings = || existing(json!({ SWITCH: false, "gbotsEnabled": true }));
    let mut main = Computer::new("S1a", settings()).await;
    let mut laptop = Computer::new("S2b", settings()).await;
    follow(&mut main, &mut laptop).await;
    let pick = |id: &str| json!({ "op": "mainPick", "serverId": id });
    let picked = async || {
        let status = main.call("/api/readSettingsSync", json!({})).await;
        status["primary"]["serverId"].clone()
    };
    for agent in agents(&main.state) {
        refused(
            &agent,
            call(&main.state, &agent, "/api/gbots", pick("S2b")).await,
        );
        assert_eq!(picked().await, "S1a", "{}", agent.name);
    }
    for user in users(&main.state) {
        for id in ["S2b", "S1a"] {
            taken(
                &user,
                call(&main.state, &user, "/api/gbots", pick(id)).await,
            );
            assert_eq!(picked().await, *id, "{}", user.name);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_undoes_a_listed_change_that_turned_sync_off() {
    let (main, _laptop) = main_and_laptop().await;
    let shared = format!("primary/setting/{SWITCH}");
    let list = |id: &str, key: &str, value: Value| {
        crate::settings_sync::list_a_lost_change(&main.state, id, key, value);
    };
    list("on", &shared, json!(true));
    list("off", &shared, json!(false));
    list(
        "pick",
        "group/primary",
        json!({ "serverId": "S2b", "name": "Laptop" }),
    );
    for agent in agents(&main.state) {
        refused(
            &agent,
            call(&main.state, &agent, UNDO, json!({ "id": "on" })).await,
        );
        refused(
            &agent,
            call(&main.state, &agent, UNDO, json!({ "id": "pick" })).await,
        );
        assert!(!syncs(&main, SWITCH).await, "{}", agent.name);
    }
    let [agent, terminal] = agents(&main.state);
    refused(
        &agent,
        call(&main.state, &agent, UNDO, json!({ "id": "off" })).await,
    );
    taken(
        &terminal,
        call(&main.state, &terminal, UNDO, json!({ "id": "off" })).await,
    );
    let user = the_app(&main.state);
    taken(
        &user,
        call(&main.state, &user, UNDO, json!({ "id": "on" })).await,
    );
    assert!(syncs(&main, SWITCH).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_undoes_an_agents_change_that_turned_sync_off() {
    let (mut main, _laptop) = main_and_laptop().await;
    let user = the_app(&main.state);
    taken(
        &user,
        call(&main.state, &user, TURN_ON, json!({ "switches": [SWITCH] })).await,
    );
    main.app_saves().await;
    assert_eq!(main.settings()[SWITCH], json!(true));

    let agent = working_agent(&main.state);
    taken(
        &agent,
        save(&mut main, &agent, json!({ SWITCH: false })).await,
    );
    let (_, listed) = call(&main.state, &agent, CONTROLS, json!({ "op": "changes" })).await;
    let id = listed["result"]["changes"][0]["id"].clone();
    assert!(
        id.is_number() || id.is_string(),
        "the change is listed: {listed}"
    );

    let undo = json!({ "op": "undo", "id": id });
    let (status, body) = call(&main.state, &agent, CONTROLS, undo.clone()).await;
    assert_ne!(status, StatusCode::OK, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("Settings > Sync"), "{message}");
    assert_eq!(main.settings()[SWITCH], json!(false));

    let state = main.state.clone();
    let (answer, ()) = tokio::join!(call(&state, &user, CONTROLS, undo), main.app_saves());
    taken(&user, answer);
    assert_eq!(main.settings()[SWITCH], json!(true));
}

const CONTROLS: &str = "/api/agentControls";

/// An agent in a chat gxserver knows, whose changes are listed with its name.
fn working_agent(state: &AppState) -> Caller {
    let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
    let repository = crate::domain::DomainRepository::new(&db, &state.metadata.server_id);
    let folder = state.paths.app_config_dir.clone();
    let project = json!({ "name": "App", "path": folder });
    let project = repository
        .create_project(project.as_object().expect("params"))
        .expect("project")["projectId"]
        .as_str()
        .expect("id")
        .to_string();
    let session = json!({
        "agentId": "claude", "kind": "agent", "projectId": project, "title": "Tidy up",
    });
    let session = repository
        .create_session(session.as_object().expect("params"), true)
        .expect("session")["sessionId"]
        .as_str()
        .expect("id")
        .to_string();
    Caller {
        name: "an agent at work",
        token: state
            .security
            .session_tokens
            .mint_session(&project, &session, SessionRole::Agent),
        pane: None,
    }
}
