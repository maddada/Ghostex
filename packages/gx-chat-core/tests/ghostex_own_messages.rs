//! What Ghostex sends an agent by itself leaves no trace in the chat, in any agent's chat and in
//! chats from before gxserver marked such messages: no bubble, gap, time label or "Worked for"
//! line, no number and no place among your messages. The rows are what sessions on a real computer
//! hold (Ghostex AI's first message, a worker's brief, the carry-on after a restart), with
//! synthetic replies between them.

use ghostex_gx_chat_core::protocol::ChatMessage;
use ghostex_gx_chat_core::session::appended_notes::{shown_message, with_system_notes};
use ghostex_gx_chat_core::session::composition::compose;
use ghostex_gx_chat_core::transcript::ghostex_words::{mark_note, SentBy};
use ghostex_gx_chat_core::transcript::presentation::build;
use ghostex_gx_chat_core::{ChatContext, ChatState, TranscriptItem};
use serde_json::{json, Value};

/// 2026-12-23 09:00 UTC.
const T0: i64 = 1_798_016_400_000;
const MINUTE: i64 = 60_000;

const GUIDE: &str = "Read and adhere to this skill: run `ghostex coordinator guide` and follow what it prints for the whole session.";
const GHOSTEX_AI: &str = "Read and adhere to this skill: run `ghostex coordinator guide` and follow what it prints for the whole session.\n\nYou are Ghostex AI, the Ghostex-wide coordinator on this computer and the user's starting point in Ghostex: they ask you about any session, agent, project or computer, or about Ghostex itself, and you help them set it up. Before your first reply, and again after any context compaction, run `ghostex chief guide` and follow it; where it differs from the coordinator guide, it wins. Then greet the user as its \"Your first reply\" section says.";
const CARRY_ON: &str =
    "Ghostex closed while you were working. Carry on where you left off, or say you're finished.";

fn message(value: Value) -> ChatMessage {
    serde_json::from_value(value).expect("a chat row")
}

fn row(id: &str, role: &str, text: &str, at: i64) -> ChatMessage {
    message(json!({
        "id": id,
        "role": role,
        "source": "transcript",
        "timestamp": at,
        "blocks": [{ "type": "text", "text": text }],
    }))
}

/// A call the agent made on the way to its reply, and its result.
fn command(id: &str, at: i64) -> [ChatMessage; 2] {
    [
        message(json!({
            "id": id, "role": "assistant", "source": "transcript", "timestamp": at,
            "blocks": [{ "type": "tool-call", "name": "Bash", "input": { "command": "ghostex chief guide" }, "callId": format!("{id}-call") }],
        })),
        message(json!({
            "id": format!("{id}-result"), "role": "tool", "source": "transcript", "timestamp": at + 1_000,
            "blocks": [{ "type": "tool-result", "output": "# Ghostex AI", "callId": format!("{id}-call") }],
        })),
    ]
}

/// A message as gxserver sends it now.
fn marked(text: &str) -> String {
    let mark = mark_note(text, SentBy::Other).expect("a mark");
    with_system_notes(text, &[&mark])
}

fn drawn(messages: &[ChatMessage]) -> Vec<Value> {
    let mut state = ChatState::default();
    // As a page or a frame of rows joins the chat's list (`session/merge.rs`).
    state.messages.list = messages
        .iter()
        .map(|row| shown_message(row).unwrap_or_else(|| row.clone()))
        .map(std::sync::Arc::new)
        .collect();
    state.messages.composed = compose(&state, None, false);
    let context = ChatContext {
        now_ms: (T0 + 600 * MINUTE) as f64,
        utc_offset_minutes: 0,
        ..Default::default()
    };
    build(&state, &context)
        .items
        .iter()
        .map(|item: &TranscriptItem| serde_json::to_value(item).expect("an item"))
        .collect()
}

/// Whether anything drawn holds `words`.
fn says(items: &[Value], words: &str) -> bool {
    items.iter().any(|item| item.to_string().contains(words))
}

#[test]
fn a_new_ghostex_ai_chat_opens_with_its_greeting() {
    for first in [GHOSTEX_AI.to_string(), marked(GHOSTEX_AI)] {
        let mut rows = vec![row("first", "user", &first, T0)];
        rows.extend(command("read", T0 + 5_000));
        rows.push(row(
            "hello",
            "assistant",
            "Hi, I'm Ghostex AI.",
            T0 + 20_000,
        ));
        let items = drawn(&rows);
        // The greeting alone: no bubble, and no "Worked for" line for reading the guide.
        assert_eq!(items.len(), 1, "{items:#?}");
        assert!(says(&items, "Hi, I'm Ghostex AI."));
        assert!(!says(&items, "adhere to this skill"));
        // The user's own first message then looks like any other.
        rows.push(row("ask", "user", "Why is my fan loud?", T0 + 60 * MINUTE));
        rows.push(row(
            "answer",
            "assistant",
            "A build is running.",
            T0 + 61 * MINUTE,
        ));
        let items = drawn(&rows);
        assert!(says(&items, "Why is my fan loud?"));
        assert!(!says(&items, "adhere to this skill"));
    }
}

#[test]
fn a_coordinators_first_message_shows_only_the_request() {
    let text = format!("{GUIDE}\n\nClean up the release notes.");
    for first in [text.clone(), marked(&text)] {
        let items = drawn(&[
            row("first", "user", &first, T0),
            row("done", "assistant", "They are clean.", T0 + MINUTE),
        ]);
        assert!(says(&items, "Clean up the release notes."));
        assert!(!says(&items, "adhere to this skill"), "{items:#?}");
        assert!(!says(&items, "Ghostex's own instruction"), "{items:#?}");
    }
}

/// The work a carry-on set off is real work: it keeps its line and its reply; only the message
/// that Ghostex sent is not drawn.
#[test]
fn a_carry_on_keeps_the_work_it_set_off() {
    for carry_on in [CARRY_ON.to_string(), marked(CARRY_ON)] {
        let mut rows = vec![
            row("ask", "user", "Fix the sidebar drag.", T0),
            row("partly", "assistant", "Halfway there.", T0 + MINUTE),
            row("carry-on", "user", &carry_on, T0 + 30 * MINUTE),
        ];
        rows.extend(command("test", T0 + 31 * MINUTE));
        rows.push(row(
            "done",
            "assistant",
            "The drag works.",
            T0 + 35 * MINUTE,
        ));
        let items = drawn(&rows);
        assert!(!says(&items, "Ghostex closed while"), "{items:#?}");
        for words in ["Fix the sidebar drag.", "Halfway there.", "The drag works."] {
            assert!(says(&items, words), "{words}: {items:#?}");
        }
        assert!(
            items
                .iter()
                .any(|item| item["kind"] == "completed-work" || item["kind"] == "completedWork"),
            "{items:#?}"
        );
    }
}

#[test]
fn an_agent_that_only_says_ok_to_ghostex_says_nothing() {
    let items = drawn(&[
        row("ask", "user", "Fix the sidebar drag.", T0),
        row("done", "assistant", "The drag works.", T0 + MINUTE),
        row("carry-on", "user", &marked(CARRY_ON), T0 + 30 * MINUTE),
        row("ok", "assistant", "ok", T0 + 31 * MINUTE),
    ]);
    let without = drawn(&[
        row("ask", "user", "Fix the sidebar drag.", T0),
        row("done", "assistant", "The drag works.", T0 + MINUTE),
    ]);
    assert_eq!(items.len(), without.len(), "{items:#?}");
}

/// A user who pastes one of Ghostex's messages, or writes about it, still sees their words.
#[test]
fn what_the_user_sent_is_drawn_whole() {
    let quoted = format!("Why did you get this?\n\n{GUIDE}");
    let mark = mark_note(CARRY_ON, SentBy::User).expect("a mark");
    let pasted = with_system_notes(CARRY_ON, &[&mark]);
    let items = drawn(&[
        row("quoted", "user", &quoted, T0),
        row("a", "assistant", "It is my playbook.", T0 + MINUTE),
        row("pasted", "user", &pasted, T0 + 2 * MINUTE),
        row("b", "assistant", "Carrying on.", T0 + 3 * MINUTE),
    ]);
    assert!(says(&items, "adhere to this skill"));
    assert!(says(&items, "Ghostex closed while"));
    assert!(
        !says(&items, "The user wrote the message above"),
        "{items:#?}"
    );
}

/// Read again after its mark is gone, a quoted text stays: beside a picture, and as the request
/// under a new coordinator's first line.
#[test]
fn a_quoted_text_stays_on_every_reading() {
    let mark = mark_note(CARRY_ON, SentBy::User).expect("a mark");
    let pasted: ChatMessage = serde_json::from_value(json!({
        "id": "pasted", "role": "user", "source": "transcript", "timestamp": T0,
        "blocks": [
            { "type": "text", "text": with_system_notes(CARRY_ON, &[&mark]) },
            { "type": "image-ref", "path": "/tmp/shot.png" },
        ],
    }))
    .expect("a message");
    let first = format!("{GUIDE}\n\n{CARRY_ON}");
    let request: ChatMessage = serde_json::from_value(json!({
        "id": "request", "role": "user", "source": "transcript", "timestamp": T0,
        "blocks": [{ "type": "text", "text": marked(&first) }],
    }))
    .expect("a message");
    for message in [pasted, request] {
        let once = shown_message(&message).expect("the mark goes");
        let again = shown_message(&once).unwrap_or_else(|| once.clone());
        for read in [&once, &again] {
            let text = serde_json::to_string(&read.blocks).expect("json");
            assert!(text.contains("Ghostex closed while"), "{text}");
            assert!(!text.contains("adhere to this skill"), "{text}");
            assert!(!text.contains("The user wrote the message"), "{text}");
        }
    }
}
