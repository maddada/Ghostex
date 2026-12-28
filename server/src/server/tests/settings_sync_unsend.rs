//! Unsend is off for new users only (packages/settings-catalog/src/unsend.rs): whoever has it today
//! keeps it, on every one of their computers, and a choice they made stays as it is.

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

#[test]
fn only_a_first_start_with_no_earlier_data_turns_it_off() {
    let file = |paths: &crate::paths::GxserverPaths| {
        paths.app_config_dir.join("native-sidebar-settings.json")
    };
    assert_eq!(
        unsend_keys(&first_start(|_| (), true)),
        [json!(false), json!(true), json!(true)]
    );
    let nothing = [Value::Null, Value::Null, Value::Null];
    // A database from before, with no settings ever saved.
    assert_eq!(unsend_keys(&first_start(|_| (), false)), nothing);
    // Settings that never named Unsend, the most common old install.
    let old = first_start(
        |paths| std::fs::write(file(paths), r#"{"theme":"dark"}"#).expect("settings"),
        true,
    );
    assert_eq!(unsend_keys(&old), nothing);
    // The settings file is gone, and only its last good copy says Ghostex was used.
    let lost = first_start(
        |paths| {
            let mut copy = file(paths).into_os_string();
            copy.push(".bak");
            std::fs::write(copy, "{}").expect("copy");
        },
        true,
    );
    assert_eq!(unsend_keys(&lost), nothing);
}

#[tokio::test]
async fn a_new_computer_never_turns_it_off_on_the_others() {
    let mut desk = Computer::new("S1a", existing(json!({}))).await;
    let mut laptop = Computer::new("S2b", started_off()).await;
    meet(&mut desk, &mut laptop).await;
    assert_ne!(desk.settings()["chatUnsend"], json!(false));
    assert_ne!(desk.settings()["chatUnsendAsked"], json!(true));
    assert_eq!(laptop.settings()["chatUnsend"], json!(false));
    // Nobody chose, so no choice is synced, and the phone hears that it is on.
    assert_eq!(synced(&desk, "always/setting/chatUnsend"), None);
    for computer in [&desk, &laptop] {
        assert_eq!(synced(computer, "always/unsendStarted"), Some(json!("on")));
    }

    // "Keep it on" ends the question on both, and the laptop follows.
    desk.write(existing(json!({ "chatUnsendAsked": true })));
    meet(&mut desk, &mut laptop).await;
    assert_eq!(laptop.settings()["chatUnsend"], json!(true));
    assert_ne!(desk.settings()["chatUnsend"], json!(false));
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
async fn a_new_users_computers_stay_off_until_they_turn_it_on() {
    let mut desk = Computer::new("S1a", started_off()).await;
    let mut laptop = Computer::new("S2b", started_off()).await;
    meet(&mut desk, &mut laptop).await;
    for computer in [&desk, &laptop] {
        assert_eq!(computer.settings()["chatUnsend"], json!(false));
        assert_eq!(synced(computer, "always/unsendStarted"), Some(json!("off")));
    }
    let mut on = started_off();
    on["chatUnsend"] = json!(true);
    desk.write(on);
    meet(&mut desk, &mut laptop).await;
    assert_eq!(laptop.settings()["chatUnsend"], json!(true));
}

#[tokio::test]
async fn a_new_computer_that_went_back_a_version_and_updated_never_turns_it_off() {
    let mut desk = Computer::new("S1a", existing(json!({}))).await;
    let mut laptop = Computer::new("S2b", started_off()).await;
    meet(&mut desk, &mut laptop).await;
    change_sync_state(&laptop, forget_unsend);
    meet(&mut desk, &mut laptop).await;
    assert_eq!(synced(&laptop, "always/setting/chatUnsend"), None);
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
