//! A chat whose account keeps its chats apart stays with its agent and on its computer.
use super::limit_carry_on::Chat;
use super::*;
use crate::accounts::{apart, store};
use crate::joined_chat::{computer, switch};

/// A chat on the account "Work", which is one of two and keeps its chats apart, or not.
fn chat(kept: bool) -> Chat {
    let chat = Chat::new(
        "claude",
        json!({ "accountId": "claude-2", "accountProvider": "claude" }),
    );
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let mut registry = store::read(&db).unwrap();
    registry.accounts = ["Home", "Work"]
        .iter()
        .zip(1..)
        .map(|(name, n)| {
            serde_json::from_value(json!({
                "id": format!("claude-{n}"), "provider": "claude", "selector": n.to_string(),
                "identity": format!("id-{n}"), "name": name, "color": "neutral",
                "eligible": true, "sharedHistory": true,
            }))
            .unwrap()
        })
        .collect();
    store::write(&db, &registry).unwrap();
    apart::save(&db, "claude-2", kept).unwrap();
    chat
}

fn asked(chat: &Chat, more: Value) -> Map<String, Value> {
    let mut params = more.as_object().cloned().unwrap();
    params.insert("projectId".into(), json!(chat.project));
    params.insert("sessionId".into(), json!(chat.session));
    params
}

const STAYS: &str = "Work keeps its chats apart, so this chat stays with its agent and on this computer. Start a new chat to go on elsewhere.";

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_kept_apart_keeps_its_agent() {
    let chat = chat(true);
    let before = chat.stored();
    let params = asked(&chat, json!({ "agentId": "codex", "stopWorking": true }));
    let refused = switch::change_agent(&chat.state, params).await.unwrap_err();
    assert_eq!(refused.message, STAYS);
    let key = (chat.project.clone(), chat.session.clone());
    // A pick on a limit card, too.
    assert!(!switch::carry_on_with(&chat.state, &key, "codex", ("", ""), None).await);
    assert_eq!(chat.stored(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_kept_apart_keeps_its_command() {
    for kept in [true, false] {
        let chat = chat(kept);
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let project = json!({ "projectId": chat.project, "customAgents": [{
            "agentId": "custom-claude", "name": "Mine", "command": "claude", "icon": "claude",
        }] });
        DomainRepository::new(&db, chat.state.metadata.server_id.as_str())
            .update_project(project.as_object().unwrap())
            .unwrap();
        let before = chat.stored();
        let params = Value::Object(asked(&chat, json!({ "agentId": "custom-claude" })));
        let went =
            crate::server::internal_rpc(&chat.state, "/api/switchSessionAgent", params).await;
        match kept {
            true => {
                let refused = format!("{:?}", went.unwrap_err());
                assert!(refused.contains("Work keeps its chats apart"), "{refused}");
                assert_eq!(chat.stored(), before);
            }
            false => assert_eq!(chat.stored()["agentId"], "custom-claude", "{went:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_kept_apart_stays_on_its_computer() {
    for kept in [true, false] {
        let chat = chat(kept);
        let before = chat.stored();
        let names = json!({ "fromName": "Laptop", "toName": "Studio", "stopWorking": true });
        let body = json!({ "protocolVersion": 1, "params": asked(&chat, names) });
        let path = "/api/packChatMove".to_string();
        let routed = computer::handle(chat.state.clone(), path, "r".into(), &body).await;
        let bytes = axum::body::to_bytes(routed.response.into_body(), usize::MAX)
            .await
            .unwrap();
        let answer: Value = serde_json::from_slice(&bytes).unwrap();
        let said = answer.to_string();
        assert_eq!(said.contains(STAYS), kept, "{said:.300}");
        if kept {
            assert!(answer.pointer("/result/pack").is_none());
            assert_eq!(chat.stored(), before);
        }
    }
}

/// Every way to another agent or computer asks `leaving::refuse`. It goes by the conversation's
/// file too: "Work" was removed from Ghostex and the chat is saved with "Home".
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_only_a_removed_accounts_own_history_has_stays() {
    const CHAT: &str = "0b9c2f3e-3a63-4d53-9b0c-6f5f3f1f8a33";
    let chat = chat(true);
    apart::use_places_for_test(&chat.state.paths);
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let mut registry = store::read(&db).unwrap();
    registry.accounts.retain(|account| account.id != "claude-2");
    store::write(&db, &registry).unwrap();
    let write = |projects: std::path::PathBuf| {
        std::fs::create_dir_all(projects.join("p")).unwrap();
        std::fs::write(projects.join(format!("p/{CHAT}.jsonl")), "{}\n").unwrap();
    };
    let own = apart::files::store(&chat.state.paths.app_data_dir, "claude-2");
    write(own.join("projects"));
    let mut session = chat.stored();
    let runtime = &mut session["runtimeSettings"];
    runtime["accountId"] = json!("claude-1");
    runtime["agentSessionId"] = json!(CHAT);
    runtime["agentSessionPath"] = Value::Null;

    let refused = apart::leaving::refuse(&db, &session).unwrap_err();
    let stays = "This account keeps its chats apart, so this chat stays with its agent";
    assert!(refused.message.starts_with(stays), "{}", refused.message);
    // With the shared history having it as well, it isn't that account's alone.
    let shared = ghostex_paths::agent_homes::claude_default_home(&chat.state.paths.home_dir);
    write(shared.join("projects"));
    assert!(apart::leaving::refuse(&db, &session).is_ok());
    // Nobody used the switch: nothing is looked for.
    std::fs::remove_dir_all(&shared).unwrap();
    apart::save(&db, "claude-2", false).unwrap();
    assert!(apart::leaving::refuse(&db, &session).is_ok());
}
