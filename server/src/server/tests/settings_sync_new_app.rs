//! A freshly installed Windows app puts its settings file over the one of a WSL Ghostex already in
//! use (settings_sync/settings_file_owner.rs): it must change nothing on the other computers.

use super::settings_sync_follow_main::{existing, meet, Computer};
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

/// The copy in WSL of what an app saved at its first start.
fn started(profile: &str) -> Value {
    json!({
        "chatUnsend": false, "chatUnsendAsked": true, "chatUnsendStartedOff": true,
        SPACES: false, "windowsAppProfile": profile,
    })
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
    for before in [json!({}), json!({ "windowsAppProfile": "old" })] {
        let (mut desk, mut wsl) = two_in_use(before).await;
        let own = desk.settings();
        wsl.write(started("app new spaces-started-off"));
        round_alone(&mut wsl).await;
        for (key, value) in chosen().as_object().expect("settings") {
            assert_eq!(&wsl.settings()[key], value, "{key}");
        }
        meet(&mut desk, &mut wsl).await;
        assert_eq!(desk.settings(), own);
        assert_eq!(synced(&desk, "always/setting/chatUnsend"), None);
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
async fn an_app_in_use_that_moves_to_a_used_wsl_keeps_its_settings_but_turns_nothing_off() {
    let (mut desk, mut wsl) = two_in_use(json!({})).await;
    let own = json!({ "chatUnsendSeconds": 20, "chatEnterSends": false });
    wsl.write(with(started("app spaces-started-off"), own));
    round_alone(&mut wsl).await;
    meet(&mut desk, &mut wsl).await;
    assert_eq!(wsl.settings()["chatUnsendSeconds"], json!(20));
    assert_eq!(desk.settings()["chatUnsendSeconds"], json!(20));
    assert_ne!(desk.settings()[SPACES], json!(false));
    assert_ne!(desk.settings()["chatUnsend"], json!(false));
}

#[tokio::test]
async fn the_app_that_already_used_this_wsl_keeps_sending_its_changes_when_it_updates() {
    let (mut desk, mut wsl) = two_in_use(json!({})).await;
    let update = json!({ "windowsAppProfile": "same", "chatUnsendSeconds": 20, SPACES: false });
    wsl.write(with(wsl.settings(), update));
    meet(&mut desk, &mut wsl).await;
    assert_eq!(desk.settings()["chatUnsendSeconds"], json!(20));
    assert_eq!(desk.settings()[SPACES], json!(false));
}
