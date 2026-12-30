//! Nothing starts following the main computer before the user has seen what that changes
//! (settings_sync/not_seen.rs): not by a call that doesn't say so, and not by a switch turned on in
//! the settings file.

use super::settings_sync_follow_main::{existing, follow, meet, Computer};
use super::*;

const SWITCH: &str = "syncEverythingElse";
const COPY: &str = "chatCopyOnSelect";
/// Off on both computers, whose sounds are the same.
const SOUNDS: &str = "syncSoundsAndNotifications";
const TURN_ON: &str = "/api/turnOnSettingsSync";
const PICK: &str = "/api/setSettingsSyncPrimary";
const REMOVE: &str = "/api/removeSettingsSyncComputer";
const ADD_BACK: &str = "/api/restoreSettingsSyncComputer";

fn everything_else() -> Value {
    json!({ "switches": [SWITCH] })
}

/// A main computer and a laptop with their own `COPY`.
async fn main_and_laptop(main: bool, laptop: bool) -> (Computer, Computer) {
    let mut main = Computer::new("S1a", existing(json!({ COPY: main }))).await;
    let mut laptop = Computer::new("S2b", existing(json!({ COPY: laptop }))).await;
    follow(&mut main, &mut laptop).await;
    (main, laptop)
}

#[tokio::test]
async fn a_switch_is_turned_on_only_once_its_changes_were_seen() {
    let (mut main, mut laptop) = main_and_laptop(true, false).await;
    assert!(main.refuses(TURN_ON, everything_else()).await);
    let offer = json!({ "accept": true });
    assert!(main.refuses("/api/answerSettingsSyncOffer", offer).await);
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()[COPY], json!(false));
    assert_ne!(main.settings()[SWITCH], json!(true));

    main.call(TURN_ON, everything_else()).await;
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()[COPY], json!(true));
}

#[tokio::test]
async fn what_changes_nothing_needs_no_look() {
    let (mut main, mut laptop) = main_and_laptop(true, true).await;
    let sounds = json!({ "switches": [SOUNDS] });
    assert!(!main.refuses(TURN_ON, sounds.clone()).await);
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()[SOUNDS], json!(true));
    // On already.
    assert!(!main.refuses(TURN_ON, sounds).await);
    // The main computer again, or none.
    assert!(!laptop.refuses(PICK, json!({ "serverId": "S1a" })).await);
    assert!(!laptop.refuses(PICK, json!({ "serverId": null })).await);
}

#[tokio::test]
async fn a_main_computer_is_picked_and_added_back_only_once_its_changes_were_seen() {
    let sounds = |sound: &str, on: bool| existing(json!({ "completionSound": sound, SOUNDS: on }));
    let mut main = Computer::new("S1a", sounds("glass", true)).await;
    let mut laptop = Computer::new("S2b", sounds("ping", false)).await;
    meet(&mut main, &mut laptop).await;
    let pick = json!({ "serverId": "S1a" });
    assert!(laptop.refuses(PICK, pick.clone()).await);
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["completionSound"], json!("ping"));

    laptop.call(PICK, pick.clone()).await;
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["completionSound"], json!("glass"));

    // Taken out, and the laptop's user picks a sound again.
    laptop.call(REMOVE, pick.clone()).await;
    let mut own = laptop.settings();
    own["completionSound"] = json!("arcade");
    own[SOUNDS] = json!(false);
    laptop.write(own);
    let status = laptop.call("/api/readSettingsSync", json!({})).await;
    let computers = status["computers"].as_array().expect("computers");
    assert!(computers
        .iter()
        .any(|computer| computer["serverId"] == "S1a" && computer["wasMain"] == json!(true)));
    assert!(laptop.refuses(ADD_BACK, pick.clone()).await);
    laptop.app_saves().await;
    assert_eq!(laptop.settings()["completionSound"], json!("arcade"));
    laptop.call(ADD_BACK, pick).await;
}

#[tokio::test]
async fn a_switch_turned_on_in_the_settings_file_goes_back_off_and_the_app_says_so() {
    let (mut main, mut laptop) = main_and_laptop(true, false).await;
    // From the main computer and from one that follows it.
    for on_main in [true, false] {
        let computer = if on_main { &mut main } else { &mut laptop };
        let mut on = computer.settings();
        on[SWITCH] = json!(true);
        computer.write(on);
        let mut events = computer.state.event_hub.subscribe();
        computer.call("/api/readSettingsSync", json!({})).await;
        computer.app_saves().await;
        assert_eq!(computer.settings()[SWITCH], json!(false));
        let mut told = 0;
        while let Ok(event) = events.try_recv() {
            told += usize::from(event["note"]["kind"] == json!("syncNotSeen"));
        }
        assert_eq!(told, 1);

        meet(&mut main, &mut laptop).await;
        assert_eq!(laptop.settings()[COPY], json!(false));
        assert_ne!(laptop.settings()[SWITCH], json!(true));
        assert_ne!(main.settings()[SWITCH], json!(true));
    }

    // Turned on where the changes are shown, it stays on.
    main.call(TURN_ON, everything_else()).await;
    meet(&mut main, &mut laptop).await;
    assert_eq!(main.settings()[SWITCH], json!(true));
    assert_eq!(laptop.settings()[COPY], json!(true));
}

#[tokio::test]
async fn a_switch_turned_on_in_the_settings_file_stays_when_nothing_changes() {
    let (mut main, mut laptop) = main_and_laptop(true, true).await;
    let mut on = main.settings();
    on[SOUNDS] = json!(true);
    main.write(on);
    meet(&mut main, &mut laptop).await;
    assert_eq!(main.settings()[SOUNDS], json!(true));
    assert_eq!(laptop.settings()[SOUNDS], json!(true));
}
