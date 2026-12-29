//! `ghostex terminal -- <command>` from an agent (agents/own_terminal.rs): a chat on Skip
//! permissions starts its own new terminal with a command, and nobody else does. One test for each
//! way around it. No terminal starts here: the project's folder is gone by the time an allowed
//! start reaches the provider, so an allowed call is one that is not `forbidden`.

use super::*;
use crate::security::SessionRole;

struct Rig {
    temp: tempfile::TempDir,
    state: Arc<AppState>,
    project: String,
}

async fn rig(server_id: &str) -> Rig {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().join("state")));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    let state = test_app_state_for(paths, server_id);
    let project = add_project(&state, &temp.path().join("shop")).await;
    let rig = Rig {
        temp,
        state,
        project,
    };
    rig.settings("skip-permissions", false);
    rig
}

async fn add_project(state: &Arc<AppState>, folder: &Path) -> String {
    std::fs::create_dir_all(folder).expect("project folder");
    let token = state.auth_token.clone();
    add_project_path_for_server_test(state.clone(), &token, folder, None).await["projectId"]
        .as_str()
        .expect("projectId")
        .to_string()
}

async fn call(
    state: &Arc<AppState>,
    path: &str,
    token: &str,
    params: Value,
) -> (StatusCode, Value) {
    let body = json!({ "protocolVersion": 1, "params": params });
    let response = handle_http_request(state.clone(), rpc_request(path, token, body))
        .await
        .expect("response");
    (response.status(), response_json(response).await)
}

impl Rig {
    fn settings(&self, level: &str, delete_check: bool) {
        let settings = json!({
            "agentPermissionLevel": level,
            "agentPermissionLevelConfirmedAt": "2026-12-30T00:00:00.000Z",
            "agentAcceptAllEnabled": level == "skip-permissions",
            "agentCheckDeletesWithSupervisor": delete_check,
        });
        std::fs::create_dir_all(&self.state.paths.app_config_dir).expect("config folder");
        let file = crate::shared_settings_file::shared_settings_path(&self.state.paths);
        std::fs::write(file, settings.to_string()).expect("write the settings");
    }

    fn row(&self, params: Value) -> String {
        let db = crate::storage::open_gxserver_database(&self.state.paths).expect("database");
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        repository
            .create_session(params.as_object().expect("params"), false)
            .expect("a session")["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string()
    }

    /// A chat in Native mode, saved at `level`.
    fn native(&self, level: &str, extra: Value) -> String {
        let mut runtime = json!({ "nonCliMode": true, "acpMode": true, "acpFamily": "claude", "acpApprovalLevel": level });
        for (key, value) in extra.as_object().expect("extra") {
            runtime[key] = value.clone();
        }
        self.row(json!({ "projectId": self.project, "kind": "agent", "agentId": "claude", "title": "Sale prices", "runtimeSettings": runtime }))
    }

    /// A Terminal chat started with `command`.
    fn terminal_chat(&self, command: &str) -> String {
        self.row(json!({ "projectId": self.project, "kind": "agent", "agentId": "claude", "title": "Sale prices",
            "launchSettings": { "agentLaunchPlan": { "command": command } } }))
    }

    fn token(&self, chat: &str) -> String {
        self.state
            .security
            .session_tokens
            .mint_session(&self.project, chat, SessionRole::Agent)
    }

    /// `ghostex terminal` creates its row first.
    async fn new_terminal(&self, token: &str, project: &str, runtime: Value) -> String {
        let (status, body) = call(
            &self.state,
            "/api/createSession",
            token,
            json!({ "projectId": project, "kind": "terminal", "title": "Dev server", "runtimeSettings": runtime }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["result"]["session"]["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string()
    }

    async fn starts(&self, path: &str, token: &str, project: &str, terminal: &str) -> bool {
        let folder = self.temp.path().join("shop");
        let away = self.temp.path().join("away");
        std::fs::rename(&folder, &away).expect("move the folder away");
        let (status, body) = call(
            &self.state,
            path,
            token,
            json!({ "projectId": project, "sessionId": terminal, "startupText": "bun run dev" }),
        )
        .await;
        std::fs::rename(&away, &folder).expect("move it back");
        if status == StatusCode::FORBIDDEN {
            assert!(
                body["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("Only your own devices"),
                "{body}"
            );
        }
        status != StatusCode::FORBIDDEN
    }

    /// The whole of `ghostex terminal -- bun run dev` in `chat`.
    async fn may(&self, chat: &str) -> bool {
        let token = self.token(chat);
        let terminal = self.new_terminal(&token, &self.project, json!({})).await;
        self.starts(
            "/api/startSessionProvider",
            &token,
            &self.project,
            &terminal,
        )
        .await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_chat_on_skip_permissions_starts_its_dev_server_in_a_terminal() {
    let rig = rig("S5a").await;
    assert!(rig.may(&rig.native("full-access", json!({}))).await);
    for level in ["ask", "auto-edits", "auto"] {
        assert!(!rig.may(&rig.native(level, json!({}))).await, "{level}");
    }
    let skips = rig.terminal_chat("claude --dangerously-skip-permissions");
    assert!(rig.may(&skips).await);
    assert!(!rig.may(&rig.terminal_chat("claude")).await);
    assert!(
        !rig.may(&rig.terminal_chat("claude --permission-mode auto"))
            .await
    );
    // Lowered since: at once.
    rig.settings("ask-risky", false);
    assert!(!rig.may(&skips).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_kept_in_stays_in_whatever_its_level() {
    let rig = rig("S5b").await;
    let api = json!({ "gbot": { "botId": "b", "openedBy": "api:key" } });
    assert!(!rig.may(&rig.native("full-access", api)).await);
    let read_only = json!({ "readOnlyThread": true });
    assert!(!rig.may(&rig.native("full-access", read_only)).await);
    // The user's check of delete commands never sees a terminal's command.
    rig.settings("skip-permissions", true);
    assert!(!rig.may(&rig.native("full-access", json!({}))).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_its_own_new_terminal_in_its_own_project() {
    let rig = rig("S5c").await;
    let chat = rig.native("full-access", json!({}));
    let token = rig.token(&chat);
    let start = "/api/startSessionProvider";
    let project = rig.project.as_str();

    // Another chat's terminal, also when the request that made it named this chat as the opener.
    let asks = rig.native("ask", json!({}));
    let claim = json!({ "openedByChat": { "projectId": project, "sessionId": chat } });
    let theirs = rig.new_terminal(&rig.token(&asks), project, claim).await;
    assert!(!rig.starts(start, &token, project, &theirs).await);
    assert!(!rig.starts(start, &rig.token(&asks), project, &theirs).await);
    // The user's own terminal, and a chat (its own included).
    let users = rig
        .new_terminal(&rig.state.auth_token, project, json!({}))
        .await;
    assert!(!rig.starts(start, &token, project, &users).await);
    assert!(!rig.starts(start, &token, project, &chat).await);
    assert!(!rig.starts(start, &token, project, &asks).await);
    // Nor does a wake or an attach carry a command.
    let own = rig.new_terminal(&token, project, json!({})).await;
    assert!(!rig.starts("/api/wakeSession", &token, project, &own).await);
    assert!(
        !rig.starts("/api/attachSessionMetadata", &token, project, &own)
            .await
    );
    // An update can't hand a terminal over.
    let (status, body) = call(
        &rig.state,
        "/api/updateSession",
        &token,
        json!({ "projectId": project, "sessionId": theirs, "runtimeSettings": { "openedByChat": { "projectId": project, "sessionId": chat } } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!rig.starts(start, &token, project, &theirs).await);
    // Another project.
    let other = add_project(&rig.state, &rig.temp.path().join("other")).await;
    let there = rig.new_terminal(&token, &other, json!({})).await;
    assert!(!rig.starts(start, &token, &other, &there).await);
    // The token file, which any program of the user's reads.
    let file = rig.state.auth_token.clone();
    let terminal = rig.new_terminal(&token, project, json!({})).await;
    assert!(
        rig.starts(start, &file, project, &terminal).await,
        "a user's caller, as before"
    );
    // One the user closed and the chat reopened.
    let (status, body) = call(
        &rig.state,
        "/api/createSession",
        &token,
        json!({ "projectId": project, "kind": "terminal", "title": "Dev server", "restoredFromSessionId": users }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let reopened = &body["result"]["session"];
    assert!(
        reopened["runtimeSettings"]["openedByChat"].is_null(),
        "{reopened}"
    );
    let reopened = reopened["sessionId"].as_str().expect("sessionId");
    assert!(!rig.starts(start, &token, project, reopened).await);
    // One that ran before.
    let ran = rig.new_terminal(&token, project, json!({})).await;
    let db = crate::storage::open_gxserver_database(&rig.state.paths).expect("database");
    db.execute(
        "UPDATE sessions SET lifecycleState = 'stopped' WHERE sessionId = ?1",
        [&ran],
    )
    .expect("stop it");
    assert!(!rig.starts(start, &token, project, &ran).await);
}

/// The user lowered a working chat: the level is saved, but its busy host still answers the old one.
#[tokio::test(flavor = "multi_thread")]
async fn a_lowered_level_is_never_left_to_the_host() {
    let rig = rig("S5f").await;
    let db = crate::storage::open_gxserver_database(&rig.state.paths).expect("database");
    let repository = DomainRepository::new(&db, rig.state.metadata.server_id.as_str());
    let settings = crate::agents::read_agent_settings(&db).expect("settings");
    for (level, asks_host) in [("ask", false), ("auto", false), ("full-access", true)] {
        let chat = rig.native(level, json!({}));
        let terminal = rig
            .new_terminal(&rig.token(&chat), &rig.project, json!({}))
            .await;
        assert_eq!(
            crate::agents::own_terminal::allowed_by_rows(
                &repository,
                &settings,
                (&rig.project, &chat),
                (&rig.project, &terminal),
            ),
            asks_host,
            "{level}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_of_the_project_counts_only_when_git_says_it_is_one() {
    if !git_available() {
        return;
    }
    let rig = rig("S5d").await;
    let main = rig.temp.path().join("shop");
    create_git_repository_for_server_test(&main);
    let worktree = rig.temp.path().join("shop-fix");
    run_git_for_server_test(
        &main,
        &[
            "worktree",
            "add",
            "-b",
            "fix",
            worktree.to_str().expect("path"),
        ],
    );
    let worktree_id = add_project(&rig.state, &worktree).await;
    let other = add_project(&rig.state, &rig.temp.path().join("other")).await;
    let token = rig.token(&rig.native("full-access", json!({})));
    let allowed = |project: String| {
        let (state, token) = (rig.state.clone(), token.clone());
        async move {
            let db = crate::storage::open_gxserver_database(&state.paths).expect("database");
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let (_, body) = call(
                &state,
                "/api/createSession",
                &token,
                json!({ "projectId": project, "kind": "terminal", "title": "Dev server" }),
            )
            .await;
            let terminal = body["result"]["session"]["sessionId"]
                .as_str()
                .expect("id")
                .to_string();
            let chat = body["result"]["session"]["runtimeSettings"]["openedByChat"].clone();
            crate::agents::own_terminal::allowed_by_rows(
                &repository,
                &crate::agents::read_agent_settings(&db).expect("settings"),
                (
                    chat["projectId"].as_str().expect("id"),
                    chat["sessionId"].as_str().expect("id"),
                ),
                (&project, &terminal),
            )
        }
    };
    assert!(allowed(worktree_id).await);
    call(
        &rig.state,
        "/api/updateProject",
        &token,
        json!({ "projectId": other, "worktree": { "parentProjectId": rig.project, "name": "x" } }),
    )
    .await;
    assert!(!allowed(other).await, "a record an agent wrote");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_allowed_start_is_in_the_security_log_with_its_chat_and_command() {
    let rig = rig("S5e").await;
    let chat = rig.native("full-access", json!({}));
    assert!(rig.may(&chat).await);
    let target = format!("{}:{chat}", rig.project);
    let logged = crate::audit::live_log()
        .read_recent(200)
        .into_iter()
        .find(|entry| {
            entry.action == "terminal.agentOpen" && entry.target.as_deref() == Some(target.as_str())
        })
        .expect("an entry");
    assert!(
        logged.summary.contains("runs bun in ") && logged.summary.ends_with("shop"),
        "{}",
        logged.summary
    );
    assert!(!logged.summary.contains("run dev"), "{}", logged.summary);
    assert_eq!(logged.actor.kind, "session");
}
