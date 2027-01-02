//! A Quiet View line never says a turn's time twice, and a line with nothing inside never opens
//! (CDXC:SessionChat 2026-12-23 in `transcript/quiet_contents.rs`).

use ghostex_gx_chat_core::transcript::chat_look::ChatLookSettings;
use ghostex_gx_chat_core::transcript::quiet_view::{
    apply_settings, QuietStretch, QuietViewSettings,
};
use ghostex_gx_chat_core::{assemble_with, AssembleCache, ChatContext, ChatState, TranscriptItem};
use ghostex_gx_protocol::ChatMessage;
use serde_json::{json, Value};

const T0: i64 = 1_794_358_800_000;
const LOOKS: [&str; 3] = ["default", "reduced", "quiet"];

fn row(id: &str, role: &str, at: i64, block: Value) -> ChatMessage {
    serde_json::from_value(json!({
        "id": id, "role": role, "timestamp": T0 + at, "source": "transcript", "blocks": [block],
    }))
    .expect("a chat message")
}

fn text(id: &str, role: &str, at: i64, text: &str) -> ChatMessage {
    row(id, role, at, json!({ "type": "text", "text": text }))
}

fn bash(id: &str, at: i64) -> [ChatMessage; 2] {
    [
        row(
            id,
            "assistant",
            at,
            json!({ "type": "tool-call", "name": "Bash", "callId": id, "input": { "command": "ls" } }),
        ),
        row(
            &format!("{id}-r"),
            "tool",
            at + 500,
            json!({ "type": "tool-result", "callId": id, "output": "a" }),
        ),
    ]
}

/// A prompt whose older rows are still on the server, `calls` as gxserver counted them.
fn held(id: &str, at: i64, calls: Option<u64>) -> ChatMessage {
    let mut value = serde_json::to_value(text(id, "user", at, "go")).unwrap();
    value["deferredWork"] = json!({
        "beforeOffset": 50, "startId": id, "endId": "a1", "completedAt": T0 + at + 2_000,
        "messageCount": 3, "filePaths": [], "toolCallCount": calls,
    });
    serde_json::from_value(value).unwrap()
}

fn chat(rows: Vec<ChatMessage>, look: &str) -> ChatState {
    let mut state = ChatState::default();
    state.session.agent = Some("claude".into());
    state.core.controller_started = true;
    state.transcript_view.chat_look =
        state
            .transcript_view
            .chat_look
            .with_settings(&ChatLookSettings {
                agent_work: Some(look.into()),
                ..Default::default()
            });
    set_rows(&mut state, rows);
    apply_settings(&mut state, QuietViewSettings::default());
    state
}

fn set_rows(state: &mut ChatState, mut rows: Vec<ChatMessage>) {
    for (at, row) in rows.iter_mut().enumerate() {
        row.byte_offset.get_or_insert(at as u64 * 100);
    }
    let rows: Vec<_> = rows.into_iter().map(std::sync::Arc::new).collect();
    state.messages.composed = rows.clone();
    state.messages.list = rows;
    state.messages.compose_generation += 1;
}

/// The lines, and the rows they stand over.
fn read(state: &mut ChatState) -> (Vec<QuietStretch>, Vec<TranscriptItem>) {
    let context = ChatContext {
        now_ms: (T0 + 600_000) as f64,
        ..Default::default()
    };
    ghostex_gx_chat_core::transcript::rows::refresh(state, &context);
    let items = ghostex_gx_chat_core::transcript::rows::rows(state, &context);
    let quiet = assemble_with(state, &context, &mut AssembleCache::default())
        .quiet_view
        .expect("the chat is in Quiet View");
    (quiet.stretches.to_vec(), items)
}

fn only(state: &mut ChatState) -> QuietStretch {
    let (mut lines, _) = read(state);
    assert_eq!(lines.len(), 1, "{lines:?}");
    lines.remove(0)
}

/// What an opened line draws of the finished turns' own times: the title of each card or line
/// still drawn, and each mark.
fn times_inside(line: &QuietStretch, items: &[TranscriptItem]) -> Vec<String> {
    let mut said = Vec::new();
    if line.empty {
        return said; // It does not open.
    }
    for row in line.start..line.end {
        let look = line.turns.iter().find(|look| look.row == row);
        let label = match &items[row] {
            TranscriptItem::CompletedWork { label, .. }
            | TranscriptItem::GroupedWork { label, .. } => label,
            _ => continue,
        };
        match look {
            Some(look) if look.flat => said.extend(look.marks.iter().map(|m| m.text.clone())),
            Some(look) if !look.title.is_empty() => said.push(look.title.clone()),
            _ => said.push(label.clone()),
        }
    }
    said
}

#[test]
fn a_reply_alone_gives_a_line_that_does_not_open() {
    for look in LOOKS {
        let rows = vec![
            text("u1", "user", 0, "It works"),
            text("a1", "assistant", 2_000, "Great."),
        ];
        let mut state = chat(rows, look);
        let line = only(&mut state);
        assert_eq!(line.text, "Worked for 2s", "{look}");
        assert!(line.empty && !line.open, "{look}: {line:?}");
        assert!(line.turns.is_empty() && line.open_inner.is_none() && line.loads.is_empty());

        // Detailed view opens every line that has something inside, and only those.
        state.transcript_view.simple_override = Some(false);
        let line = only(&mut state);
        assert!(line.empty && !line.open, "{look}, Detailed: {line:?}");
    }
}

#[test]
fn a_thought_alone_sits_on_the_line_without_a_second_title() {
    for look in LOOKS {
        let mut state = chat(
            vec![
                text("u1", "user", 0, "Why?"),
                text("t1", "reasoning", 1_000, "Weighing the two layouts."),
                text("a1", "assistant", 2_000, "Because."),
            ],
            look,
        );
        let (lines, items) = read(&mut state);
        let line = &lines[0];
        assert!(!line.empty, "{look}");
        assert_eq!(line.open_text, "Worked for 2s");
        assert!(line.turns[0].flat, "{look}: {line:?}");
        assert!(times_inside(line, &items).is_empty(), "{look}: {line:?}");
    }
}

#[test]
fn a_turn_with_calls_keeps_its_card_titled_by_them() {
    for look in LOOKS {
        let mut rows = vec![text("u1", "user", 0, "go")];
        rows.extend(bash("c1", 1_000));
        rows.extend(bash("c2", 2_000));
        rows.push(text("a1", "assistant", 4_000, "Done."));
        let (lines, items) = read(&mut chat(rows, look));
        assert!(!lines[0].empty);
        assert_eq!(times_inside(&lines[0], &items), ["2 tool calls"], "{look}");
    }
}

#[test]
fn a_running_turn_that_ends_with_nothing_shuts_its_line() {
    let rows = vec![
        text("u1", "user", 0, "It works"),
        text("t1", "reasoning", 1_000, "Short one."),
    ];
    let mut state = chat(rows.clone(), "default");
    state.session.server_working = true;
    // Expand the last turn is off until someone turns it on: one line with the newest thought.
    let line = only(&mut state);
    assert!(line.running && !line.open && !line.empty, "{line:?}");
    assert_eq!(line.text, "Working \u{b7} Short one.");
    if let Some(settings) = state.transcript_view.quiet_view_settings.as_mut() {
        settings.expand_last = true;
    }
    let line = only(&mut state);
    assert!(line.running && line.open && !line.empty, "{line:?}");

    // The thought is not in the finished transcript, as Claude leaves its words out.
    state.session.server_working = false;
    set_rows(
        &mut state,
        vec![rows[0].clone(), text("a1", "assistant", 2_000, "Great.")],
    );
    let line = only(&mut state);
    assert!(line.empty && !line.open && !line.running, "{line:?}");
}

#[test]
fn a_turn_still_on_the_server_is_titled_by_its_counted_calls() {
    for look in LOOKS {
        let rows = |calls| {
            vec![
                held("u1", 0, calls),
                text("a1", "assistant", 2_000, "Done."),
            ]
        };
        let (lines, items) = read(&mut chat(rows(Some(3)), look));
        assert!(!lines[0].empty, "{look}");
        assert_eq!(times_inside(&lines[0], &items), ["3 tool calls"], "{look}");
        assert_eq!(lines[0].loads.len(), 1, "{look}");

        // Nothing counted: what it holds is read onto the line's rail.
        for calls in [Some(0), None] {
            let (lines, items) = read(&mut chat(rows(calls), look));
            assert!(!lines[0].empty && lines[0].turns[0].flat, "{look}");
            assert!(times_inside(&lines[0], &items).is_empty(), "{look}");
            assert_eq!(lines[0].loads.len(), 1, "{look}");
            assert_eq!(lines[0].open_inner.as_deref(), Some("work:u1"), "{look}");

            // Detailed view opens it only once its rows are here.
            let mut state = chat(rows(calls), look);
            state.transcript_view.simple_override = Some(false);
            assert!(!only(&mut state).open, "{look}: nothing read yet");
            state.transcript_view.deferred.insert(
                "u1".into(),
                vec![std::sync::Arc::new(text(
                    "t1",
                    "reasoning",
                    1_000,
                    "Weighing it.",
                ))],
            );
            state.transcript_view.invalidate();
            assert!(only(&mut state).open, "{look}: read back");
        }
    }
}

/// The card's title and the line's own words add up the same calls: gxserver's count
/// already holds the ones that are here.
#[test]
fn a_turn_partly_on_the_server_counts_all_its_calls() {
    for look in LOOKS {
        let mut rows = vec![held("u1", 0, Some(3))];
        rows.extend(bash("b1", 1_000));
        rows.push(text("a1", "assistant", 2_000, "Done."));
        let (lines, items) = read(&mut chat(rows, look));
        assert_eq!(times_inside(&lines[0], &items), ["3 tool calls"], "{look}");
        assert!(
            !lines[0].text.contains("4 tool"),
            "{look}: {}",
            lines[0].text
        );
    }
}

#[test]
fn a_section_read_back_empty_leaves_nothing_to_open() {
    for look in LOOKS {
        let mut state = chat(
            vec![
                held("u1", 0, Some(0)),
                text("a1", "assistant", 2_000, "Done."),
            ],
            look,
        );
        state
            .transcript_view
            .deferred
            .insert("u1".into(), Default::default());
        let line = only(&mut state);
        assert!(line.empty, "{look}: {line:?}");
    }
}

/// Several wake-up turns under one line: a mark stands only over a turn that shows something.
#[test]
fn a_turn_with_nothing_inside_gets_no_mark() {
    let wake = |id: &str, at: i64| {
        text(
            id,
            "user",
            at,
            "<task-notification><task-id>x</task-id><status>completed</status><summary>Watcher</summary></task-notification>",
        )
    };
    for look in LOOKS {
        let mut rows = vec![
            text("u1", "user", 0, "Start it"),
            text("a1", "assistant", 3_000, "Started."),
            wake("w1", 10_000),
        ];
        rows.extend(bash("c1", 11_000));
        rows.push(text("a2", "assistant", 15_000, "Looked at it."));
        let (lines, items) = read(&mut chat(rows, look));
        for line in &lines {
            let inside = times_inside(line, &items);
            assert!(
                !inside
                    .iter()
                    .any(|said| line.open_text.contains(said.as_str())),
                "{look}: {line:?} {inside:?}"
            );
            assert!(
                !inside.iter().any(|said| said.starts_with("Then")),
                "{look}: {line:?}"
            );
        }
    }
}
