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

fn open_todo_runtime() -> Value {
    json!({
        "last": 1,
        "open": [{
            "tag": "Q1",
            "title": "Check the deploy",
            "detail": "",
            "askedAt": "2026-12-29T10:00:00.000Z",
        }],
        "settled": [],
    })
}

fn project_chat_row(chat: &Chat) -> Value {
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
    let project = repo.get_project(&chat.project).unwrap().unwrap();
    let session = repo
        .get_session(&chat.project, &chat.session)
        .unwrap()
        .unwrap();
    let mut row = crate::presentation::project_presentation_session(
        &project,
        &crate::presentation::default_group_id(&chat.project),
        &session,
        &crate::presentation::now_iso(),
    );
    crate::coordinators::insert_coordinator_session_projection(&mut row, &db, &repo, &session);
    row
}

/// GitHub #3244 point 5 (Q3568): an open to-do alone no longer blocks idle compaction or Native
/// idle release, its pink dot stays while sleeping (and never double-counts on a sleeping
/// coordinator), manual `compact-command` keeps refusing, and every real wait still holds.
#[tokio::test]
async fn open_todo_allows_idle_compaction_and_native_release_while_keeping_pink_dot() {
    let chat = Chat::new("claude", json!({ "sessionNeedsYou": open_todo_runtime() }));
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    db.execute(
        "UPDATE sessions SET lastActiveAt = '2026-12-01T00:00:00.000Z' WHERE sessionId = ?1",
        [&chat.session],
    )
    .unwrap();

    // 1. Running Native chat with only an open to-do: pink dot shows, both idle gates allow it.
    let running_row = project_chat_row(&chat);
    assert_eq!(running_row["pendingQuestionCount"], json!(1));
    assert_eq!(running_row["pendingNeedsYouCount"], json!(1));
    assert!(
        crate::session_native_release::row_allows_release(&running_row),
        "Native idle release allows an open to-do: {running_row}"
    );
    assert!(
        crate::server::session_idle_compaction_sweep::row_allows_compaction(&running_row),
        "Idle compaction allows an open to-do: {running_row}"
    );

    // 2. Manual compact-command keeps refusing while a to-do is open.
    let compact = route_http(
        chat.state.clone(),
        rpc_request(
            "/api/compactSessionConversation",
            &chat.state.auth_token,
            json!({ "params": { "projectId": chat.project, "sessionId": chat.session } }),
        ),
        "compact".to_string(),
    )
    .await;
    let compact_answer = response_json(compact.response).await;
    assert_eq!(
        compact_answer["ok"],
        json!(false),
        "manual compact-command must keep refusing on open to-do: {compact_answer}"
    );
    assert!(
        compact_answer["message"]
            .as_str()
            .is_some_and(|message| message.contains("waiting on the user")),
        "manual compact-command must name the open to-do wait: {compact_answer}"
    );

    // 3. Adding a real question (form/page), question card, approval, queued message or
    //    background work alongside the to-do still holds both idle gates.
    let mut with_page = running_row.clone();
    with_page["pendingQuestionCount"] = json!(2);
    assert!(!crate::session_native_release::row_allows_release(
        &with_page
    ));
    assert!(!crate::server::session_idle_compaction_sweep::row_allows_compaction(&with_page));

    let mut with_card = running_row.clone();
    with_card["awaitingAnswer"] = json!(true);
    assert!(!crate::session_native_release::row_allows_release(
        &with_card
    ));
    assert!(!crate::server::session_idle_compaction_sweep::row_allows_compaction(&with_card));

    let mut with_approval = running_row.clone();
    with_approval["awaitingApproval"] = json!(true);
    assert!(!crate::session_native_release::row_allows_release(
        &with_approval
    ));
    assert!(!crate::server::session_idle_compaction_sweep::row_allows_compaction(&with_approval));

    let mut with_queue = running_row.clone();
    with_queue["queuedPromptCount"] = json!(1);
    assert!(!crate::session_native_release::row_allows_release(
        &with_queue
    ));
    assert!(!crate::server::session_idle_compaction_sweep::row_allows_compaction(&with_queue));

    let mut with_bg = running_row.clone();
    with_bg["backgroundWorkDetectedAt"] = json!("2026-12-29T10:00:00.000Z");
    assert!(!crate::session_native_release::row_allows_release(&with_bg));
    assert!(!crate::server::session_idle_compaction_sweep::row_allows_compaction(&with_bg));

    // 4. `/api/sleepSession` with `nativeIdle` does NOT decline for an open to-do alone, whereas
    //    Terminal-based `automatic` Auto Sleep still declines `pendingQuestion`.
    let auto_sleep = route_http(
        chat.state.clone(),
        rpc_request(
            "/api/sleepSession",
            &chat.state.auth_token,
            json!({ "params": { "projectId": chat.project, "sessionId": chat.session,
                "sleepTrigger": "automatic" } }),
        ),
        "auto-sleep".to_string(),
    )
    .await;
    assert_eq!(
        response_json(auto_sleep.response).await["result"]["declined"],
        json!("pendingQuestion")
    );

    // An open question form beside the to-do still declines `nativeIdle`.
    chat.set("sessionChatOpenQuestions", json!({ "count": 1 }));
    let page_sleep = route_http(
        chat.state.clone(),
        rpc_request(
            "/api/sleepSession",
            &chat.state.auth_token,
            json!({ "params": { "projectId": chat.project, "sessionId": chat.session,
                "sleepTrigger": crate::session_keep_awake::NATIVE_IDLE_SLEEP_TRIGGER } }),
        ),
        "native-sleep-page".to_string(),
    )
    .await;
    assert_eq!(
        response_json(page_sleep.response).await["result"]["declined"],
        json!("pendingQuestion")
    );
    chat.set("sessionChatOpenQuestions", json!({ "count": 0 }));

    // With only the open to-do, `nativeIdle` is NOT declined (either sleeps or hits zmx lookup in
    // environments without zmx).
    let native_sleep = route_http(
        chat.state.clone(),
        rpc_request(
            "/api/sleepSession",
            &chat.state.auth_token,
            json!({ "params": { "projectId": chat.project, "sessionId": chat.session,
                "sleepTrigger": crate::session_keep_awake::NATIVE_IDLE_SLEEP_TRIGGER } }),
        ),
        "native-sleep".to_string(),
    )
    .await;
    let native_answer = response_json(native_sleep.response).await;
    assert!(
        native_answer["result"]["declined"].is_null(),
        "nativeIdle sleep must not decline for an open to-do alone: {native_answer}"
    );

    // 5. Once sleeping, the released Native chat keeps its pink dot (and stays 0 when stopped).
    db.execute(
        "UPDATE sessions SET lifecycleState = 'sleeping' WHERE sessionId = ?1",
        [&chat.session],
    )
    .unwrap();
    let sleeping_row = project_chat_row(&chat);
    assert_eq!(sleeping_row["lifecycleState"], json!("sleeping"));
    assert_eq!(sleeping_row["pendingQuestionCount"], json!(1));
    assert_eq!(sleeping_row["pendingNeedsYouCount"], json!(1));

    // A sleeping Native coordinator with an open to-do must not double-count it when
    // `add_coordinator_open_questions` adds open work-item asks.
    let key = (chat.project.clone(), chat.session.clone());
    crate::coordinators::insert_coordinator(&db, &key.0, &key.1, "goal", "").unwrap();
    let coord_sleeping_row = project_chat_row(&chat);
    assert_eq!(
        coord_sleeping_row["pendingQuestionCount"],
        json!(1),
        "sleeping Native coordinator must not double-count its open to-do: {coord_sleeping_row}"
    );
    assert_eq!(coord_sleeping_row["pendingNeedsYouCount"], json!(1));
    crate::coordinators::write_work_item(
        &db,
        &key,
        &crate::coordinators::WorkItem {
            number: 1,
            title: "Ship".into(),
            asks: vec![crate::coordinators::WorkAsk {
                tag: "Q2".into(),
                text: "Ship it?".into(),
                asked_at: "2026-12-29T10:00:00.000Z".into(),
                ..crate::coordinators::WorkAsk::default()
            }],
            ..crate::coordinators::WorkItem::default()
        },
    )
    .unwrap();
    let coord_with_ask_row = project_chat_row(&chat);
    assert_eq!(coord_with_ask_row["pendingQuestionCount"], json!(2));
    assert_eq!(coord_with_ask_row["pendingNeedsYouCount"], json!(1));

    // While running, a coordinator's open work-item ask alongside a to-do still holds both
    // `row_allows_release` and `/api/sleepSession` (`nativeIdle`).
    db.execute(
        "UPDATE sessions SET lifecycleState = 'running' WHERE sessionId = ?1",
        [&chat.session],
    )
    .unwrap();
    let coord_running_with_ask = project_chat_row(&chat);
    assert_eq!(coord_running_with_ask["pendingQuestionCount"], json!(2));
    assert_eq!(coord_running_with_ask["pendingNeedsYouCount"], json!(1));
    assert!(!crate::session_native_release::row_allows_release(
        &coord_running_with_ask
    ));
    let coord_ask_sleep = route_http(
        chat.state.clone(),
        rpc_request(
            "/api/sleepSession",
            &chat.state.auth_token,
            json!({ "params": { "projectId": chat.project, "sessionId": chat.session,
                "sleepTrigger": crate::session_keep_awake::NATIVE_IDLE_SLEEP_TRIGGER } }),
        ),
        "native-sleep-coord-ask".to_string(),
    )
    .await;
    assert_eq!(
        response_json(coord_ask_sleep.response).await["result"]["declined"],
        json!("pendingQuestion")
    );

    // Stopped chats drop the dot back to 0.
    db.execute(
        "UPDATE sessions SET lifecycleState = 'stopped' WHERE sessionId = ?1",
        [&chat.session],
    )
    .unwrap();
    let stopped_row = project_chat_row(&chat);
    assert_eq!(stopped_row["pendingQuestionCount"], json!(0));
    assert!(stopped_row.get("pendingNeedsYouCount").is_none());
}
