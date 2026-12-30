//! What a coordinator's threads sent to the Inbox stands in its chat where it arrived, one row each,
//! and moves to where it was answered (`transcript/inbox_deliveries.rs`).

use ghostex_gx_chat_core::{ChatContext, ChatState};
use ghostex_gx_protocol::{ChatMessage, InboxDelivery};
use serde_json::{json, Value};
use std::sync::Arc;

const T0: i64 = 1_793_818_000_000;

fn text(id: &str, role: &str, at: i64, text: &str) -> ChatMessage {
    serde_json::from_value(json!({
        "id": id, "role": role, "timestamp": at, "source": "transcript",
        "blocks": [{ "type": "text", "text": text }],
    }))
    .expect("a chat message")
}

fn deliveries(value: Value) -> Arc<Vec<InboxDelivery>> {
    Arc::new(serde_json::from_value(value).expect("deliveries"))
}

fn turns() -> Vec<ChatMessage> {
    vec![
        text("u1", "user", T0, "start"),
        text("a1", "assistant", T0 + 10_000, "Started."),
        text("u2", "user", T0 + 100_000, "and?"),
        text("a2", "assistant", T0 + 110_000, "Going."),
    ]
}

fn chat(mut rows: Vec<ChatMessage>, sent: Value) -> ChatState {
    let mut state = ChatState::default();
    state.session.agent = Some("claude".into());
    *state.session.coordinator_threads = Some(json!({ "threads": [], "items": [] }).into());
    state.session.inbox_deliveries = deliveries(sent);
    for (at, row) in rows.iter_mut().enumerate() {
        row.byte_offset.get_or_insert(at as u64 * 100);
    }
    state.messages.list = rows.into_iter().map(Arc::new).collect();
    changed(&mut state);
    state
}

fn changed(state: &mut ChatState) {
    state.messages.list_revision += 1;
    state.messages.composition_identity += 1;
}

/// Every row in the order it draws, a finished turn's kept ones before its reply.
fn drawn(state: &mut ChatState) -> Vec<Value> {
    let context = ChatContext {
        now_ms: (T0 + 600_000) as f64,
        ..Default::default()
    };
    ghostex_gx_chat_core::session::composition::compose_cached(state, None, false);
    ghostex_gx_chat_core::transcript::rows::refresh(state, &context);
    ghostex_gx_chat_core::transcript::rows::rows(state, &context)
        .iter()
        .map(|item| serde_json::to_value(item).expect("an item"))
        .flat_map(|item| {
            let kept = item["artifacts"].as_array().cloned().unwrap_or_default();
            std::iter::once(item["message"].clone())
                .chain(kept)
                .chain(std::iter::once(item["final"].clone()))
        })
        .filter(|message| message["id"].is_string())
        .collect()
}

fn ids(rows: &[Value]) -> Vec<&str> {
    rows.iter().filter_map(|row| row["id"].as_str()).collect()
}

fn question(settled: Option<i64>) -> Value {
    json!([{
        "id": "Q61", "place": "pings", "kind": "question", "title": "Which name?",
        "thread": "Names", "threadRef": "P1:G2", "atMs": T0 + 50_000,
        "outcome": if settled.is_some() { "picked" } else { "" },
        "answer": if settled.is_some() { "Harbor" } else { "" },
        "settledAtMs": settled,
    }])
}

#[test]
fn it_stands_where_it_arrived_and_moves_to_where_it_was_answered() {
    let mut state = chat(turns(), question(None));
    let rows = drawn(&mut state);
    assert_eq!(ids(&rows), ["u1", "a1", "inbox-delivery:Q61", "u2", "a2"]);
    let card = &rows[2]["systemCard"];
    assert_eq!(card["tooltip"], "Pings \u{b7} Question");
    assert_eq!(card["waits"], true);
    assert_eq!(card["happened"], "");
    assert_eq!(rows[2]["delivered"]["title"], "Names");

    state.session.inbox_deliveries = deliveries(question(Some(T0 + 200_000)));
    let rows = drawn(&mut state);
    assert_eq!(ids(&rows), ["u1", "a1", "u2", "a2", "inbox-delivery:Q61"]);
    assert_eq!(rows[4]["systemCard"]["happened"], "You picked Harbor");
}

#[test]
fn rows_that_arrive_after_it_never_double_it() {
    let mut state = chat(turns(), question(Some(T0 + 200_000)));
    drawn(&mut state);
    let later = text("u3", "user", T0 + 300_000, "thanks");
    state.messages.list.push(Arc::new(later));
    changed(&mut state);
    assert_eq!(
        ids(&drawn(&mut state)),
        ["u1", "a1", "u2", "a2", "inbox-delivery:Q61", "u3"]
    );
}

#[test]
fn only_a_coordinator_shows_them_and_older_ones_wait_for_history() {
    let mut worker = chat(turns(), question(None));
    *worker.session.coordinator_threads = None;
    changed(&mut worker);
    assert_eq!(ids(&drawn(&mut worker)), ["u1", "a1", "u2", "a2"]);

    let mut state = chat(turns().split_off(2), question(None));
    assert_eq!(ids(&drawn(&mut state)), ["u2", "a2"]);
}

#[test]
fn finished_work_has_no_check_mark() {
    let mut state = chat(
        turns(),
        json!([{
            "id": "S4", "place": "finished", "kind": "result", "title": "Renamed it",
            "thread": "Names", "atMs": T0 + 50_000, "outcome": "seen", "settledAtMs": T0 + 60_000,
        }]),
    );
    let rows = drawn(&mut state);
    let card = &rows[2]["systemCard"];
    assert_eq!(card["tooltip"], "Finished");
    assert_eq!(card["happened"], "");
    assert_eq!(card["waits"], false);
}

/// Taken back with its page's card, it must not come up as a card of its own.
#[test]
fn a_page_that_was_taken_back_leaves_no_second_card() {
    let mut sent = question(None);
    sent[0]["pageId"] = "Page1".into();
    let mut state = chat(turns(), sent);
    assert_eq!(drawn(&mut state).len(), 5);
    state.session.retired_page_ids = vec!["page1".into()];
    assert_eq!(ids(&drawn(&mut state)), ["u1", "a1", "u2", "a2"]);
}
