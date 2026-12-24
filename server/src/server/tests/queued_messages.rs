//! Messages in a chat's queue: which ones wait, which ones go, and in what order after gxserver
//! stopped in the middle of a delivery.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::{all_taken, nothing_taken};
use super::*;
use std::time::Duration;

/// A message as the queue keeps it.
fn row(chat: &Chat, at: i64, text: &str, state: &str) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt, startupSend, version, paused) VALUES (?1,?2,?3,?4,?5,?6,?7,?7,0,1,0)",
            rusqlite::params![id, chat.project, chat.session, at, text, state, now],
        )
        .unwrap();
    id
}

/// gxserver stopped while the first message was going out; one more waits behind it.
fn cut_off(chat: &Chat, first: &str, second: &str) {
    use crate::session_chat_send_requests::{begin, SendRequestKey};
    let id = row(chat, 0, first, "sending");
    let key = SendRequestKey::new(&chat.project, &chat.session, &format!("queuedPrompt:{id}"));
    let needles = crate::coordinators::delivery_needles(first);
    drop(begin(&chat.state.paths, &key, "queuedPromptDelivery", &needles).unwrap());
    row(chat, 1, second, "queued");
}

/// gxserver is back, and the user presses Retry on what it marked Not sent.
fn restarted(chat: &Chat) {
    let paths = &chat.state.paths;
    crate::session_chat_queue::recover_session_chat_queue_after_restart(paths).unwrap();
    for row in chat.waiting().iter().filter(|row| row.state == "failed") {
        let params = json!({ "projectId": chat.project, "sessionId": chat.session,
            "promptId": row.id, "retry": true });
        crate::session_chat_queue::handle_session_chat_queue_endpoint(
            paths,
            chat.state.metadata.server_id.as_str(),
            "/api/updateSessionChatQueuedPrompt",
            params.as_object().unwrap(),
        )
        .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_the_agent_got_before_a_restart_is_not_sent_again() {
    let chat = Chat::new("claude", json!({}));
    let host = Host::open(&chat, None);
    cut_off(&chat, "Refactor the parser", "Now commit it");
    chat.write_row(json!({ "type": "user",
        "message": { "role": "user", "content": "Refactor the parser" } }));
    chat.answers();
    restarted(&chat);
    let _queue = chat.runs_queue();
    all_taken(&host, &["Now commit it"]).await;
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_a_restart_cut_off_goes_out_first_and_once() {
    let chat = Chat::new("claude", json!({}));
    let host = Host::open(&chat, None);
    cut_off(&chat, "Refactor the parser", "Now commit it");
    chat.answers();
    restarted(&chat);
    let _queue = chat.runs_queue();
    all_taken(&host, &["Refactor the parser", "Now commit it"]).await;
    assert!(chat.waiting().is_empty());
}

/// GitHub #1535: a message that reached an agent waiting for an approval refused its tool call.
#[tokio::test(flavor = "multi_thread")]
async fn no_message_reaches_an_agent_that_waits_for_an_approval() {
    let chat = Chat::new("claude", json!({}));
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    let card = json!({ "kind": "approval", "tool": "Bash", "summary": "rm -rf build" });
    *host.asks.lock().unwrap() = card.clone();
    // Opening the chat already made its status idle; the card is what still waits.
    chat.set(
        "agentActivity",
        json!({ "activity": "idle", "sessionChatPrompt": card.to_string() }),
    );
    row(&chat, 0, "queued before", "queued");
    let answer = chat.write("sent now").await;
    assert_eq!(answer["queuedReason"], "waitingForAnswer", "{answer}");
    nothing_taken(&host).await;
    assert_eq!(chat.waiting().len(), 2);
    // The user answered it.
    *host.asks.lock().unwrap() = Value::Null;
    chat.set("agentActivity", json!({ "activity": "idle" }));
    all_taken(&host, &["queued before", "sent now"]).await;
}

/// GitHub #1596: one refused model change held every later message for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_model_change_holds_no_message() {
    let chat = Chat::new("claude", json!({}));
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_model_selections (projectId, sessionId, selectionId, model, effort, state, errorMessage, retryAt) VALUES (?1, ?2, 'pick', 'claude-opus-5-6', '', 'failed', 'The agent refused it.', 0)",
            rusqlite::params![chat.project, chat.session],
        )
        .unwrap();
    let host = Host::open(&chat, None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answer = chat.write("sent now").await;
    assert!(answer["queuedReason"].is_null(), "{answer}");
    row(&chat, 0, "queued", "queued");
    let _queue = chat.runs_queue();
    all_taken(&host, &["sent now", "queued"]).await;
}
