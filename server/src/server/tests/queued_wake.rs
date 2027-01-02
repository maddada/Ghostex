//! Queued messages in a Native chat whose terminal ended with a crash or a restart of the computer:
//! they bring its agent back, once, and only where the user would expect it.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::all_taken;
use super::*;
use crate::session_chat_send_wake::{
    stand_in::{self, Daemon},
    wake_session_holding_startup_send,
};
use std::time::Duration;

/// A chat still marked running whose terminal is gone, with these messages queued.
fn cut_off(texts: &[&str], daemon: Daemon) -> Chat {
    let chat = Chat::new("claude", json!({}));
    chat.answers();
    stand_in::set(&chat.state, &chat.session, daemon);
    for (at, text) in texts.iter().enumerate() {
        queue(&chat, at as i64, text, chrono::Duration::zero());
    }
    chat
}

fn queue(chat: &Chat, at: i64, text: &str, age: chrono::Duration) {
    let queued_at = (chrono::Utc::now() - age).to_rfc3339();
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt, startupSend, version, paused) VALUES (?1,?2,?3,?4,?5,'queued',?6,?6,0,1,0)",
            rusqlite::params![uuid::Uuid::new_v4().to_string(), chat.project, chat.session, at, text, queued_at],
        )
        .unwrap();
}

/// What the queue does for the first waiting message each time its wait has lasted long enough.
fn wake_check(chat: &Chat) {
    let head = chat.waiting()[0].id.clone();
    wake_session_holding_startup_send(&chat.state, &chat.project, &chat.session, Some(head));
}

fn wakes(chat: &Chat) -> u32 {
    stand_in::get(&chat.state, &chat.session).unwrap().wakes
}

async fn a_moment() {
    tokio::time::sleep(Duration::from_millis(700)).await;
}

/// Nothing woke the chat, and its message waits as it was.
async fn left_alone(chat: &Chat) {
    a_moment().await;
    assert_eq!(wakes(chat), 0);
    let row = &chat.waiting()[0];
    assert!(row.state == "queued" && !row.startup_send);
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_messages_bring_the_agent_back_and_go_in_once_each() {
    let chat = cut_off(&["first", "second", "third"], Daemon::default());
    let _queue = chat.runs_queue();
    chat.until("woken by the queue itself", |chat| wakes(chat) == 1)
        .await;
    let host = Host::open(&chat, None);
    all_taken(&host, &["first", "second", "third"]).await;
    assert_eq!(wakes(&chat), 1);
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn enter_and_the_queue_waking_together_during_a_slow_start_send_nothing_twice() {
    let slow = Daemon {
        slow: Duration::from_secs(3),
        ..Daemon::default()
    };
    let chat = cut_off(&["queued"], slow);
    let _queue = chat.runs_queue();
    wake_check(&chat);
    // Enter while that start is under way, and the queue looking again meanwhile.
    let (answer, ()) = tokio::join!(chat.write("typed"), async {
        for _ in 0..4 {
            a_moment().await;
            wake_check(&chat);
        }
    });
    assert_eq!(answer["queued"], true, "{answer}");
    chat.until("up", |chat| wakes(chat) == 1).await;
    let host = Host::open(&chat, None);
    all_taken(&host, &["queued", "typed"]).await;
    assert_eq!(wakes(&chat), 1);
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_the_user_closed_stays_closed() {
    let chat = cut_off(&["queued"], Daemon::default());
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "UPDATE sessions SET lifecycleState = 'stopped' WHERE sessionId = ?1",
            [&chat.session],
        )
        .unwrap();
    // Closed while the queue was already on its way to wake it.
    wake_check(&chat);
    left_alone(&chat).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_agent_under_way_is_left_alone() {
    let chat = cut_off(&["queued"], Daemon::default());
    // What a change of agent, a move and Retry hold while the old agent is gone.
    let lock = crate::acp::channel::session_switch_lock(&chat.project, &chat.session);
    let change = lock.lock().await;
    wake_check(&chat);
    left_alone(&chat).await;
    drop(change);
    wake_check(&chat);
    chat.until("woken after it", |chat| wakes(chat) == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_agent_after_a_failed_try_is_left_alone() {
    let broken = Daemon {
        cannot_start: true,
        ..Daemon::default()
    };
    let chat = cut_off(&["queued"], broken);
    wake_check(&chat);
    chat.until("tried", |chat| wakes(chat) == 1).await;
    a_moment().await;
    // The message is a held one from now on.
    assert!(chat.waiting()[0].startup_send);
    let lock = crate::acp::channel::session_switch_lock(&chat.project, &chat.session);
    let change = lock.lock().await;
    wake_check(&chat);
    a_moment().await;
    assert_eq!(wakes(&chat), 1);
    drop(change);
    wake_check(&chat);
    chat.until("tried after it", |chat| wakes(chat) == 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_from_days_ago_wakes_nothing() {
    let chat = cut_off(&[], Daemon::default());
    queue(&chat, 0, "old", chrono::Duration::days(3));
    wake_check(&chat);
    left_alone(&chat).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_message_wakes_nothing() {
    let chat = cut_off(&["later"], Daemon::default());
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute("UPDATE session_chat_queued_prompts SET paused = 1", [])
        .unwrap();
    wake_check(&chat);
    left_alone(&chat).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_cannot_start_is_tried_five_times_for_all_messages_together() {
    let broken = Daemon {
        cannot_start: true,
        ..Daemon::default()
    };
    let chat = cut_off(&["first", "second", "third"], broken);
    for tried in 1..=5 {
        wake_check(&chat);
        chat.until("tried", |chat| wakes(chat) == tried).await;
        a_moment().await;
    }
    // Each stays with its words and Retry, and none of them starts the count again.
    let rows = chat.waiting();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.state == "failed"), "{rows:?}");
    let _queue = chat.runs_queue();
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!(wakes(&chat), 5);
}
