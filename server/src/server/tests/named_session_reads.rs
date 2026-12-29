//! Reads that name one session (`onlySessions`), what every `ghostex` command starts with.

use super::connected_computers_routes::temp_state;
use super::*;

fn fields(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("object")
}

fn session(state: &Arc<AppState>, project_id: &str, agent_id: &str, runtime: Value) -> String {
    let db = open_gxserver_database(&state.paths).expect("open db");
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .create_session(
            &fields(json!({
                "projectId": project_id,
                "kind": "agent",
                "agentId": agent_id,
                "title": "Chat",
                "lifecycleState": "running",
                "runtimeSettings": runtime,
            })),
            false,
        )
        .expect("create session");
    session["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string()
}

fn project(state: &Arc<AppState>, path: &Path) -> String {
    let db = open_gxserver_database(&state.paths).expect("open db");
    let project = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .create_project(&fields(json!({ "name": "Shared", "path": path })))
        .expect("create project");
    project["projectId"]
        .as_str()
        .expect("projectId")
        .to_string()
}

async fn read(state: &Arc<AppState>, path: &str, params: Value) -> Value {
    let request = rpc_request(path, &state.auth_token, json!({ "params": params }));
    let response = route_http(state.clone(), request, "named".to_string()).await;
    response_json(response.response).await["result"].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_named_list_holds_only_those_rows_and_repairs_the_others_too() {
    let (dir, state) = temp_state("S7n");
    let project_id = project(&state, dir.path());
    let first = session(&state, &project_id, "claude", json!({}));
    let second = session(&state, &project_id, "claude", json!({}));
    let closed = session(&state, &project_id, "claude", json!({}));
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "UPDATE sessions SET lifecycleState = 'stopped' WHERE sessionId = ?1",
            [&closed],
        )
        .expect("close");
    }
    let key = |id: &str| (project_id.clone(), id.to_string());
    let named = |id: &str| json!({ "projectId": project_id, "sessionId": id });
    let fresh = |id: &str| {
        session_repair_gate::all_session_keys_fresh(&state.paths.state_db_file, &[key(id)])
    };
    assert!(!fresh(&second));
    let list = read(
        &state,
        "/api/listSessions",
        json!({ "includeStopped": false, "slim": true, "onlySessions": [
            named(&first), named(&closed), named("Gnone"),
        ] }),
    )
    .await;
    assert!(fresh(&second), "the session not named was not repaired");
    let whole = read(
        &state,
        "/api/listSessions",
        json!({ "includeStopped": false, "slim": true }),
    )
    .await;
    let rows = list["sessions"].as_array().expect("rows");
    assert_eq!(rows.len(), 1, "{rows:?}");
    let whole = whole["sessions"].as_array().expect("rows");
    assert_eq!(whole.len(), 2);
    assert!(whole.contains(&rows[0]));
    assert_eq!(rows[0]["sessionId"], first.as_str());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_named_project_is_its_row_in_the_slim_list() {
    let (dir, state) = temp_state("S7p");
    let wanted = project(&state, dir.path());
    let other = tempfile::tempdir().expect("tempdir");
    project(&state, other.path());
    let whole = read(&state, "/api/listProjects", json!({ "slim": true })).await;
    let one = read(
        &state,
        "/api/listProjects",
        json!({ "slim": true, "onlyProjectId": wanted }),
    )
    .await;
    let one = one["projects"].as_array().expect("projects");
    assert_eq!(one.len(), 1);
    assert_eq!(one[0]["projectId"], wanted.as_str());
    assert!(whole["projects"]
        .as_array()
        .expect("projects")
        .contains(&one[0]));
}

/// Two chats of one agent in one folder, and only the one without a conversation is asked for: it
/// must not take the other's.
#[test]
fn a_session_asked_for_alone_leaves_the_other_chats_conversation() {
    for agent_id in ["dsh", "freebuff"] {
        let (dir, state) = temp_state("S7q");
        let folder = std::fs::canonicalize(dir.path()).expect("folder");
        let project_id = project(&state, &folder);
        let asked = session(&state, &project_id, agent_id, json!({}));
        let started = chrono::Utc::now() + chrono::Duration::milliseconds(500);
        let conversation = if agent_id == "dsh" {
            let id = "session-of-the-other".to_string();
            let cwd = folder.to_str().expect("path");
            let store = crate::session_chat_dsh::dsh_home()
                .join("sessions")
                .join(crate::session_chat_dsh::dsh_project_key(cwd))
                .join(&id);
            std::fs::create_dir_all(&store).expect("store");
            let header = json!({
                "type": "session", "version": 4, "id": id, "isSeeded": false,
                "createdAt": started.timestamp_millis(), "cwd": cwd,
            });
            std::fs::write(store.join("session.v4.jsonl"), format!("{header}\n")).expect("log");
            id
        } else {
            let id = started.format("%Y-%m-%dT%H-%M-%S%.3fZ").to_string();
            let chat = crate::session_chat_freebuff::freebuff_config_dir()
                .join("projects")
                .join(folder.file_name().expect("name"))
                .join("chats")
                .join(&id);
            std::fs::create_dir_all(&chat).expect("store");
            std::fs::write(chat.join("chat-messages.json"), "[]").expect("chat");
            id
        };
        let owner = session(
            &state,
            &project_id,
            agent_id,
            json!({ "agentSessionId": conversation }),
        );
        let db = open_gxserver_database(&state.paths).expect("open db");
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let discover = || {
            let row = repository
                .get_session(&project_id, &asked)
                .expect("read")
                .expect("row");
            discover_unbound_conversation(&repository, &row, Some(agent_id))
                .expect("discover")
                .map(|(id, _)| id)
        };
        assert_eq!(discover(), None, "{agent_id}");
        // With the owner closed the conversation is free, so the lookup above did find it.
        db.execute(
            "UPDATE sessions SET lifecycleState = 'stopped' WHERE sessionId = ?1",
            [&owner],
        )
        .expect("close");
        assert_eq!(discover(), Some(conversation), "{agent_id}");
    }
}
