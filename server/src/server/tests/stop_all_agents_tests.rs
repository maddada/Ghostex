use super::limit_carry_on::Chat;
use super::*;
use crate::security::{Principal, SessionRole};

async fn request(chat: &Chat, caller: Principal, params: Value) -> RoutedResponse {
    crate::server::stop_all_agents::handle(
        &chat.state,
        &caller,
        "/api/stopAllAgents".into(),
        "test".into(),
        &json!({"params":params}),
    )
    .await
}

#[tokio::test]
async fn stop_all_agents_rejects_session_credentials_even_with_force_and_confirmation() {
    let chat = Chat::new("claude", json!({}));
    for role in [
        SessionRole::Agent,
        SessionRole::Thread,
        SessionRole::Coordinator,
    ] {
        let caller = Principal::Session {
            project_id: chat.project.clone(),
            session_id: chat.session.clone(),
            role,
        };
        let response = request(
            &chat,
            caller,
            json!({"terminalConfirmation":"quit all agents","force":true}),
        )
        .await;
        assert_eq!(response.response.status(), StatusCode::FORBIDDEN);
    }
    let response = request(&chat, Principal::LocalAgent, json!({})).await;
    assert_eq!(response.response.status(), StatusCode::FORBIDDEN);
    assert_eq!(chat.stored()["lifecycleState"], "running");
    assert!(!crate::server::stop_all_agents::held(&chat.stored()));
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_all_agents_keeps_waiting_messages_asleep_until_the_user_resumes() {
    let _alone = super::sleep_until_compaction::PASSES.lock().await;
    let chat = Chat::new("claude", json!({}));
    {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        db.execute("UPDATE sessions SET lifecycleState = 'sleeping', cwd = '/nonexistent/ghostex-test' WHERE sessionId = ?1",[&chat.session]).unwrap();
        crate::session_chat_queue::enqueue_session_chat_prompt(
            &db,
            &chat.project,
            &chat.session,
            "Water the tulips",
            false,
        )
        .unwrap();
    }
    let caller = Principal::Owner {
        device_id: "test".into(),
    };
    let response = request(&chat, caller.clone(), json!({})).await;
    assert_eq!(response.response.status(), StatusCode::OK);
    assert!(crate::server::stop_all_agents::held(&chat.stored()));
    let _queue = chat.runs_queue();
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let waiting = chat.waiting();
    assert_eq!(waiting.len(), 1);
    assert!(!waiting[0].startup_send);
    assert!(!waiting[0].paused);
    assert_eq!(chat.stored()["lifecycleState"], "sleeping");
    drop(_queue);
    crate::server::stop_all_agents::resume(
        &chat.state,
        &caller,
        "/api/wakeSession",
        &json!({"params":{"projectId":chat.project,"sessionId":chat.session}}),
    )
    .await
    .unwrap();
    assert!(!crate::server::stop_all_agents::held(&chat.stored()));
}

#[tokio::test]
async fn stop_all_agents_allows_start_but_not_edit_on_a_first_message() {
    let chat = Chat::new("claude", json!({"quitAllAgents":true}));
    let owner = Principal::Owner {
        device_id: "test".into(),
    };
    let body = json!({"params":{"projectId":chat.project,"sessionId":chat.session}});
    for (action, held) in [
        ("/api/editSessionChatFirstMessage", true),
        ("/api/startSessionChatFirstMessage", false),
    ] {
        crate::server::stop_all_agents::resume(&chat.state, &owner, action, &body)
            .await
            .unwrap();
        assert_eq!(crate::server::stop_all_agents::held(&chat.stored()), held);
    }
}

#[tokio::test]
async fn stop_all_agents_refuses_the_shared_token_from_a_named_pane() {
    let chat = Chat::new("claude", json!({}));
    let named = crate::audit::Caller::SharedToken {
        claimed_session: Some(chat.session.clone()),
    };
    let response = crate::audit::with_caller(
        named,
        request(
            &chat,
            Principal::LocalAgent,
            json!({"confirmedInMenu":true,"terminalConfirmation":"quit all agents","force":true}),
        ),
    )
    .await;
    assert_eq!(response.response.status(), StatusCode::FORBIDDEN);
    assert!(!crate::server::stop_all_agents::held(&chat.stored()));
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_all_agents_keeps_a_sleeping_coordinator_asleep_through_restore_and_later_sends() {
    use crate::server::stop_all_agents::{held, resume};
    let _alone = super::sleep_until_compaction::PASSES.lock().await;
    let chat = Chat::new("claude", json!({"coordinatorRole":"skill"}));
    open_gxserver_database(&chat.state.paths).unwrap().execute(
        "UPDATE sessions SET lifecycleState = 'sleeping', cwd = '/nonexistent/ghostex-test' WHERE sessionId = ?1",
        [&chat.session]).unwrap();
    let owner = Principal::Owner {
        device_id: "test".into(),
    };
    assert!(chat.waiting().is_empty());
    let stopped = request(&chat, owner.clone(), json!({})).await;
    assert_eq!(stopped.response.status(), StatusCode::OK);
    let mut body = json!({"params":{"projectId":chat.project,"sessionId":chat.session,"workspaceRestore":true}});
    resume(&chat.state, &owner, "/api/wakeSession", &body)
        .await
        .unwrap();
    assert!(held(&chat.stored()));
    let mut other = Principal::Peer {
        server_id: "other".into(),
        name: "other".into(),
        user_acted: Some(false),
    };
    body["params"]["workspaceRestore"] = json!(false);
    body["params"]["text"] = json!("A later message");
    resume(&chat.state, &other, "/api/sendSessionChatMessage", &body)
        .await
        .unwrap();
    let answer = crate::session_chat_send::handle_send_session_chat_message_http(
        &chat.state,
        "/api/sendSessionChatMessage".into(),
        "later".into(),
        &body,
    )
    .await;
    let receipt = response_json(answer.response).await;
    assert_eq!(
        receipt["result"]["queuedReason"], "quitAllAgents",
        "{receipt}"
    );
    let queue = chat.runs_queue();
    chat.until("waiting for the user to resume", |chat| {
        chat.waiting().first().is_some_and(|row| {
            row.wait_reason.as_deref() == Some("Sends when you resume this chat.")
                && row.wait_label.as_deref() == Some("Stopped")
        })
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(chat.waiting().len(), 1);
    assert!(held(&chat.stored()));
    assert_eq!(chat.stored()["lifecycleState"], "sleeping");
    drop(queue);
    if let Principal::Peer { user_acted, .. } = &mut other {
        *user_acted = Some(true);
    }
    resume(&chat.state, &other, "/api/wakeSession", &body)
        .await
        .unwrap();
    assert!(!held(&chat.stored()));
}

#[tokio::test]
async fn stop_all_agents_leaves_a_busy_survivor_attachable_and_only_forces_after_interrupt() {
    use crate::server::stop_all_agents::{can_sleep, check_start, held, release_running};
    let chat = Chat::new(
        "claude",
        json!({"quitAllAgents":true,"agentActivity":{"activity":"working"}}),
    );
    assert!(!can_sleep(true, true, false));
    assert!(!can_sleep(true, false, true));
    assert!(can_sleep(true, true, true));
    assert!(can_sleep(false, true, false));
    assert!(held(&chat.stored()));
    release_running(&chat.state, chat.project.clone(), chat.session.clone()).await;
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
    let row = chat.stored();
    assert!(!held(&row));
    assert!(check_start(&repo, &row).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_all_agents_checks_the_native_host_after_escape_settles_the_row_idle() {
    use crate::server::stop_all_agents::{can_sleep, working};
    let chat = Chat::new("claude", json!({}));
    let _host = super::limit_carry_on::Host::open_mid_turn(&chat);
    chat.until("Native host", |c| {
        crate::acp::channel::live(&c.project, &c.session, "state").is_some()
    })
    .await;
    let idle = chat.stored();
    assert!(!crate::agents::stored_activity_is_working(&idle));
    let busy = working(&idle).await;
    assert!(busy);
    assert!(!can_sleep(busy, true, false));
    assert!(can_sleep(busy, true, true));
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_all_agents_never_uses_restarting_abort_on_an_unresponsive_native_turn() {
    let chat = Chat::new("claude", json!({}));
    let host = super::limit_carry_on::Host::open_mid_turn(&chat);
    chat.until("Native host", |c| {
        crate::acp::channel::live(&c.project, &c.session, "interrupt_only").is_some()
    })
    .await;
    let owner = Principal::Owner {
        device_id: "test".into(),
    };
    let reply = request(&chat, owner, json!({})).await;
    let body = response_json(reply.response).await;
    assert_eq!(body["result"]["stopped"], 0, "{body}");
    assert_eq!(
        body["result"]["stillRunning"],
        json!([format!("{}:{}", chat.project, chat.session)])
    );
    assert_eq!(
        host.interrupts.lock().unwrap().as_slice(),
        ["interrupt_only"]
    );
    assert_eq!(chat.stored()["lifecycleState"], "running");
    assert!(!crate::server::stop_all_agents::held(&chat.stored()));
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_all_agents_forces_a_native_host_that_refuses_the_interrupt_only_on_request() {
    let chat = Chat::new("claude", json!({}));
    crate::zmx::provider::close_test_zmx::install(&chat.state.paths.home_dir);
    let host = super::limit_carry_on::Host::refusing_interrupt(&chat);
    chat.until("Native host", |c| {
        crate::acp::channel::live(&c.project, &c.session, "interrupt_only").is_some()
    })
    .await;
    for force in [false, true] {
        let reply = request(
            &chat,
            Principal::LocalAgent,
            json!({"terminalConfirmation":"quit all agents","force":force}),
        )
        .await;
        let body = response_json(reply.response).await;
        let result = &body["result"];
        if force {
            assert_eq!(result["stopped"], 1, "{body}");
            assert_eq!(result["stillRunning"], json!([]));
            assert_eq!(chat.stored()["lifecycleState"], "sleeping");
        } else {
            assert_eq!(result["stopped"], 0, "{body}");
            assert_eq!(
                result["stillRunning"],
                json!([format!("{}:{}", chat.project, chat.session)])
            );
            assert_eq!(chat.stored()["lifecycleState"], "running");
        }
        assert_eq!(crate::server::stop_all_agents::held(&chat.stored()), force);
    }
    assert_eq!(
        host.interrupts.lock().unwrap().as_slice(),
        ["interrupt_only", "interrupt_only"]
    );
}
