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
        &json!({"params":{"projectId":chat.project,"sessionId":chat.session}}),
    )
    .await
    .unwrap();
    assert!(!crate::server::stop_all_agents::held(&chat.stored()));
}
