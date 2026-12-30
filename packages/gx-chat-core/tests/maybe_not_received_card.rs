//! A message nobody can tell about, which a move brought along
//! (server/src/joined_chat/handed_over.rs), has its own words and offers Retry and Remove.

use ghostex_gx_chat_core::composer::delivery_card::project;
use ghostex_gx_chat_core::composer::delivery_words::MAYBE_NOT_RECEIVED;
use ghostex_gx_chat_core::ChatState;
use ghostex_gx_protocol::ChatMessage;
use serde_json::{json, Value};

fn card(reason: &str) -> Value {
    let row = json!({ "id": "Q1", "text": "hello", "startupSend": true, "state": "failed",
        "errorMessage": reason });
    let message: ChatMessage = serde_json::from_value(json!({
        "id": "startup:Q1", "role": "user", "source": "client", "timestamp": null,
        "blocks": [{ "type": "text", "text": "hello" }],
        "startupDelivery": { "promptId": "Q1", "state": "failed", "errorMessage": reason },
    }))
    .unwrap();
    let mut state = ChatState::default();
    state.messages.composed = vec![message.into()];
    state.session.queue_prompts = Some(vec![row]).into();
    project(&state).0["Q1"].clone()
}

#[test]
fn it_says_that_nobody_can_tell() {
    let card = card(MAYBE_NOT_RECEIVED);
    assert_eq!(card["title"], "Maybe not received");
    assert_eq!(card["sentence"], MAYBE_NOT_RECEIVED);
    assert_eq!(card["level"], "needs");
    let offers = |list: &str, id: &str| {
        let items = card[list].as_array().unwrap();
        items.iter().any(|item| item["id"] == id)
    };
    assert!(offers("buttons", "retry"));
    assert!(offers("menu", "remove"));
}

#[test]
fn another_reason_still_says_not_sent() {
    assert_eq!(card("The agent refused your message.")["title"], "Not sent");
}
