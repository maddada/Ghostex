//! Nothing starts following the main computer before the user has seen what that changes
//! (settings_sync/not_seen.rs): not by a call that doesn't say so, and not by a switch turned on in
//! the settings file.

use super::settings_sync_follow_main::{existing, follow, meet, Computer};
use super::*;
use crate::events::EventPayload;
use ghostex_gx_core::settings_sync::preview_marks;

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

/// How often the app was told that a switch went back off.
fn told(events: &mut tokio::sync::broadcast::Receiver<EventPayload>) -> usize {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter(|event| event["note"]["kind"] == json!("syncNotSeen"))
        .count()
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
    // A yes that doesn't say to what.
    let vague = json!({ "switches": [SWITCH], "seen": true });
    assert!(main.refuses(TURN_ON, vague).await);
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
async fn a_yes_counts_for_the_list_it_was_given_to() {
    let sounds = |sound: &str| existing(json!({ "completionSound": sound }));
    let mut main = Computer::new("S1a", sounds("glass")).await;
    let mut laptop = Computer::new("S2b", sounds("ping")).await;
    follow(&mut main, &mut laptop).await;
    let turn_on = json!({ "switches": [SOUNDS] });
    let marks = |list: &Value| json!(preview_marks(list, |_| true));
    let list = json!({ "params": turn_on });
    let shown = main.send("/api/previewSettingsSync", list.clone()).await;
    // The same list, whichever computer is asked.
    let elsewhere = laptop.send("/api/previewSettingsSync", list).await;
    assert_eq!(marks(&shown), marks(&elsewhere));

    // The laptop's user picks another sound before the yes.
    let mut own = laptop.settings();
    own["completionSound"] = json!("arcade");
    laptop.write(own);
    meet(&mut main, &mut laptop).await;
    let yes = |list: &Value| json!({ "params": { "switches": [SOUNDS], "seen": marks(list) } });
    let answer = main.send(TURN_ON, yes(&shown)).await;
    let now = &answer["lookAgain"];
    assert!(now.to_string().contains("Arcade"), "{answer}");
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["completionSound"], json!("arcade"));

    let answer = main.send(TURN_ON, yes(now)).await;
    assert_eq!(answer["lookAgain"], Value::Null);
    meet(&mut main, &mut laptop).await;
    assert_eq!(laptop.settings()["completionSound"], json!("glass"));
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
        crate::settings_sync::prepare_round(&computer.state).expect("round");
        computer.app_saves().await;
        assert_eq!(computer.settings()[SWITCH], json!(false));
        assert_eq!(told(&mut events), 1);
        // Once for each app that opens, until one of them has shown it: an older one can't.
        computer.call("/api/readSettingsSync", json!({})).await;
        assert_eq!(told(&mut events), 0);
        let hub = &computer.state.event_hub;
        let (send, _newer_app) = hub.client_channel();
        hub.register_renderer_client("renderer-newer", send).await;
        computer.call("/api/readSettingsSync", json!({})).await;
        assert_eq!(told(&mut events), 1);
        let shown = json!({ "shown": "syncNotSeen" });
        computer.call("/api/readSettingsSync", shown).await;
        let (send, _another_app) = hub.client_channel();
        hub.register_renderer_client("renderer-another", send).await;
        computer.call("/api/readSettingsSync", json!({})).await;
        assert_eq!(told(&mut events), 0);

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

/// Without a main computer every switch is this computer's own, as before (decision 2026-12-05 in
/// gx-core settings_sync/mod.rs).
#[tokio::test]
async fn without_a_main_computer_a_switch_in_the_settings_file_stays_on() {
    let sounds = |sound: &str| existing(json!({ "completionSound": sound }));
    let mut one = Computer::new("S1a", sounds("glass")).await;
    let mut other = Computer::new("S2b", sounds("ping")).await;
    meet(&mut one, &mut other).await;
    let mut on = one.settings();
    on[SOUNDS] = json!(true);
    one.write(on);
    let mut events = one.state.event_hub.subscribe();
    meet(&mut one, &mut other).await;
    assert_eq!(one.settings()[SOUNDS], json!(true));
    assert_eq!(told(&mut events), 0);
}

/// A move to the main computer that a restart cut short goes on while the pick stands, and asks
/// that again on every pass (gbots/main_computer/job.rs).
#[tokio::test]
async fn a_pick_stands_after_a_restart_without_another_question() {
    let (mut main, mut laptop) = main_and_laptop(true, false).await;
    main.restart().await;
    laptop.restart().await;
    for computer in [&mut main, &mut laptop] {
        let mut events = computer.state.event_hub.subscribe();
        computer.send("/api/readSettingsSync", json!({})).await;
        let group = crate::settings_sync::group_view(&computer.state).expect("the group");
        let pick = group.primary.map(|primary| primary.server_id);
        assert_eq!(pick.as_deref(), Some("S1a"));
        assert_eq!(told(&mut events), 0);
    }
}
