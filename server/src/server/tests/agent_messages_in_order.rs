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

/// Waits until the queue has said why the first of these messages is held.
async fn held_by(chat: &Chat, kind: &str) -> Vec<Value> {
    chat.until(kind, |chat| {
        listed(chat, None)
            .first()
            .is_some_and(|row| row["heldBy"] == kind)
    })
    .await;
    listed(chat, None)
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
    let before = chat.runs_queue();
    held_by(&chat, "working").await;
    // The server goes down and comes back, the way it starts: cut-off rows first.
    drop(before);
    crate::session_chat_queue::recover_session_chat_queue_after_restart(&chat.state.paths).unwrap();
    chat.set("agentActivity", json!({ "activity": "idle" }));
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    all_taken(&host, &[&texts[0], &texts[1], &texts[2]]).await;
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sender_reads_what_waits_and_why() {
    let chat = Chat::new("claude", json!({}));
    chat.works();
    let _host = Host::open_mid_turn(&chat);
    queues(&chat, &from("G1", "first"), false);
    queues(&chat, &from("G2", "second"), false);
    queues(&chat, "the user's own", false);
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
        (&own[0]["ahead"], &own[0]["heldBy"]),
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
    queues(&asleep, &from("G1", "later"), false);
    let _queue = asleep.runs_queue();
    held_by(&asleep, "asleep").await;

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
}
