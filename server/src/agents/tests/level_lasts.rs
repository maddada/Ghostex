//! A level picked for one chat holds when it wakes in Terminal; every other chat follows.

use serde_json::{json, Map, Value};

use super::*;
use crate::acp::approval::{follow_again, terminal_pick_level, AcpApprovalLevel};
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::session_chat_mode_restart::{start_in_bypass, START_IN_BYPASS_KEY};
use crate::session_chat_model_selection as picks;
use crate::storage::open_gxserver_database;

const LEVEL: &str = "acpApprovalLevel";
const PICKED: &str = "acpApprovalLevelPicked";
const KEPT: &str = "acpApprovalLevelKept";

fn map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("object")
}

struct Agent {
    icon: &'static str,
    command: &'static str,
    mode: &'static str,
}

const CLAUDE: Agent = Agent {
    icon: "claude",
    command: "claude --verbose",
    mode: "inherit",
};

/// What a Terminal chat of `agent` runs when it wakes, and a copy of it with the copy's row.
/// `saved` is what its row says about its level; `skips` is this computer on Skip permissions,
/// else on Ask for everything.
fn wakes(agent: &Agent, saved: &Value, skips: bool) -> (String, String, Value) {
    let (_temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S7k");
    let project = repository
        .create_project(&map(json!({
            "customAgents": [{
                "agentId": "custom-work", "name": "Work", "icon": agent.icon,
                "command": agent.command, "acceptAllMode": agent.mode,
            }],
            "name": "Work",
            "path": std::env::temp_dir()
        })))
        .expect("project");
    let params = create_agent_session_params_for_project(
        &db,
        &project,
        &map(json!({
            "agentId": "custom-work", "projectId": project["projectId"],
            crate::acp::SESSION_NON_CLI_ACTIVE_KEY: false,
        })),
    )
    .expect("create params");
    let mut session = repository.create_session(&params, false).expect("session");
    let runtime = session["runtimeSettings"].as_object_mut().expect("runtime");
    runtime.extend(map(json!({
        "agentSessionId": "12345678-1234-1234-1234-123456789abc",
        crate::acp::SESSION_NON_CLI_ACTIVE_KEY: false,
    })));
    runtime.extend(map(saved.clone()));
    let settings = normalize_agent_settings(Some(&json!({ "agentAcceptAllEnabled": skips })));
    let wake = build_agent_resume_plan(&project, &session, &settings);
    let copy = build_agent_fork_plan(&project, &session, &settings);
    let row = create_agent_fork_session_params(&project, &session, &copy);
    // The ids differ from one test database to the next.
    let text = |value: &Value| {
        let mut text = value.as_str().unwrap_or_default().to_string();
        for id in [&project["projectId"], &session["sessionId"]] {
            text = text.replace(id.as_str().expect("id"), "ID");
        }
        text
    };
    (
        text(&wake["runtimeCommand"]),
        text(&copy["primaryCommand"]),
        row["runtimeSettings"].clone(),
    )
}

#[test]
fn a_picked_ask_holds_when_its_chat_wakes() {
    for (icon, command, asks) in [
        ("claude", "claude", "--permission-mode default"),
        ("codex", "codex", ""),
    ] {
        for mode in ["inherit", "enabled", "auto", "disabled"] {
            for skips in [true, false] {
                let agent = Agent {
                    icon,
                    command,
                    mode,
                };
                let (wake, copy, row) =
                    wakes(&agent, &json!({ LEVEL: "ask", PICKED: true }), skips);
                for run in [&wake, &copy] {
                    let told = format!("{icon}, {mode}, {skips}: {run}");
                    assert!(run.contains(command), "{told}");
                    assert!(!own_terminal::launch_skips_asking(icon, run), "{told}");
                    assert!(run.contains(asks), "{told}");
                    for looser in ["--permission-mode auto", "--approve-for-me"] {
                        assert!(!run.contains(looser), "{told}");
                    }
                }
                assert_eq!((&row[LEVEL], &row[KEPT]), (&json!("ask"), &json!(true)));
            }
        }
    }
}

#[test]
fn a_picked_ask_stands_behind_the_agents_own_command() {
    for command in [
        "claude --permission-mode auto --verbose",
        "claude --dangerously-skip-permissions --verbose",
        "my-claude --verbose",
    ] {
        let agent = Agent { command, ..CLAUDE };
        let (wake, copy, _) = wakes(&agent, &json!({ LEVEL: "ask", PICKED: true }), true);
        for run in [&wake, &copy] {
            assert!(!run.contains("--permission-mode auto"), "{run}");
            assert!(!run.contains("--dangerously-skip-permissions"), "{run}");
            let asks = run.rfind("--permission-mode default").expect(run);
            assert!(run.find("--verbose").is_some_and(|own| own < asks), "{run}");
        }
    }
}

const PICKS: [(&str, AcpApprovalLevel); 3] = [
    ("auto-edits", AcpApprovalLevel::AutoEdits),
    ("auto", AcpApprovalLevel::Auto),
    ("full-access", AcpApprovalLevel::FullAccess),
];

/// The switch a pick starts `icon`'s CLI with, `None` where the CLI has none for it.
fn switch_of(icon: &str, level: AcpApprovalLevel) -> Option<&'static str> {
    use AcpApprovalLevel::{Ask, Auto, AutoEdits, FullAccess};
    match (icon, level) {
        ("claude", AutoEdits) => Some("--permission-mode acceptEdits"),
        ("claude", Auto) => Some("--permission-mode auto"),
        ("codex", Auto) => Some("--approve-for-me"),
        ("codex", FullAccess) => Some("--yolo"),
        ("antigravity", AutoEdits) => Some("--mode accept-edits"),
        ("antigravity", Auto) => Some("--mode auto"),
        ("claude" | "antigravity", FullAccess) => Some("--dangerously-skip-permissions"),
        (_, Ask | AutoEdits | Auto | FullAccess) => None,
    }
}

#[test]
fn a_picked_level_holds_when_its_chat_wakes() {
    for (icon, command) in [
        ("claude", "claude"),
        ("claude", "claude --permission-mode auto --verbose"),
        ("claude", "claude --permission-mode acceptEdits --verbose"),
        ("claude", "claude --permission-mode plan --verbose"),
        ("claude", "claude --dangerously-skip-permissions --verbose"),
        ("codex", "codex"),
        ("codex", "codex --yolo"),
        ("codex", "codex --approve-for-me"),
        ("antigravity", "agy"),
        ("antigravity", "agy --mode auto"),
        ("command-code", "command-code"),
    ] {
        for mode in ["inherit", "enabled", "auto", "disabled"] {
            for skips in [true, false] {
                let agent = Agent {
                    icon,
                    command,
                    mode,
                };
                for (saved, picked) in PICKS {
                    let (wake, copy, row) =
                        wakes(&agent, &json!({ LEVEL: saved, PICKED: true }), skips);
                    for run in [&wake, &copy] {
                        let told = format!("{command}, {mode}, {skips}, {saved}: {run}");
                        assert_eq!(
                            own_terminal::launch_skips_asking(icon, run),
                            picked == AcpApprovalLevel::FullAccess,
                            "{told}"
                        );
                        let own = switch_of(icon, picked);
                        if let Some(own) = own {
                            assert!(run.contains(own), "{told}");
                        }
                        if picked == AcpApprovalLevel::FullAccess {
                            continue;
                        }
                        // The chat's own switch is the last word, and nothing looser is left.
                        for other in PICKS
                            .iter()
                            .filter(|(_, other)| *other != picked)
                            .filter_map(|(_, other)| switch_of(icon, *other))
                        {
                            assert!(!run.contains(other), "{told}");
                        }
                        if let (Some(own), Some(plan)) = (own, run.rfind("--permission-mode plan"))
                        {
                            assert!(run.rfind(own).is_some_and(|own| plan < own), "{told}");
                        }
                    }
                    assert_eq!((&row[LEVEL], &row[PICKED]), (&json!(saved), &json!(true)));
                }
            }
        }
    }
}

#[test]
fn a_picked_level_goes_along_to_another_account() {
    let switched = |saved: Value| {
        let (_temp, db) = open_test_database();
        let repository = DomainRepository::new(&db, "S7k");
        let account = |id: &str| {
            json!({
                "agentId": id, "name": id, "icon": "claude", "command": "claude",
                "acceptAllMode": "enabled",
            })
        };
        let project = repository
            .create_project(&map(json!({
                "customAgents": [account("custom-one"), account("custom-two")],
                "name": "Work", "path": std::env::temp_dir(),
            })))
            .expect("project");
        let mut runtime = map(json!({
            "agentSessionId": "12345678-1234-1234-1234-123456789abc",
            "firstUserMessage": "Hello",
            crate::acp::SESSION_NON_CLI_ACTIVE_KEY: false,
        }));
        runtime.extend(map(saved));
        let session = repository
            .create_session(
                &map(json!({
                    "projectId": project["projectId"], "kind": "agent", "agentId": "custom-one",
                    "title": "Work", "lifecycleState": "sleeping", "runtimeSettings": runtime,
                })),
                false,
            )
            .expect("session");
        let params = map(json!({
            "projectId": project["projectId"], "sessionId": session["sessionId"],
            "agentId": "custom-two",
        }));
        let output = match switch_session_agent(&repository, &db, &params, None) {
            Ok(output) => output.result,
            Err(_) => panic!("the chat switches"),
        };
        assert_eq!(output["session"]["agentId"], "custom-two");
        output["plan"]["runtimeCommand"]
            .as_str()
            .expect("command")
            .to_string()
    };
    assert!(own_terminal::launch_skips_asking(
        "claude",
        &switched(json!({}))
    ));
    for (saved, picked) in PICKS {
        let run = switched(json!({ LEVEL: saved, PICKED: true }));
        let own = switch_of("claude", picked).expect("switch");
        assert!(run.contains(own), "{saved}: {run}");
        assert_eq!(
            own_terminal::launch_skips_asking("claude", &run),
            picked == AcpApprovalLevel::FullAccess,
            "{saved}: {run}"
        );
    }
}

#[test]
fn a_gbots_chat_and_a_side_chat_keep_no_other_pick_than_ask() {
    for home in [
        json!({ "gbot": { "botId": "b_1" } }),
        json!({ crate::side_chats::PARENT_KEY: "p1" }),
    ] {
        let run = |saved: Value, skips: bool| {
            let mut runtime = map(home.clone());
            runtime.extend(map(saved));
            wakes(&CLAUDE, &Value::Object(runtime), skips).0
        };
        for skips in [true, false] {
            for (saved, _) in PICKS {
                assert_eq!(
                    run(json!({ LEVEL: saved, PICKED: true }), skips),
                    run(json!({}), skips),
                    "{home}, {skips}, {saved}"
                );
            }
        }
    }
}

#[test]
fn every_other_chat_follows() {
    for (icon, command) in [("claude", "claude --verbose"), ("codex", "codex")] {
        for mode in ["inherit", "auto", "disabled"] {
            for skips in [true, false] {
                let agent = Agent {
                    icon,
                    command,
                    mode,
                };
                let (follows, follows_copy, _) = wakes(&agent, &json!({}), skips);
                if mode == "inherit" {
                    let told = format!("{icon}, {skips}: {follows}");
                    assert_eq!(
                        own_terminal::launch_skips_asking(icon, &follows),
                        skips,
                        "{told}"
                    );
                }
                // A level nobody picked is only what the chat last followed, or ran in.
                for saved in [
                    json!({ LEVEL: "ask" }),
                    json!({ LEVEL: "auto" }),
                    json!({ LEVEL: "full-access" }),
                    json!({ LEVEL: "auto-edits", KEPT: true }),
                    json!({ LEVEL: "auto", KEPT: true }),
                    json!({ LEVEL: "full-access", KEPT: true }),
                ] {
                    let (wake, copy, row) = wakes(&agent, &saved, skips);
                    assert_eq!(wake, follows, "{icon}, {mode}, {skips}, {saved}");
                    assert_eq!(copy, follows_copy, "{icon}, {mode}, {skips}, {saved}");
                    assert_eq!(row.get(LEVEL), None);
                }
            }
        }
    }
}

#[test]
fn a_side_chat_set_to_ask_keeps_it() {
    let started = |saved: Value| {
        let mut side = map(json!({ crate::side_chats::PARENT_KEY: "p1" }));
        side.extend(map(saved));
        wakes(&CLAUDE, &Value::Object(side), true).0
    };
    let asks = started(json!({ LEVEL: "ask", PICKED: true }));
    assert!(asks.contains("--permission-mode default"), "{asks}");
    assert!(
        !own_terminal::launch_skips_asking("claude", &asks),
        "{asks}"
    );
}

/// A Terminal chat of `agent` in a server of its own, asleep.
struct Chat {
    _temp: tempfile::TempDir,
    state: std::sync::Arc<AppState>,
    project_id: String,
    session_id: String,
}

impl Chat {
    fn new(agent: &str, runtime: Value) -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = crate::server::tests::helpers::test_app_state(
            crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf())),
        );
        let db = open_gxserver_database(&state.paths).expect("db");
        let repository = DomainRepository::new(&db, &state.metadata.server_id);
        let project = repository
            .create_project(&map(json!({ "name": "Work", "path": temp.path() })))
            .expect("project");
        let mut settings = map(json!({
            "agentName": agent, crate::acp::SESSION_NON_CLI_ACTIVE_KEY: false,
        }));
        settings.extend(map(runtime));
        let session = repository
            .create_session(
                &map(json!({
                    "projectId": project["projectId"], "kind": "agent", "agentId": agent,
                    "title": "Work", "lifecycleState": "sleeping", "runtimeSettings": settings,
                })),
                false,
            )
            .expect("session");
        let id = |row: &Value, key: &str| row[key].as_str().expect("id").to_string();
        Self {
            project_id: id(&project, "projectId"),
            session_id: id(&session, "sessionId"),
            state,
            _temp: temp,
        }
    }

    fn params(&self, options: Value) -> Map<String, Value> {
        map(json!({
            "projectId": self.project_id, "sessionId": self.session_id, "options": options,
        }))
    }

    async fn pick(&self, options: Value, by_user: bool) {
        picks::keep_picked_level(&self.state, &self.params(options), by_user).await;
    }

    async fn pick_in_native(&self, level: &str, by_user: bool) {
        // Asleep, so there is no agent to tell; the saved row is what counts here.
        let _ = crate::acp::channel::set_approval_level(
            &self.state,
            &self.project_id,
            &self.session_id,
            level,
            by_user,
        )
        .await;
    }

    fn runtime(&self) -> Value {
        let db = open_gxserver_database(&self.state.paths).expect("db");
        DomainRepository::new(&db, &self.state.metadata.server_id)
            .get_session(&self.project_id, &self.session_id)
            .expect("read")
            .expect("session")["runtimeSettings"]
            .clone()
    }

    /// The saved level and whether it is the user's pick.
    fn saved(&self) -> (Option<String>, bool) {
        let runtime = self.runtime();
        (
            runtime[LEVEL].as_str().map(str::to_string),
            runtime[PICKED] == true,
        )
    }

    fn asked_by(&self) -> Option<bool> {
        let db = open_gxserver_database(&self.state.paths).expect("db");
        picks::read_pending(&db, &self.project_id, &self.session_id)
            .expect("pending")
            .options
            .owner_approved
    }
}

fn level(name: &str, picked: bool) -> (Option<String>, bool) {
    (Some(name.to_string()), picked)
}

#[tokio::test]
async fn a_level_picked_in_a_terminal_is_saved_until_the_users_next_pick() {
    for (agent, plan, ask, others) in [
        (
            "claude",
            json!({ "mode": "plan" }),
            json!({ "mode": "manual" }),
            [
                (json!({ "mode": "accept-edits" }), "auto-edits"),
                (json!({ "mode": "auto" }), "auto"),
                (json!({ "mode": "bypass" }), "full-access"),
            ],
        ),
        (
            "codex",
            json!({ "mode": "plan" }),
            json!({ "permissions": "ask-for-approval" }),
            [
                (json!({ "permissions": "approve-for-me" }), "auto"),
                (json!({ "permissions": "full-access" }), "full-access"),
                (
                    json!({ "mode": "default", "permissions": "full-access" }),
                    "full-access",
                ),
            ],
        ),
    ] {
        let chat = Chat::new(agent, json!({}));
        // Nobody else's pick but Ask is saved, and Plan is no level.
        chat.pick(plan.clone(), true).await;
        for (other, _) in &others {
            chat.pick(other.clone(), false).await;
        }
        assert_eq!(chat.saved(), (None, false), "{agent}");
        for (other, saved) in &others {
            chat.pick(other.clone(), true).await;
            chat.pick(plan.clone(), true).await;
            assert_eq!(chat.saved(), level(saved, true), "{agent}, {other}");
            // Another caller's looser or stricter pick is not the chat's own, except Ask.
            for (another, _) in &others {
                chat.pick(another.clone(), false).await;
            }
            assert_eq!(chat.saved(), level(saved, true), "{agent}, {other}");
            for by_user in [true, false] {
                chat.pick(ask.clone(), by_user).await;
                assert_eq!(chat.saved(), level("ask", true), "{agent}");
            }
            chat.pick(other.clone(), false).await;
            assert_eq!(chat.saved(), level("ask", true), "{agent}, {other}");
        }
    }
}

#[tokio::test]
async fn a_gbots_chat_and_a_side_chat_save_only_ask() {
    for home in [
        json!({ "gbot": { "botId": "b_1" } }),
        json!({ crate::side_chats::PARENT_KEY: "p1" }),
    ] {
        let chat = Chat::new("claude", home);
        for mode in ["accept-edits", "auto", "bypass"] {
            chat.pick(json!({ "mode": mode }), true).await;
            assert_eq!(chat.saved(), (None, false), "{mode}");
            chat.pick(json!({ "mode": "manual" }), true).await;
            assert_eq!(chat.saved(), level("ask", true), "{mode}");
            chat.pick(json!({ "mode": mode }), true).await;
            assert!(!chat.saved().1, "{mode}");
            chat.pick(json!({ "mode": "manual" }), false).await;
            assert_eq!(chat.saved(), level("ask", true), "{mode}");
            start_in_bypass(&chat.state, &chat.project_id, &chat.session_id).await;
        }
    }
}

#[tokio::test]
async fn a_restart_in_full_permissions_and_a_picked_level_replace_each_other() {
    let chat = Chat::new("claude", json!({}));
    for (mode, saved) in [
        ("manual", "ask"),
        ("accept-edits", "auto-edits"),
        ("auto", "auto"),
        ("manual", "ask"),
    ] {
        chat.pick(json!({ "mode": mode }), true).await;
        assert_eq!(chat.saved(), level(saved, true));
        assert_eq!(chat.runtime().get(START_IN_BYPASS_KEY), None);
        start_in_bypass(&chat.state, &chat.project_id, &chat.session_id).await;
        assert_eq!(chat.saved(), (None, false));
        assert_eq!(chat.runtime()[START_IN_BYPASS_KEY], "on");
        // Bypass picked in it changes nothing, nor does another caller's lower pick.
        chat.pick(json!({ "mode": "bypass" }), true).await;
        chat.pick(json!({ "mode": "auto" }), false).await;
        assert_eq!(chat.runtime()[START_IN_BYPASS_KEY], "on");
    }
}

#[tokio::test]
async fn a_queued_pick_is_the_users_only_when_every_part_is() {
    let codex = Chat::new("codex", json!({}));
    let queue = |chat: &Chat, options: Value, by_user: bool| {
        picks::enqueue_for_caller(&chat.state, &chat.params(options), by_user).expect("queued");
        chat.asked_by()
    };
    let ask = json!({ "permissions": "ask-for-approval" });
    let full = json!({ "permissions": "full-access" });
    let plan = json!({ "mode": "plan" });
    assert_eq!(queue(&codex, ask.clone(), true), Some(true));
    assert_eq!(queue(&codex, plan.clone(), true), Some(true));
    assert_eq!(queue(&codex, full.clone(), false), Some(false));
    // The other caller's part is still in it.
    assert_eq!(queue(&codex, plan, true), Some(false));
    assert_eq!(queue(&codex, full, true), Some(false));
    let both = json!({ "mode": "default", "permissions": "ask-for-approval" });
    assert_eq!(queue(&codex, both, true), Some(true));

    let claude = Chat::new("claude", json!({}));
    let auto = json!({ "mode": "auto" });
    // A mode Ghostex puts back by itself is nobody's pick.
    picks::enqueue_unless_pending(&claude.state, &claude.params(auto.clone())).expect("queued");
    assert_eq!(claude.asked_by(), None);
    assert_eq!(queue(&claude, auto.clone(), false), Some(false));
    assert_eq!(queue(&claude, auto, true), Some(true));
}

#[tokio::test]
async fn only_the_users_own_pick_fixes_a_native_chats_level() {
    let native = |saved: Value| {
        let mut runtime = map(json!({ crate::acp::SESSION_NON_CLI_ACTIVE_KEY: true }));
        runtime.extend(map(saved));
        Chat::new("claude", Value::Object(runtime))
    };
    // This chat follows a computer on Skip permissions.
    let chat = native(json!({ LEVEL: "full-access" }));
    for followed in ["full-access", "auto"] {
        chat.pick_in_native(followed, false).await;
        assert_eq!(chat.saved(), level(followed, false));
    }
    chat.pick_in_native("auto", true).await;
    assert_eq!(chat.saved(), level("auto", true));
    // The user's pick stays the user's when another caller names the same level.
    chat.pick_in_native("auto", false).await;
    assert_eq!(chat.saved(), level("auto", true));
    chat.pick_in_native("full-access", false).await;
    assert_eq!(chat.saved(), level("auto", true));
    chat.pick_in_native("ask", false).await;
    assert_eq!(chat.saved(), level("ask", true));

    let chat = native(json!({ LEVEL: "full-access" }));
    chat.pick_in_native("ask", false).await;
    assert_eq!(chat.saved(), level("ask", true));
}

#[test]
fn a_gbots_own_ask_is_not_taken_away() {
    let gbot = json!({
        "gbot": { "botId": "b_1" }, LEVEL: "ask", PICKED: true, KEPT: true,
    });
    for (mode, left) in [("disabled", Some(&json!("ask"))), ("enabled", None)] {
        let mut runtime = map(gbot.clone());
        let launch = map(json!({ "acceptAllMode": mode }));
        assert!(follow_again(&mut runtime, Some(&launch)), "{mode}");
        assert_eq!(runtime.get(LEVEL), left, "{mode}");
        assert_eq!((runtime.get(PICKED), runtime.get(KEPT)), (None, None));
    }
    // A chat without marks only shows what it followed, and a GBot's other level is its GBot's.
    for saved in [
        json!({ LEVEL: "ask" }),
        json!({ LEVEL: "auto", KEPT: true }),
        json!({ "gbot": { "botId": "b_1" }, LEVEL: "auto", PICKED: true }),
    ] {
        let mut runtime = map(saved.clone());
        assert!(!follow_again(&mut runtime, None));
        assert_eq!(Value::Object(runtime), saved);
    }
}

#[test]
fn a_terminal_mode_is_a_level_or_none() {
    use AcpApprovalLevel::{Ask, Auto, AutoEdits, FullAccess};
    for (mode, level) in [
        ("manual", Some(Ask)),
        ("accept-edits", Some(AutoEdits)),
        ("auto", Some(Auto)),
        ("bypass", Some(FullAccess)),
        ("plan", None),
    ] {
        assert_eq!(terminal_pick_level("claude", Some(mode), None), level);
        // OpenCode's modes are its agents' names, Codex's is Plan on or off.
        assert_eq!(terminal_pick_level("opencode", Some(mode), None), None);
        assert_eq!(terminal_pick_level("codex", Some(mode), None), None);
    }
    for (permissions, level) in [
        ("read-only", Ask),
        ("ask-for-approval", Ask),
        ("approve-for-me", Auto),
        ("full-access", FullAccess),
    ] {
        let picked = terminal_pick_level("codex", Some("plan"), Some(permissions));
        assert_eq!(picked, Some(level), "{permissions}");
    }
}
