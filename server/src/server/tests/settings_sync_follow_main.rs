//! A main computer's settings on the user's other computers (server/src/settings_sync/follow_main.rs,
//! own_report.rs): what would change is known before it happens, each computer keeps a copy of its
//! own, Go back changes only the computer it is pressed on, what belongs to one computer never
//! travels, and nobody takes a third computer's settings while the main one is off.

use std::fs;

use super::*;
use tokio::time::{timeout, Duration};

struct Computer {
    state: Arc<AppState>,
    id: &'static str,
    app: crate::events::EventClientReceiver,
    _home: tempfile::TempDir,
}

impl Computer {
    async fn new(id: &'static str, settings: Value) -> Computer {
        let home = tempfile::tempdir().expect("tempdir");
        let state = test_app_state_for(get_gxserver_paths(Some(home.path().to_path_buf())), id);
        fs::create_dir_all(&state.paths.app_config_dir).expect("config dir");
        let (send, app) = state.event_hub.client_channel();
        state
            .event_hub
            .register_renderer_client("renderer-follow-main", send)
            .await;
        let computer = Computer {
            state,
            id,
            app,
            _home: home,
        };
        computer.write(settings);
        computer
    }

    fn file(&self) -> std::path::PathBuf {
        self.state
            .paths
            .app_config_dir
            .join("native-sidebar-settings.json")
    }

    fn write(&self, settings: Value) {
        fs::write(self.file(), settings.to_string()).expect("settings file");
    }

    fn settings(&self) -> Value {
        serde_json::from_slice(&fs::read(self.file()).expect("settings file")).expect("settings")
    }

    async fn call(&self, path: &str, params: Value) -> Value {
        self.send(path, json!({ "params": params })).await
    }

    async fn send(&self, path: &str, body: Value) -> Value {
        let routed = route_http(
            self.state.clone(),
            rpc_request(path, &self.state.auth_token, body),
            "follow-main".to_string(),
        )
        .await;
        assert_eq!(routed.response.status(), StatusCode::OK, "{path}");
        response_json(routed.response).await["result"].clone()
    }

    /// The desktop app: saves every patch the server hands it, as the real one does.
    async fn app_saves(&mut self) {
        while let Ok(Some(event)) = timeout(Duration::from_millis(400), self.app.recv()).await {
            let command = &event["command"];
            if command["action"] != json!("updateSettingsPatch") {
                continue;
            }
            let mut settings = self.settings();
            for (key, value) in command["payload"]["patch"].as_object().expect("patch") {
                settings[key] = value.clone();
            }
            self.write(settings);
            let id = command["commandId"].as_str().expect("command id");
            self.state
                .event_hub
                .handle_renderer_command_result(&serde_json::Map::from_iter([
                    ("commandId".to_string(), json!(id)),
                    ("ok".to_string(), json!(true)),
                    ("result".to_string(), json!({ "ok": true })),
                ]))
                .await;
        }
    }

    async fn status(&self) -> Value {
        self.call("/api/readSettingsSync", json!({})).await
    }
}

/// `caller` hands `entries` to `to`, which answers with all of its own.
async fn exchange(to: &Computer, caller: &Computer, entries: Value) -> Value {
    let name = crate::connected_computers::this_computer_name();
    to.send(
        crate::settings_sync::EXCHANGE_ENDPOINT,
        json!({ "serverId": caller.id, "name": name, "entries": entries }),
    )
    .await["entries"]
        .clone()
}

/// Two computers meet, both ways, until neither has news, and their apps save what came.
async fn meet(one: &mut Computer, other: &mut Computer) {
    for _ in 0..3 {
        let entries = exchange(one, other, json!([])).await;
        let entries = exchange(other, one, entries).await;
        exchange(one, other, entries).await;
        one.app_saves().await;
        other.app_saves().await;
    }
}

/// Settings of a computer in use for a while: its Sync switches were decided long ago.
fn existing(own: Value) -> Value {
    let mut settings = json!({
        "syncSpaces": false, "syncAppearance": false, "syncAgentDefaults": false,
        "syncAgents": false, "syncSkills": false, "syncAccounts": false, "syncBoosts": false,
        "syncSoundsAndNotifications": false, "syncKeybindings": false, "syncCoordinator": false,
        "syncAutopilot": false,
    });
    for (key, value) in own.as_object().expect("settings") {
        settings[key] = value.clone();
    }
    settings
}

/// `main` picked as the main computer and met by `other`, with Everything else still undecided, as
/// on an install from before it existed.
async fn follow(main: &mut Computer, other: &mut Computer) {
    for computer in [&*main, &*other] {
        let db = crate::storage::open_gxserver_database(&computer.state.paths).expect("database");
        db.execute(
            "INSERT OR REPLACE INTO metadata (key, value, updatedAt) VALUES ('settingsSync', ?1, '')",
            [json!({ "defaultsDecided": true }).to_string()],
        )
        .expect("an earlier Ghostex's sync state");
    }
    meet(main, other).await;
    main.call(
        "/api/setSettingsSyncPrimary",
        json!({ "serverId": main.id }),
    )
    .await;
    meet(main, other).await;
}

fn changes(preview: &Value, computer: &str) -> Vec<String> {
    preview["categories"]
        .as_array()
        .expect("categories")
        .iter()
        .flat_map(|category| category["computers"].as_array().expect("computers"))
        .filter(|entry| entry["serverId"] == json!(computer))
        .inspect(|entry| assert_eq!(entry["known"], json!(true), "{computer} is known"))
        .flat_map(|entry| entry["changes"].as_array().expect("changes").clone())
        .map(|change| {
            format!(
                "{}: {} > {}",
                change["title"].as_str().unwrap_or_default(),
                change["from"].as_str().unwrap_or_default(),
                change["to"].as_str().unwrap_or_default()
            )
        })
        .collect()
}

#[tokio::test]
async fn everything_else_is_shown_first_copied_and_can_be_undone_on_one_computer() {
    let mut main = Computer::new(
        "S1a",
        existing(json!({ "chatCopyOnSelect": true, "agentPermissionLevel": "all" })),
    )
    .await;
    let mut laptop = Computer::new(
        "S2b",
        existing(json!({ "chatCopyOnSelect": false, "agentPermissionLevel": "risky" })),
    )
    .await;
    follow(&mut main, &mut laptop).await;

    // Different settings: nothing is turned on or changed without asking.
    assert_eq!(main.status().await["offerEverythingElse"], json!(true));
    assert_eq!(laptop.settings()["chatCopyOnSelect"], json!(false));
    let preview = main
        .call(
            "/api/previewSettingsSync",
            json!({ "switches": ["syncEverythingElse"] }),
        )
        .await;
    let listed = changes(&preview, "S2b");
    assert_eq!(listed.len(), 1, "only what differs and travels: {listed:?}");
    assert!(listed[0].ends_with(": off > on"), "{listed:?}");

    main.call(
        "/api/turnOnSettingsSync",
        json!({ "switches": ["syncEverythingElse"] }),
    )
    .await;
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["chatCopyOnSelect"], json!(true));
    assert_eq!(laptop.settings()["agentPermissionLevel"], json!("risky"));
    let copy = laptop.status().await["followBackup"].clone();
    assert_eq!(copy["count"], json!(1), "{copy}");
    assert_eq!(copy["switches"], json!(["Everything else"]));

    // A later change on the main computer still arrives, and the copy stays the laptop's own.
    let mut newer = main.settings();
    newer["chatTypeToReply"] = json!(false);
    main.write(newer);
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["chatTypeToReply"], json!(false));

    laptop
        .call("/api/restoreSettingsSyncBackup", json!({}))
        .await;
    laptop.app_saves().await;
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["chatCopyOnSelect"], json!(false));
    assert_ne!(laptop.settings()["chatTypeToReply"], json!(false));
    assert_eq!(laptop.settings()["syncEverythingElse"], json!(false));
    // The main computer keeps its own settings; only the switch went off there.
    assert_eq!(main.settings()["chatCopyOnSelect"], json!(true));
    assert_eq!(main.settings()["chatTypeToReply"], json!(false));
    assert_eq!(main.settings()["syncEverythingElse"], json!(false));
    assert_eq!(laptop.status().await["followBackup"], Value::Null);

    // On again: the copy is what the laptop has now, not the first one.
    let mut own = laptop.settings();
    own["chatInboxReplyArrow"] = json!(false);
    laptop.write(own);
    main.call(
        "/api/turnOnSettingsSync",
        json!({ "switches": ["syncEverythingElse"] }),
    )
    .await;
    meet(&mut main, &mut laptop).await;
    assert_ne!(laptop.settings()["chatInboxReplyArrow"], json!(false));
    laptop
        .call("/api/restoreSettingsSyncBackup", json!({}))
        .await;
    laptop.app_saves().await;
    assert_eq!(laptop.settings()["chatInboxReplyArrow"], json!(false));
}

#[tokio::test]
async fn everything_else_turns_on_by_itself_only_where_nothing_changes() {
    let mut main = Computer::new("S1a", existing(json!({ "chatCopyOnSelect": true }))).await;
    let mut laptop = Computer::new(
        "S2b",
        // Different, but its own: it never travels.
        existing(json!({ "chatCopyOnSelect": true, "startServerAtLogin": true })),
    )
    .await;
    follow(&mut main, &mut laptop).await;
    assert_eq!(main.settings()["syncEverythingElse"], json!(true));
    assert_eq!(laptop.settings()["syncEverythingElse"], json!(true));
    assert_eq!(main.status().await["offerEverythingElse"], json!(false));
    assert_ne!(main.settings()["startServerAtLogin"], json!(true));
}

#[tokio::test]
async fn while_the_main_computer_is_off_nobody_takes_a_third_ones_settings() {
    let mut main = Computer::new("S1a", existing(json!({ "chatCopyOnSelect": true }))).await;
    let mut laptop = Computer::new(
        "S2b",
        existing(json!({ "chatCopyOnSelect": false, "chatTypeToReply": false })),
    )
    .await;
    let mut desk = Computer::new("S3c", existing(json!({ "chatCopyOnSelect": false }))).await;
    follow(&mut main, &mut laptop).await;
    meet(&mut laptop, &mut desk).await;

    // The main computer is off; the switch goes on at the laptop and reaches the desk.
    laptop
        .call(
            "/api/turnOnSettingsSync",
            json!({ "switches": ["syncEverythingElse"] }),
        )
        .await;
    laptop.app_saves().await;
    meet(&mut laptop, &mut desk).await;
    assert_ne!(desk.settings()["chatTypeToReply"], json!(false));
    assert_eq!(laptop.settings()["chatCopyOnSelect"], json!(false));

    // It is back: its settings are everyone's.
    meet(&mut main, &mut laptop).await;
    meet(&mut laptop, &mut desk).await;
    for computer in [&main, &laptop, &desk] {
        assert_eq!(computer.settings()["chatCopyOnSelect"], json!(true));
        assert_ne!(computer.settings()["chatTypeToReply"], json!(false));
    }
}

#[tokio::test]
async fn going_back_waits_for_a_closed_app() {
    let mut main = Computer::new("S1a", existing(json!({ "chatCopyOnSelect": true }))).await;
    let mut laptop = Computer::new("S2b", existing(json!({ "chatCopyOnSelect": false }))).await;
    follow(&mut main, &mut laptop).await;
    main.call(
        "/api/turnOnSettingsSync",
        json!({ "switches": ["syncEverythingElse"] }),
    )
    .await;
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["chatCopyOnSelect"], json!(true));

    // Pressed while the app can't save: the file still says the main computer's.
    let (send, app) = laptop.state.event_hub.client_channel();
    laptop
        .state
        .event_hub
        .unregister_renderer_client("renderer-follow-main")
        .await;
    laptop
        .call("/api/restoreSettingsSyncBackup", json!({}))
        .await;
    assert_eq!(laptop.settings()["chatCopyOnSelect"], json!(true));
    // The app opens: it is asked again, and nothing of the main computer comes back.
    laptop.app = app;
    laptop
        .state
        .event_hub
        .register_renderer_client("renderer-follow-main", send)
        .await;
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["chatCopyOnSelect"], json!(false));
    assert_eq!(main.settings()["chatCopyOnSelect"], json!(true));
}
