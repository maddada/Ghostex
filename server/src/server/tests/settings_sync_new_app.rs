//! A freshly installed Windows app puts its settings file over the one of a WSL Ghostex already in
//! use (settings_sync/settings_file_owner.rs): it must change nothing on the other computers.

use super::settings_sync_follow_main::{existing, follow, meet, Computer};
use super::settings_sync_unsend::synced;
use super::*;

const SPACES: &str = "sidebarSpacesEnabled";

fn with(mut settings: Value, more: Value) -> Value {
    for (key, value) in more.as_object().expect("settings") {
        settings[key] = value.clone();
    }
    settings
}

fn in_use() -> Value {
    existing(json!({ "syncSpaces": true, "syncAppearance": true }))
}

fn chosen() -> Value {
    json!({ "chatUnsendSeconds": 9, "chatEnterSends": false, "chatQueueWhileWorking": true })
}

/// What an app saves at its first start.
fn start() -> Value {
    json!({
        "chatUnsend": false, "chatUnsendAsked": true, "chatUnsendStartedOff": true,
        SPACES: false, "agentSessionMode": { "claude": "non-cli" },
    })
}

/// The copy in WSL of that app's file, once its user chose `own`.
fn moved_in(own: Value) -> Value {
    let app = json!({ "id": "app", "usedWslBefore": false, "startedWith": start() });
    with(with(start(), own), json!({ "windowsAppProfile": app }))
}

/// The user's computer and their WSL Ghostex, in sync, with settings they changed.
async fn two_in_use(wsl_file: Value) -> (Computer, Computer) {
    let mut desk = Computer::new("S1a", in_use()).await;
    let mut wsl = Computer::new("S2b", with(in_use(), wsl_file)).await;
    meet(&mut desk, &mut wsl).await;
    desk.write(with(desk.settings(), chosen()));
    meet(&mut desk, &mut wsl).await;
    assert_eq!(wsl.settings()["chatUnsendSeconds"], json!(9));
    (desk, wsl)
}

/// A round of the WSL server while no other computer has news, and its app saves what came.
async fn round_alone(wsl: &mut Computer) {
    crate::settings_sync::prepare_round(&wsl.state).expect("round");
    wsl.app_saves().await;
}

#[tokio::test]
async fn a_new_windows_app_over_a_used_wsl_gets_the_settings_and_changes_nothing_elsewhere() {
    for before in [
        json!({}),
        json!({ "windowsAppProfile": { "id": "old", "usedWslBefore": true } }),
    ] {
        let (mut desk, mut wsl) = two_in_use(before).await;
        let own = desk.settings();
        wsl.write(moved_in(json!({})));
        round_alone(&mut wsl).await;
        for (key, value) in chosen().as_object().expect("settings") {
            assert_eq!(&wsl.settings()[key], value, "{key}");
        }
        meet(&mut desk, &mut wsl).await;
        assert_eq!(desk.settings(), own);
        // On, as nobody chose anything about it.
        assert_eq!(
            synced(&desk, "always/setting/chatUnsend"),
            Some(json!(true))
        );
        // From here on, what the user changes in the new app is a change like any other.
        for (key, value) in [("chatUnsendSeconds", json!(12)), (SPACES, json!(true))] {
            wsl.write(with(wsl.settings(), json!({ key: value })));
        }
        meet(&mut desk, &mut wsl).await;
        wsl.write(with(wsl.settings(), json!({ SPACES: false })));
        meet(&mut desk, &mut wsl).await;
        assert_eq!(desk.settings()["chatUnsendSeconds"], json!(12));
        assert_eq!(desk.settings()[SPACES], json!(false));
    }
}

#[tokio::test]
async fn an_app_that_moves_to_a_used_wsl_sends_what_its_user_chose_and_nothing_else() {
    let (mut desk, mut wsl) = two_in_use(json!({})).await;
    let mut own = desk.settings();
    wsl.write(moved_in(json!({ "chatUnsendSeconds": 20 })));
    round_alone(&mut wsl).await;
    meet(&mut desk, &mut wsl).await;
    own["chatUnsendSeconds"] = json!(20);
    assert_eq!(desk.settings(), own);
    assert_eq!(wsl.settings()["chatUnsendSeconds"], json!(20));
    assert_eq!(wsl.settings()["chatQueueWhileWorking"], json!(true));
}

#[tokio::test]
async fn the_app_that_already_used_this_wsl_keeps_sending_its_changes_when_it_updates() {
    let (mut desk, mut wsl) = two_in_use(json!({})).await;
    let app = json!({ "id": "same", "usedWslBefore": true });
    // Back to the default is a choice too.
    let update = json!({
        "windowsAppProfile": app, "chatUnsendSeconds": 20, SPACES: false, "chatEnterSends": true,
    });
    wsl.write(with(wsl.settings(), update));
    meet(&mut desk, &mut wsl).await;
    assert_eq!(desk.settings()["chatUnsendSeconds"], json!(20));
    assert_eq!(desk.settings()[SPACES], json!(false));
    assert_eq!(desk.settings()["chatEnterSends"], json!(true));
}

#[tokio::test]
async fn an_app_that_moves_to_a_wsl_that_synced_with_nobody_keeps_its_settings() {
    let mut wsl = Computer::new("S2b", with(in_use(), chosen())).await;
    round_alone(&mut wsl).await;
    wsl.write(with(in_use(), moved_in(json!({ "chatUnsendSeconds": 20 }))));
    let own = wsl.settings();
    round_alone(&mut wsl).await;
    assert_eq!(wsl.settings()["chatUnsendSeconds"], json!(20));
    // Nor does what the old app had there come up once there is another computer.
    let mut desk = Computer::new("S1a", in_use()).await;
    meet(&mut desk, &mut wsl).await;
    for computer in [&desk, &wsl] {
        assert_ne!(computer.settings()["chatEnterSends"], json!(false));
        assert_ne!(computer.settings()["chatQueueWhileWorking"], json!(true));
    }
    assert_eq!(wsl.settings()[SPACES], own[SPACES]);
}

/// The main computer with Everything else on, and the WSL Ghostex that follows it.
async fn main_and_follower() -> (Computer, Computer) {
    let mut main = Computer::new("S1a", existing(json!({ "chatCopyOnSelect": true }))).await;
    let old = existing(json!({ "chatInboxReplyArrow": false }));
    let mut wsl = Computer::new("S2b", old).await;
    follow(&mut main, &mut wsl).await;
    main.call(
        "/api/turnOnSettingsSync",
        json!({ "switches": ["syncEverythingElse"] }),
    )
    .await;
    meet(&mut main, &mut wsl).await;
    assert_ne!(wsl.settings()["chatInboxReplyArrow"], json!(false));
    (main, wsl)
}

#[tokio::test]
async fn an_app_that_moves_to_a_wsl_with_a_main_computer_follows_it_and_can_go_back() {
    let (mut main, mut wsl) = main_and_follower().await;
    let own = main.settings();

    // The new app's user had chosen something: the main computer's setting wins there too.
    wsl.write(moved_in(json!({ "chatTypeToReply": false })));
    round_alone(&mut wsl).await;
    meet(&mut main, &mut wsl).await;
    assert_eq!(main.settings(), own);
    assert_ne!(wsl.settings()["chatTypeToReply"], json!(false));
    assert_eq!(wsl.settings()["chatCopyOnSelect"], json!(true));

    // Go back brings that choice back here, and nothing of the app before it.
    wsl.call("/api/restoreSettingsSyncBackup", json!({})).await;
    wsl.app_saves().await;
    meet(&mut main, &mut wsl).await;
    assert_eq!(wsl.settings()["chatTypeToReply"], json!(false));
    assert_ne!(wsl.settings()["chatInboxReplyArrow"], json!(false));
    assert_ne!(wsl.settings()["chatCopyOnSelect"], json!(true));
    assert_ne!(main.settings()["chatTypeToReply"], json!(false));
}

#[tokio::test]
async fn a_go_back_the_old_app_never_saved_does_not_reach_the_new_one() {
    let (mut main, mut wsl) = main_and_follower().await;
    wsl.call("/api/restoreSettingsSyncBackup", json!({})).await;
    wsl.app_saves_nothing().await;
    assert_ne!(wsl.settings()["chatInboxReplyArrow"], json!(false));
    wsl.write(moved_in(
        json!({ "chatInboxReplyArrow": wsl.settings()["chatInboxReplyArrow"] }),
    ));
    round_alone(&mut wsl).await;
    meet(&mut main, &mut wsl).await;
    assert_ne!(wsl.settings()["chatInboxReplyArrow"], json!(false));
}
