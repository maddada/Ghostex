//! A big finished Native Claude chat sleeps until its idle compaction is due, its agent is started
//! just before, once and unseen, and nothing that arrives meanwhile is lost or sent twice.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::all_taken;
use super::*;
use crate::agents::idle_compaction::{
    note_stop, released_by_ghostex, session_waiting_for_idle_compaction, IdleClock,
    IdleCompactAgent, IdleTiming,
};
use crate::server::session_idle_compaction_sweep::{run_sweep, Started};
use crate::server::session_native_release_sweep::{select_targets, still_as_picked};
use crate::session_chat_send_wake::stand_in::{self, Daemon};
use std::time::Duration;

/// Each pass replaces the list of chats an automatic sleep waits for, which all tests share, and
/// starts nothing while any chat is held for a downgrade (slept_while_waiting.rs).
pub(super) static PASSES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Just before the 52 minutes at which a Native Claude chat is compacted.
const SOON: f64 = 51.5;

/// A chat of 250K tokens on the 1-hour cache whose last turn ended this many minutes ago and whose
/// reply nobody has opened.
fn finished(minutes: f64) -> Chat {
    let chat = Chat::new("claude", json!({}));
    chat.write_row(json!({ "type": "assistant", "message": {
        "role": "assistant", "model": "claude-opus-5-6", "stop_reason": "end_turn",
        "content": [{ "type": "text", "text": "All done." }],
        "usage": { "input_tokens": 10, "output_tokens": 20,
            "cache_read_input_tokens": 249_000, "cache_creation_input_tokens": 1_000,
            "cache_creation": { "ephemeral_1h_input_tokens": 1_000,
                "ephemeral_5m_input_tokens": 0 } },
    } }));
    turn_ended(&chat, minutes);
    stand_in::set(&chat.state, &chat.session, Daemon::default());
    chat
}

fn turn_ended(chat: &Chat, minutes: f64) {
    let at = chrono::Utc::now() - chrono::Duration::milliseconds((minutes * 60_000.0) as i64);
    let at = at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    chat.set(
        "agentActivity",
        json!({ "activity": "attention", "attentionSource": "turnComplete",
            "isAcknowledged": false, "attentionEventId": "turn-1",
            "lastMeaningfulActivityAt": at, "lastChangedAt": at, "updatedAt": at }),
    );
    store(chat, "lastActiveAt", &at);
}

fn store(chat: &Chat, column: &str, value: &str) {
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            &format!("UPDATE sessions SET {column} = ?2 WHERE sessionId = ?1"),
            [chat.session.as_str(), value],
        )
        .unwrap();
}

/// As the idle release leaves it (`by_release`), or any other sleep.
fn sleeps(chat: &Chat, by_release: bool) {
    store(chat, "lifecycleState", "sleeping");
    note_stop(
        &open_gxserver_database(&chat.state.paths).unwrap(),
        &chat.project,
        &chat.session,
        by_release,
    );
}

fn asleep(minutes: f64) -> Chat {
    let chat = finished(minutes);
    sleeps(&chat, true);
    chat
}

fn wakes(chat: &Chat) -> u32 {
    stand_in::get(&chat.state, &chat.session).unwrap().wakes
}

/// Whether the idle release has to leave the chat running after a pass.
async fn held_after_pass(chat: &Chat) -> bool {
    run_sweep(&chat.state, &mut Started::new()).await;
    session_waiting_for_idle_compaction(&chat.stored(), chrono::Utc::now().timestamp_millis())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_chat_is_kept_running_only_around_its_compaction() {
    let _alone = PASSES.lock().await;
    for (minutes, held) in [
        (3.0, false),
        (40.0, false),
        (SOON, true),
        (54.0, true),
        (59.0, false),
    ] {
        assert_eq!(held_after_pass(&finished(minutes)).await, held, "{minutes}");
    }
}

#[test]
fn the_other_agents_chats_keep_running_for_their_compaction() {
    let ended = chrono::Utc::now();
    let clock = IdleClock::of_session(&json!({ "runtimeSettings": { "agentActivity": {
        "activity": "idle", "lastMeaningfulActivityAt": ended.to_rfc3339() } } }))
    .unwrap();
    for agent in [
        IdleCompactAgent::Antigravity,
        IdleCompactAgent::OpenCode,
        IdleCompactAgent::Grok,
    ] {
        assert!(!agent.sleeps_until_due());
        let just_before = ended.timestamp_millis() + 25 * 60_000 - 1;
        assert_eq!(clock.timing(agent, just_before), IdleTiming::Early);
        assert_eq!(clock.timing(agent, just_before + 1), IdleTiming::Due);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_could_not_come_back_as_it_is_stays_running() {
    let _alone = PASSES.lock().await;
    let no_folder = finished(3.0);
    store(&no_folder, "cwd", "/nonexistent/ghostex-test");
    assert!(held_after_pass(&no_folder).await);
    let import = finished(3.0);
    import.set(crate::chat_import::READ_ONLY_KEY, json!(true));
    assert!(held_after_pass(&import).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn its_agent_is_started_once_and_the_reply_stays_unread() {
    let _alone = PASSES.lock().await;
    let chat = asleep(SOON);
    let before = chat.stored();
    let mut started = Started::new();
    run_sweep(&chat.state, &mut started).await;
    assert_eq!(wakes(&chat), 1);
    assert_eq!(
        stand_in::get(&chat.state, &chat.session).unwrap().switches,
        ["unlessClosed", "keepActivity"]
    );
    let after = chat.stored();
    assert_eq!(after["lifecycleState"], "running");
    assert_eq!(after["lastActiveAt"], before["lastActiveAt"]);
    assert_eq!(
        after["runtimeSettings"]["agentActivity"],
        before["runtimeSettings"]["agentActivity"]
    );
    // The release leaves it alone from the pass that started it on.
    assert!(session_waiting_for_idle_compaction(
        &after,
        chrono::Utc::now().timestamp_millis()
    ));
    // Stopped again without having been compacted, it is not started over and over.
    sleeps(&chat, true);
    run_sweep(&chat.state, &mut started).await;
    assert_eq!(wakes(&chat), 1);
    // The next turn's end is another wait.
    turn_ended(&chat, SOON);
    run_sweep(&chat.state, &mut started).await;
    assert_eq!(wakes(&chat), 2);
}

/// What the Native host reports once its agent is up.
async fn agent_reports_its_start(chat: &Chat) {
    let routed = route_http(
        chat.state.clone(),
        rpc_request(
            "/api/ingestAgentHookEvent",
            &chat.state.auth_token,
            json!({ "params": { "projectId": chat.project, "sessionId": chat.session,
                "agentName": "claude", "eventName": "SessionStart", "status": "idle",
                "timestamp": chrono::Utc::now().timestamp_millis() } }),
        ),
        "start".to_string(),
    )
    .await;
    let answer = response_json(routed.response).await;
    assert!(answer["result"]["session"].is_object(), "{answer}");
}

#[tokio::test]
async fn the_report_of_the_started_agent_leaves_the_reply_unread() {
    let chat = asleep(SOON);
    let before = chat.runtime("/agentActivity");
    store(&chat, "lifecycleState", "running");
    agent_reports_its_start(&chat).await;
    assert_eq!(chat.runtime("/agentActivity"), before);
    // Any other start of the agent settles it as before.
    sleeps(&chat, false);
    store(&chat, "lifecycleState", "running");
    agent_reports_its_start(&chat).await;
    assert_eq!(chat.runtime("/agentActivity/activity"), "idle");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sleeping_chat_is_left_alone_when_nobody_would_expect_its_start() {
    let _alone = PASSES.lock().await;
    let by_the_user = asleep(SOON);
    sleeps(&by_the_user, false);
    let parked = asleep(SOON);
    store(&parked, "isParked", "1");
    let snoozed = asleep(SOON);
    store(&snoozed, "snoozedAt", "2026-12-31T00:00:00.000Z");
    store(&snoozed, "snoozedUntil", "2099-01-01T00:00:00.000Z");
    let waits_for_account = asleep(SOON);
    waits_for_account.set(
        "accountRecovery",
        json!({ "status": "waiting", "trigger": "usageLimit",
            "nextAttemptAt": "2099-01-01T00:00:00Z" }),
    );
    let failed_message = asleep(SOON);
    queue(&failed_message, "never arrived", "failed");
    let waiting_message = asleep(SOON);
    queue(&waiting_message, "on its way", "queued");
    let no_folder = asleep(SOON);
    store(&no_folder, "cwd", "/nonexistent/ghostex-test");
    let no_conversation = asleep(SOON);
    no_conversation.set("agentSessionPath", json!("/nonexistent/ghostex-test.jsonl"));
    let closed = asleep(SOON);
    store(&closed, "lifecycleState", "stopped");
    for (what, chat) in [
        ("put to sleep by the user", by_the_user),
        ("parked", parked),
        ("snoozed", snoozed),
        ("waiting for its account", waits_for_account),
        ("with a failed message", failed_message),
        ("with a waiting message", waiting_message),
        ("whose folder is gone", no_folder),
        ("whose conversation is gone", no_conversation),
        ("closed", closed),
        ("too early", asleep(40.0)),
        ("too late", asleep(59.0)),
    ] {
        run_sweep(&chat.state, &mut Started::new()).await;
        assert_eq!(wakes(&chat), 0, "{what}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_the_chat_under_way_comes_first() {
    let _alone = PASSES.lock().await;
    let chat = asleep(SOON);
    let mut started = Started::new();
    // What a send, a change of agent and a move hold.
    let change = crate::acp::channel::session_switch_lock(&chat.project, &chat.session)
        .lock_owned()
        .await;
    run_sweep(&chat.state, &mut started).await;
    assert_eq!(wakes(&chat), 0);
    drop(change);
    run_sweep(&chat.state, &mut started).await;
    assert_eq!(wakes(&chat), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_during_the_start_goes_in_once() {
    let _alone = PASSES.lock().await;
    let chat = asleep(SOON);
    stand_in::set(
        &chat.state,
        &chat.session,
        Daemon {
            slow: Duration::from_secs(2),
            ..Daemon::default()
        },
    );
    let _queue = chat.runs_queue();
    let mut started = Started::new();
    let (_, answer) = tokio::join!(run_sweep(&chat.state, &mut started), async {
        tokio::time::sleep(Duration::from_millis(600)).await;
        chat.write("typed").await
    });
    assert!(answer["declined"].is_null(), "{answer}");
    let host = Host::open(&chat, None);
    all_taken(&host, &["typed"]).await;
    assert_eq!(wakes(&chat), 1);
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_the_sleeping_chat_goes_in_once_and_ends_the_wait() {
    let _alone = PASSES.lock().await;
    let chat = asleep(SOON);
    let _queue = chat.runs_queue();
    queue(&chat, "from a thread", "queued");
    chat.until("woken by the message", |chat| wakes(chat) == 1)
        .await;
    run_sweep(&chat.state, &mut Started::new()).await;
    let host = Host::open(&chat, None);
    all_taken(&host, &["from a thread"]).await;
    assert_eq!(wakes(&chat), 1);
    assert!(chat.waiting().is_empty());
}

/// A start that failed, or an agent that is not up yet, must not leave the command in the queue,
/// where the user would see it and it would start the agent again.
#[tokio::test(flavor = "multi_thread")]
async fn no_command_is_queued_for_an_agent_that_is_not_up() {
    let _alone = PASSES.lock().await;
    let broken = asleep(SOON);
    stand_in::set(
        &broken.state,
        &broken.session,
        Daemon {
            cannot_start: true,
            ..Daemon::default()
        },
    );
    run_sweep(&broken.state, &mut Started::new()).await;
    assert_eq!(wakes(&broken), 1);
    let not_up = finished(53.0);
    run_sweep(&not_up.state, &mut Started::new()).await;
    for chat in [broken, not_up] {
        assert!(chat.waiting().is_empty());
        assert!(chat.runtime("/idleCompactionSentAt").is_null());
    }
}

/// The release picks its chats first and stops them one by one.
#[tokio::test]
async fn what_arrives_while_a_chat_is_about_to_sleep_keeps_it_running() {
    let chat = finished(3.0);
    let picked = select_targets(&chat.state);
    let [(_, _, _, seen)] = picked.as_slice() else {
        panic!("{} chats picked", picked.len());
    };
    let may_stop = || still_as_picked(&chat.state, &chat.project, &chat.session, seen);
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    assert!(may_stop());
    queue(&chat, "just in time", "queued");
    assert!(!may_stop());
    db.execute("DELETE FROM session_chat_queued_prompts", [])
        .unwrap();
    assert!(may_stop());
    db.execute(
        "INSERT INTO delayed_sends (projectId, sessionId, trigger, deadlineAt, state, createdAt, updatedAt) VALUES (?1, ?2, 'timer', '2099-01-01T00:00:00Z', 'armed', '2027-01-01T00:00:00Z', '2027-01-01T00:00:00Z')",
        [&chat.project, &chat.session],
    )
    .unwrap();
    assert!(!may_stop());
    db.execute("DELETE FROM delayed_sends", []).unwrap();
    assert!(may_stop());
    chat.works();
    assert!(!may_stop());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_release_marks_a_chat_as_stopped_by_ghostex() {
    let sleep = |chat: &Chat, trigger: Option<&str>| {
        let mut params = json!({ "projectId": chat.project, "sessionId": chat.session });
        if let Some(trigger) = trigger {
            params["sleepTrigger"] = json!(trigger);
        }
        route_http(
            chat.state.clone(),
            rpc_request(
                "/api/sleepSession",
                &chat.state.auth_token,
                json!({ "params": params }),
            ),
            "sleep".to_string(),
        )
    };
    // The release comes too late: the user had put the chat to sleep.
    let chat = asleep(SOON);
    sleeps(&chat, false);
    let late = sleep(
        &chat,
        Some(crate::session_keep_awake::NATIVE_IDLE_SLEEP_TRIGGER),
    )
    .await;
    assert_eq!(
        response_json(late.response).await["result"]["declined"],
        "notRunning"
    );
    assert!(!released_by_ghostex(&chat.stored()));
    // And the user's own Sleep of a chat Ghostex had stopped stays one.
    sleeps(&chat, true);
    assert!(released_by_ghostex(&chat.stored()));
    sleep(&chat, None).await;
    assert!(!released_by_ghostex(&chat.stored()));
}

fn queue(chat: &Chat, text: &str, state: &str) {
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt, startupSend, version, paused) VALUES (?1,?2,?3,0,?4,?5,?6,?6,0,1,0)",
            rusqlite::params![
                uuid::Uuid::new_v4().to_string(),
                chat.project,
                chat.session,
                text,
                state,
                chrono::Utc::now().to_rfc3339()
            ],
        )
        .unwrap();
}
