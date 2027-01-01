//! What the user was writing when a tapped answer took its place in the chat box waits in the queue
//! until the answers are sent (gx-chat-core `questions/box_answers.rs`). Nobody sees it go wrong: a
//! row that is not paused from the start can go to an idle agent half written.
use super::limit_carry_on::Chat;
use super::*;

fn call(chat: &Chat, path: &str, params: Value) -> Value {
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

#[tokio::test]
async fn kept_words_are_paused_from_the_start_and_survive_a_restart() {
    let chat = Chat::new("claude", json!({}));
    let kept = json!({ "text": "Half a thought", "paused": true, "comesBack": true, "preserveDraft": true });
    let queued = call(&chat, "/api/queueSessionChatPrompt", kept);
    assert_eq!(queued["queue"][0]["paused"], true);
    assert_eq!(queued["queue"][0]["comesBack"], true);
    let id = queued["prompt"]["id"].clone();
    assert_eq!(id, queued["queue"][0]["id"]);

    crate::session_chat_queue::recover_session_chat_queue_after_restart(&chat.state.paths).unwrap();
    let read = call(&chat, "/api/readSessionChatQueue", json!({}));
    assert_eq!(read["queue"][0]["text"], "Half a thought");
    assert_eq!(read["queue"][0]["paused"], true);
    assert_eq!(read["queue"][0]["comesBack"], true);

    // Typed on while it was being queued: the same row takes the longer text and stays paused.
    let longer =
        json!({ "promptId": id, "text": "Half a thought more", "expectedText": "Half a thought" });
    let read = call(&chat, "/api/updateSessionChatQueuedPrompt", longer);
    assert_eq!(read["queue"][0]["text"], "Half a thought more");
    assert_eq!(read["queue"][0]["paused"], true);
    assert_eq!(read["queue"][0]["comesBack"], true);

    // Resumed by the user, it is a message of the queue.
    let resumed = json!({ "promptId": id, "paused": false });
    let read = call(&chat, "/api/updateSessionChatQueuedPrompt", resumed);
    assert_eq!(read["queue"][0]["paused"], false);
    assert!(read["queue"][0]["comesBack"].is_null());
}

/// Passed on like a message, the half-written words would go to the agent of the chat that moved.
#[tokio::test(flavor = "multi_thread")]
async fn kept_words_of_a_chat_that_moved_are_refused_and_nothing_is_sent() {
    let chat = Chat::new("claude", json!({}));
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let new = json!({ "projectId": chat.project, "kind": "agent", "agentId": "claude",
        "title": "Moved", "runtimeSettings": { "agentName": "claude" } });
    let new = DomainRepository::new(&db, chat.state.metadata.server_id.as_str())
        .create_session(new.as_object().unwrap(), false)
        .unwrap()["sessionId"]
        .clone();
    let moved = json!({ "movedTo": { "serverId": chat.state.metadata.server_id.to_string(),
        "projectId": chat.project, "sessionId": new, "computer": "studio" } });
    db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_patch(runtimeSettingsJson, ?2) WHERE sessionId = ?1",
        rusqlite::params![chat.session, moved.to_string()],
    )
    .unwrap();
    let body = json!({ "protocolVersion": 1, "params": { "projectId": chat.project,
        "sessionId": chat.session, "text": "Half a thought", "paused": true, "comesBack": true } });
    let answer = crate::session_chat_queue_runtime::handle_session_chat_queue_http(
        &chat.state,
        "/api/queueSessionChatPrompt".into(),
        "r1".into(),
        &body,
    )
    .await;
    assert_ne!(answer.response.status(), StatusCode::OK);
    let rows: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM session_chat_queued_prompts",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
}

/// A chat that moves to another computer brings its queue along (joined_chat/computer.rs), and its
/// agent starts there at once: paused messages and words kept aside while tapping answers must
/// keep both flags on the other computer, and an ordinary message whose picture vanished keeps its
/// words instead of being dropped.
#[tokio::test]
async fn paused_and_kept_messages_stay_so_when_their_chat_moves() {
    use crate::joined_chat::computer;
    let (here, there) = (
        Chat::new("claude", json!({})),
        Chat::new("claude", json!({})),
    );
    let queue = "/api/queueSessionChatPrompt";
    call(&here, queue, json!({ "text": "Paint the door" }));
    let later = call(&here, queue, json!({ "text": "Not yet: sell it" }));
    let id = later["prompt"]["id"].clone();
    call(
        &here,
        "/api/updateSessionChatQueuedPrompt",
        json!({ "promptId": id, "paused": true }),
    );
    call(
        &here,
        queue,
        json!({ "text": "Half a thought", "paused": true, "comesBack": true }),
    );

    let db = open_gxserver_database(&here.state.paths).unwrap();
    let from_key = (here.project.clone(), here.session.clone());
    // On the way it is JSON, and an older Ghostex there reads it too.
    let packed = json!(computer::waiting_messages(&db, &from_key).unwrap());
    let mut came: Vec<computer::QueuedMessage> = serde_json::from_value(packed).unwrap();
    came[0].images.push("/nonexistent/missing.png".to_string());
    let to_key = (there.project.clone(), there.session.clone());
    for message in &came {
        computer::put_in_queue(&there.state, &to_key, message).unwrap();
    }

    let read = call(&there, "/api/readSessionChatQueue", json!({}));
    let rows: Vec<Value> = (read["queue"].as_array().unwrap().iter())
        .map(|row| json!([row["text"], row["paused"], row["comesBack"] == true]))
        .collect();
    assert_eq!(
        rows,
        [
            json!([
                "Paint the door\n\n(Its picture missing.png is gone and didn't come along.)",
                false,
                false
            ]),
            json!(["Not yet: sell it", true, false]),
            json!(["Half a thought", true, true]),
        ]
    );
}
