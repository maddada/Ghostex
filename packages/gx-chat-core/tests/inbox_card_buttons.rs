//! What the buttons of an Inbox card say (CDXC:Coordinators 2026-12-25 at `asks_a_question`): Done
//! only for a step the user does, a question's own choices, Reply alone for one answered in words,
//! and a question waited on for a day back as itself.

use ghostex_gx_chat_core::{ChatContext, ChatCore, ChatFrame, ChatSnapshotFrame, Event, Tri};
use serde_json::{json, Value};

/// 2026-12-25T05:01:20Z.
const NOW_MS: f64 = 1_798_174_880_000.0;
const NOW: &str = "2026-12-25T05:01:00Z";
const A_DAY_AGO: &str = "2026-12-24T05:00:00Z";
const TWO_DAYS_AGO: &str = "2026-12-23T05:00:00Z";

fn ask(text: &str, answers: Value, asked: &str) -> Value {
    json!({ "tag": "Q1", "open": true, "askedAt": asked, "text": text, "title": text, "answers": answers })
}

fn item(number: u64, title: &str, asks: Vec<Value>) -> Value {
    json!({
        "key": format!("work:{number}"),
        "ref": format!("W{number}"),
        "kind": "item",
        "title": title,
        "status": "needs",
        "at": A_DAY_AGO,
        "now": "",
        "today": true,
        "asks": asks,
        "threads": [],
        "waits": [],
        "steps": [],
        "owner": { "kind": "coordinator", "label": "Coordinator" },
        "history": [],
    })
}

/// The Inbox rows for `items`.
fn rows(items: Vec<Value>) -> Vec<Value> {
    let mut core = ChatCore::new();
    core.state_mut().identity.project_id = "proj-1".into();
    core.state_mut().identity.session_id = "coord-1".into();
    core.state_mut().identity.session_key = "buttons:proj-1:coord-1".into();
    core.state_mut().session.agent = Some("claude".into());
    core.state_mut().core.controller_started = true;
    let frame: ChatSnapshotFrame = serde_json::from_value(json!({
        "type": "sessionChatSnapshot",
        "projectId": "proj-1",
        "sessionId": "coord-1",
        "epoch": 1,
        "seq": 1,
        "protocolVersion": 1,
        "serverId": "srv-1",
        "status": "ready",
        "working": false,
        "agent": "claude",
        "messages": [],
        "hasMore": false,
        "oldestIndex": 0,
        "totalMessages": 0,
        "sessionWork": { "enabled": true, "work": { "items": items, "threads": [], "title": "Work", "topicEditable": false } },
    }))
    .unwrap();
    let context = ChatContext {
        now_ms: NOW_MS,
        ..Default::default()
    }
    .with_random_ids([1, 2]);
    core.handle(
        Event::Frame(Box::new(ChatFrame::Snapshot(Box::new(frame)))),
        context,
    );
    match &core.document().work_dock {
        Tri::Value(dock) => dock["rows"].as_array().cloned().unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn labels(row: &Value) -> Vec<&str> {
    row["buttons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|button| button["label"].as_str())
        .collect()
}

#[test]
fn done_is_only_for_a_step_the_user_does() {
    let step = rows(vec![item(
        1,
        "Phone release",
        vec![ask("Approve the prompt on Mac16", json!([]), NOW)],
    )]);
    assert_eq!(labels(&step[0]), ["Done"]);

    let words = rows(vec![item(
        1,
        "Phone release",
        vec![ask(
            "Phone release: how many people test it?",
            json!([]),
            NOW,
        )],
    )]);
    assert!(labels(&words[0]).is_empty());
    assert!(words[0]["reply"].is_object());
}

#[test]
fn a_reminder_is_the_question_with_its_choices_and_stands_by_its_time() {
    let choices = json!([
        { "label": "After 40% of the window", "recommended": true },
        { "label": "When it is large", "recommended": false },
    ]);
    let mut waited = ask(
        "Automatic compaction: which words should its card say?",
        choices.clone(),
        TWO_DAYS_AGO,
    );
    waited["reminder"] = json!(true);
    let mut newer = ask("Sidebar: keep the old arrows?", choices, A_DAY_AGO);
    newer["tag"] = json!("Q2");
    let rows = rows(vec![
        item(1, "Sidebar", vec![newer]),
        item(2, "Automatic compaction", vec![waited]),
    ]);
    assert_eq!(rows[0]["title"], "Sidebar: keep the old arrows?");
    assert_eq!(
        rows[1]["title"],
        "Automatic compaction: which words should its card say?"
    );
    assert_eq!(rows[1]["reminder"], true);
    assert_eq!(
        labels(&rows[1]),
        ["After 40% of the window", "When it is large"]
    );
}

/// gxserver 14.2.0 and older mark the waiting line of work itself.
#[test]
fn an_older_gxservers_waiting_line_is_no_card() {
    let mut waiting = item(1, "Automatic compaction: stop saying 'when full'", vec![]);
    waiting["escalatedAsk"] = json!("Q2511");
    waiting["reminder"] = json!(true);
    let step = ask("Approve the prompt on Mac16", json!([]), NOW);
    let rows = rows(vec![waiting, item(2, "Phone release", vec![step])]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"], "Approve the prompt on Mac16");
}
