//! A chat keeps a saved copy however it loaded, and without anything else happening in it
//! (CDXC:SessionChat 2026-12-29 in `session/events.rs`).

use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatFrame, Effect, Event, RpcOutcome, StartConfig,
};
use serde_json::{json, Value};

const T0: f64 = 1_798_070_400_000.0;

fn at(ms: f64) -> ChatContext {
    ChatContext {
        now_ms: T0 + ms,
        ..Default::default()
    }
}

/// Runs one event and answers its storage reads with nothing; returns the copies it wrote.
fn drive(core: &mut ChatCore, event: Event, ms: f64) -> Vec<Option<String>> {
    let mut written = Vec::new();
    let mut pending = core.handle(event, at(ms));
    while let Some(effect) = pending.pop() {
        let keys = match effect {
            Effect::ReadStorage { key } => vec![key],
            Effect::ReadStorageBatch { keys } => keys,
            Effect::WriteRetainedSnapshot { value } => {
                written.push(value);
                continue;
            }
            _ => continue,
        };
        for key in keys {
            pending.extend(core.handle(Event::StorageLoaded { key, value: None }, at(ms)));
        }
    }
    written
}

fn open(light: bool, saved: Option<String>) -> ChatCore {
    let mut core = ChatCore::new();
    let start = StartConfig {
        project_id: "project-1".into(),
        session_id: "session-1".into(),
        retained_key: "[\"local\",\"project-1\",\"session-1\"]".into(),
        light_seed: light,
        ..Default::default()
    };
    drive(&mut core, Event::Start(Box::new(start)), 0.0);
    drive(&mut core, Event::ComposerBootRead(Box::default()), 0.0);
    drive(
        &mut core,
        Event::RetainedSnapshotLoaded { value: saved },
        0.0,
    );
    core
}

fn chat(epoch: u64, words: Option<&str>) -> Value {
    let messages: Vec<Value> = words
        .iter()
        .map(|words| {
            json!({"id": "m1", "role": "user", "source": "transcript",
                "blocks": [{"type": "text", "text": words}]})
        })
        .collect();
    json!({
        "projectId": "project-1", "sessionId": "session-1", "serverId": "server-1",
        "protocolVersion": 1, "epoch": epoch, "seq": 0, "status": "ready", "agent": "claude",
        "agentSessionId": "agent-1", "messages": messages, "hasMore": false, "beforeOffset": 0,
    })
}

fn answer(core: &mut ChatCore, result: Value, ms: f64) -> Vec<Option<String>> {
    let request_id = core.state().messages.reads[0].request_id;
    drive(
        core,
        Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Ok { result }),
        },
        ms,
    )
}

/// The one copy written by the tick the chat asked for itself.
fn copy_after_its_own_wake(core: &mut ChatCore, ms: f64) -> String {
    let wake = core.next_wake_ms().expect("the chat wakes itself to save") as f64;
    assert!(wake <= 1_000.0, "within a second, not {wake} ms");
    let mut written = drive(core, Event::Tick, ms + wake);
    assert_eq!(written.len(), 1, "one copy");
    written.remove(0).expect("a copy with rows")
}

#[test]
fn a_chat_that_nothing_follows_is_saved_after_its_read() {
    let mut core = open(false, None);
    answer(&mut core, chat(0, Some("Hello from the read")), 100.0);
    let copy = copy_after_its_own_wake(&mut core, 100.0);
    assert!(copy.contains("Hello from the read"));

    // And the next opening shows it before any answer.
    let again = open(true, Some(copy));
    assert_eq!(again.state().messages.list.len(), 1);
}

#[test]
fn a_followed_chat_is_saved_without_another_event() {
    let mut core = open(false, None);
    let frame = serde_json::from_value(chat(3, Some("Hello from the stream"))).unwrap();
    let frame = Event::Frame(Box::new(ChatFrame::Snapshot(Box::new(frame))));
    drive(&mut core, frame, 100.0);
    assert!(copy_after_its_own_wake(&mut core, 100.0).contains("Hello from the stream"));
}

#[test]
fn an_answer_without_rows_keeps_the_copy() {
    let mut core = open(false, None);
    answer(&mut core, chat(0, None), 100.0);
    assert!(drive(&mut core, Event::Tick, 5_000.0).is_empty());
}

#[test]
fn epoch_zero_does_not_confirm_a_copy() {
    let mut core = open(false, None);
    answer(&mut core, chat(0, Some("Hello from the read")), 100.0);
    let copy = copy_after_its_own_wake(&mut core, 100.0);

    let mut again = open(true, Some(copy));
    assert!(again.state().messages.saved_copy_since_ms.is_some());
    answer(
        &mut again,
        chat(0, Some("One row of the light read")),
        200.0,
    );
    assert!(
        again.state().messages.saved_copy_since_ms.is_some(),
        "gxserver has not said the copy is current"
    );
}
