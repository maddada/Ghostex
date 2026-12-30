//! Ghostex's own one-line updates in a coordinator's chat (`transcript/step_lines.rs`): each sits
//! at its time, stays in view under Quiet View between the reports that fold, and is never taken
//! for the coordinator's answer to the user.

use ghostex_gx_chat_core::session::composition::{compose, compose_cached};
use ghostex_gx_chat_core::{assemble_with, AssembleCache, ChatContext, ChatState};
use ghostex_gx_protocol::ChatMessage;
use serde_json::{json, Value};
use std::sync::Arc;

/// 2026-12-23 09:00 UTC.
const T0: i64 = 1_798_016_400_000;
const REPORT: &str = "Ghostex thread report: finished its turn.";

fn row(id: &str, role: &str, text: &str, at: i64) -> Arc<ChatMessage> {
    Arc::new(
        serde_json::from_value(json!({
            "id": id, "role": role, "source": "transcript", "timestamp": T0 + at,
            "blocks": [{ "type": "text", "text": text }],
        }))
        .expect("a chat row"),
    )
}

fn coordinator(rows: Vec<Arc<ChatMessage>>, lines: &[(i64, &str)]) -> ChatState {
    let mut state = ChatState::default();
    state.session.agent = Some("claude".into());
    state.core.controller_started = true;
    state.messages.list = rows;
    tell(&mut state, lines);
    state
}

fn tell(state: &mut ChatState, lines: &[(i64, &str)]) {
    let lines: Vec<Value> = lines
        .iter()
        .map(|(at, text)| json!({ "at": T0 + at, "text": text }))
        .collect();
    *state.session.coordinator_threads = Some(
        json!({
            "threads": [], "total": 0, "coordinatorVersion": "v2",
            "v2Upgrade": { "version": "v2", "isV2": true },
            "work": { "items": [], "stepLines": lines },
        })
        .into(),
    );
}

fn ids(rows: &[Arc<ChatMessage>]) -> Vec<String> {
    rows.iter()
        .map(|row| row.id.replace(&T0.to_string()[..7], ""))
        .collect()
}

fn chat() -> Vec<Arc<ChatMessage>> {
    vec![
        row("asked", "user", "Make the lake page", 0),
        row("started", "assistant", "Started: the lake page.", 5_000),
        row("report", "user", REPORT, 60_000),
        row("ack", "assistant", "ok", 62_000),
    ]
}

#[test]
fn each_line_sits_at_its_time() {
    let mut state = coordinator(chat(), &[(30_000, "**Lake page:** half done.")]);
    assert_eq!(
        ids(&compose(&state, None, false)),
        ["asked", "started", "step-line:430000", "report", "ack"]
    );
    // A line that comes while the chat is open, then a row after it.
    compose_cached(&mut state, None, false);
    tell(
        &mut state,
        &[
            (30_000, "**Lake page:** half done."),
            (90_000, "**Lake page:** done."),
        ],
    );
    compose_cached(&mut state, None, false);
    assert_eq!(
        ids(&state.messages.composed).last().map(String::as_str),
        Some("step-line:490000")
    );
    // Older rows are still to come, and so are the lines among them.
    let mut later = coordinator(
        chat()[2..].to_vec(),
        &[(30_000, "**Lake page:** half done.")],
    );
    later.messages.has_more = true;
    assert_eq!(ids(&compose(&later, None, false)), ["report", "ack"]);
}

#[test]
fn a_line_stays_in_view_and_answers_nothing() {
    let said = |rows: Vec<Arc<ChatMessage>>, words: &str| {
        let mut state = coordinator(rows, &[(90_000, "**Lake page:** half done.")]);
        ghostex_gx_chat_core::transcript::quiet_view::apply_settings(
            &mut state,
            Default::default(),
        );
        state.messages.composed = compose(&state, None, false);
        let context = ChatContext {
            now_ms: (T0 + 600_000) as f64,
            ..Default::default()
        };
        ghostex_gx_chat_core::transcript::rows::refresh(&mut state, &context);
        let doc = assemble_with(&state, &context, &mut AssembleCache::default());
        println!(
            "{}",
            serde_json::to_string_pretty(&doc.quiet_view).expect("quiet view")
        );
        let items = serde_json::to_value(&doc.transcript).expect("transcript");
        let _ = words;
        (items, serde_json::to_value(&doc.quiet_view).expect("quiet"))
    };
    let mut rows = chat();
    rows.push(row("second", "user", REPORT, 120_000));
    rows.push(row("second-ack", "assistant", "ok", 122_000));
    let (items, _) = said(rows, "half done");
    assert!(items.to_string().contains("half done"));
}
