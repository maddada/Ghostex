//! The record of a chat's earlier agents (`runtimeSettings.joinedChat`) is gxserver's: a settings
//! update keeps it as it is, and a create or an agent switch brings none along.

use super::*;
use crate::security::SessionRole;

const RECORD: &str = crate::joined_chat::record::JOINED_CHAT_KEY;

#[tokio::test(flavor = "multi_thread")]
async fn a_settings_update_keeps_the_record_of_earlier_agents() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state_for(get_gxserver_paths(Some(temp.path().to_path_buf())), "S5a");
    let db = open_gxserver_database(&state.paths).expect("db");
    let repository = DomainRepository::new(&db, "S5a");
    let project = json!({ "name": "shop", "path": temp.path() });
    let project = repository.create_project(project.as_object().expect("params"));
    let project = project.expect("project")["projectId"].clone();
    let own = json!({ "history": "/chats/one.jsonl", "turns": 3 });
    let chat = |runtime: Value| {
        let params = json!({ "projectId": project, "kind": "agent", "agentId": "claude",
            "runtimeSettings": runtime });
        let chat = repository.create_session(params.as_object().expect("params"), false);
        chat.expect("chat")["sessionId"]
            .as_str()
            .expect("id")
            .to_string()
    };
    let (with, without) = (chat(json!({ RECORD: own })), chat(json!({})));
    let id = project.as_str().expect("id");
    let tokens = &state.security.session_tokens;
    let callers = [
        tokens.mint_owner("desktop"),
        tokens.mint_session(id, &with, SessionRole::Agent),
        state.auth_token.clone(),
    ];
    for token in &callers {
        for sent in [
            json!({ RECORD: { "history": "/other" }, "note": 1 }),
            json!({ "note": 1 }),
        ] {
            for (chat, kept) in [(&with, &own), (&without, &Value::Null)] {
                let update = json!({ "protocolVersion": 1, "params": { "projectId": project,
                    "sessionId": chat, "runtimeSettings": sent } });
                let request = rpc_request("/api/updateSession", token, update);
                let response = handle_http_request(state.clone(), request).await;
                assert_eq!(response.expect("response").status(), StatusCode::OK);
                let row = repository
                    .get_session(id, chat)
                    .expect("read")
                    .expect("chat");
                assert_eq!(&row["runtimeSettings"][RECORD], kept);
                assert_eq!(row["runtimeSettings"]["note"], 1, "the rest is saved");
            }
        }
    }
}

#[test]
fn a_create_and_an_agent_switch_bring_no_record_along() {
    let sent =
        json!({ "agentId": "codex", "runtimeSettings": { RECORD: { "history": "/other" } } });
    for is_user_device in [false, true] {
        let create = sent.as_object().expect("params");
        let create =
            crate::acp::approval::guard_create_session_params(create, is_user_device, true);
        assert_eq!(create.expect("a create")["runtimeSettings"], json!({}));
    }
    let request = json!({ "protocolVersion": 1, "params": sent });
    let switch = crate::joined_chat::switch::read_request(&request).expect("a switch");
    assert_eq!(Value::Object(switch), json!({ "agentId": "codex" }));
}
