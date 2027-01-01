//! A main computer's settings on the user's other computers (server/src/settings_sync/follow_main.rs,
//! own_report.rs): what would change is known before it happens, each computer keeps a copy of its
//! own, Go back changes only the computer it is pressed on, what belongs to one computer never
//! travels, and nobody takes a third computer's settings while the main one is off.

use std::fs;

use super::*;
use ghostex_settings_catalog::ToJson as _;
use tokio::time::{timeout, Duration};

pub(super) struct Computer {
    pub(super) state: Arc<AppState>,
    id: &'static str,
    app: crate::events::EventClientReceiver,
    _home: tempfile::TempDir,
}

impl Computer {
    pub(super) async fn new(id: &'static str, settings: Value) -> Computer {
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

    pub(super) fn write(&self, settings: Value) {
        fs::write(self.file(), settings.to_string()).expect("settings file");
    }

    pub(super) fn settings(&self) -> Value {
        serde_json::from_slice(&fs::read(self.file()).expect("settings file")).expect("settings")
    }

    /// The user has seen what the call changes, and says yes (settings_sync/not_seen.rs).
    pub(super) async fn call(&self, path: &str, mut params: Value) -> Value {
        params["seen"] = seen(&self.state, path, &params).await;
        self.send(path, json!({ "params": params })).await
    }

    pub(super) async fn refuses(&self, path: &str, params: Value) -> bool {
        self.answer(path, params).await.0 != StatusCode::OK
    }

    async fn answer(&self, path: &str, params: Value) -> (StatusCode, Value) {
        let routed = route_http(
            self.state.clone(),
            rpc_request(path, &self.state.auth_token, json!({ "params": params })),
            "follow-main".to_string(),
        )
        .await;
        let status = routed.response.status();
        (status, response_json(routed.response).await)
    }

    fn skill(&self) -> std::path::PathBuf {
        self.state
            .paths
            .agent_config_home_dir()
            .join(".agents/skills/tidy-notes/SKILL.md")
    }

    fn write_skill(&self, words: &str) {
        fs::create_dir_all(self.skill().parent().expect("folder")).expect("skill folder");
        let text = format!("---\nname: tidy-notes\ndescription: Tidies notes.\n---\n{words}\n");
        fs::write(self.skill(), text).expect("skill");
    }

    pub(super) async fn send(&self, path: &str, body: Value) -> Value {
        ask(self.state.clone(), path, body).await
    }

    /// The desktop app: saves every patch the server hands it, as the real one does.
    pub(super) async fn app_saves(&mut self) {
        self.app_answers(true).await;
    }

    /// The app closed before it saved what the server handed it.
    pub(super) async fn app_saves_nothing(&mut self) {
        self.app_answers(false).await;
    }

    /// The app is open while `call` runs and saves what it is handed, until the call has its
    /// answer: on a busy computer that takes longer than any time set here.
    pub(super) async fn app_saves_during<T>(
        &mut self,
        call: impl std::future::Future<Output = T>,
    ) -> T {
        let answered = tokio::sync::Notify::new();
        let call = async {
            let answer = call.await;
            answered.notify_one();
            answer
        };
        let app = async {
            loop {
                let event = tokio::select! {
                    () = answered.notified() => break,
                    event = self.app.recv() => event,
                };
                let Some(event) = event else { break };
                self.app_answers_one(&event, true).await;
            }
            // What the server handed it with the answer.
            self.app_saves().await;
        };
        tokio::join!(call, app).0
    }

    /// Everything that is there for the app already.
    async fn app_answers(&mut self, saves: bool) {
        while let Ok(Some(event)) = timeout(Duration::from_millis(400), self.app.recv()).await {
            self.app_answers_one(&event, saves).await;
        }
    }

    async fn app_answers_one(&self, event: &Value, saves: bool) {
        let command = &event["command"];
        if command["action"] != json!("updateSettingsPatch") {
            return;
        }
        let mut settings = self.settings();
        for (key, value) in command["payload"]["patch"].as_object().expect("patch") {
            settings[key] = value.clone();
        }
        if saves {
            self.write(settings);
        }
        let id = command["commandId"].as_str().expect("command id");
        self.state
            .event_hub
            .handle_renderer_command_result(&serde_json::Map::from_iter([
                ("commandId".to_string(), json!(id)),
                ("ok".to_string(), json!(saves)),
                ("result".to_string(), json!({ "ok": saves })),
            ]))
            .await;
    }

    async fn status(&self) -> Value {
        self.call("/api/readSettingsSync", json!({})).await
    }

    /// About > Reset all settings, as the app does it (tabs/about/reset.rs).
    async fn reset(&mut self) {
        let stopped = self.stop_sharing().await;
        self.save_defaults(stopped);
    }

    /// The app saves what it is handed while it waits for the answer.
    async fn stop_sharing(&mut self) -> bool {
        let answer = stop_sharing(&self.state);
        self.app_saves_during(answer).await
    }

    /// The one save of a reset: every setting's default, and the Sync switches off with `sync_off`.
    fn save_defaults(&self, sync_off: bool) {
        let mut settings = self.settings();
        for (key, value) in settings.as_object_mut().expect("settings") {
            if let Some(default) = ghostex_settings_catalog::default_value(key) {
                *value = default.to_json().to_value();
            }
        }
        for category in ghostex_gx_core::settings_sync::SYNC_CATEGORIES {
            let key = category.setting_key;
            settings[key] = json!(!sync_off && default_of(key) == json!(true));
        }
        self.write(settings);
    }

    /// The Sync switches this computer's settings file doesn't say are off.
    fn not_off(&self) -> Vec<&'static str> {
        let settings = self.settings();
        ghostex_gx_core::settings_sync::SYNC_CATEGORIES
            .iter()
            .filter(|category| category.available)
            .map(|category| category.setting_key)
            .filter(|key| settings.get(*key) != Some(&json!(false)))
            .collect()
    }

    /// gxserver starts again on the same files.
    pub(super) async fn restart(&mut self) {
        self.state = test_app_state_for(self.state.paths.clone(), self.id);
        let (send, app) = self.state.event_hub.client_channel();
        self.state
            .event_hub
            .register_renderer_client("renderer-follow-main", send)
            .await;
        self.app = app;
    }
}

/// What a yes to call `path` brings with it: the marks of the list of what the call changes.
pub(super) async fn seen(state: &Arc<AppState>, path: &str, params: &Value) -> Value {
    let about = match path {
        "/api/turnOnSettingsSync" => json!({ "switches": params["switches"] }),
        "/api/setSettingsSyncPrimary" | "/api/restoreSettingsSyncComputer" => {
            json!({ "mainServerId": params["serverId"] })
        }
        "/api/answerSettingsSyncOffer" => {
            let switches = ghostex_gx_core::settings_sync::SYNC_CATEGORIES.iter();
            let switches: Vec<&str> = switches.map(|category| category.setting_key).collect();
            json!({ "switches": switches })
        }
        _ => return Value::Null,
    };
    let list = json!({ "params": about });
    let list = ask(state.clone(), "/api/previewSettingsSync", list).await;
    json!(ghostex_gx_core::settings_sync::preview_marks(&list, |_| {
        true
    }))
}

async fn ask(state: Arc<AppState>, path: &str, body: Value) -> Value {
    let request = rpc_request(path, &state.auth_token, body);
    let routed = route_http(state, request, "follow-main".to_string()).await;
    assert_eq!(routed.response.status(), StatusCode::OK, "{path}");
    response_json(routed.response).await["result"].clone()
}

/// Asks gxserver to turn the Sync switches off, and answers whether other computers share.
fn stop_sharing(state: &Arc<AppState>) -> impl std::future::Future<Output = bool> {
    let state = state.clone();
    async move {
        let answer = ask(state, "/api/stopSettingsSync", json!({ "params": {} })).await;
        answer["stopped"].as_bool().expect("an answer")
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
pub(super) async fn meet(one: &mut Computer, other: &mut Computer) {
    for _ in 0..3 {
        let entries = exchange(one, other, json!([])).await;
        let entries = exchange(other, one, entries).await;
        exchange(one, other, entries).await;
        one.app_saves().await;
        other.app_saves().await;
    }
}

/// Settings of a computer in use for a while: its Sync switches were decided long ago.
pub(super) fn existing(own: Value) -> Value {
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

/// `other`, in use for a while too, meets a main computer that was picked before.
async fn follow_too(main: &mut Computer, other: &mut Computer) {
    decided_long_ago(other);
    meet(main, other).await;
}

fn decided_long_ago(computer: &Computer) {
    let db = crate::storage::open_gxserver_database(&computer.state.paths).expect("database");
    db.execute(
        "INSERT OR REPLACE INTO metadata (key, value, updatedAt) VALUES ('settingsSync', ?1, '')",
        [json!({ "defaultsDecided": true }).to_string()],
    )
    .expect("an earlier Ghostex's sync state");
}

/// `main` picked as the main computer and met by `other`, with Everything else still undecided, as
/// on an install from before it existed.
pub(super) async fn follow(main: &mut Computer, other: &mut Computer) {
    decided_long_ago(main);
    decided_long_ago(other);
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

/// The rows an older Ghostex leaves after it saved its state once: only the fields it knows.
fn saved_by_an_older_version(computer: &Computer) {
    let db = crate::storage::open_gxserver_database(&computer.state.paths).expect("database");
    let text: String = db
        .query_row(
            "SELECT value FROM metadata WHERE key = 'settingsSync'",
            [],
            |row| row.get(0),
        )
        .expect("sync state");
    for new in [
        "goingBack",
        "everythingElseDecided",
        "\"items",
        "\"applied",
        "\"starting",
        "\"closed",
    ] {
        assert!(
            !text.contains(new),
            "{new} is in the row an older Ghostex rewrites"
        );
    }
}

#[tokio::test]
async fn a_switch_off_and_on_again_keeps_each_computers_own_copy() {
    let mut main = Computer::new("S1a", existing(json!({ "chatCopyOnSelect": true }))).await;
    let mut laptop = Computer::new("S2b", existing(json!({ "chatCopyOnSelect": false }))).await;
    let mut desk = Computer::new(
        "S3c",
        existing(json!({ "chatCopyOnSelect": false, "chatTypeToReply": false })),
    )
    .await;
    follow(&mut main, &mut laptop).await;
    follow_too(&mut main, &mut desk).await;
    let on = json!({ "switches": ["syncEverythingElse"] });
    main.call("/api/turnOnSettingsSync", on.clone()).await;
    meet(&mut main, &mut laptop).await;
    meet(&mut main, &mut desk).await;
    assert_ne!(desk.settings()["chatTypeToReply"], json!(false));
    saved_by_an_older_version(&desk);

    // Go back on the laptop turns the switch off for all; the desk keeps the main one's settings.
    laptop
        .call("/api/restoreSettingsSyncBackup", json!({}))
        .await;
    laptop.app_saves().await;
    meet(&mut main, &mut laptop).await;
    meet(&mut main, &mut desk).await;
    assert_eq!(desk.settings()["syncEverythingElse"], json!(false));
    // Meanwhile the desk's user changes one of the two themselves.
    let mut own = desk.settings();
    own["chatInboxReplyArrow"] = json!(false);
    desk.write(own);

    main.call("/api/turnOnSettingsSync", on).await;
    meet(&mut main, &mut desk).await;
    desk.call("/api/restoreSettingsSyncBackup", json!({})).await;
    desk.app_saves().await;
    assert_eq!(desk.settings()["chatTypeToReply"], json!(false));
    assert_eq!(desk.settings()["chatCopyOnSelect"], json!(false));
    assert_eq!(desk.settings()["chatInboxReplyArrow"], json!(false));
}

#[tokio::test]
async fn a_computer_nobody_heard_from_stops_everything_else_from_turning_on_by_itself() {
    let mut main = Computer::new("S1a", existing(json!({ "chatCopyOnSelect": true }))).await;
    let mut laptop = Computer::new("S2b", existing(json!({ "chatCopyOnSelect": true }))).await;
    // An older Ghostex the main computer never met: the laptop names it.
    let member = json!([{
        "key": "group/member/S3c", "value": { "name": "Old desk" },
        "hlc": "1700000000000-000000-S2b", "parent": null, "origin": "S2b", "originName": "S2b",
    }]);
    decided_long_ago(&main);
    decided_long_ago(&laptop);
    exchange(&main, &laptop, member).await;
    meet(&mut main, &mut laptop).await;
    main.call("/api/setSettingsSyncPrimary", json!({ "serverId": "S1a" }))
        .await;
    meet(&mut main, &mut laptop).await;
    assert_ne!(main.settings()["syncEverythingElse"], json!(true));
    assert_eq!(main.status().await["offerEverythingElse"], json!(true));
    let preview = main
        .call(
            "/api/previewSettingsSync",
            json!({ "switches": ["syncEverythingElse"] }),
        )
        .await;
    let old = preview["categories"][0]["computers"]
        .as_array()
        .expect("computers")
        .iter()
        .find(|computer| computer["serverId"] == json!("S3c"))
        .expect("the old desk is listed")
        .clone();
    assert_eq!(old["known"], json!(false));
}

#[tokio::test]
async fn right_after_a_switch_went_off_the_main_computer_is_the_one_not_heard_from() {
    let mut main = main_with_settings().await;
    let mut laptop = Computer::new("S2b", existing(json!({}))).await;
    follow(&mut main, &mut laptop).await;
    turn_on_everything_else(&main).await;
    meet(&mut main, &mut laptop).await;
    let mut off = laptop.settings();
    off["syncEverythingElse"] = json!(false);
    laptop.write(off);

    let asked = json!({ "switches": ["syncEverythingElse"] });
    let preview = laptop.call("/api/previewSettingsSync", asked.clone()).await;
    assert_eq!(preview["main"]["known"], json!(true));
    assert_eq!(preview["categories"][0]["mainKnown"], json!(false));

    meet(&mut main, &mut laptop).await;
    let preview = laptop.call("/api/previewSettingsSync", asked).await;
    assert_eq!(preview["categories"][0]["mainKnown"], json!(true));
    changes(&preview, "S2b");
}

#[tokio::test]
async fn without_a_main_computer_everything_else_stays_on_each_computer() {
    let on = |copy: bool| existing(json!({ "chatCopyOnSelect": copy, "syncEverythingElse": true }));
    let mut one = Computer::new("S1a", on(true)).await;
    let mut other = Computer::new("S2b", on(false)).await;
    meet(&mut one, &mut other).await;
    assert_eq!(one.settings()["chatCopyOnSelect"], json!(true));
    assert_eq!(other.settings()["chatCopyOnSelect"], json!(false));
}

#[tokio::test]
async fn a_closed_app_keeps_its_own_copy_when_the_main_one_changes_and_the_switch_goes_off_and_on()
{
    let mut main = Computer::new("S1a", existing(json!({ "completionSound": "glass" }))).await;
    let mut laptop = Computer::new("S2b", existing(json!({ "completionSound": "ping" }))).await;
    follow(&mut main, &mut laptop).await;
    let sounds = json!({ "switches": ["syncSoundsAndNotifications"] });
    main.call("/api/turnOnSettingsSync", sounds.clone()).await;
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["completionSound"], json!("glass"));

    // The laptop's app is closed: the main computer's next choice reaches it, but no file.
    let mut settings = main.settings();
    settings["completionSound"] = json!("arcade");
    main.write(settings);
    for _ in 0..2 {
        let from_main = exchange(&laptop, &main, json!([])).await;
        main.app_saves().await;
        let from_laptop = exchange(&main, &laptop, from_main).await;
        exchange(&laptop, &main, from_laptop).await;
    }
    assert_eq!(laptop.settings()["completionSound"], json!("glass"));

    let mut settings = main.settings();
    settings["syncSoundsAndNotifications"] = json!(false);
    main.write(settings);
    meet(&mut main, &mut laptop).await;
    main.call("/api/turnOnSettingsSync", sounds).await;
    meet(&mut main, &mut laptop).await;
    laptop
        .call("/api/restoreSettingsSyncBackup", json!({}))
        .await;
    laptop.app_saves().await;
    assert_eq!(laptop.settings()["completionSound"], json!("ping"));
}

#[tokio::test]
async fn a_computer_made_the_main_one_by_mistake_keeps_its_own_copy() {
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
    for id in ["S2b", "S1a"] {
        main.call("/api/setSettingsSyncPrimary", json!({ "serverId": id }))
            .await;
        meet(&mut main, &mut laptop).await;
    }
    laptop
        .call("/api/restoreSettingsSyncBackup", json!({}))
        .await;
    laptop.app_saves().await;
    assert_eq!(laptop.settings()["chatCopyOnSelect"], json!(false));
    meet(&mut main, &mut laptop).await;
    assert_eq!(main.settings()["chatCopyOnSelect"], json!(true));
}

#[tokio::test]
async fn a_refused_go_back_changes_nothing_on_any_computer() {
    let mut main = Computer::new("S1a", existing(json!({ "completionSound": "glass" }))).await;
    let mut laptop = Computer::new("S2b", existing(json!({ "completionSound": "ping" }))).await;
    main.write_skill("The office's words.");
    laptop.write_skill("My own words.");
    let words = |computer: &Computer| fs::read_to_string(computer.skill()).expect("skill");
    follow(&mut main, &mut laptop).await;
    main.call(
        "/api/turnOnSettingsSync",
        json!({ "switches": ["syncSoundsAndNotifications", "syncSkills"] }),
    )
    .await;
    meet(&mut main, &mut laptop).await;
    assert!(words(&laptop).contains("The office's words."));

    // The skills folder can't be read right now.
    let skills = laptop
        .state
        .paths
        .agent_config_home_dir()
        .join(".agents/skills");
    let aside = skills.with_file_name("skills-aside");
    fs::rename(&skills, &aside).expect("aside");
    fs::write(&skills, "not a folder").expect("in the way");
    assert!(
        laptop
            .refuses("/api/restoreSettingsSyncBackup", json!({}))
            .await
    );
    fs::remove_file(&skills).expect("out of the way");
    fs::rename(&aside, &skills).expect("back");
    meet(&mut main, &mut laptop).await;
    for computer in [&main, &laptop] {
        assert_eq!(computer.settings()["completionSound"], json!("glass"));
        assert_eq!(computer.settings()["syncSkills"], json!(true));
        assert!(words(computer).contains("The office's words."));
    }

    laptop
        .call("/api/restoreSettingsSyncBackup", json!({}))
        .await;
    laptop.app_saves().await;
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["completionSound"], json!("ping"));
    assert!(words(&laptop).contains("My own words."));
    assert_eq!(main.settings()["completionSound"], json!("glass"));
    assert!(words(&main).contains("The office's words."));
}

// About > Reset all settings (follow_main.rs `stop_sharing`). One setting of Everything else, one of
// Sidebar organization, one that always syncs, and one that belongs to each computer.
const COPY: &str = "chatCopyOnSelect";
const EMPTY: &str = "sidebarHideProjectsWithoutSessions";
const SENDS: &str = "chatEnterSends";
const LEVEL: &str = "agentPermissionLevel";

fn default_of(key: &str) -> Value {
    ghostex_settings_catalog::default_value(key)
        .unwrap_or_else(|| panic!("{key} has a default"))
        .to_json()
        .to_value()
}

fn changed(key: &str) -> Value {
    json!(default_of(key) != json!(true))
}

fn assert_kept(computer: &Computer, name: &str) {
    let settings = computer.settings();
    assert_eq!(settings[COPY], changed(COPY), "{name}: Everything else");
    assert_eq!(settings[EMPTY], changed(EMPTY), "{name}: the sidebar");
}

fn assert_reset(computer: &Computer, name: &str) {
    let settings = computer.settings();
    for key in [COPY, EMPTY, SENDS] {
        // A setting the file doesn't have is at its default.
        let value = settings
            .get(key)
            .cloned()
            .unwrap_or_else(|| default_of(key));
        assert_eq!(value, default_of(key), "{name}: {key}");
    }
}

/// A main computer with settings of its own in every kind of group.
async fn main_with_settings() -> Computer {
    Computer::new(
        "S1a",
        existing(json!({
            "syncSpaces": true, "syncBoosts": true, LEVEL: "risky",
            COPY: changed(COPY), EMPTY: changed(EMPTY), SENDS: changed(SENDS),
        })),
    )
    .await
}

pub(super) async fn turn_on_everything_else(main: &Computer) {
    main.call(
        "/api/turnOnSettingsSync",
        json!({ "switches": ["syncEverythingElse"] }),
    )
    .await;
}

#[tokio::test]
async fn a_reset_while_the_main_computer_is_away_changes_only_what_always_syncs() {
    let mut main = main_with_settings().await;
    let mut laptop = Computer::new("S2b", existing(json!({ "syncSpaces": true }))).await;
    let mut desk = Computer::new("S3c", existing(json!({ LEVEL: "all" }))).await;
    follow(&mut main, &mut laptop).await;
    follow_too(&mut main, &mut desk).await;
    turn_on_everything_else(&main).await;
    meet(&mut main, &mut laptop).await;
    meet(&mut main, &mut desk).await;
    for (computer, name) in [(&laptop, "the laptop"), (&desk, "the desk")] {
        assert_kept(computer, name);
        assert_eq!(computer.settings()[SENDS], changed(SENDS), "{name}");
    }

    // The main computer is away. The laptop is reset, and the desk's user changes a setting.
    laptop.reset().await;
    let mut own = desk.settings();
    own["chatTypeToReply"] = changed("chatTypeToReply");
    desk.write(own);
    meet(&mut laptop, &mut desk).await;
    assert_kept(&desk, "the desk, while the main one is away");
    assert_eq!(desk.settings()[SENDS], default_of(SENDS), "always syncs");
    assert_eq!(desk.not_off(), Vec::<&str>::new());

    // It is back, and meets the others in turn: nothing follows again.
    for _ in 0..2 {
        meet(&mut main, &mut desk).await;
        meet(&mut main, &mut laptop).await;
        meet(&mut laptop, &mut desk).await;
    }
    assert_kept(&main, "the main one");
    assert_kept(&desk, "the desk");
    assert_reset(&laptop, "the laptop");
    for computer in [&main, &laptop, &desk] {
        assert_eq!(computer.not_off(), Vec::<&str>::new(), "{}", computer.id);
    }
    assert_eq!(main.settings()[LEVEL], json!("risky"));
    assert_eq!(desk.settings()[LEVEL], json!("all"));
    assert_eq!(
        desk.settings()["chatTypeToReply"],
        changed("chatTypeToReply"),
        "what was changed on the desk meanwhile"
    );
    // Later choices stay where they are made.
    let mut later = main.settings();
    later[COPY] = default_of(COPY);
    main.write(later);
    meet(&mut main, &mut desk).await;
    assert_kept(&desk, "the desk, later");
}

#[tokio::test]
async fn a_reset_just_after_a_switch_went_on_elsewhere_sends_no_defaults() {
    let mut main = main_with_settings().await;
    let mut laptop = Computer::new("S2b", existing(json!({}))).await;
    follow(&mut main, &mut laptop).await;
    // The laptop hears that Everything else is on for everyone, but its file doesn't say so yet.
    turn_on_everything_else(&main).await;
    // An open app saves right away; the next test is about one that takes long.
    main.app_saves().await;
    let from_main = exchange(&main, &laptop, json!([])).await;
    exchange(&laptop, &main, from_main).await;
    laptop.app_saves_nothing().await;
    assert_ne!(laptop.settings()["syncEverythingElse"], json!(true));

    laptop.reset().await;
    meet(&mut main, &mut laptop).await;
    assert_kept(&main, "the main one");
    assert_reset(&laptop, "the laptop");
    assert_eq!(main.not_off(), Vec::<&str>::new());
    assert_eq!(laptop.not_off(), Vec::<&str>::new());
}

#[tokio::test]
async fn a_switch_on_its_way_to_the_app_is_saved_before_a_reset_saves_the_defaults() {
    let mut main = main_with_settings().await;
    let mut laptop = Computer::new("S2b", existing(json!({ "syncSpaces": true }))).await;
    follow(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()[EMPTY], changed(EMPTY), "shared before");
    // Everything else goes on, and the main computer's app is too busy to save that.
    turn_on_everything_else(&main).await;
    assert_ne!(main.settings()["syncEverythingElse"], json!(true));

    let mut stopped = Box::pin(stop_sharing(&main.state));
    let early = timeout(Duration::from_millis(300), &mut stopped).await;
    assert!(
        early.is_err(),
        "the defaults would be saved before the switch"
    );
    let stopped = main.app_saves_during(stopped).await;
    assert!(stopped);
    assert_eq!(main.not_off(), Vec::<&str>::new());
    main.save_defaults(stopped);

    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()[EMPTY], changed(EMPTY), "the laptop's");
    assert_reset(&main, "the main one");
    assert_eq!(main.not_off(), Vec::<&str>::new());
    // `laptop` never had Everything else in its file (default false), so it stays absent (off)
    // while every switch written there — including `syncSpaces` — is explicitly off.
    assert_eq!(laptop.not_off(), vec!["syncEverythingElse"]);
    assert_eq!(laptop.settings().get("syncEverythingElse"), None);
}

#[tokio::test]
async fn a_reset_without_a_main_computer_leaves_the_other_one_its_sidebar() {
    let mut desk = main_with_settings().await;
    let mut laptop = Computer::new("S2b", existing(json!({ "syncSpaces": true }))).await;
    decided_long_ago(&desk);
    decided_long_ago(&laptop);
    meet(&mut desk, &mut laptop).await;
    assert_eq!(laptop.settings()[EMPTY], changed(EMPTY), "shared before");

    laptop.reset().await;
    meet(&mut desk, &mut laptop).await;
    assert_kept(&desk, "the desk");
    assert_eq!(desk.settings()["syncSpaces"], json!(true), "its own switch");
    assert_eq!(desk.settings()[SENDS], default_of(SENDS), "always syncs");
    assert_reset(&laptop, "the laptop");
    assert_eq!(laptop.not_off(), Vec::<&str>::new());
}

#[tokio::test]
async fn a_reset_of_the_main_computer_leaves_the_others_their_settings_also_after_a_restart() {
    let mut main = main_with_settings().await;
    let mut laptop = Computer::new("S2b", existing(json!({ "syncSpaces": true }))).await;
    follow(&mut main, &mut laptop).await;
    turn_on_everything_else(&main).await;
    meet(&mut main, &mut laptop).await;
    assert_kept(&laptop, "the laptop, before");

    main.reset().await;
    main.restart().await;
    meet(&mut main, &mut laptop).await;
    main.restart().await;
    laptop.restart().await;
    meet(&mut main, &mut laptop).await;
    assert_kept(&laptop, "the laptop");
    assert_reset(&main, "the main one");
    assert_eq!(main.not_off(), Vec::<&str>::new());
    assert_eq!(laptop.not_off(), Vec::<&str>::new());
}

#[tokio::test]
async fn a_reset_that_gives_up_says_that_sync_is_off() {
    let mut main = main_with_settings().await;
    let mut laptop = Computer::new("S2b", existing(json!({}))).await;
    follow(&mut main, &mut laptop).await;
    turn_on_everything_else(&main).await;
    meet(&mut main, &mut laptop).await;

    // The app is open and doesn't say that it saved the switches.
    let (status, body) = main.answer("/api/stopSettingsSync", json!({})).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("Sync is off now"), "{message}");
    assert_kept(&main, "nothing was reset");
    main.app_saves().await;
    assert_eq!(main.not_off(), Vec::<&str>::new());
}

#[tokio::test]
async fn a_new_installs_switches_are_written_as_off_also_when_the_defaults_never_come() {
    // Every switch is on without being in the file: a new install.
    let own = json!({ COPY: changed(COPY), EMPTY: changed(EMPTY) });
    let mut one = Computer::new("S1a", own).await;
    let mut other = Computer::new("S2b", json!({})).await;
    meet(&mut one, &mut other).await;
    assert_ne!(one.not_off(), Vec::<&str>::new());

    // The app gets as far as gxserver's step, and no defaults are saved.
    assert!(one.stop_sharing().await);
    assert_eq!(one.not_off(), Vec::<&str>::new());
    assert_kept(&one, "nothing is lost");
    one.restart().await;
    meet(&mut one, &mut other).await;
    assert_eq!(one.not_off(), Vec::<&str>::new());
    assert_kept(&one, "nothing is lost after a restart");
}

#[tokio::test]
async fn a_computer_alone_keeps_the_default_switches_in_a_reset() {
    let mut one = main_with_settings().await;
    let mut other = Computer::new("S2b", existing(json!({}))).await;
    decided_long_ago(&one);
    assert!(!one.stop_sharing().await);
    one.reset().await;
    one.app_saves().await;
    assert_eq!(one.settings()["syncSpaces"], default_of("syncSpaces"));
    assert_eq!(one.settings()["syncBoosts"], default_of("syncBoosts"));

    // One that is away counts, one that was removed doesn't.
    meet(&mut one, &mut other).await;
    assert!(one.stop_sharing().await);
    one.call(
        "/api/removeSettingsSyncComputer",
        json!({ "serverId": other.id }),
    )
    .await;
    assert!(!one.stop_sharing().await);
}

/// The one way it follows again: the main computer's user chose so meanwhile.
#[tokio::test]
async fn a_switch_the_main_computer_turned_on_again_while_away_wins_over_the_reset() {
    let mut main = main_with_settings().await;
    let mut laptop = Computer::new("S2b", existing(json!({ "syncSpaces": true }))).await;
    follow(&mut main, &mut laptop).await;
    turn_on_everything_else(&main).await;
    meet(&mut main, &mut laptop).await;

    laptop.reset().await;
    let mut off = main.settings();
    off["syncEverythingElse"] = json!(false);
    main.write(off);
    main.status().await;
    turn_on_everything_else(&main).await;
    main.app_saves().await;
    meet(&mut main, &mut laptop).await;
    assert_kept(&main, "the main one");
    assert_eq!(laptop.settings()["syncEverythingElse"], json!(true));
    assert_eq!(
        laptop.settings()[COPY],
        changed(COPY),
        "the main one's again"
    );
    assert_eq!(
        laptop.settings()[EMPTY],
        default_of(EMPTY),
        "that one stays off"
    );
}
