//! Picking another account shows the switch card on the press and holds sending; a refusal leaves
//! the old account and says why on the card (`menus/switch_press.rs`).

use ghostex_gx_chat_core::composer::document::account_busy;
use ghostex_gx_chat_core::menus::controls::account_switch_status;
use ghostex_gx_chat_core::menus::{actions, switch_press};
use ghostex_gx_chat_core::{ChatContext, ChatState, Effect, RpcOutcome};
use ghostex_gx_protocol::Tri;
use serde_json::json;

const NOW_MS: i64 = 1_798_000_000_000;

/// An idle Claude chat on Home, with Work saved too.
fn chat() -> ChatState {
    let mut state = ChatState::default();
    state.session.agent = Some("claude".into());
    let account = |id: &str| json!({ "id": id, "name": id, "provider": "claude", "status": "ready", "usage": [] });
    state.menus.accounts = Some(json!({
        "accounts": [account("Home"), account("Work")],
        "session": { "provider": "claude", "accountId": "Home" },
    }));
    state
}

fn pick(state: &mut ChatState, account: &str) -> u64 {
    let request = json!({ "operation": "select", "accountId": account });
    let action = json!({ "type": "accounts", "request": request });
    let action = serde_json::from_value(action).expect("an action");
    let context = ChatContext {
        now_ms: NOW_MS as f64,
        ..Default::default()
    };
    let effects = actions::handle(state, &action, &context);
    let sent = effects.iter().find_map(|effect| match effect {
        Effect::SendRpc { request_id, .. } => Some(*request_id),
        _ => None,
    });
    sent.expect("the pick goes out")
}

/// The card's phase, where it goes and why it failed.
fn card(state: &ChatState) -> Option<(String, String, Option<String>)> {
    let shown = account_switch_status(state, NOW_MS).visible?;
    Some((shown.phase, shown.to_account_id?, shown.reason))
}

fn gxserver_reports(state: &mut ChatState, phase: &str) {
    state.session.account_switch = Tri::Value(json!({ "id": "s1", "provider": "claude",
        "source": "manual", "phase": phase, "fromAccountId": "Home", "toAccountId": "Work",
        "updatedAt": "2026-12-24T10:00:00.000Z" }));
}

#[test]
fn a_pick_shows_the_card_at_once_and_a_refusal_says_why() {
    let mut state = chat();
    let request = pick(&mut state, "Work");
    assert_eq!(
        card(&state),
        Some(("switching".into(), "Work".into(), None))
    );
    assert!(account_busy(&state), "sending waits");

    let reason = "This account needs to be reconnected first.";
    let refusal = RpcOutcome::Err {
        message: reason.into(),
        code: Some("badRequest".into()),
        endpoint: None,
    };
    switch_press::settled(&mut state, request, &refusal);
    let failed = Some(("failed".into(), "Work".into(), Some(reason.into())));
    assert_eq!(card(&state), failed);
    assert!(!account_busy(&state), "the old account can be used");
}

#[test]
fn gxservers_own_report_takes_over() {
    let mut state = chat();
    let request = pick(&mut state, "Work");
    gxserver_reports(&mut state, "resuming");
    assert_eq!(card(&state).unwrap().0, "resuming");
    // A late refusal of the call does not cover what gxserver says of the switch.
    let refusal = RpcOutcome::Err {
        message: "Timed out.".into(),
        code: None,
        endpoint: None,
    };
    switch_press::settled(&mut state, request, &refusal);
    assert_eq!(card(&state).unwrap().0, "resuming");
}

#[test]
fn a_lost_answer_does_not_hold_sending_for_ever() {
    let mut state = chat();
    pick(&mut state, "Work");
    switch_press::give_up(&mut state);
    assert_eq!(card(&state), None);
    assert!(!account_busy(&state));
}

#[test]
fn picking_the_account_in_use_shows_nothing() {
    let mut state = chat();
    pick(&mut state, "Home");
    assert_eq!(card(&state), None);
}
