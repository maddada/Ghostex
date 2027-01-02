//! What one agent wrote to another goes in in the order it was written, once each, whatever the
//! recipient is doing, and the sender can read what still waits and why.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::{all_taken, nothing_taken};
use super::*;
use crate::session_chat_queue::enqueue_session_chat_prompt;
use crate::session_chat_queue_agents::{waiting_agent_messages, waiting_agent_messages_anywhere};

fn from(sender: &str, body: &str) -> String {
    format!(
        "{body}\n\nMessage from another agent\nAgent: Claude\nSession: {sender}\nSession ID: {sender}\nAgent ID: claude\nAgent Session ID: unavailable\nReply to: S1:P1:{sender}"
    )
}

/// `ghostex agents send --queue`, or with `held_for_a_moment` a normal send the chat couldn't take yet.
fn queues(chat: &Chat, text: &str, held_for_a_moment: bool) {
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    enqueue_session_chat_prompt(&db, &chat.project, &chat.session, text, held_for_a_moment)
        .unwrap();
}

fn listed(chat: &Chat, sender: Option<&str>) -> Vec<Value> {
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    waiting_agent_messages(&db, &chat.project, &chat.session, sender)
}

fn still_waiting(chat: &Chat) -> Vec<String> {
    chat.waiting().into_iter().map(|row| row.text).collect()
}

async fn send_to(chat: &Chat, session: &str, text: &str, id: Option<&str>) -> Value {
    let body = json!({ "params": { "projectId": chat.project, "sessionId": session,
        "text": text, "sendRequestId": id } });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        &chat.state,
        "/api/sendSessionChatMessage".to_string(),
        "r1".to_string(),
        &body,
    )
    .await;
    response_json(routed.response).await
}

/// Waits until the queue has said why the first of these messages is held.
async fn held_by(chat: &Chat, kind: &str) -> Vec<Value> {
    let mut rows = Vec::new();
    chat.until(kind, |chat| {
        rows = listed(chat, None);
        rows.first().is_some_and(|row| row["heldBy"] == kind)
    })
    .await;
    rows
}

#[tokio::test(flavor = "multi_thread")]
async fn a_later_message_takes_its_senders_queued_ones_in_first() {
    for agent in ["claude", "codex", "opencode"] {
        let chat = Chat::new(agent, json!({}));
        chat.works();
        let host = Host::open_mid_turn(&chat);
        let (others, users) = (from("G2", "other"), "then write the changelog");
        let (first, second, third) = (from("G1", "1"), from("G1", "2"), from("G1", "3"));
        for text in [users, &others, &first, &second] {
            queues(&chat, text, false);
        }
        let _queue = chat.runs_queue();
        nothing_taken(&host).await;
        let answer = chat.agent_writes(&third).await;
        assert_eq!(answer["queuedReason"], "behindEarlier", "{agent}: {answer}");
        all_taken(&host, &[&first, &second, &third]).await;
        // What the user and another agent queued still waits for the turn's end.
        assert_eq!(still_waiting(&chat), [users, &others], "{agent}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_held_for_a_moment_does_not_wait_behind_one_for_the_next_stop() {
    let chat = Chat::new("claude", json!({}));
    chat.works();
    let host = Host::open_mid_turn(&chat);
    let (later, now) = (from("G1", "next task"), from("G2", "now"));
    queues(&chat, &later, false);
    queues(&chat, &now, true);
    let _queue = chat.runs_queue();
    all_taken(&host, &[&now]).await;
    assert_eq!(still_waiting(&chat), [later]);
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_messages_go_in_once_each_and_in_order_when_the_turn_ends_after_a_restart() {
    let chat = Chat::new("claude", json!({}));
    chat.works();
    let texts = ["1", "2", "3"].map(|body| from("G1", body));
    for text in &texts {
        queues(&chat, text, false);
    }
    let host = Host::open(&chat, None);
    let before = chat.runs_queue();
    held_by(&chat, "working").await;
    // The server goes down and comes back, the way it starts: cut-off rows first.
    drop(before);
    // Only the first message reached the transcript before shutdown.
    use crate::session_chat_send_requests::{begin, SendRequestKey};
    let id = chat.waiting()[0].id.clone();
    let key = SendRequestKey::new(&chat.project, &chat.session, &format!("queuedPrompt:{id}"));
    let needles = crate::coordinators::delivery_needles(&texts[0]);
    drop(begin(&chat.state.paths, &key, "queuedPromptDelivery", &needles).unwrap());
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "UPDATE session_chat_queued_prompts SET state = 'sending' WHERE promptId = ?1",
            [&id],
        )
        .unwrap();
    chat.write_row(json!({ "type": "user", "message": { "role": "user", "content": texts[0] } }));
    chat.answers();
    crate::session_chat_queue::recover_session_chat_queue_after_restart(&chat.state.paths).unwrap();
    chat.set("agentActivity", json!({ "activity": "idle" }));
    let _queue = chat.runs_queue();
    all_taken(&host, &[&texts[1], &texts[2]]).await;
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sender_reads_what_waits_and_why() {
    let chat = Chat::new("claude", json!({}));
    chat.works();
    let _host = Host::open_mid_turn(&chat);
    queues(&chat, &from("G1", "first"), false);
    queues(&chat, &from("G2", "second"), false);
    let pasted = from("G1", "copied by the user");
    crate::session_chat_send::sender_mark::note_user_send(
        &chat.state.paths,
        &chat.project,
        &chat.session,
        &pasted,
    );
    queues(&chat, &pasted, false);
    let _queue = chat.runs_queue();
    let rows = held_by(&chat, "working").await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(
        rows[0]["heldUntil"],
        "Sends when the agent finishes replying."
    );
    assert_eq!(rows[0]["message"], "first");
    let own = listed(&chat, Some("S1:P1:G2"));
    assert_eq!(own.len(), 1);
    assert_eq!(
        (&rows[1]["ahead"], &rows[1]["heldBy"]),
        (&json!(1), &json!("working"))
    );
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    assert_eq!(
        waiting_agent_messages_anywhere(&db, Some("S1:P1:G2")).len(),
        1
    );
    assert!(waiting_agent_messages_anywhere(&db, Some("S1:P1:G3")).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sleeping_chat_and_one_at_its_limit_say_so() {
    let asleep = Chat::new("claude", json!({}));
    open_gxserver_database(&asleep.state.paths)
        .unwrap()
        .execute("UPDATE sessions SET lifecycleState = 'sleeping'", [])
        .unwrap();
    use crate::session_chat_send_wake::stand_in::{self, Daemon};
    stand_in::set(
        &asleep.state,
        &asleep.session,
        Daemon {
            slow: std::time::Duration::from_secs(3),
            ..Daemon::default()
        },
    );
    let later = from("G1", "later");
    queues(&asleep, &later, false);
    let _queue = asleep.runs_queue();
    held_by(&asleep, "starting").await;
    asleep
        .until("woken", |chat| chat.stored()["lifecycleState"] == "running")
        .await;
    let awake_host = Host::open(&asleep, None);
    all_taken(&awake_host, &[&later]).await;
    assert_eq!(
        stand_in::get(&asleep.state, &asleep.session).unwrap().wakes,
        1
    );

    let limited = Chat::waiting_for_reset();
    let host = Host::open(&limited, None);
    limited.hits_limit();
    queues(&limited, &from("G1", "1"), false);
    let _queue = limited.runs_queue();
    held_by(&limited, "atLimit").await;
    limited.agent_writes(&from("G1", "2")).await;
    nothing_taken(&host).await;
    let bodies: Vec<_> = listed(&limited, None)
        .into_iter()
        .map(|row| row["message"].clone())
        .collect();
    assert_eq!(bodies, ["1", "2"]);
    limited.moves();
    all_taken(&host, &[&from("G1", "1"), &from("G1", "2")]).await;
    assert!(limited.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_background_job_does_not_hold_the_next_queued_message() {
    let chat = Chat::new("claude", json!({}));
    chat.works();
    let host = Host::open(&chat, None);
    let text = from("G1", "after the turn");
    queues(&chat, &text, false);
    let _queue = chat.runs_queue();
    held_by(&chat, "working").await;
    let mut activity = chat.runtime("/agentActivity");
    activity["backgroundOnlySince"] = json!(chrono::Utc::now().to_rfc3339());
    chat.set("agentActivity", activity);
    all_taken(&host, &[&text]).await;
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rejected_follow_up_does_not_release_the_earlier_message() {
    let chat = Chat::new("claude", json!({}));
    chat.works();
    let _host = Host::open_mid_turn(&chat);
    queues(&chat, &from("G1", "later"), false);
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_follow_up BEFORE INSERT ON session_chat_queued_prompts
                        BEGIN SELECT RAISE(ABORT, 'full'); END;",
        )
        .unwrap();
    let now = from("G1", "now");
    let id = Some("follow-up");
    let refused = send_to(&chat, &chat.session, &now, id).await;
    assert_eq!(refused["error"], "dependencyUnavailable", "{refused}");
    let waiting = chat.waiting();
    assert_eq!(waiting.len(), 1);
    assert!(!waiting[0].startup_send);
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute_batch("DROP TRIGGER refuse_follow_up")
        .unwrap();
    let retry = send_to(&chat, &chat.session, &now, id).await;
    assert_eq!(retry["result"]["queuedReason"], "behindEarlier", "{retry}");
    let again = send_to(&chat, &chat.session, &now, id).await;
    assert_eq!(again["result"]["duplicate"], true);
    assert_eq!(still_waiting(&chat), [from("G1", "later"), now]);
    assert!(chat.waiting().iter().all(|row| row.startup_send));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_retry_of_the_same_request_is_a_duplicate() {
    let chat = Chat::waiting_for_reset();
    let _host = Host::open(&chat, None);
    chat.hits_limit();
    let first = from("G1", "same");
    queues(&chat, &first, false);
    let second = from("G1", "different");
    chat.agent_writes(&second).await;
    // A legacy client has no id to repeat. It gets the same waiting message back.
    let retry = chat.agent_writes(&second).await;
    assert_eq!(retry["alreadyHeld"], true, "{retry}");
    for _ in 0..2 {
        send_to(&chat, &chat.session, &first, Some("another-message")).await;
    }
    assert_eq!(still_waiting(&chat), [first.clone(), second, first]);
}

#[tokio::test(flavor = "multi_thread")]
async fn held_counts_reflect_mid_turn_priority() {
    let chat = Chat::new("claude", json!({}));
    chat.works();
    // This host cannot take even the highest-priority message during a turn.
    let _host = Host::open(&chat, None);
    queues(&chat, &from("G1", "next stop"), false);
    queues(&chat, &from("G2", "as soon as possible"), true);
    let _queue = chat.runs_queue();
    let rows = held_by(&chat, "working").await;
    assert_eq!(rows[0]["ahead"], 1);
    assert_eq!(rows[1]["ahead"], 0);
    assert_eq!(rows[1]["heldBy"], "working");
}

/// A chat moved away and came back under a different reference. The old reference
/// passes messages through the same request body as the cross-computer route.
#[tokio::test(flavor = "multi_thread")]
async fn retries_through_an_old_chat_reference_keep_the_original_id_kind() {
    let chat = Chat::waiting_for_reset();
    let _host = Host::open(&chat, None);
    chat.hits_limit();
    let old = {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let server = chat.state.metadata.server_id.as_str();
        let params = json!({
            "projectId": chat.project, "kind": "agent", "agentId": "claude", "title": "Before move",
            "lifecycleState": "stopped",
            "runtimeSettings": { "agentName": "claude", "movedTo": {
                "serverId": server, "projectId": chat.project, "sessionId": chat.session
            } }
        });
        DomainRepository::new(&db, server)
            .create_session(params.as_object().unwrap(), false)
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let text = from("G1", "remember");
    for id in [None, None, Some("second"), Some("second")] {
        let answer = send_to(&chat, &old, &text, id).await;
        assert_eq!(answer["result"]["queued"], true, "{answer}");
    }
    assert_eq!(still_waiting(&chat), [text.clone(), text]);
}
