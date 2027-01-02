//! What settings sync must never take for "the user deleted it": something this computer can't
//! send, can't read, or doesn't sync at all.
use std::collections::BTreeMap;
use std::fs;

use sha2::{Digest, Sha256};

use super::settings_sync_follow_main::{existing, Computer};
use super::settings_sync_unsend::synced;
use super::*;

fn computer(temp: &tempfile::TempDir) -> Arc<AppState> {
    let state = test_app_state_for(get_gxserver_paths(Some(temp.path().to_path_buf())), "S1a");
    fs::create_dir_all(&state.paths.app_config_dir).unwrap();
    fs::create_dir_all(&state.paths.app_state_dir).unwrap();
    fs::write(
        state
            .paths
            .app_config_dir
            .join("native-sidebar-settings.json"),
        "{}",
    )
    .unwrap();
    state
}

/// Another computer sends `entries`; the values this one holds afterwards, by key.
async fn exchange(state: &Arc<AppState>, entries: Value) -> BTreeMap<String, Value> {
    let routed = route_http(
        state.clone(),
        rpc_request(
            crate::settings_sync::EXCHANGE_ENDPOINT,
            &state.auth_token,
            json!({ "serverId": "S9z", "name": "S9z", "entries": entries }),
        ),
        "exchange".to_string(),
    )
    .await;
    assert_eq!(routed.response.status(), StatusCode::OK);
    response_json(routed.response).await["result"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["key"].as_str().unwrap().to_string(),
                entry["value"].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_skill_too_large_to_sync_is_not_removed_from_the_other_computers() {
    const KEY: &str = "skills/own/my-skill";
    let temp = tempfile::tempdir().unwrap();
    let state = computer(&temp);
    let skill = state
        .paths
        .agent_config_home_dir()
        .join(".agents/skills/my-skill");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "---\nname: my-skill\n---\nhi").unwrap();
    let sent = exchange(&state, json!([])).await[KEY].clone();
    assert!(!sent.is_null());
    fs::write(skill.join("big.bin"), vec![7u8; 600 * 1024]).unwrap();
    assert_eq!(exchange(&state, json!([])).await[KEY], sent);
    assert!(skill.join("big.bin").exists());
    // Really deleted, it goes everywhere.
    fs::remove_dir_all(&skill).unwrap();
    assert!(exchange(&state, json!([])).await[KEY].is_null());
}

#[tokio::test]
async fn a_damaged_boosts_file_comes_back_instead_of_deleting_every_boost() {
    let temp = tempfile::tempdir().unwrap();
    let state = computer(&temp);
    let ask = |params: Value| {
        crate::boosts::handle(&state.paths, params.as_object().unwrap())
            .unwrap()
            .to_string()
    };
    ask(json!({ "op": "addCustom", "label": "Mine", "prompt": "Do it" }));
    exchange(&state, json!([])).await;
    let file = state.paths.app_state_dir.join("boosts.json");
    fs::write(&file, "{ half").unwrap();
    let values = exchange(&state, json!([])).await;
    let mine: Vec<_> = values
        .iter()
        .filter(|(key, _)| key.starts_with("boosts/custom"))
        .collect();
    assert!(
        !mine.is_empty() && mine.iter().all(|(_, value)| !value.is_null()),
        "{mine:?}"
    );
    assert!(ask(json!({ "op": "list" })).contains("Mine"));
}

#[tokio::test]
async fn a_synced_account_change_keeps_new_sessions_on_the_hub() {
    use crate::accounts::model::{NewSessionAccount, Provider};
    let temp = tempfile::tempdir().unwrap();
    let state = computer(&temp);
    let db = open_gxserver_database(&state.paths).unwrap();
    let mut registry = crate::accounts::store::read(&db).unwrap();
    // An account's id is the hash of its login.
    let id = format!("codex-{}", hex::encode(Sha256::digest(b"gone")));
    let account = json!({ "id": id, "provider": "codex", "selector": "1", "identity": "gone",
        "name": "Gone", "color": "neutral", "showInTitlebar": true, "eligible": true,
        "sharedHistory": true });
    registry
        .accounts
        .push(serde_json::from_value(account).unwrap());
    let pinned = |id: &str| NewSessionAccount::Pinned { id: id.into() };
    registry
        .new_session_accounts
        .insert(Provider::Claude, pinned("cliproxy:hub1"));
    registry
        .new_session_accounts
        .insert(Provider::Codex, pinned(&id));
    crate::accounts::store::write(&db, &registry).unwrap();
    let key = format!("accounts/account/{id}");
    assert!(!exchange(&state, json!([])).await[&key].is_null());
    // The user removes that account on another computer.
    let removed_at = chrono::Utc::now().timestamp_millis() + 1_000;
    exchange(
        &state,
        json!([{ "key": key, "value": null, "origin": "S9z",
            "hlc": format!("{removed_at:013}-000000-S9z") }]),
    )
    .await;
    let chosen = crate::accounts::store::read(&db)
        .unwrap()
        .new_session_accounts;
    assert_eq!(
        chosen.get(&Provider::Claude),
        Some(&pinned("cliproxy:hub1"))
    );
    assert_eq!(chosen.get(&Provider::Codex), None);
}

/// Work's Columns view had a setting until 15.1; computers on 15.0 still sync it.
#[tokio::test]
async fn a_setting_this_version_no_longer_has_stays_synced_and_is_never_written_here() {
    const GONE: &str = "coordinator/setting/coordinatorBoardView";
    const KNOWN: &str = "always/setting/chatUnsendSeconds";
    let mut new = Computer::new("S1a", existing(json!({ "syncCoordinator": true }))).await;
    let sent_at = chrono::Utc::now().timestamp_millis();
    let entry = |key: &str, value: Value| {
        json!({ "key": key, "value": value, "origin": "S9z",
            "hlc": format!("{sent_at:013}-000000-S9z") })
    };
    let entries = json!([entry(GONE, json!("columns")), entry(KNOWN, json!(9))]);
    exchange(&new.state, entries).await;
    new.app_saves().await;
    // Later rounds, with nothing new, don't bring it back either.
    for _ in 0..2 {
        assert_eq!(exchange(&new.state, json!([])).await[GONE], "columns");
        new.app_saves().await;
    }
    assert_eq!(new.settings()["chatUnsendSeconds"], json!(9));
    assert_eq!(new.settings().get("coordinatorBoardView"), None);
    assert_eq!(synced(&new, GONE), Some(json!("columns")));
}

#[tokio::test]
async fn older_setup_edits_leave_work_kinds_and_unrelated_settings_intact() {
    use super::settings_sync_follow_main::meet;
    use crate::coordinators::{set_setup_default, setup_default};
    const BASE: &str = "coordinator/setup/defaults";
    const WORK: &str = "coordinator/setup/workKinds/v1";
    const OTHER: &str = "always/setting/chatUnsendSeconds";
    let mut desk = Computer::new(
        "S1a",
        existing(json!({"syncCoordinator": true, "chatUnsendSeconds": 9})),
    )
    .await;
    let mut laptop = Computer::new("S2b", existing(json!({"syncCoordinator": true}))).await;
    let kinds: Vec<_> = (0..9)
        .map(|i| {
            json!({
                "id":format!("kind-{i}"), "name":format!("Kind {i}"), "when":"x".repeat(1900),
                "models":[{"agent":"codex","model":"test"}]
            })
        })
        .collect();
    let mut setup = json!({"version":1, "carryOn":true, "kinds":kinds, "kindOptions":{"hard":{"mostLeft":true}}});
    let save = |computer: &Computer, value: &Value| {
        let db = open_gxserver_database(&computer.state.paths).unwrap();
        set_setup_default(&db, Some(value)).unwrap();
    };
    let read = |computer: &Computer| {
        let db = open_gxserver_database(&computer.state.paths).unwrap();
        setup_default(&db).unwrap().unwrap()
    };
    save(&desk, &setup);
    let sent = exchange(&desk.state, json!([])).await;
    desk.app_saves().await;
    assert!(sent[WORK].to_string().len() > 16 * 1024);
    assert!(sent[BASE].to_string().len() <= 16 * 1024);
    assert_eq!(sent[BASE], json!({"version":1,"carryOn":true}));
    assert_eq!(sent[OTHER], 9);
    // A downgraded server compares only its known settings against this baseline.
    {
        let db = open_gxserver_database(&desk.state.paths).unwrap();
        let saved: String = db
            .query_row(
                "SELECT value FROM metadata WHERE key='settingsSync'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let saved: Value = serde_json::from_str(&saved).unwrap();
        assert!(saved["valueBaselines"]["coordinator"].get(WORK).is_none());
    }
    // An old peer rebuilds just the original setup. It also sends another changed setting.
    let stamp = chrono::Utc::now().timestamp_millis() + 1;
    let entry = |key: &str, value: Value| {
        json!({
            "key":key,"value":value,"origin":"S9z","hlc":format!("{stamp:013}-000000-S9z")
        })
    };
    let mut old = sent[BASE].clone();
    old["carryOn"] = json!(false);
    exchange(
        &desk.state,
        json!([entry(BASE, old.clone()), entry(OTHER, json!(7))]),
    )
    .await;
    desk.app_saves().await;
    setup["carryOn"] = json!(false);
    assert_eq!(read(&desk), setup);
    assert_eq!(desk.settings()["chatUnsendSeconds"], 7);
    meet(&mut desk, &mut laptop).await;
    assert_eq!(read(&laptop), setup);
    assert_eq!(laptop.settings()["chatUnsendSeconds"], 7);
    // A downgraded peer retains the newer remote entry but cannot update the
    // local work document or keep the separate baseline. Upgrade must import it.
    {
        let db = open_gxserver_database(&laptop.state.paths).unwrap();
        db.execute("UPDATE metadata SET value=json_remove(value, '$.workKindsBaseline') WHERE key='settingsSync'", []).unwrap();
        let mut stale = setup.clone();
        stale["kinds"][0]["name"] = json!("Older local name");
        set_setup_default(&db, Some(&stale)).unwrap();
    }
    meet(&mut laptop, &mut desk).await;
    assert_eq!(read(&laptop), setup);
    assert_eq!(read(&desk), setup);
    // A current editor deliberately removes the last kind and option.
    save(&laptop, &old);
    meet(&mut laptop, &mut desk).await;
    assert_eq!(read(&desk), old);
    assert_eq!(synced(&desk, WORK), None);
}
