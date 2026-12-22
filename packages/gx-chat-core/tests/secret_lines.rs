//! A finished secret request is one status row in the transcript, where it happened, beside the
//! model line it is drawn like (`transcript/secret_lines.rs`).

use ghostex_gx_chat_core::extras::transcript_search::{transcript_matches, SearchFolds};
use ghostex_gx_chat_core::{ChatContext, ChatState};
use ghostex_gx_protocol::{ChatMessage, SecretLine};
use serde_json::{json, Value};

const T0: i64 = 1_793_818_000_000;

fn row(id: &str, role: &str, at: i64, blocks: Value) -> ChatMessage {
    serde_json::from_value(
        json!({ "id": id, "role": role, "timestamp": at, "source": "transcript", "blocks": blocks }),
    )
    .expect("a chat message")
}

fn text(id: &str, role: &str, at: i64, text: &str) -> ChatMessage {
    row(id, role, at, json!([{ "type": "text", "text": text }]))
}

fn lines(value: Value) -> Vec<SecretLine> {
    serde_json::from_value(value).expect("secret lines")
}

/// A turn whose call waited for the secret, answered while the call ran, then a model change.
fn turn() -> Vec<ChatMessage> {
    vec![
        text("u1", "user", T0, "deploy it"),
        row(
            "c1",
            "assistant",
            T0 + 1_000,
            json!([{ "type": "tool-call", "name": "Bash", "callId": "c1",
                "input": { "command": "ghostex secret request --label 'Example token'" } }]),
        ),
        row(
            "r1",
            "tool",
            T0 + 9_000,
            json!([{ "type": "tool-result", "callId": "c1", "output": "{\"status\":\"saved\"}" }]),
        ),
        text("a1", "assistant", T0 + 10_000, "Deployed."),
        text(
            "m1",
            "user",
            T0 + 20_000,
            "<local-command-stdout>Set model to `claude-opus-5-6`</local-command-stdout>",
        ),
    ]
}

fn chat(mut rows: Vec<ChatMessage>, secret_lines: Value) -> ChatState {
    let mut state = ChatState::default();
    state.session.agent = Some("claude".into());
    state.session.secret_lines = Some(lines(secret_lines));
    for (at, row) in rows.iter_mut().enumerate() {
        row.byte_offset.get_or_insert(at as u64 * 100);
    }
    state.messages.list = rows.into_iter().map(std::sync::Arc::new).collect();
    state.messages.list_revision += 1;
    state.messages.composition_identity += 1;
    state
}

fn items(state: &mut ChatState) -> Vec<Value> {
    let context = ChatContext {
        now_ms: (T0 + 60_000) as f64,
        ..Default::default()
    };
    ghostex_gx_chat_core::session::composition::compose_cached(state, None, false);
    ghostex_gx_chat_core::transcript::rows::refresh(state, &context);
    ghostex_gx_chat_core::transcript::rows::rows(state, &context)
        .iter()
        .map(|item| serde_json::to_value(item).expect("an item"))
        .collect()
}

/// The status rows in view, in the order they draw: a finished turn's stay out of its fold
/// (`artifacts`), the others are rows of their own.
fn status_rows(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .flat_map(|item| {
            let kept = item["artifacts"].as_array().cloned().unwrap_or_default();
            std::iter::once(item["message"].clone()).chain(kept)
        })
        .map(|message| message["suppressed"].clone())
        .filter(|row| row["kind"] == "status")
        .collect()
}

fn status_labels(items: &[Value]) -> Vec<String> {
    status_rows(items)
        .iter()
        .map(|row| row["label"].as_str().unwrap().to_string())
        .collect()
}

fn saved() -> Value {
    json!([{ "id": "l1", "label": "Example token", "outcome": "saved", "atMs": T0 + 8_000 }])
}

#[test]
fn a_line_stays_in_view_where_it_happened_like_the_model_line() {
    let mut state = chat(turn(), saved());
    let drawn = items(&mut state);
    assert_eq!(
        status_labels(&drawn),
        ["Secret saved: Example token", "Set model to Opus 5.6"]
    );
    // Its turn keeps it above the reply, out of the "Worked for" fold, which still counts one
    // call: the line does not split the call from its result.
    let turn = drawn
        .iter()
        .find(|item| item["kind"] == "completed-work")
        .expect("the finished turn");
    assert_eq!(turn["artifacts"].as_array().unwrap().len(), 1);
    let whole = serde_json::to_string(turn).unwrap();
    assert!(whole.contains("1 tool call"), "{whole}");
}

#[test]
fn composing_again_and_new_rows_never_double_it() {
    let mut state = chat(turn(), saved());
    items(&mut state);
    let later = text("u2", "user", T0 + 30_000, "thanks");
    state.messages.list.push(std::sync::Arc::new(later));
    state.messages.list_revision += 1;
    state.messages.composition_identity += 1;
    // The frame that follows carries the same lines again, as every frame does.
    state.session.secret_lines = Some(lines(saved()));
    assert_eq!(
        status_labels(&items(&mut state))
            .iter()
            .filter(|label| label.starts_with("Secret"))
            .count(),
        1
    );
}

#[test]
fn every_outcome_has_its_words_and_look() {
    for (outcome, words, subject, tone) in [
        ("saved", "Secret saved: Example token", "secret", "ok"),
        (
            "reused",
            "Saved secret used again: Example token",
            "secret",
            "ok",
        ),
        (
            "declined",
            "Secret declined: Example token",
            "secretClosed",
            "neutral",
        ),
        (
            "withdrawn",
            "Secret request withdrawn: Example token",
            "secretClosed",
            "neutral",
        ),
        (
            "expired",
            "Secret request expired: Example token",
            "secretClosed",
            "neutral",
        ),
    ] {
        let mut state = chat(
            turn(),
            json!([{ "id": "l", "label": "Example token", "outcome": outcome, "atMs": T0 + 8_000 }]),
        );
        let drawn = items(&mut state);
        let line = &status_rows(&drawn)[0];
        assert_eq!(line["label"], words);
        assert_eq!(line["subject"], subject);
        assert_eq!(line["tone"], tone);
    }
    // An outcome only a newer gxserver knows draws nothing, and its frame still reads.
    let mut state = chat(
        turn(),
        json!([{ "id": "l", "label": "Example token", "outcome": "later", "atMs": T0 + 8_000 }]),
    );
    assert_eq!(status_labels(&items(&mut state)), ["Set model to Opus 5.6"]);
}

#[test]
fn a_line_waits_for_history_that_is_not_loaded() {
    let mut state = chat(turn().split_off(3), saved());
    assert_eq!(status_labels(&items(&mut state)), ["Set model to Opus 5.6"]);
}

/// Quiet View and Agent work Quiet keep it in view, as they keep the model line.
#[test]
fn quiet_keeps_it_in_view() {
    use ghostex_gx_chat_core::transcript::chat_look::ChatLookSettings;
    for agent_work in ["default", "reduced", "quiet"] {
        let mut state = chat(turn(), saved());
        state.transcript_view.chat_look =
            state
                .transcript_view
                .chat_look
                .with_settings(&ChatLookSettings {
                    agent_work: Some(agent_work.into()),
                    ..Default::default()
                });
        let whole = serde_json::to_string(&items(&mut state)).unwrap();
        for label in ["Secret saved: Example token", "Set model to Opus 5.6"] {
            assert_eq!(
                whole.matches(&format!("\"label\":\"{label}\"")).count(),
                1,
                "{agent_work}: {label}"
            );
        }
    }
}

#[test]
fn find_treats_it_like_the_model_line() {
    let mut state = chat(turn(), saved());
    let drawn = items(&mut state);
    let found = |query: &str| transcript_matches(&drawn, query, &SearchFolds::default()).len();
    assert_eq!(found("Secret saved"), found("Set model to"));
}
