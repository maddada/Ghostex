//! A message that waits for an account (`sendNow` on its queue row,
//! server/src/accounts/limit_hold.rs) offers Send now on its card; other waits do not.

use ghostex_gx_chat_core::composer::delivery_card::project;
use ghostex_gx_chat_core::ChatState;
use ghostex_gx_protocol::ChatMessage;
use serde_json::{json, Value};

fn state(row: Value) -> ChatState {
    let mut state = ChatState::default();
    let message: ChatMessage = serde_json::from_value(json!({
        "id": "startup:Q1", "role": "user", "source": "client", "timestamp": null, "blocks": [{ "type": "text", "text": "hello" }],
        "startupDelivery": { "promptId": "Q1", "state": row["state"], "waitReason": row["waitReason"] },
    }))
    .unwrap();
    state.messages.composed = vec![message.into()];
    state.session.queue_prompts = Some(vec![row]).into();
    state
}

fn buttons(row: Value) -> Vec<Value> {
    let (cards, _) = project(&state(row));
    cards["Q1"]["buttons"].as_array().unwrap().clone()
}

#[test]
fn a_message_that_waits_for_an_account_can_go_now() {
    let row = |send_now: bool, state: &str| {
        json!({ "id": "Q1", "text": "hello", "startupSend": true, "state": state,
            "waitReason": "Waiting for an account.", "sendNow": send_now })
    };
    let shown = buttons(row(true, "queued"));
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["label"], "Send now");
    assert_eq!(
        shown[0]["command"],
        json!({ "type": "sendQueue", "promptId": "Q1" })
    );
    assert!(buttons(row(false, "queued")).is_empty());
    // It is on its way: a second press would send nothing anyway.
    assert!(buttons(row(true, "sending")).is_empty());
}
