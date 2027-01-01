//! Broadcast mode: the card of a chat whose account was removed, and its waiting row, name no account.

use ghostex_gx_chat_core::state::ChatState;
use ghostex_gx_chat_core::{composer, questions, ChatContext, Document};
use serde_json::{json, Value};

/// The card and the waiting row's sentence, as the chat draws them.
fn drawn(broadcast: bool, title: &str, detail: &str, reason: &str) -> (Value, Value) {
    let mut state = ChatState::default();
    state.core.screenshot_mode = broadcast;
    state.session.agent = Some("claude".into());
    state.session.terminal_notice = Some(json!({
        "kind": "loginExpired", "severity": "error", "source": "watchdog", "title": title, "detail": detail,
        "actions": [{"id": "useOwnLogin", "label": "Use this computer's login", "kind": "restartAgent"}],
    }));
    *state.session.queue_prompts = Some(vec![
        json!({"id": "q1", "text": "Go on", "state": "queued", "waitReason": reason,
            "createdAt": "2027-01-01T00:00:00Z", "updatedAt": "2027-01-01T00:00:00Z"}),
    ]);
    let mut document = Document::default();
    questions::document::document(&state, &ChatContext::default(), &mut document);
    let card = serde_json::to_value(&document.terminal_notice).unwrap();
    let queue = serde_json::to_value(composer::document::queue(&state)).unwrap();
    (card, queue["prompts"][0]["waitReason"].clone())
}

const BELONGS: &str =
    "This conversation belongs to Jane Private, which keeps its chats apart. Switch to it to go on.";

#[test]
fn the_card_and_the_waiting_row_name_no_account() {
    let (card, reason) = drawn(
        true,
        "Jane Old was removed",
        BELONGS,
        "Switch to Jane Private to send this.",
    );
    assert_eq!(card["title"], "Account removed");
    assert_eq!(
        card["detail"],
        "This conversation belongs to an account that keeps its chats apart."
    );
    assert_eq!(card["actions"][0]["id"], "useOwnLogin");
    assert_eq!(
        reason,
        "This conversation belongs to an account that keeps its chats apart."
    );
}

#[test]
fn sentences_without_a_name_stay() {
    let detail = "This chat's Claude account was removed from Ghostex. Use this computer's login to continue. Waiting messages stay queued until then.";
    let waits = "Use this computer’s login or switch accounts to send this.";
    let (card, reason) = drawn(true, "Account removed", detail, waits);
    assert_eq!(
        (&card["title"], &card["detail"]),
        (&json!("Account removed"), &json!(detail))
    );
    assert_eq!(reason, waits);
}

#[test]
fn without_broadcast_mode_the_names_show() {
    let waits = "Switch to Jane Private to send this.";
    let (card, reason) = drawn(false, "Jane Old was removed", BELONGS, waits);
    assert_eq!(
        (&card["title"], &card["detail"]),
        (&json!("Jane Old was removed"), &json!(BELONGS))
    );
    assert_eq!(reason, waits);
}

/// The waiting message drawn in the chat itself: its card's sentence, an answered question's line,
/// and a refused start that holds the card's words.
#[test]
fn no_other_drawn_sentence_names_the_account() {
    let mut model = json!({
        "deliveryCard": {"title": "Waiting to send", "sentence": "Switch to Jane to send this."},
        "questions": [{"queuedStatus": "Switch to Jane to send this."}],
        "startupDelivery": {"waitReason": "Switch to Jane to send this.",
            "errorMessage": "Claude can't start. This conversation belongs to Jane, which keeps its chats apart. Switch to it to go on. Try again."},
        "other": "Switch to dark mode to see this.",
    });
    ghostex_gx_chat_core::transcript::screen_mask::mask_model(&mut model);
    let unnamed = "This conversation belongs to an account that keeps its chats apart.";
    assert_eq!(model["deliveryCard"]["sentence"], unnamed);
    assert_eq!(model["questions"][0]["queuedStatus"], unnamed);
    assert_eq!(model["startupDelivery"]["waitReason"], unnamed);
    assert_eq!(
        model["startupDelivery"]["errorMessage"],
        format!("Claude can't start. {unnamed} Try again.")
    );
    assert_eq!(model["other"], "Switch to dark mode to see this.");
}
