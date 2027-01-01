//! Ghostex's own one-line updates in a coordinator's chat (`transcript/step_lines.rs`): each sits
//! at its time, stays in view under Quiet View between the reports that fold, and is never taken
//! for the coordinator's answer to the user.

use ghostex_gx_chat_core::session::composition::{compose, compose_cached};
use ghostex_gx_chat_core::transcript::internal_wake::{STILL_WAITS_END, STILL_WAITS_OPEN};
use ghostex_gx_chat_core::{assemble_with, AssembleCache, ChatContext, ChatState, TranscriptItem};
use ghostex_gx_protocol::ChatMessage;
use serde_json::{json, Value};
use std::sync::Arc;

/// 2026-12-23 09:00 UTC.
const T0: i64 = 1_798_016_400_000;
/// As gxserver types it, with the block that names its sender (`coordinators/brief.rs`): without
/// that block a quiet line folds the row but counts no report.
const REPORT: &str = "Ghostex thread report: finished its turn. Its final message:

The lake page has its water.

Message from another agent
Agent: Claude
Session: Lake page
Session ID: G1lak
Agent ID: claude
Agent Session ID: 00000000-0000-4000-8000-000000000001
Reply to: S1a:P1a:G1lak";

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
    quiet_in(coordinator(rows, lines), false)
}

/// [`quiet`] in an app that draws bubbles.
fn quiet_bubbles(rows: Vec<Arc<ChatMessage>>, lines: &[(i64, &str)]) -> (Vec<String>, Vec<String>) {
    quiet_in(coordinator(rows, lines), true)
}

fn quiet_in(mut state: ChatState, bubbles: bool) -> (Vec<String>, Vec<String>) {
    ghostex_gx_chat_core::transcript::quiet_view::apply_settings(
        &mut state,
        ghostex_gx_chat_core::transcript::quiet_view::QuietViewSettings {
            bubbles,
            ..Default::default()
        },
    );
    state.messages.composed = compose(&state, None, false);
    let context = ChatContext {
        now_ms: (T0 + 600_000) as f64,
        ..Default::default()
    };
    ghostex_gx_chat_core::transcript::rows::refresh(&mut state, &context);
    let doc = assemble_with(&state, &context, &mut AssembleCache::default());
    let folds = doc.quiet_view.expect("Quiet View").stretches;
    let id = |row: &Value| row["id"].as_str().expect("a row's id").to_string();
    let mut seen: Vec<String> = Vec::new();
    for (at, item) in ghostex_gx_chat_core::transcript::rows::rows(&state, &context)
        .iter()
        .enumerate()
    {
        let line = folds
            .iter()
            .find(|line| (line.start..line.end).contains(&at));
        // Each finished turn's kept rows and its reply; one by itself, or several drawn as one row.
        let turns: Vec<(Vec<String>, Option<String>)> = match item {
            TranscriptItem::Message { message } => {
                if line.is_none_or(|line| line.tail_at(at).is_some()) {
                    seen.push(id(message));
                }
                continue;
            }
            TranscriptItem::CompletedWork {
                artifacts,
                final_message,
                ..
            } => vec![(
                artifacts.iter().map(|row| id(row)).collect(),
                final_message.as_ref().map(|row| id(row)),
            )],
            TranscriptItem::GroupedWork { turns, .. } => turns
                .iter()
                .map(|turn| {
                    (
                        turn.artifacts.iter().map(|row| id(row)).collect(),
                        turn.final_message.as_ref().map(|row| id(row)),
                    )
                })
                .collect(),
            TranscriptItem::Unknown(row) => panic!("a row of no known kind: {row}"),
        };
        for (place, (artifacts, reply)) in turns.into_iter().enumerate() {
            let Some(line) = line else {
                seen.extend(artifacts);
                seen.extend(reply);
                continue;
            };
            let kept = line
                .tail_at(at)
                .and_then(|tail| tail.turns.iter().find(|turn| turn.turn == place));
            if let Some(kept) = kept {
                seen.extend(
                    artifacts
                        .into_iter()
                        .filter(|id| kept.artifacts.contains(id)),
                );
                seen.extend(reply.filter(|_| kept.reply));
            }
        }
    }
    (
        seen.iter()
            .map(|id| id.replace(&T0.to_string()[..7], ""))
            .collect(),
        folds
            .iter()
            .filter(|line| !line.hidden)
            .map(|line| line.text.clone())
            .collect(),
    )
}

#[test]
fn a_line_stays_in_view_between_the_reports_that_fold() {
    let mut rows = chat();
    rows.push(row("second", "user", REPORT, 120_000));
    rows.push(row("second-ack", "assistant", "ok", 122_000));
    let (seen, lines) = quiet(rows, &[(90_000, "**Lake page:** half done.")]);
    assert_eq!(seen, ["asked", "started", "step-line:490000"], "{lines:?}");
    let reports = lines.iter().filter(|line| line.contains("report")).count();
    assert!(
        reports == 2,
        "{lines:?}: one report before the update, one after"
    );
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
    let (seen, lines) = quiet(rows.clone(), &[(30_000, "**Lake page:** half done.")]);
    assert_eq!(seen, ["asked", "step-line:430000", "answer"], "{lines:?}");
    // One that comes after the answer leaves it in view too.
    let (seen, lines) = quiet(rows.clone(), &[(90_000, "**Lake page:** half done.")]);
    assert_eq!(seen, ["asked", "answer", "step-line:490000"], "{lines:?}");
    let (seen, lines) = quiet(rows, &[]);
    assert_eq!(seen, ["asked", "answer"], "{lines:?}");
}

/// One call and its result, which make the turn around them a finished one.
fn call(id: &str, at: i64) -> [Arc<ChatMessage>; 2] {
    let made = |id: String, role: &str, block: Value, at: i64| {
        Arc::new(
            serde_json::from_value(json!({
                "id": id, "role": role, "source": "transcript", "timestamp": T0 + at,
                "blocks": [block],
            }))
            .expect("a call"),
        )
    };
    [
        made(
            format!("{id}-call"),
            "assistant",
            json!({ "type": "tool-call", "name": "Bash", "callId": id,
                "input": { "command": "sed -n 1p notes.txt", "description": "Read the notes" } }),
            at,
        ),
        made(
            format!("{id}-result"),
            "tool",
            json!({ "type": "tool-result", "callId": id, "output": "ok" }),
            at + 500,
        ),
    ]
}

/// The user asks a busy coordinator, a report joins its turn, and the turn ends with only "ok". The
/// reminder Ghostex sends then is never drawn, so the answer to it stands right after that "ok".
#[test]
fn the_answer_to_ghostex_s_reminder_stays_in_view() {
    let reminder = format!(
        "{STILL_WAITS_OPEN}How far is the lake page?\". Your turn ended without one. {STILL_WAITS_END}"
    );
    let mut asked = vec![row("asked", "user", "How far is the lake page?", 0)];
    asked.extend(call("first", 2_000));
    asked.push(row("report", "user", REPORT, 10_000));
    asked.extend(call("second", 12_000));
    asked.push(row("ok", "assistant", "ok", 20_000));
    asked.push(row("reminder", "user", &reminder, 24_000));
    asked.extend(call("third", 25_000));

    let mut rows = asked.clone();
    rows.push(row(
        "answer",
        "assistant",
        "The lake page is ready.",
        28_000,
    ));
    let (seen, lines) = quiet(rows.clone(), &[]);
    assert_eq!(seen, ["asked", "ok", "answer"], "{lines:?}");

    // What comes later is about reports alone again.
    rows.push(row("next", "user", REPORT, 40_000));
    rows.extend(call("fourth", 41_000));
    rows.push(row("next-ack", "assistant", "ok", 42_000));
    rows.push(row("last", "user", REPORT, 50_000));
    rows.extend(call("fifth", 51_000));
    rows.push(row(
        "narration",
        "assistant",
        "The lake thread carries on.",
        52_000,
    ));
    let (seen, lines) = quiet(rows.clone(), &[]);
    assert_eq!(seen, ["asked", "ok", "answer"], "{lines:?}");
    let (seen, lines) = quiet(rows, &[(45_000, "**Lake page:** done.")]);
    assert_eq!(
        seen,
        ["asked", "ok", "answer", "step-line:445000"],
        "{lines:?}"
    );

    // The user asked for no answer: the second "ok" is not drawn.
    asked.push(row("second-ok", "assistant", "ok", 28_000));
    let (seen, lines) = quiet(asked, &[]);
    assert_eq!(seen, ["asked", "ok"], "{lines:?}");
}

#[test]
fn words_about_a_report_alone_still_fold_beside_a_line() {
    let mut rows = chat();
    rows[3] = row(
        "narration",
        "assistant",
        "The lake thread carries on.",
        62_000,
    );
    let (seen, lines) = quiet(rows.clone(), &[]);
    assert_eq!(seen, ["asked", "started"], "{lines:?}");
    let (seen, lines) = quiet(rows, &[(90_000, "**Lake page:** half done.")]);
    assert_eq!(seen, ["asked", "started", "step-line:490000"], "{lines:?}");
}

/// Everything between two things the user reads is one line without counts, however many bubbles
/// stand among it.
#[test]
fn the_coordinators_own_work_is_one_line_past_every_bubble() {
    let mut rows = chat();
    for (at, id) in [(120_000, "second"), (180_000, "third")] {
        rows.push(row(id, "user", REPORT, at));
        rows.extend(call(&format!("{id}-look"), at + 1_000));
        rows.push(row(&format!("{id}-ack"), "assistant", "ok", at + 2_000));
    }
    let news = [
        (90_000, "**Lake page:** half done."),
        (150_000, "**Lake page:** done."),
        // Inside the last turn.
        (180_500, "**Forest page:** done."),
    ];
    let (seen, lines) = quiet_bubbles(rows.clone(), &news);
    assert_eq!(
        seen,
        [
            "asked",
            "started",
            "step-line:490000",
            "step-line:550000",
            "step-line:580500"
        ],
        "{lines:?}"
    );
    // The answer to what the user wrote keeps its time; everything after it is one line.
    assert_eq!(lines.len(), 2, "FAILED {lines:?}");
    assert!(lines[0].starts_with("Worked for"), "FAILED {lines:?}");
    assert_eq!(
        lines[1], "Coordinator\u{2019}s own work",
        "FAILED {lines:?}"
    );
    // The phone's app doesn't know bubbles yet: a line ends at each update, as before.
    let (_, lines) = quiet(rows, &news);
    assert!(lines.len() > 1, "{lines:?}");
}

/// Work on what the user wrote says how long it took and nothing else.
#[test]
fn work_on_the_users_message_keeps_its_time() {
    let mut rows = vec![row("asked", "user", "How far is the lake page?", 0)];
    rows.extend(call("look", 2_000));
    rows.push(row("answer", "assistant", "It has its water.", 9_000));
    let (seen, lines) = quiet_bubbles(rows, &[]);
    assert_eq!(seen, ["asked", "answer"], "{lines:?}");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("Worked"), "{lines:?}");
    assert!(!lines[0].contains("call"), "{lines:?}");
}

/// News of a thread names it for the bubble's icon; the coordinator's own words don't.
#[test]
fn news_says_which_thread_it_came_from() {
    let mut state = coordinator(chat(), &[]);
    *state.session.coordinator_threads = Some(
        json!({
            "threads": [], "total": 0, "coordinatorVersion": "v2",
            "work": { "items": [], "stepLines": [
                { "at": T0 + 90_000, "text": "**Lake page:** The lake has water.",
                  "say": "The lake has water.", "thread": "Lake page", "threadRef": "P1a:G1lak" },
                { "at": T0 + 91_000, "text": "**Boats:** They come on Monday." },
            ] },
        })
        .into(),
    );
    let rows = compose(&state, None, false);
    let context = ChatContext::default();
    let line = |at: usize| {
        let row = &rows[rows.len() - at];
        let sender = ghostex_gx_chat_core::transcript::inbox_deliveries::delivered(row, &context);
        let ghostex_gx_protocol::ChatBlock::Text { text } = &row.blocks[0] else {
            panic!("words");
        };
        (text.clone(), sender["title"].as_str().map(str::to_string))
    };
    assert_eq!(
        line(2),
        (
            "The lake has water.".to_string(),
            Some("Lake page".to_string())
        )
    );
    assert_eq!(
        line(1),
        ("**Boats:** They come on Monday.".to_string(), None)
    );
}

/// A thread's page stands only in the Inbox while it waits; marked Seen there it has its bubble,
/// though its record still says it waits.
#[test]
fn a_page_has_its_bubble_once_it_was_marked_seen() {
    use ghostex_gx_chat_core::transcript::published_pages::published_page_marks;
    let id = "0123456789abcdef0123456789abcdef";
    let mut state = coordinator(chat(), &[]);
    *state.session.resource_index = vec![json!({
        "id": id, "kind": "page", "title": "Lake pictures", "atMs": T0 + 30_000,
        "status": "waiting", "url": format!("http://127.0.0.1:1/visual/{id}"),
        "fromThread": { "title": "Lake page", "projectId": "P1a", "sessionId": "G1lak" },
        "linkedFrom": "published", "awaitsSeen": true,
    })]
    .into();
    assert!(published_page_marks(&state)[0].waits);
    *state.session.removed_question_ids = vec![id.to_string()];
    assert!(!published_page_marks(&state)[0].waits);
    let bubble = format!("published-page:{id}");
    assert!(compose(&state, None, false)
        .iter()
        .any(|row| row.id == bubble));
}

/// The coordinator answered with the same news a moment ago, so no line repeats it.
#[test]
fn a_line_does_not_repeat_the_reply_before_it() {
    let rows = vec![
        row("asked", "user", "Is the lake done?", 0),
        row("answer", "assistant", "Yes, the lake page is done.", 5_000),
    ];
    // A line written at `line_at` about what happened at `since`.
    let at = |line_at: i64, since: Option<i64>, text: &str| {
        let mut state = coordinator(rows.clone(), &[]);
        *state.session.coordinator_threads = Some(
            json!({
                "threads": [], "total": 0, "coordinatorVersion": "v2",
                "v2Upgrade": { "version": "v2", "isV2": true },
                "work": { "items": [], "stepLines": [
                    { "at": T0 + line_at, "since": since.map(|since| T0 + since), "text": text },
                ] },
            })
            .into(),
        );
        ids(&compose(&state, None, false)).len()
    };
    let lake = "**Lake page:** done.";
    assert_eq!(at(70_000, Some(2_000), lake), 2);
    assert_eq!(at(70_000, Some(2_000), "**Forest page:** done."), 3);
    // The reply is older than the news, or long ago.
    assert_eq!(at(70_000, Some(6_000), lake), 3);
    assert_eq!(at(400_000, Some(2_000), lake), 3);
    // An older computer doesn't say when it happened.
    assert_eq!(at(70_000, None, lake), 3);
}
