//! Chats that Ghostex may or may not put to sleep by itself while they wait, and what still
//! happens to them once they sleep.
use super::limit_carry_on::Chat;
use super::*;

/// GitHub #2078: Auto Sleep stopped the agent at its approval, and the approval was gone.
#[tokio::test]
async fn an_automatic_sleep_leaves_a_chat_that_waits_for_an_approval() {
    let chat = Chat::new("claude", json!({}));
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "UPDATE sessions SET lastActiveAt = '2026-12-01T00:00:00.000Z' WHERE sessionId = ?1",
            [&chat.session],
        )
        .unwrap();
    // Opening the chat already made its status idle; the card is what still waits.
    let card = json!({ "kind": "approval", "tool": "Bash", "summary": "rm -rf build" });
    chat.set(
        "agentActivity",
        json!({ "activity": "idle", "sessionChatPrompt": card.to_string() }),
    );
    for trigger in [
        "automatic",
        crate::session_keep_awake::NATIVE_IDLE_SLEEP_TRIGGER,
    ] {
        let routed = route_http(
            chat.state.clone(),
            rpc_request(
                "/api/sleepSession",
                &chat.state.auth_token,
                json!({ "params": { "projectId": chat.project, "sessionId": chat.session,
                    "sleepTrigger": trigger } }),
            ),
            "sleep".to_string(),
        )
        .await;
        let answer = response_json(routed.response).await;
        assert_eq!(
            answer["result"]["declined"], "pendingApproval",
            "{trigger}: {answer}"
        );
    }
    assert_eq!(chat.stored()["lifecycleState"], "running");
}

/// How often recovery has tried to wake a chat whose wait for its limit is over, after a sleep
/// Ghostex started (`automatic`) or the user did.
fn wakes_after_sleep(automatic: bool) -> Value {
    let chat = Chat::new(
        "claude",
        json!({
            "accountPolicyOverride": { "enabled": true, "atLimit": "wait",
                "priority": "soonestReset", "retryErrors": true },
            "accountRecovery": { "status": "waiting", "trigger": "usageLimit",
                "nextAttemptAt": "2026-12-01T00:00:00Z" },
        }),
    );
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    // No folder to start in: no wake here ever starts an agent, also where zmx is installed.
    db.execute(
        "UPDATE sessions SET lifecycleState = 'sleeping', cwd = '/nonexistent/ghostex-test' WHERE sessionId = ?1",
        [&chat.session],
    )
    .unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
    crate::accounts::asleep::note_sleep(&repo, &chat.stored(), automatic);
    let _ = crate::accounts::recovery::plan_session(
        &chat.state,
        &db,
        &repo,
        &Default::default(),
        &Default::default(),
        &crate::session_chat_options::SessionChatOptionDetector::new(&chat.state),
        &chat.stored(),
    )
    .unwrap();
    chat.runtime("/accountRecovery/attempt")
}

/// The chat was put to sleep after a few idle minutes and then never went on after its reset.
#[tokio::test]
async fn a_chat_ghostex_put_to_sleep_goes_on_once_its_limit_is_over() {
    assert_eq!(wakes_after_sleep(true), 1);
    // The user's own sleep stays one.
    assert!(wakes_after_sleep(false).is_null());
}

/// Whether the queue takes a waiting message up, and by that wakes its sleeping chat, after a sleep
/// asked for with `params`.
async fn message_wakes_after_sleep(params: Value) -> bool {
    let chat = Chat::new("claude", json!({}));
    crate::session_chat_queue_hold::note_sleep(
        params.as_object().unwrap(),
        &chat.project,
        &chat.session,
    );
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    // No folder to start in: no wake here ever starts an agent, also where zmx is installed.
    db.execute(
        "UPDATE sessions SET lifecycleState = 'sleeping', cwd = '/nonexistent/ghostex-test' WHERE sessionId = ?1",
        [&chat.session],
    )
    .unwrap();
    crate::session_chat_queue::enqueue_session_chat_prompt(
        &db,
        &chat.project,
        &chat.session,
        "Water the tulips",
        false,
    )
    .unwrap();
    let _queue = chat.runs_queue();
    let mut woken = false;
    for _ in 0..30 {
        let waiting = chat.waiting();
        assert_eq!(waiting.len(), 1);
        assert!(!waiting[0].paused);
        woken = waiting[0].startup_send;
        if woken {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    crate::session_chat_queue_hold::end(&chat.project, &chat.session);
    woken
}

/// A downgrade puts Native chats to sleep, and their waiting messages must not start them again
/// under the version that is about to go.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_waits_in_a_chat_that_sleeps_for_a_downgrade() {
    let _alone = super::sleep_until_compaction::PASSES.lock().await;
    assert!(!message_wakes_after_sleep(json!({ "holdQueueSeconds": 300 })).await);
    assert!(message_wakes_after_sleep(json!({})).await);
}

#[test]
fn the_hold_of_a_downgrade_ends_by_itself_and_with_the_next_sleep_or_wake() {
    use crate::session_chat_queue_hold::{end, held, note_sleep};
    let _alone = super::sleep_until_compaction::PASSES.blocking_lock();
    let sleep = |params: Value| note_sleep(params.as_object().unwrap(), "P-hold", "G-hold");
    sleep(json!({ "holdQueueSeconds": 1 }));
    assert!(held("P-hold", "G-hold"));
    assert!(!held("P-hold", "G-other"));
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert!(!held("P-hold", "G-hold"));
    sleep(json!({ "holdQueueSeconds": 300 }));
    assert!(held("P-hold", "G-hold"));
    sleep(json!({}));
    assert!(!held("P-hold", "G-hold"));
    sleep(json!({ "holdQueueSeconds": 300 }));
    end("P-hold", "G-hold");
    assert!(!held("P-hold", "G-hold"));
}
