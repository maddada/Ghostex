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
