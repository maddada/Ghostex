//! An approval card's reason line and "Stop asking in this chat" (questions/approval_why.rs): what
//! it says, that its notice comes first, and that nothing but the confirmed press sends anything.

use ghostex_gx_chat_core::questions::approval_why;
use ghostex_gx_chat_core::state::ChatState;
use ghostex_gx_chat_core::{ActionKind, ChatRpcMethod, Effect, UserAction};
use serde_json::{json, Value};

fn waiting(id: &str, why: Value) -> ChatState {
    let mut state = ChatState::default();
    state.identity.project_id = "p1".into();
    state.identity.session_id = "s1".into();
    state.session.agent = Some("claude".into());
    state.session.prompt = Some(json!({
        "kind": "approval", "tool": "Bash", "summary": "git push origin gift-cards",
        "toolUseId": id, "why": why,
    }));
    state
}

fn why(from: &str) -> Value {
    json!({ "level": "auto", "from": from, "canStop": true, "counts": "now", "deletesChecked": false })
}

fn press(state: &mut ChatState, op: &str, id: &str) -> Vec<Effect> {
    let mut action = UserAction::new(ActionKind::StopAsking);
    action.params.insert("op".into(), json!(op));
    action.params.insert("id".into(), json!(id));
    approval_why::act(state, &action)
}

#[test]
fn the_line_names_the_level_and_what_set_it() {
    let line = |from: &str| {
        approval_why::project(&waiting("t1", why(from))).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(
        line("chat"),
        "Asked because this chat is set to Ask for risky things."
    );
    let card = approval_why::project(&waiting("t1", why("chat"))).unwrap();
    assert_eq!(
        (&card["level"], &card["levelName"]),
        (&json!("auto"), &json!("Ask for risky things"))
    );
    assert!(line("computer").starts_with("Asked because this computer is set to"));
    assert!(line("project").starts_with("Asked because this project is set to"));
    assert!(line("agent").ends_with("in Settings > Agents."));
}

#[test]
fn the_notice_comes_before_anything_is_sent() {
    let mut state = waiting("t1", why("chat"));
    let card = approval_why::project(&state).unwrap();
    assert_eq!(card["stopLabel"], "Stop asking in this chat");
    assert!(card["notice"].is_null());
    assert!(
        press(&mut state, "confirm", "t1").is_empty(),
        "no notice was read yet"
    );
    assert!(press(&mut state, "open", "t1").is_empty());
    let notice = approval_why::project(&state).unwrap()["notice"].clone();
    assert!(notice["text"]
        .as_str()
        .unwrap()
        .contains("includes delete commands"));
    let sent = press(&mut state, "confirm", "t1");
    match sent.as_slice() {
        [Effect::SendRpc { method, params, .. }] => {
            assert_eq!(*method, ChatRpcMethod::StopAskingInChat);
            assert_eq!(params["toolUseId"], "t1");
            assert_eq!(params["confirmed"], true);
            assert_eq!(params["sessionId"], "s1");
        }
        other => panic!("one call, got {other:?}"),
    }
}

#[test]
fn a_notice_never_counts_for_the_request_that_took_its_place() {
    let mut state = waiting("t1", why("chat"));
    press(&mut state, "open", "t1");
    state.session.prompt = waiting("t2", why("chat")).session.prompt;
    assert!(approval_why::project(&state).unwrap()["notice"].is_null());
    assert!(press(&mut state, "confirm", "t1").is_empty());
    assert!(press(&mut state, "confirm", "t2").is_empty());
}

#[test]
fn back_closes_the_notice_and_sends_nothing() {
    let mut state = waiting("t1", why("chat"));
    press(&mut state, "open", "t1");
    assert!(press(&mut state, "back", "t1").is_empty());
    assert!(approval_why::project(&state).unwrap()["notice"].is_null());
    assert!(press(&mut state, "confirm", "t1").is_empty());
}

#[test]
fn a_card_gxserver_offers_nothing_on_has_no_button() {
    let mut told = why("chat");
    told["canStop"] = json!(false);
    let mut state = waiting("t1", told);
    let card = approval_why::project(&state).unwrap();
    assert!(card["stopLabel"].is_null() && card["stopCommand"].is_null());
    press(&mut state, "open", "t1");
    assert!(press(&mut state, "confirm", "t1").is_empty());
    assert!(approval_why::project(&waiting("t1", Value::Null)).is_none());
}

#[test]
fn a_request_from_before_the_switch_says_why_it_still_waits() {
    let mut told = why("earlier");
    told["level"] = json!("full-access");
    told["canStop"] = json!(false);
    let card = approval_why::project(&waiting("t1", told)).unwrap();
    assert_eq!(
        card["text"],
        "Asked before this chat changed to Skip permissions. New requests run without asking."
    );
    assert_eq!(card["levelName"], "Skip permissions");
    assert!(card["stopLabel"].is_null() && card["settingsLabel"].is_null());
}

#[test]
fn the_users_own_claude_rule_opens_its_file() {
    let rule = json!({
        "level": "auto", "from": "claudeRule", "canStop": false, "counts": "now",
        "deletesChecked": false, "rulesFile": "/home/ada/.claude/settings.json",
    });
    let mut state = waiting("t1", rule);
    let card = approval_why::project(&state).unwrap();
    assert_eq!(card["stopLabel"], "Open my Claude rules");
    assert!(card["settingsLabel"].is_null() && card["text"].is_null());
    assert!(matches!(
        press(&mut state, "rules", "t1").as_slice(),
        [Effect::Open(_)]
    ));
    assert!(press(&mut state, "confirm", "t1").is_empty());
}
