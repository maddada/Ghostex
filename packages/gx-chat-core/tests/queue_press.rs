//! Delete, Pause and Send now on a waiting message show on the press, and a refusal puts the message
//! back in its old place (`composer/queue_press.rs`).

use ghostex_gx_chat_core::composer::actions::handle;
use ghostex_gx_chat_core::composer::document::queue;
use ghostex_gx_chat_core::composer::send::settle_queue_mutation;
use ghostex_gx_chat_core::session::before_compose;
use ghostex_gx_chat_core::session::composition::compose;
use ghostex_gx_chat_core::{ChatContext, ChatState, Effect, RpcOutcome};
use ghostex_gx_protocol::ChatBlock;
use serde_json::{json, Value};

fn now() -> ChatContext {
    ChatContext {
        now_ms: 1_798_000_000_000.0,
        ..Default::default()
    }
}

fn row(id: &str, text: &str) -> Value {
    json!({ "id": id, "text": text, "startupSend": false, "state": "queued", "paused": false,
        "createdAt": "2026-12-24T10:00:00.000Z", "updatedAt": "2026-12-24T10:00:00.000Z" })
}

/// A chat with three waiting messages.
fn chat() -> ChatState {
    let mut state = ChatState::default();
    state.session.agent = Some("claude".into());
    *state.session.queue_prompts = Some(rows());
    state.composer.transport.remove_queued_prompt = true;
    state.composer.transport.update_queued_prompt = true;
    state.composer.transport.send_queued_prompt = true;
    state
}

fn rows() -> Vec<Value> {
    vec![row("a", "one"), row("b", "two"), row("c", "three")]
}

fn press(state: &mut ChatState, action: Value) -> u64 {
    let action = serde_json::from_value(action).expect("an action");
    let effects = handle(state, &action, &now());
    before_compose(state, &now());
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::SendRpc { request_id, .. } => Some(*request_id),
            _ => None,
        })
        .expect("the call goes out")
}

fn refuse(state: &mut ChatState, request: u64) {
    let refusal = RpcOutcome::Err {
        message: "The computer can't be reached.".into(),
        code: Some("internal".into()),
        endpoint: None,
    };
    settle_queue_mutation(state, request, &refusal).expect("its own answer");
    before_compose(state, &now());
}

fn answer(state: &mut ChatState, request: u64, queue: Vec<Value>) {
    let ok = RpcOutcome::Ok {
        result: json!({ "queue": queue }),
    };
    settle_queue_mutation(state, request, &ok).expect("its own answer");
    before_compose(state, &now());
}

/// The waiting messages above the chat box.
fn waiting(state: &ChatState) -> Vec<String> {
    let rows = queue(state).prompts.into_iter();
    rows.map(|row| match row.paused.value() {
        Some(true) => format!("{} (paused)", row.text),
        _ => row.text,
    })
    .collect()
}

/// The messages in the chat, with how each is doing.
fn in_chat(state: &ChatState) -> Vec<(String, String)> {
    compose(state, None, false)
        .iter()
        .filter_map(|message| {
            let text = message.blocks.iter().find_map(|block| match block {
                ChatBlock::Text { text } => Some(text.clone()),
                _ => None,
            })?;
            let delivery = message.startup_delivery.as_ref();
            Some((
                text,
                delivery.map(|it| it.state.clone()).unwrap_or_default(),
            ))
        })
        .collect()
}

#[test]
fn a_deleted_message_goes_on_the_press_and_is_back_when_refused() {
    let mut state = chat();
    let delete = json!({ "type": "removeQueue", "promptId": "b" });
    let request = press(&mut state, delete.clone());
    assert_eq!(waiting(&state), ["one", "three"]);
    refuse(&mut state, request);
    assert_eq!(waiting(&state), ["one", "two", "three"], "its old place");

    let request = press(&mut state, delete);
    answer(
        &mut state,
        request,
        vec![row("a", "one"), row("c", "three")],
    );
    assert_eq!(waiting(&state), ["one", "three"]);
}

#[test]
fn a_message_sent_now_moves_into_the_chat_and_is_back_when_refused() {
    let mut state = chat();
    let send = json!({ "type": "sendQueue", "promptId": "b" });
    let request = press(&mut state, send.clone());
    assert_eq!(waiting(&state), ["one", "three"]);
    assert_eq!(in_chat(&state), [("two".into(), "sending".into())]);
    refuse(&mut state, request);
    assert_eq!(waiting(&state), ["one", "two", "three"]);
    assert!(in_chat(&state).is_empty());

    // Delivered: it stays in the chat until the transcript has it.
    let request = press(&mut state, send.clone());
    answer(
        &mut state,
        request,
        vec![row("a", "one"), row("c", "three")],
    );
    assert_eq!(waiting(&state), ["one", "three"]);
    assert_eq!(in_chat(&state), [("two".into(), "sending".into())]);

    // Taken, but the agent asked something first: it waits where it was.
    let mut state = chat();
    let request = press(&mut state, send);
    answer(&mut state, request, rows());
    assert_eq!(waiting(&state), ["one", "two", "three"]);
    assert!(in_chat(&state).is_empty());
}

/// The transcript records no message for a command, so it never gets a bubble that can't end.
#[test]
fn a_command_sent_now_gets_no_bubble() {
    let mut state = chat();
    *state.session.queue_prompts = Some(vec![row("a", "/compact")]);
    press(&mut state, json!({ "type": "sendQueue", "promptId": "a" }));
    assert!(in_chat(&state).is_empty());
    assert_eq!(queue(&state).prompts[0].state, "sending");
}

#[test]
fn a_paused_message_says_so_on_the_press_and_goes_on_waiting_when_refused() {
    let mut state = chat();
    let pause = json!({ "type": "pauseQueue", "promptId": "a", "paused": true });
    let request = press(&mut state, pause);
    assert_eq!(waiting(&state), ["two", "three", "one (paused)"]);
    refuse(&mut state, request);
    assert_eq!(waiting(&state), ["one", "two", "three"]);
}

/// Two quick presses: each one's answer decides about its own message only, and neither the other's
/// answer nor an update from before the press brings a deleted message back.
#[test]
fn quick_presses_stand_on_their_own() {
    let mut state = chat();
    let first = press(
        &mut state,
        json!({ "type": "removeQueue", "promptId": "a" }),
    );
    let second = press(
        &mut state,
        json!({ "type": "removeQueue", "promptId": "c" }),
    );
    assert_eq!(waiting(&state), ["two"]);
    answer(&mut state, second, vec![row("a", "one"), row("b", "two")]);
    assert_eq!(waiting(&state), ["two"], "the first is still on its way");
    refuse(&mut state, first);
    assert_eq!(waiting(&state), ["one", "two"]);
}

/// An old gxserver sends no version: the first call's late answer still lists what the second took.
#[test]
fn a_late_answer_brings_nothing_back() {
    let mut state = chat();
    let remove = |id: &str| json!({ "type": "removeQueue", "promptId": id });
    let first = press(&mut state, remove("a"));
    let second = press(&mut state, remove("c"));
    answer(&mut state, second, vec![row("b", "two")]);
    answer(&mut state, first, vec![row("b", "two"), row("c", "three")]);
    assert_eq!(waiting(&state), ["two"]);
}

/// The answer to a Pause arrives after another device has resumed the message.
#[test]
fn an_answer_older_than_the_queue_ends_its_press() {
    let mut state = chat();
    let pause = json!({ "type": "pauseQueue", "promptId": "a", "paused": true });
    let request = press(&mut state, pause);
    state.session.server_queue_version = Some(2);
    let mut paused = rows();
    paused[0]["paused"] = json!(true);
    let ok = RpcOutcome::Ok {
        result: json!({ "queue": paused, "queueVersion": 1 }),
    };
    settle_queue_mutation(&mut state, request, &ok).expect("its own answer");
    assert_eq!(waiting(&state), ["one", "two", "three"]);
}

#[test]
fn a_dragged_order_stays_when_another_message_is_paused() {
    let mut state = chat();
    state.composer.transport.reorder_queue = true;
    let drag = json!({ "type": "moveQueue", "promptId": "c", "targetId": "a" });
    let dragged = press(&mut state, drag);
    assert_eq!(waiting(&state), ["three", "one", "two"]);
    let pause = json!({ "type": "pauseQueue", "promptId": "a", "paused": true });
    let paused = press(&mut state, pause);
    assert_eq!(waiting(&state), ["three", "two", "one (paused)"]);
    refuse(&mut state, paused);
    assert_eq!(waiting(&state), ["three", "one", "two"]);
    refuse(&mut state, dragged);
    assert_eq!(waiting(&state), ["one", "two", "three"]);
}

/// The first Edit holds the only copy of the message once it has left the queue.
#[test]
fn a_second_edit_waits_for_the_first() {
    let mut state = chat();
    let edit = json!({ "type": "removeQueue", "promptId": "a", "edit": true });
    press(&mut state, edit.clone());
    let again = serde_json::from_value(edit).expect("an action");
    assert!(handle(&mut state, &again, &now()).is_empty());
}

/// The buttons are on the message's row and in its popup: after Send now or Delete no other call
/// goes out, and after a refusal the message is there to press again.
#[test]
fn a_message_on_its_way_out_takes_no_second_press() {
    let send = json!({ "type": "sendQueue", "promptId": "b" });
    let edit = json!({ "type": "removeQueue", "promptId": "b", "edit": true });
    let delete = json!({ "type": "removeQueue", "promptId": "b" });
    for first in [&send, &delete] {
        let mut state = chat();
        let request = press(&mut state, first.clone());
        for second in [&send, &edit, &delete] {
            let second = serde_json::from_value(second.clone()).expect("an action");
            let effects = handle(&mut state, &second, &now());
            assert!(effects.is_empty(), "{first} then {second:?}");
        }
        refuse(&mut state, request);
        assert_eq!(waiting(&state), ["one", "two", "three"], "{first}");
        press(&mut state, send.clone());
    }
}

/// The answer to an Edit can get lost with the view that asked: the message still waits then, and
/// Send now and Delete must work on it.
#[test]
fn an_unanswered_edit_leaves_the_other_buttons_working() {
    for next in [
        json!({ "type": "sendQueue", "promptId": "b" }),
        json!({ "type": "removeQueue", "promptId": "b" }),
    ] {
        let mut state = chat();
        state.composer.transport.queue_prompt = true;
        press(
            &mut state,
            json!({ "type": "removeQueue", "promptId": "b", "edit": true }),
        );
        press(&mut state, next);
        assert_eq!(waiting(&state), ["one", "three"]);
    }
}
