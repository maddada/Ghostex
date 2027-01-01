//! A folder that is a project only because an agent's worker started in it (agents/worker_folders.rs):
//! who makes one, what the lists are told, and when it becomes a project of the user's.

use super::*;
use crate::agents::worker_folders::starts_worker;
use crate::security::{Principal, SessionRole};

struct Computer {
    temp: tempfile::TempDir,
    state: Arc<AppState>,
    shop: String,
    chat: String,
}

async fn computer(id: &str) -> Computer {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().join("state")));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    let state = test_app_state_for(paths, id);
    let folder = temp.path().join("shop");
    std::fs::create_dir_all(&folder).expect("folder");
    let token = state.auth_token.clone();
    let shop = add_project_path_for_server_test(state.clone(), &token, &folder, None).await
        ["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();
    let db = open_gxserver_database(&state.paths).expect("db");
    let params = json!({ "projectId": shop, "kind": "agent", "agentId": "claude", "title": "Shop",
        "runtimeSettings": { "agentName": "claude" } });
    let chat = DomainRepository::new(&db, id)
        .create_session(params.as_object().expect("params"), false)
        .expect("chat")["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    Computer {
        temp,
        state,
        shop,
        chat,
    }
}

impl Computer {
    fn agent(&self, role: SessionRole) -> String {
        let tokens = &self.state.security.session_tokens;
        tokens.mint_session(&self.shop, &self.chat, role)
    }

    async fn call(&self, path: &str, token: &str, params: Value) -> Value {
        let body = json!({ "protocolVersion": 1, "params": params });
        let response = handle_http_request(self.state.clone(), rpc_request(path, token, body));
        let response = response.await.expect("response");
        let status = response.status();
        let body = response_json(response).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["result"].clone()
    }

    /// Starts a chat in `folder` as `agents create --path` does; its project's id.
    async fn start_in(&self, token: &str, folder: &str, extra: Value) -> String {
        let mut params = json!({ "projectPath": self.temp.path().join(folder), "agentId": "claude",
            "title": "Build the clock" });
        for (key, value) in extra.as_object().expect("extra") {
            params[key] = value.clone();
        }
        let made = self.call("/api/createAgentSession", token, params).await;
        made["session"]["projectId"]
            .as_str()
            .expect("projectId")
            .to_string()
    }

    /// Whether clients are told to leave the project out while it is empty.
    fn is_marked(&self, project_id: &str) -> bool {
        let db = open_gxserver_database(&self.state.paths).expect("db");
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        let project = repository.get_project(project_id).expect("read");
        crate::agents::worker_folders::is_worker_folder(&project.expect("project"))
    }

    fn starts_worker(&self, caller: &Principal, params: Value) -> bool {
        let db = open_gxserver_database(&self.state.paths).expect("db");
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        starts_worker(
            &db,
            &repository,
            caller,
            params.as_object().expect("params"),
        )
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workers_folder_is_marked_and_the_users_own_is_not() {
    let computer = computer("W1f").await;
    let agent = computer.agent(SessionRole::Agent);
    let user = computer.state.security.session_tokens.mint_owner("desktop");

    let clock = computer.start_in(&agent, "clock", json!({})).await;
    assert!(computer.is_marked(&clock));
    // Another worker there changes nothing.
    assert_eq!(computer.start_in(&agent, "clock", json!({})).await, clock);
    assert!(computer.is_marked(&clock));
    // One in a project of the user's leaves it theirs.
    assert_eq!(
        computer.start_in(&agent, "shop", json!({})).await,
        computer.shop
    );
    assert!(!computer.is_marked(&computer.shop));

    let alone = json!({ "subworker": false });
    let alone = computer.start_in(&agent, "asked-for", alone).await;
    assert!(!computer.is_marked(&alone), "a --standalone chat");
    let own = computer.start_in(&user, "own", json!({})).await;
    assert!(!computer.is_marked(&own), "the user's chat");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mark_goes_once_the_user_takes_the_folder() {
    let computer = computer("W2f").await;
    let agent = computer.agent(SessionRole::Agent);
    let user = computer.state.security.session_tokens.mint_owner("desktop");
    let folder = |name: &str| json!({ "path": computer.temp.path().join(name) });

    let added = computer.start_in(&agent, "added", json!({})).await;
    computer
        .call("/api/addProjectPath", &agent, folder("added"))
        .await;
    assert!(computer.is_marked(&added), "an agent adding it again");
    computer
        .call("/api/addProjectPath", &user, folder("added"))
        .await;
    assert!(!computer.is_marked(&added), "Add Project");

    let used = computer.start_in(&agent, "used", json!({})).await;
    let chat = json!({ "projectId": used, "agentId": "claude" });
    computer.call("/api/createAgentSession", &user, chat).await;
    assert!(!computer.is_marked(&used), "the user's chat in it");

    let pinned = computer.start_in(&agent, "pinned", json!({})).await;
    let pin = json!({ "projectId": pinned, "isPinned": true });
    computer.call("/api/updateProject", &user, pin).await;
    assert!(!computer.is_marked(&pinned), "a pinned one");

    let closed = computer.start_in(&agent, "closed", json!({})).await;
    let id = json!({ "projectId": closed });
    computer
        .call("/api/closeProjectToRecent", &user, id.clone())
        .await;
    computer.call("/api/restoreRecentProject", &user, id).await;
    assert!(!computer.is_marked(&closed), "one the user opened again");
}

/// A worker's `--worktree` in a folder of several repositories gets a project of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_folder_is_marked_like_its_parent() {
    use crate::agents::worker_folders::mark_like_parent;
    let computer = computer("W4f").await;
    let agent = computer.agent(SessionRole::Agent);
    let repos = computer.start_in(&agent, "repos", json!({})).await;
    for (parent, marked) in [(&repos, true), (&computer.shop, false)] {
        let folder = computer.temp.path().join(format!("tree-{marked}"));
        std::fs::create_dir_all(&folder).expect("folder");
        let token = computer.state.auth_token.clone();
        let tree =
            add_project_path_for_server_test(computer.state.clone(), &token, &folder, None).await;
        mark_like_parent(&computer.state, parent, &tree).expect("marked");
        let tree = tree["projectId"].as_str().expect("projectId");
        assert_eq!(computer.is_marked(tree), marked);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn who_starts_a_worker() {
    let computer = computer("W3f").await;
    let session = |role| Principal::Session {
        project_id: computer.shop.clone(),
        session_id: computer.chat.clone(),
        role,
    };
    let peer = Principal::Peer {
        server_id: "S9t".to_string(),
        name: "Studio".to_string(),
        user_acted: None,
    };
    let thread = json!({ "coordinatorThread": true });
    let subworker = json!({ "runtimeSettings": { "remoteSubworkerOf": "S9t:P1a:G1a" } });
    assert!(computer.starts_worker(&session(SessionRole::Agent), json!({})));
    assert!(computer.starts_worker(&peer, thread.clone()));
    assert!(computer.starts_worker(&peer, subworker));
    let empty = json!({ "remoteSubworkerOf": null, "runtimeSettings": { "remoteCoordinatorThreadOf": " " } });
    assert!(
        !computer.starts_worker(&peer, empty),
        "a mark that names nobody"
    );

    // Ghostex AI's chats stand in the project they work in, here and on another computer.
    assert!(!computer.starts_worker(&session(SessionRole::Head), thread));
    let its_own = json!({ "coordinatorThread": true, "subworker": false });
    assert!(!computer.starts_worker(&peer, its_own));
    assert!(
        !computer.starts_worker(&peer, json!({})),
        "the user, on that computer"
    );
    let coordinator = json!({ "coordinator": { "goal": "Ship" } });
    assert!(!computer.starts_worker(&session(SessionRole::Agent), coordinator));
    assert!(!computer.starts_worker(&Principal::LocalAgent, json!({})));
}
