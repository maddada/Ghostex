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

/// Both marks are gxserver's own.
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

#[tokio::test(flavor = "multi_thread")]
async fn moving_a_v2_coordinator_from_no_project_keeps_v2_and_metadata() {
    use crate::coordinators::{
        add_standing_rule, attach_confirm_tag, coordinator_release, guide_read_state,
        hold_done_card, is_coordinator_v2, latest_release, mark_compaction_needs_summary,
        promote_session_to_coordinator, read_item_outcomes, read_metadata, read_standing_rules,
        remove_standing_rule, upsert_item_outcome, write_metadata, CoordinatorVersion,
        HeldDoneCard, RuleTrigger,
    };

    let computer = computer("S4v");
    computer.first_project_is_no_project();
    let from_key = (computer.projects[0].clone(), computer.chats[0].clone());
    let (confirmed_rule_id, pending_rule_id) = {
        let db = open_gxserver_database(&computer.state.paths).expect("db");
        db.execute(
            "UPDATE sessions SET lifecycleState = 'sleeping' WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![&from_key.0, &from_key.1],
        )
        .expect("sleep session");
        let promote = json!({
            "projectId": from_key.0,
            "sessionId": from_key.1,
            "goal": "No-project coordinator",
        });
        promote_session_to_coordinator(&db, "S4v", promote.as_object().expect("promote"))
            .expect("promote to v2");
        write_metadata(
            &db,
            &format!("coordinatorControl/v1/{}/{}", from_key.0, from_key.1),
            &json!({
                "config": { "workItems": false, "autoHeal": true },
                "firstRequest": "",
                "nonce": "initial",
            }),
        )
        .expect("write initial control");
        upsert_item_outcome(
            &db,
            &from_key,
            3,
            Some("2026-12-29T10:00:00Z"),
            Some("move"),
            Some("stays v2"),
        );
        let (confirmed, _) = add_standing_rule(
            &db,
            &from_key,
            RuleTrigger::Always,
            "Never drop v2 metadata on move",
            true,
        )
        .expect("confirmed rule");
        let (pending, _) = add_standing_rule(
            &db,
            &from_key,
            RuleTrigger::AfterMerge,
            "Post summary after merge",
            false,
        )
        .expect("pending rule");
        attach_confirm_tag(&db, &from_key, &pending.id, "Q88");
        hold_done_card(
            &db,
            &from_key,
            HeldDoneCard {
                item: 4,
                headline: "Held piece".to_string(),
                note: String::new(),
                thread: "worker".to_string(),
            },
        );
        mark_compaction_needs_summary(&db, &from_key);
        assert!(is_coordinator_v2(&db, &from_key));
        (confirmed.id, pending.id)
    };

    let owner = computer.state.security.session_tokens.mint_owner("desktop");
    let (status, body) = computer
        .call(
            MOVE,
            &owner,
            false,
            json!({
                "projectId": computer.projects[0],
                "sessionId": computer.chats[0],
                "targetProjectId": computer.projects[1],
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let moved_sid = body["result"]["session"]["sessionId"]
        .as_str()
        .expect("moved sessionId")
        .to_string();
    let to_key = (computer.projects[1].clone(), moved_sid.clone());
    {
        let db = open_gxserver_database(&computer.state.paths).expect("db");
        let repository = DomainRepository::new(&db, "S4v");
        assert!(
            is_coordinator_v2(&db, &to_key),
            "moved coordinator must stay v2"
        );
        assert_eq!(
            coordinator_release(&db, &to_key),
            latest_release(CoordinatorVersion::V2)
        );
        assert!(
            !is_coordinator_v2(&db, &from_key),
            "old key must not retain stale v2 rollout state"
        );
        assert_eq!(
            guide_read_state(&db, &repository, &to_key).expect("guide state")["state"],
            json!("unread")
        );
        assert_eq!(
            crate::coordinators::control::config(&db, &to_key)
                .expect("config on target")
                .work_items,
            Some(false)
        );
        assert_eq!(
            read_item_outcomes(&db, &to_key)
                .get(&3)
                .map(|m| m.done_when.as_str()),
            Some("stays v2")
        );
        let rules = read_standing_rules(&db, &to_key);
        assert_eq!(rules.len(), 2);
        assert_eq!(
            rules
                .iter()
                .find(|r| r.id == pending_rule_id)
                .map(|r| r.confirm_tag.as_str()),
            Some("Q88"),
            "move must keep confirm_tag for the open confirmation card"
        );
        assert_eq!(
            read_metadata(&db, &format!("heldDoneCards:{}:{}", to_key.0, to_key.1))
                .expect("held cards")["cards"][0]["item"],
            json!(4)
        );
        assert_eq!(
            read_metadata(&db, &format!("coordinatorDrift:{}:{}", to_key.0, to_key.1))
                .expect("drift")["pendingPostCompactSummary"],
            json!(true)
        );

        // Before Undo: change control, delete both rules, add a new outcome, and plant a stale
        // older release at the old key (as 15.0.0 left behind).
        write_metadata(
            &db,
            &format!("coordinatorControl/v1/{}/{}", to_key.0, to_key.1),
            &json!({
                "config": { "workItems": true, "autoHeal": false },
                "firstRequest": "",
                "nonce": "changed-in-project",
            }),
        )
        .expect("update control in project");
        remove_standing_rule(&db, &to_key, &confirmed_rule_id, true).expect("delete confirmed");
        remove_standing_rule(&db, &to_key, &pending_rule_id, true).expect("delete pending");
        upsert_item_outcome(
            &db,
            &to_key,
            8,
            Some("2026-12-29T11:00:00Z"),
            Some("undo"),
            Some("outcome added in project"),
        );
        let mut stale_rollout = read_metadata(&db, "coordinatorV2Rollout").expect("rollout");
        stale_rollout["releases"][format!("{}:{}", from_key.0, from_key.1)] = json!("2.1");
        write_metadata(&db, "coordinatorV2Rollout", &stale_rollout).expect("plant stale release");
    }

    // Undo back to No project must keep v2 and carry the edited project state back cleanly.
    let (status, undo_body) = computer
        .call(
            MOVE,
            &owner,
            false,
            json!({
                "projectId": computer.projects[1],
                "sessionId": moved_sid,
                "targetProjectId": computer.projects[0],
                "undo": true,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{undo_body}");
    let back_sid = undo_body["result"]["session"]["sessionId"]
        .as_str()
        .expect("back sessionId")
        .to_string();
    let back_key = (computer.projects[0].clone(), back_sid);
    let db = open_gxserver_database(&computer.state.paths).expect("db");
    assert!(
        is_coordinator_v2(&db, &back_key),
        "undone move back to No project must stay v2"
    );
    assert_eq!(
        coordinator_release(&db, &back_key),
        latest_release(CoordinatorVersion::V2),
        "source release must replace a stale release at the old key"
    );
    assert!(!is_coordinator_v2(&db, &to_key));
    let back_config = crate::coordinators::control::config(&db, &back_key).expect("back config");
    assert_eq!(back_config.work_items, Some(true));
    assert_eq!(back_config.auto_heal, Some(false));
    assert!(
        read_standing_rules(&db, &back_key).is_empty(),
        "rules deleted in the project must not come back on Undo"
    );
    assert_eq!(
        read_item_outcomes(&db, &back_key)
            .get(&8)
            .map(|m| m.done_when.as_str()),
        Some("outcome added in project"),
        "outcome added in the project must survive Undo"
    );
    assert_eq!(
        read_metadata(&db, &format!("heldDoneCards:{}:{}", back_key.0, back_key.1))
            .expect("held cards back")["cards"][0]["item"],
        json!(4)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_an_existing_v1_coordinator_from_no_project_keeps_it_v1() {
    use crate::coordinators::{coordinator_version, insert_coordinator, CoordinatorVersion};

    let computer = computer("S4w");
    computer.first_project_is_no_project();
    let from_key = (computer.projects[0].clone(), computer.chats[0].clone());
    {
        let db = open_gxserver_database(&computer.state.paths).expect("db");
        db.execute(
            "UPDATE sessions SET lifecycleState = 'sleeping' WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![&from_key.0, &from_key.1],
        )
        .expect("sleep session");
        insert_coordinator(&db, &from_key.0, &from_key.1, "Legacy goal", "").expect("insert v1");
        assert_eq!(coordinator_version(&db, &from_key), CoordinatorVersion::V1);
    }

    let owner = computer.state.security.session_tokens.mint_owner("desktop");
    let (status, body) = computer
        .call(
            MOVE,
            &owner,
            false,
            json!({
                "projectId": computer.projects[0],
                "sessionId": computer.chats[0],
                "targetProjectId": computer.projects[1],
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let moved_sid = body["result"]["session"]["sessionId"]
        .as_str()
        .expect("moved sessionId")
        .to_string();
    let to_key = (computer.projects[1].clone(), moved_sid);
    let db = open_gxserver_database(&computer.state.paths).expect("db");
    assert_eq!(
        coordinator_version(&db, &to_key),
        CoordinatorVersion::V1,
        "existing v1 coordinator must not be converted on move"
    );
}
