//! Unsend is on for everybody until they choose (packages/settings-catalog/src/unsend.rs), also where
//! a new install once started without it, and a choice stays as it is on every computer.

use super::settings_sync_follow_main::{existing, meet, Computer};
use super::*;

/// What gxserver saves at the first start of a computer that had `before`.
fn first_start(before: impl FnOnce(&crate::paths::GxserverPaths), new_database: bool) -> Value {
    let home = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(home.path().to_path_buf()));
    std::fs::create_dir_all(&paths.app_config_dir).expect("config dir");
    before(&paths);
    crate::native_mode_default::seed_fresh_install_native_mode_once(&paths, new_database);
    crate::shared_settings_file::read_shared_settings(&paths).unwrap_or(json!({}))
}

fn unsend_keys(settings: &Value) -> [Value; 3] {
    ["chatUnsend", "chatUnsendAsked", "chatUnsendStartedOff"]
        .map(|key| settings.get(key).cloned().unwrap_or(Value::Null))
}

fn started_off() -> Value {
    existing(json!({
        "chatUnsend": false, "chatUnsendAsked": true, "chatUnsendStartedOff": true,
    }))
}

fn sync_state(computer: &Computer) -> Value {
    let db = crate::storage::open_gxserver_database(&computer.state.paths).expect("database");
    let saved: String = db
        .query_row(
            "SELECT value FROM metadata WHERE key = 'settingsSync'",
            [],
            |row| row.get(0),
        )
        .expect("sync state");
    serde_json::from_str(&saved).expect("sync state")
}

fn change_sync_state(computer: &Computer, change: impl FnOnce(&mut Value)) {
    let mut state = sync_state(computer);
    change(&mut state);
    let db = crate::storage::open_gxserver_database(&computer.state.paths).expect("database");
    db.execute(
        "UPDATE metadata SET value = ?1 WHERE key = 'settingsSync'",
        [state.to_string()],
    )
    .expect("sync state");
}

/// What a version from before Unsend leaves of this computer's baseline.
fn forget_unsend(state: &mut Value) {
    let baseline = state["valueBaselines"]["always"]
        .as_object_mut()
        .expect("baseline");
    let before = baseline.len();
    baseline.retain(|key, _| !key.contains("chatUnsend"));
    assert!(baseline.len() < before);
}

pub(super) fn synced(computer: &Computer, key: &str) -> Option<Value> {
    let state = sync_state(computer);
    let entry = &state["entries"][key];
    (!entry["value"].is_null()).then(|| entry["value"].clone())
}

/// A round while no other computer has news, and the app saves what came.
async fn round_alone(computer: &mut Computer) {
    crate::settings_sync::prepare_round(&computer.state).expect("round");
    computer.app_saves().await;
}

/// On, and the question still to come: what nothing saved means.
fn on_and_not_asked(computer: &Computer) -> bool {
    let settings = computer.settings();
    let settings = settings.as_object().expect("settings");
    ghostex_settings_catalog::unsend::is_on(settings)
        && ghostex_settings_catalog::unsend::question_open(settings)
}

/// Whether the synced switch only says that nobody chose.
fn nobody_chose(computer: &Computer) -> bool {
    let entry = &sync_state(computer)["entries"]["always/setting/chatUnsend"];
    entry["value"] == json!(true) && entry["hlc"] == json!("0000000000000-000000-")
}

#[test]
fn a_first_start_saves_nothing_about_it() {
    for new_database in [true, false] {
        assert_eq!(
            unsend_keys(&first_start(|_| (), new_database)),
            [Value::Null, Value::Null, Value::Null]
        );
    }
}

#[tokio::test]
async fn an_install_that_started_without_it_gets_it_and_is_asked() {
    let mut desk = Computer::new("S1a", started_off()).await;
    // The app saves it a little later: until then nothing reads as a change made here.
    for _ in 0..3 {
        crate::settings_sync::prepare_round(&desk.state).expect("round");
        assert!(nobody_chose(&desk));
    }
    desk.app_saves().await;
    assert_eq!(
        unsend_keys(&desk.settings()),
        [json!(true), json!(false), json!(false)]
    );
    assert!(on_and_not_asked(&desk));
    round_alone(&mut desk).await;
    assert!(nobody_chose(&desk));
    assert_eq!(synced(&desk, "always/unsendStarted"), Some(json!("on")));
    // Turned off from here on, it is a choice, and stays.
    let mut off = desk.settings();
    off["chatUnsend"] = json!(false);
    desk.write(off);
    for _ in 0..3 {
        round_alone(&mut desk).await;
    }
    assert_eq!(desk.settings()["chatUnsend"], json!(false));
}

#[tokio::test]
async fn a_new_user_who_turned_it_on_and_off_again_keeps_it_off() {
    let mut desk = Computer::new("S1a", existing(json!({}))).await;
    round_alone(&mut desk).await;
    // How the entries look after 15.0.x saw the two changes.
    for on in [true, false] {
        desk.write(existing(json!({ "chatUnsend": !on })));
        round_alone(&mut desk).await;
        desk.write(existing(json!({ "chatUnsend": on })));
        round_alone(&mut desk).await;
    }
    desk.write(started_off());
    for _ in 0..2 {
        round_alone(&mut desk).await;
    }
    assert_eq!(
        unsend_keys(&desk.settings()),
        [json!(false), json!(true), json!(false)]
    );
    // And whoever turned it on is not asked.
    let mut laptop = Computer::new("S2b", started_off()).await;
    let mut on = started_off();
    on["chatUnsend"] = json!(true);
    laptop.write(on);
    for _ in 0..2 {
        round_alone(&mut laptop).await;
    }
    assert_eq!(laptop.settings()["chatUnsend"], json!(true));
    assert_eq!(laptop.settings()["chatUnsendAsked"], json!(true));
}

#[tokio::test]
async fn one_that_started_without_it_never_turns_it_on_where_it_was_switched_off() {
    for chosen_first in [true, false] {
        let off = existing(json!({ "chatUnsend": false, "chatUnsendAsked": true }));
        let mut desk = Computer::new("S1a", off).await;
        let mut laptop = Computer::new("S2b", started_off()).await;
        if !chosen_first {
            // On already, before it ever met the computer where it is off.
            round_alone(&mut laptop).await;
            assert!(on_and_not_asked(&laptop));
        }
        meet(&mut desk, &mut laptop).await;
        meet(&mut laptop, &mut desk).await;
        for computer in [&desk, &laptop] {
            assert_eq!(computer.settings()["chatUnsend"], json!(false));
            assert_eq!(computer.settings()["chatUnsendAsked"], json!(true));
        }
    }
}

#[tokio::test]
async fn a_computer_on_an_older_ghostex_follows_and_never_turns_it_off() {
    let mut desk = Computer::new("S1a", existing(json!({}))).await;
    round_alone(&mut desk).await;
    // All a computer that started without it says there: its own "off" stays with it.
    let older = json!([{
        "key": "always/unsendStarted", "value": "off", "hlc": "0000000000000-000000-S2b",
        "parent": null, "origin": "S2b", "originName": "older",
    }]);
    let answer = desk
        .send(
            crate::settings_sync::EXCHANGE_ENDPOINT,
            json!({ "serverId": "S2b", "name": "older", "entries": older }),
        )
        .await;
    desk.app_saves().await;
    assert!(on_and_not_asked(&desk));
    // What it hears back: an "on" that anything a computer says itself comes before.
    let said = answer["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|entry| entry["key"] == "always/setting/chatUnsend")
        .expect("the switch")
        .clone();
    assert_eq!(said["value"], json!(true));
    assert!(said["hlc"].as_str().expect("stamp") < "0000000000000-000000-S");
}

#[tokio::test]
async fn keep_and_turn_off_reach_every_computer() {
    for keep in [true, false] {
        let mut desk = Computer::new("S1a", existing(json!({}))).await;
        let mut laptop = Computer::new("S2b", started_off()).await;
        meet(&mut desk, &mut laptop).await;
        assert!(on_and_not_asked(&desk) && on_and_not_asked(&laptop));
        let mut answered = desk.settings();
        answered["chatUnsendAsked"] = json!(true);
        if !keep {
            answered["chatUnsend"] = json!(false);
        }
        desk.write(answered);
        meet(&mut desk, &mut laptop).await;
        assert_ne!(laptop.settings()["chatUnsend"], json!(!keep));
        assert_eq!(laptop.settings()["chatUnsendAsked"], json!(true));
        assert!(!nobody_chose(&desk) && !nobody_chose(&laptop));
    }
}

#[tokio::test]
async fn an_answer_and_a_choice_reach_the_other_computer() {
    let mut desk = Computer::new("S1a", existing(json!({ "chatUnsendSeconds": 9 }))).await;
    let mut laptop = Computer::new("S2b", existing(json!({}))).await;
    meet(&mut desk, &mut laptop).await;
    assert_eq!(laptop.settings()["chatUnsendSeconds"], json!(9));

    desk.write(existing(json!({
        "chatUnsend": false, "chatUnsendAsked": true, "chatUnsendSeconds": 9,
    })));
    meet(&mut desk, &mut laptop).await;
    assert_eq!(laptop.settings()["chatUnsend"], json!(false));
    assert_eq!(laptop.settings()["chatUnsendAsked"], json!(true));
    assert_eq!(laptop.settings()["chatUnsendSeconds"], json!(9));
}

#[tokio::test]
async fn two_that_started_without_it_both_get_it() {
    let mut desk = Computer::new("S1a", started_off()).await;
    let mut laptop = Computer::new("S2b", started_off()).await;
    meet(&mut desk, &mut laptop).await;
    for computer in [&desk, &laptop] {
        assert!(on_and_not_asked(computer) && nobody_chose(computer));
        assert_eq!(synced(computer, "always/unsendStarted"), Some(json!("on")));
    }
}

#[tokio::test]
async fn a_new_computer_that_went_back_a_version_and_updated_never_turns_it_off() {
    let mut desk = Computer::new("S1a", existing(json!({}))).await;
    let mut laptop = Computer::new("S2b", started_off()).await;
    meet(&mut desk, &mut laptop).await;
    change_sync_state(&laptop, forget_unsend);
    meet(&mut desk, &mut laptop).await;
    assert!(nobody_chose(&laptop));
    assert_ne!(desk.settings()["chatUnsend"], json!(false));
    assert_ne!(desk.settings()["chatUnsendAsked"], json!(true));
}

#[tokio::test]
async fn a_new_computer_never_answers_a_deletion_with_how_it_started() {
    let mut desk = Computer::new("S1a", existing(json!({}))).await;
    let mut old = Computer::new("S3c", existing(json!({}))).await;
    meet(&mut desk, &mut old).await;
    desk.write(existing(json!({ "chatUnsendSeconds": 9 })));
    meet(&mut desk, &mut old).await;
    // The deletion a version from before Unsend sent, as new as the edit it is made from.
    for computer in [&desk, &old] {
        change_sync_state(computer, |state| {
            let mut entry = state["entries"]["always/setting/chatUnsendSeconds"].clone();
            assert!(entry["hlc"].is_string());
            entry["key"] = json!("always/setting/chatUnsend");
            entry["value"] = Value::Null;
            state["entries"]["always/setting/chatUnsend"] = entry;
        });
    }
    let mut laptop = Computer::new("S2b", started_off()).await;
    meet(&mut desk, &mut laptop).await;
    assert_ne!(
        synced(&desk, "always/setting/chatUnsend"),
        Some(json!(false))
    );
    assert_ne!(desk.settings()["chatUnsend"], json!(false));
}
