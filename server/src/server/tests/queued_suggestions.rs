//! Suggestions the user queued: each a message of its own, whatever version put it in the queue.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::all_taken;
use super::*;

/// A chat with these open suggestions: `(id, title, detail)`.
fn chat_with(notes: &[(&str, &str, &str)]) -> Chat {
    let statuses: Vec<Value> = (notes.iter())
        .map(|(id, title, detail)| {
            json!({ "id": id, "title": title, "detail": detail, "kind": "suggestion",
                "suggestionType": "bug", "sentAt": "2026-12-28T10:00:00.000Z" })
        })
        .collect();
    Chat::new(
        "claude",
        json!({ "sessionNeedsYou": { "statusLast": 40, "statuses": statuses } }),
    )
}

/// What the agent gets for one, word for word.
fn message(id: &str, title: &str, detail: &str) -> String {
    format!("The user queued a suggestion for you to do.\n\n\"{title}\" (Bug, {id})\n\n{detail}")
}

fn board(chat: &Chat, params: Value) -> Value {
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
    let mut params = params.as_object().unwrap().clone();
    params.insert("projectId".into(), json!(chat.project));
    params.insert("sessionId".into(), json!(chat.session));
    let path = "/api/coordinatorBoard";
    crate::session_needs_you::route_board_answer(&chat.state, path, &db, &repo, &params, true)
        .unwrap()
        .unwrap()
}

fn queue_call(chat: &Chat, path: &str, params: Value) -> Value {
    let mut params = params.as_object().unwrap().clone();
    params.insert("projectId".into(), json!(chat.project));
    params.insert("sessionId".into(), json!(chat.session));
    crate::session_chat_queue::handle_session_chat_queue_endpoint(
        &chat.state.paths,
        chat.state.metadata.server_id.as_str(),
        path,
        &params,
    )
    .unwrap()
    .value
}

fn note(chat: &Chat, id: &str) -> Value {
    let notes = chat.runtime("/sessionNeedsYou/statuses");
    let found = (notes.as_array().unwrap().iter()).find(|note| note["id"] == id);
    found.unwrap().clone()
}

/// The suggestions of every row that waits, first row first.
fn rows(chat: &Chat) -> Vec<Vec<String>> {
    (chat.waiting().iter())
        .map(|row| row.suggestions.iter().map(|one| one.id.clone()).collect())
        .collect()
}

/// The row a gxserver from before put `ids` in together.
fn shared_row(chat: &Chat, at: i64, ids: &[&str], paused: bool) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let queued_at = |at: usize| format!("2026-12-28T20:09:{:02}.000Z", 10 + at);
    let items: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "id": id, "title": id }))
        .collect();
    let entry = json!({ "lastQueuedAt": queued_at(ids.len()), "items": items });
    db.execute(
        "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt, startupSend, version, paused, suggestions) VALUES (?1,?2,?3,?4,'The user queued several suggestions for you to do. ','queued',?5,?5,0,1,?6,?7)",
        rusqlite::params![id, chat.project, chat.session, at, queued_at(0), paused, entry.to_string()],
    )
    .unwrap();
    let mut statuses = chat.runtime("/sessionNeedsYou/statuses");
    for note in statuses.as_array_mut().unwrap() {
        if let Some(at) = ids.iter().position(|id| note["id"] == *id) {
            note["seenAt"] = json!(queued_at(at));
            note["queuedAt"] = json!(queued_at(at));
            note["queuedIn"] = json!(id);
            note["answer"] = json!("Queued");
        }
    }
    db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.sessionNeedsYou.statuses', json(?2)) WHERE sessionId = ?1",
        rusqlite::params![chat.session, statuses.to_string()],
    )
    .unwrap();
    id
}

fn users_row(chat: &Chat, at: i64, text: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt, startupSend, version, paused) VALUES (?1,?2,?3,?4,?5,'queued',?6,?6,0,1,0)",
            rusqlite::params![uuid::Uuid::new_v4().to_string(), chat.project, chat.session, at, text, now],
        )
        .unwrap();
}

/// gxserver starts again on what the version before left.
fn starts_again(chat: &Chat) {
    crate::session_chat_queue::recover_session_chat_queue_after_restart(&chat.state.paths).unwrap();
    crate::session_needs_you::split_shared_rows(&chat.state.paths).unwrap();
}

/// A suggestion's words can name another one: that one stays open, whether the edited message is
/// queued again or sent (the second reader of #3169).
#[tokio::test]
async fn an_edited_message_takes_only_its_own_suggestion_along() {
    let chat = chat_with(&[
        ("S1", "The list is cut off", "The same place (see S7)."),
        ("S7", "The clock is slow", "By a minute (Bug, S1)."),
    ]);
    board(&chat, json!({ "item": "S1", "op": "do" }));
    // As an older app's Edit takes it, which puts the suggestion back in the Inbox.
    for edit in [json!(true), Value::Null] {
        let id = chat.waiting()[0].id.clone();
        let taken = json!({ "promptId": id, "edit": edit });
        let taken = queue_call(&chat, "/api/removeSessionChatQueuedPrompt", taken);
        let words = format!("{}\n\nToday.", taken["prompt"]["text"].as_str().unwrap());
        queue_call(
            &chat,
            "/api/queueSessionChatPrompt",
            json!({ "text": words }),
        );
        assert_eq!(rows(&chat), [vec!["S1"]]);
        assert_eq!(note(&chat, "S1")["answer"], "Queued");
        assert_eq!(note(&chat, "S7")["seenAt"], Value::Null);
    }
}

const THREE: [(&str, &str, &str); 3] = [
    ("S1", "The list is cut off", "On a small window."),
    ("S2", "The basket forgets the size", "After a reload."),
    ("S3", "The clock is slow", "By a minute."),
];

#[tokio::test(flavor = "multi_thread")]
async fn a_shared_row_from_before_goes_out_as_single_ones_in_its_place() {
    let chat = chat_with(&THREE);
    let host = Host::open(&chat, None);
    users_row(&chat, 0, "Before them");
    let shared = shared_row(&chat, 1, &["S1", "S2", "S3"], false);
    users_row(&chat, 2, "After them");
    starts_again(&chat);
    starts_again(&chat);
    assert_eq!(
        rows(&chat),
        [vec![], vec!["S1"], vec!["S2"], vec!["S3"], vec![]]
    );
    assert_eq!(chat.waiting()[1].id, shared);
    for (row, id) in chat.waiting()[1..4].iter().zip(["S1", "S2", "S3"]) {
        assert_eq!(note(&chat, id)["queuedIn"], json!(row.id));
    }
    let _queue = chat.runs_queue();
    let single = THREE.map(|(id, title, detail)| message(id, title, detail));
    let expected = [
        "Before them",
        &single[0],
        &single[1],
        &single[2],
        "After them",
    ];
    all_taken(&host, &expected).await;
    assert!(chat.waiting().is_empty());
    assert!((THREE.iter()).all(|(id, ..)| note(&chat, id)["answer"] == "Sent"));
}

#[tokio::test]
async fn a_paused_shared_row_stays_paused_and_one_that_was_on_its_way_stays_whole() {
    let chat = chat_with(&THREE);
    shared_row(&chat, 0, &["S1", "S2"], true);
    starts_again(&chat);
    assert_eq!(rows(&chat), [vec!["S1"], vec!["S2"]]);
    assert!(chat.waiting().iter().all(|row| row.paused));

    let chat = chat_with(&THREE);
    let id = shared_row(&chat, 0, &["S1", "S2"], false);
    let key = crate::session_chat_send_requests::SendRequestKey::new(
        &chat.project,
        &chat.session,
        &format!("queuedPrompt:{id}"),
    );
    let paths = &chat.state.paths;
    drop(
        crate::session_chat_send_requests::begin(paths, &key, "queuedPromptDelivery", &[]).unwrap(),
    );
    starts_again(&chat);
    // The agent may have it already, so nothing of it may go out under another name.
    assert_eq!(rows(&chat), [vec!["S1", "S2"]]);
    // One more does not join it.
    board(&chat, json!({ "item": "S3", "op": "do" }));
    assert_eq!(rows(&chat), [vec!["S1", "S2"], vec!["S3"]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_one_is_a_message_that_can_be_edited_taken_back_and_moved() {
    let chat = chat_with(&THREE);
    let host = Host::open(&chat, None);
    for (at, (id, ..)) in THREE.iter().enumerate() {
        // The answer names the row, so its buttons work without waiting for a frame.
        let said = board(&chat, json!({ "item": id, "op": "do" }));
        assert_eq!(said["queue"][at]["suggestions"][0]["id"], *id);
        assert!(said["queueVersion"].as_u64().is_some());
    }
    assert_eq!(rows(&chat), [vec!["S1"], vec!["S2"], vec!["S3"]]);
    let row = |at: usize| chat.waiting()[at].id.clone();

    // Taken back: open in the Inbox again.
    let path = "/api/removeSessionChatQueuedPrompt";
    queue_call(&chat, path, json!({ "promptId": row(1) }));
    assert_eq!(note(&chat, "S2")["seenAt"], Value::Null);
    assert_eq!(rows(&chat), [vec!["S1"], vec!["S3"]]);

    // Edited in the chat box and queued from there: still that suggestion, with the user's words.
    let first = queue_call(&chat, path, json!({ "promptId": row(0), "edit": true }));
    assert_eq!(note(&chat, "S1")["answer"], "In the chat box");
    let other = json!({ "text": "The photos are in the S1 bucket" });
    let other = queue_call(&chat, "/api/queueSessionChatPrompt", other);
    assert_eq!(other["prompt"]["suggestions"], Value::Null);
    let other = json!({ "promptId": other["prompt"]["id"] });
    queue_call(&chat, path, other);
    let words = format!(
        "{}\n\nOnly on Linux.",
        first["prompt"]["text"].as_str().unwrap()
    );
    let queued = queue_call(
        &chat,
        "/api/queueSessionChatPrompt",
        json!({ "text": words }),
    );
    assert_eq!(queued["prompt"]["suggestions"][0]["id"], "S1");
    assert_eq!(note(&chat, "S1")["answer"], "Queued");
    // Whatever else is written to the record leaves the user's words alone.
    board(&chat, json!({ "item": "S2", "op": "seen" }));
    assert_eq!(chat.waiting()[1].text, words);

    let order = json!({ "promptIds": [row(1), row(0)] });
    queue_call(&chat, "/api/reorderSessionChatQueue", order);
    starts_again(&chat);
    let _queue = chat.runs_queue();
    all_taken(&host, &[&words, &message("S3", THREE[2].1, THREE[2].2)]).await;
    assert!((["S1", "S3"].iter()).all(|id| note(&chat, id)["answer"] == "Sent"));
}

#[tokio::test]
async fn queue_all_waits_for_its_undo() {
    let chat = chat_with(&THREE);
    board(&chat, json!({ "item": "S1", "op": "do", "undoMs": 8_000 }));
    let snapshot = |chat: &Chat| {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        crate::session_chat_queue::read_session_chat_queue_snapshot_with(
            &db,
            &chat.project,
            &chat.session,
        )
    };
    assert_eq!(rows(&chat), [vec!["S1"]]);
    assert!(snapshot(&chat).deliverable_head().is_none());
    board(
        &chat,
        json!({ "item": "S1", "op": "restore", "queued": true }),
    );
    assert!(chat.waiting().is_empty());
    board(&chat, json!({ "item": "S1", "op": "do" }));
    assert!(snapshot(&chat).deliverable_head().is_some());
}

/// Queue and pause waits for the user behind everything else, and Handle it goes ahead of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_one_is_never_sent_on_its_own_and_goes_out_once() {
    let chat = chat_with(&THREE);
    let host = Host::open(&chat, None);
    users_row(&chat, 0, "Mine first");
    let pause = json!({ "item": "S1", "op": "do", "paused": true });
    board(&chat, pause.clone());
    // The same press again, by a client that never heard of the first.
    board(&chat, pause);
    board(&chat, json!({ "item": "S2", "op": "do" }));
    // Handle it on one device, Queue and pause on another that had not heard of it.
    board(&chat, json!({ "item": "S3", "op": "do" }));
    board(&chat, json!({ "item": "S3", "op": "do", "paused": true }));
    let waiting = |chat: &Chat| -> Vec<(String, bool)> {
        (chat.waiting().iter())
            .map(|row| {
                let id = row.suggestions.first().map(|one| one.id.clone());
                (id.unwrap_or_else(|| row.text.clone()), row.paused)
            })
            .collect()
    };
    let is = |id: &str, paused: bool| (id.to_string(), paused);
    let all = [
        is("Mine first", false),
        is("S2", false),
        is("S1", true),
        is("S3", true),
    ];
    assert_eq!(waiting(&chat), all);
    starts_again(&chat);
    assert_eq!(waiting(&chat), all);

    let _queue = chat.runs_queue();
    let second = message("S2", THREE[1].1, THREE[1].2);
    all_taken(&host, &["Mine first", &second]).await;
    // The agent is free now, and the paused one still waits.
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert_eq!(waiting(&chat), [is("S1", true), is("S3", true)]);
    assert_eq!(note(&chat, "S1")["answer"], "Queued");

    let row = chat.waiting()[0].id.clone();
    let path = "/api/updateSessionChatQueuedPrompt";
    queue_call(&chat, path, json!({ "promptId": row, "paused": false }));
    let first = message("S1", THREE[0].1, THREE[0].2);
    all_taken(&host, &["Mine first", &second, &first]).await;
    assert_eq!(waiting(&chat), [is("S3", true)]);
    assert_eq!(note(&chat, "S1")["answer"], "Sent");
}
