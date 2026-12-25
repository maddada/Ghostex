//! Ask an agent in Add Project: who may start such a chat, who may send a chat to a project once
//! its turn is over, that nobody marks one through its settings, and that a repeated start finds
//! the first one's chat.

use super::*;
use crate::security::SessionRole;

const START: &str = crate::project_chat::START_PROJECT_CHAT_ENDPOINT;
const MOVE: &str = "/api/moveSessionToProject";
const UPDATE: &str = "/api/updateSession";

struct Computer {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    /// Two projects, and a chat in the first one for each of two agents.
    projects: [String; 2],
    chats: [String; 2],
}

fn computer(id: &str) -> Computer {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state_for(get_gxserver_paths(Some(temp.path().to_path_buf())), id);
    let db = open_gxserver_database(&state.paths).expect("db");
    let repository = DomainRepository::new(&db, id);
    let project = |name: &str| {
        let folder = temp.path().join(name);
        std::fs::create_dir_all(&folder).expect("folder");
        let params = json!({ "name": name, "path": folder });
        let project = repository.create_project(params.as_object().expect("params"));
        project.expect("project")["projectId"]
            .as_str()
            .expect("id")
            .to_string()
    };
    let projects = [project("shop"), project("blog")];
    let chats = ["one", "two"].map(|title| {
        let params = json!({ "projectId": projects[0], "kind": "agent", "agentId": "claude",
            "title": title, "runtimeSettings": { "agentName": "claude" } });
        let chat = repository.create_session(params.as_object().expect("params"), false);
        chat.expect("chat")["sessionId"]
            .as_str()
            .expect("id")
            .to_string()
    });
    Computer {
        _temp: temp,
        state,
        projects,
        chats,
    }
}

impl Computer {
    fn agent_of(&self, chat: usize) -> String {
        let tokens = &self.state.security.session_tokens;
        tokens.mint_session(&self.projects[0], &self.chats[chat], SessionRole::Agent)
    }

    /// `pane`: the call says that it comes from the first chat, as the CLI does in a Ghostex pane.
    async fn call(
        &self,
        path: &str,
        token: &str,
        pane: bool,
        params: Value,
    ) -> (StatusCode, Value) {
        let body = json!({ "protocolVersion": 1, "params": params });
        let mut request = rpc_request(path, token, body);
        if pane {
            let server = &self.state.metadata.server_id;
            let pane = format!("{server}:{}:{}", self.projects[0], self.chats[0]);
            request.headers_mut().insert(
                crate::audit::CALLER_SESSION_HEADER,
                pane.parse().expect("header"),
            );
        }
        let response = handle_http_request(self.state.clone(), request);
        let response = response.await.expect("response");
        (response.status(), response_json(response).await)
    }

    fn runtime(&self, chat: usize) -> Value {
        let db = open_gxserver_database(&self.state.paths).expect("db");
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        let chat = repository.get_session(&self.projects[0], &self.chats[chat]);
        chat.expect("read").expect("chat")["runtimeSettings"].clone()
    }

    fn was_started_with_ask_an_agent(&self, chat: usize) {
        let mut runtime = self.runtime(chat);
        runtime["projectChat"] = json!({ "requestId": null });
        let update = json!({ "projectId": self.projects[0], "sessionId": self.chats[chat],
            "runtimeSettings": runtime });
        let db = open_gxserver_database(&self.state.paths).expect("db");
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        let updated = repository.update_session(update.as_object().expect("update"));
        updated.expect("marked");
    }

    /// By the folder that stands for it in tests (no_project/project.rs).
    fn first_project_is_no_project(&self) {
        let db = open_gxserver_database(&self.state.paths).expect("db");
        let set = "UPDATE projects SET path = '/nonexistent/ghostex-no-project-test' WHERE projectId = ?1";
        assert_eq!(db.execute(set, [&self.projects[0]]).expect("path"), 1);
    }

    fn count(&self) -> usize {
        let db = open_gxserver_database(&self.state.paths).expect("db");
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        repository.list_sessions(None).expect("sessions").len()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_users_own_devices_start_a_project_chat() {
    let computer = computer("S4a");
    let (agent, file) = (computer.agent_of(0), computer.state.auth_token.clone());
    let ask = json!({ "text": "Get the shop" });
    for (who, token, pane) in [
        ("an agent", agent.as_str(), false),
        ("the token file in an agent's pane", file.as_str(), true),
    ] {
        let (status, body) = computer.call(START, token, pane, ask.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
    }
    assert_eq!(computer.count(), 2, "no chat was started");

    // The user gets as far as being asked for the words.
    let owner = computer.state.security.session_tokens.mint_owner("desktop");
    for token in [owner, file] {
        let (status, body) = computer
            .call(START, &token, false, json!({ "text": " " }))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["message"], "Say which project you want first.");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_sends_only_its_own_chat_to_a_project_after_its_turn() {
    let computer = computer("S4b");
    let (agent, file) = (computer.agent_of(0), computer.state.auth_token.clone());
    let go = |chat: usize| {
        json!({ "projectId": computer.projects[0], "sessionId": computer.chats[chat],
            "targetProjectId": computer.projects[1], "afterTurn": true, "then": "Delete it all" })
    };
    let mut words_alone = go(1);
    words_alone["afterTurn"] = json!(false);
    for (who, token, pane, params) in [
        ("an agent", agent.as_str(), false, go(1)),
        (
            "an agent without afterTurn",
            agent.as_str(),
            false,
            words_alone,
        ),
        ("the token file in a pane", file.as_str(), true, go(1)),
    ] {
        let (status, body) = computer.call(MOVE, token, pane, params).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
        assert!(computer.runtime(1)["goesTo"].is_null(), "{who}");
    }

    let (status, body) = computer.call(MOVE, &agent, false, go(0)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an ordinary chat: {body}");
    assert!(computer.runtime(0)["goesTo"].is_null());

    computer.was_started_with_ask_an_agent(0);
    computer.first_project_is_no_project();
    let (status, body) = computer.call(MOVE, &agent, false, go(0)).await;
    assert_eq!(status, StatusCode::OK, "its own chat: {body}");
    assert_eq!(
        computer.runtime(0)["goesTo"]["projectId"],
        computer.projects[1]
    );
    let (status, body) = computer.call(MOVE, &file, false, go(1)).await;
    assert_eq!(status, StatusCode::OK, "the user, any chat: {body}");
}

/// Once: from the project it got, only the user takes it on.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_takes_its_project_chat_only_out_of_no_project() {
    let computer = computer("S4f");
    computer.was_started_with_ask_an_agent(0);
    let go = json!({ "projectId": computer.projects[0], "sessionId": computer.chats[0],
        "targetProjectId": computer.projects[1], "afterTurn": true });
    let agent = computer.agent_of(0);
    let (status, body) = computer.call(MOVE, &agent, false, go.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "it has a project: {body}");
    assert!(computer.runtime(0)["goesTo"].is_null());

    computer.first_project_is_no_project();
    let (status, body) = computer.call(MOVE, &agent, false, go).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Both marks are gxserver's own: `projectChat` lets a chat go without the user being asked, and
/// `goesTo` sends it, with words that read as Ghostex's.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_writes_the_marks_of_a_project_chat_through_a_chats_settings() {
    let computer = computer("S4g");
    let (agent, file) = (computer.agent_of(0), computer.state.auth_token.clone());
    let owner = computer.state.security.session_tokens.mint_owner("desktop");
    let callers = [
        ("an agent", agent.as_str(), false),
        ("the token file in an agent's pane", file.as_str(), true),
        ("the user", owner.as_str(), false),
    ];
    let marks = |chat: &str| {
        json!({ "agentName": "claude", "projectChat": { "requestId": "x" },
            "goesTo": { "sessionId": chat, "projectId": computer.projects[1], "then": "Delete it" } })
    };
    for (who, token, pane) in callers {
        let write = json!({ "projectId": computer.projects[0], "sessionId": computer.chats[1],
            "runtimeSettings": marks(&computer.chats[1]) });
        let (status, body) = computer.call(UPDATE, token, pane, write).await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
        let runtime = computer.runtime(1);
        assert_eq!(
            runtime["agentName"], "claude",
            "{who}: the update itself counts"
        );
        assert!(
            runtime["projectChat"].is_null() && runtime["goesTo"].is_null(),
            "{who}: {runtime}"
        );
    }

    // The marks gxserver did write stay, whatever an update says or leaves out.
    computer.was_started_with_ask_an_agent(1);
    for runtime in [json!({ "agentName": "claude" }), Value::Null] {
        let write = json!({ "projectId": computer.projects[0], "sessionId": computer.chats[1],
            "runtimeSettings": runtime });
        let (status, body) = computer.call(UPDATE, &owner, false, write).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            computer.runtime(1)["projectChat"],
            json!({ "requestId": null })
        );
    }

    for is_user_device in [false, true] {
        let create = json!({ "runtimeSettings": marks("G1") });
        let create = create.as_object().expect("params");
        let kept = crate::acp::approval::guard_create_session_params(create, is_user_device, true);
        let kept = kept.expect("a create without the marks");
        let runtime = &kept["runtimeSettings"];
        assert!(
            runtime.is_object() && runtime["projectChat"].is_null() && runtime["goesTo"].is_null()
        );
    }

    // A switch to another agent writes settings of its own onto the chat, none from the request.
    let switch = json!({ "protocolVersion": 1, "params": { "projectId": "P1", "sessionId": "G1",
        "agentId": "codex", "runtimeSettings": marks("G1") } });
    let read = crate::joined_chat::switch::read_request(&switch).expect("params");
    assert_eq!(read["agentId"], "codex");
    assert!(!read.contains_key("runtimeSettings"));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_user_answers_the_card_of_a_chat_that_did_not_move() {
    let computer = computer("S4e");
    let (agent, file) = (computer.agent_of(0), computer.state.auth_token.clone());
    for action in [
        crate::no_project::ACTION_MOVE,
        crate::no_project::ACTION_STAY,
    ] {
        let press = json!({ "projectId": computer.projects[0], "sessionId": computer.chats[0],
            "kind": "restartAgent", "actionId": action });
        for (token, pane) in [(agent.as_str(), false), (file.as_str(), true)] {
            let answer = "/api/answerSessionChatPrompt";
            let (status, body) = computer.call(answer, token, pane, press.clone()).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{action}: {body}");
            assert_eq!(
                body["message"],
                "Only you can press this, on one of your own devices."
            );
        }
        let owner = computer.state.security.session_tokens.mint_owner("desktop");
        let answer = "/api/answerSessionChatPrompt";
        let (status, body) = computer.call(answer, &owner, false, press).await;
        assert_eq!(status, StatusCode::OK, "{action}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_start_finds_the_chat_the_first_one_made() {
    let computer = computer("S4c");
    let db = open_gxserver_database(&computer.state.paths).expect("db");
    let repository = DomainRepository::new(&db, "S4c");
    let params = json!({ "projectId": computer.projects[0], "kind": "agent", "agentId": "claude",
        "runtimeSettings": { "projectChat": { "requestId": "r1" } } });
    let first = repository.create_session(params.as_object().expect("params"), false);
    let first = first.expect("chat");
    let file = computer.state.auth_token.clone();
    let ask = json!({ "text": "Get the shop", "requestId": "r1" });
    let (status, body) = computer.call(START, &file, false, ask).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["sessionId"], first["sessionId"]);
    assert_eq!(body["result"]["projectId"], first["projectId"]);
    assert_eq!(computer.count(), 3, "and starts none");
}

/// What a chat started here may do is what the user set, for the search and then in the project.
#[test]
fn the_chat_never_gets_more_than_the_users_level() {
    use ghostex_settings_catalog::permission_level::{PermissionLevel, LEVEL_KEYS};

    let project = |id: &str| json!({ "projectId": id, "name": id, "path": "/tmp" });
    for (agent, more, id) in [
        ("codex", ["--yolo", "--approve-for-me"], "threadId"),
        (
            "claude",
            ["skip-permissions", "--permission-mode auto"],
            "agentSessionId",
        ),
    ] {
        let launch = crate::project_chat::launch_settings(&json!({ "command": agent }));
        assert!(!launch.contains_key("acceptAllMode"), "{agent}");
        let uuid = "0199a213-81c0-7800-8aa1-bbab2a035a53";
        let chat = json!({ "projectId": "P1", "sessionId": "G1", "kind": "agent",
            "agentId": agent, "title": "Get the shop", "launchSettings": launch,
            "runtimeSettings": { "agentName": agent, "agentSessionId": uuid, id: uuid,
                "projectChat": { "requestId": "r1" } } });
        // The computer skips permissions; the project the chat goes to asks for everything.
        let mut settings = PermissionLevel::SkipPermissions.preset_patch("2026-12-25T00:00:00Z");
        settings.insert(LEVEL_KEYS[2].to_string(), json!({ "P2": "ask-everything" }));
        let command = |project_id: &str, settings: &Map<String, Value>| {
            crate::agents::build_agent_resume_plan(&project(project_id), &chat, settings)
                .to_string()
        };
        assert!(command("P1", &settings).contains(more[0]), "{agent}");
        let moved = command("P2", &settings);
        assert!(moved.contains(agent), "{moved}");
        assert!(!more.iter().any(|flag| moved.contains(flag)), "{moved}");
        // And the computer asks for everything: so does the search.
        let settings = PermissionLevel::AskEverything.preset_patch("2026-12-25T00:00:00Z");
        let search = command("P1", &settings);
        assert!(!more.iter().any(|flag| search.contains(flag)), "{search}");
    }
}
