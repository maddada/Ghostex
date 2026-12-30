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
    // The "ok" to a report is never drawn (`session/appended_notes.rs`).
    assert_eq!(
        ids(&compose(&state, None, false)),
        ["asked", "started", "step-line:430000", "report"]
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

/// The ids of the messages in view under Quiet View, in the order they are drawn, and the words of
/// its lines. A line's last row can be a finished turn, whose reply and kept rows stay in view
/// after the line (`QuietTail`).
fn quiet(rows: Vec<Arc<ChatMessage>>, lines: &[(i64, &str)]) -> (Vec<String>, Vec<String>) {
    let mut state = coordinator(rows, lines);
    ghostex_gx_chat_core::transcript::quiet_view::apply_settings(&mut state, Default::default());
    state.messages.composed = compose(&state, None, false);
    let context = ChatContext {
        now_ms: (T0 + 600_000) as f64,
        ..Default::default()
    };
    ghostex_gx_chat_core::transcript::rows::refresh(&mut state, &context);
    let doc = assemble_with(&state, &context, &mut AssembleCache::default());
    let folds = doc.quiet_view.expect("Quiet View").stretches;
    let id = |row: &Value| {
        let id = row["id"].as_str().expect("a row's id");
        id.replace(&T0.to_string()[..7], "")
    };
    let mut seen = Vec::new();
    for (at, item) in ghostex_gx_chat_core::transcript::rows::rows(&state, &context)
        .iter()
        .enumerate()
    {
        let item = serde_json::to_value(item).expect("an item");
        let line = folds
            .iter()
            .find(|line| (line.start..line.end).contains(&at));
        if item["message"].is_object() {
            if line.is_none() {
                seen.push(id(&item["message"]));
            }
            continue;
        }
        // A finished turn by itself, or several drawn as one row.
        let turns = match item["turns"].as_array() {
            Some(turns) => turns.clone(),
            None => vec![item],
        };
        for (place, turn) in turns.iter().enumerate() {
            let kept = line.map(|line| {
                line.tail
                    .as_ref()
                    .filter(|tail| tail.row == at)
                    .and_then(|tail| tail.turns.iter().find(|it| it.turn == place))
            });
            for row in turn["artifacts"].as_array().into_iter().flatten() {
                let shown = kept.is_none_or(|tail| {
                    tail.is_some_and(|tail| tail.artifacts.iter().any(|id| row["id"] == **id))
                });
                if shown {
                    seen.push(id(row));
                }
            }
            let reply = &turn["finalMessage"];
            if reply.is_object() && kept.is_none_or(|tail| tail.is_some_and(|tail| tail.reply)) {
                seen.push(id(reply));
            }
        }
    }
    (seen, folds.iter().map(|line| line.text.clone()).collect())
}

#[test]
fn a_line_stays_in_view_between_the_reports_that_fold() {
    let mut rows = chat();
    rows.push(row("second", "user", REPORT, 120_000));
    rows.push(row("second-ack", "assistant", "ok", 122_000));
    let (seen, lines) = quiet(rows, &[(90_000, "**Lake page:** half done.")]);
    assert_eq!(seen, ["asked", "started", "step-line:490000"], "{lines:?}");
    let reports = lines.iter().filter(|line| line.contains("report")).count();
    assert_eq!(reports, 2, "one before the update, one after: {lines:?}");
}

#[test]
fn a_line_is_no_answer_to_the_user() {
    // The user asks, a report joins, Ghostex writes a line, and only then the answer comes.
    let rows = vec![
        row("asked", "user", "How far is the forest page?", 0),
        row("report", "user", REPORT, 10_000),
        row(
            "answer",
            "assistant",
            "The forest page has its path and light.",
            60_000,
        ),
    ];
    let (seen, lines) = quiet(rows, &[(30_000, "**Lake page:** half done.")]);
    assert_eq!(seen, ["asked", "step-line:430000", "answer"], "{lines:?}");
}
