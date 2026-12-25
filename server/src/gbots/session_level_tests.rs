//! Which permission level a GBot's new chat starts at: the computer's until the GBot has its own.
use super::*;
use crate::security::{Principal, SessionRole};
use crate::server::tests::helpers::test_app_state;
use std::sync::Arc;

struct Home {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    db: crate::storage::GxserverDatabase,
}

impl Home {
    /// A computer with the settings `settings`.
    fn new(settings: Value) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
        let state = test_app_state(paths.clone());
        let db = crate::storage::open_gxserver_database(&paths).unwrap();
        let home = Self {
            _temp: temp,
            state,
            db,
        };
        home.settings(settings);
        home
    }

    fn settings(&self, settings: Value) {
        std::fs::create_dir_all(&self.state.paths.app_config_dir).unwrap();
        std::fs::write(
            crate::shared_settings_file::shared_settings_path(&self.state.paths),
            settings.to_string(),
        )
        .unwrap();
    }

    fn repository(&self) -> DomainRepository<'_> {
        DomainRepository::new(&self.db, &self.state.metadata.server_id)
    }

    fn call(&self, caller: &Principal, params: Value) -> Result<Value, String> {
        super::super::endpoint::run(&self.state, caller, params.as_object().unwrap())
            .map_err(|error| error.message)
    }

    fn add(&self, name: &str, agent: &str) -> Bot {
        let answer = self
            .call(
                &owner(),
                json!({ "op": "create", "name": name, "agentId": agent }),
            )
            .unwrap();
        self.bot(answer["bot"]["botId"].as_str().unwrap())
    }

    fn bot(&self, bot_id: &str) -> Bot {
        super::super::record::read_bot(&self.db, bot_id)
            .unwrap()
            .unwrap()
    }

    fn set(&self, bot: &Bot, approval: &str) -> Bot {
        self.call(
            &owner(),
            json!({ "op": "edit", "bot": bot.bot_id, "approval": approval }),
        )
        .unwrap();
        self.bot(&bot.bot_id)
    }

    fn start(&self, bot: &Bot, opening: &ChatOpening<'_>, native: bool) -> Value {
        let mut start =
            chat_start(&self.state, &self.db, &self.repository(), bot, opening).unwrap();
        start.params.insert("acpMode".into(), json!(native));
        create_agent_session_params_for_project(&self.db, &start.project, &start.params)
            .unwrap()
            .into()
    }

    /// The level a Native chat starts at: `ask` when its host is told none.
    fn native(&self, bot: &Bot, opening: &ChatOpening<'_>) -> String {
        let created = self.start(bot, opening, true);
        let command = created["launchSettings"]["agentLaunchPlan"]["command"]
            .as_str()
            .unwrap();
        assert!(command.contains("acp-host"), "{command}");
        command
            .split("--approval-level ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .unwrap_or("ask")
            .to_string()
    }

    /// Whether a Terminal chat runs without asking.
    fn terminal_skips(&self, bot: &Bot, opening: &ChatOpening<'_>) -> bool {
        let created = self.start(bot, opening, false);
        let command = created["launchSettings"]["agentLaunchPlan"]["command"]
            .as_str()
            .unwrap();
        assert!(!command.contains("acp-host"), "{command}");
        crate::agents::command_skips_asking(command)
            // Codex at Full runs in its `ghostex-home` profile, which asks nothing either.
            || command.contains("never")
    }
}

fn owner() -> Principal {
    Principal::Owner {
        device_id: "owner".into(),
    }
}

fn agent(role: SessionRole) -> Principal {
    Principal::Session {
        project_id: "P1".into(),
        session_id: "G1".into(),
        role,
    }
}

fn level(value: &str) -> Value {
    json!({
        "agentPermissionLevel": value,
        "agentPermissionLevelConfirmedAt": "2026-12-25T09:00:00.000Z",
        "agentAcceptAllEnabled": true,
    })
}

/// Every way a chat starts here: by the user, as a routine's run, from another agent.
fn openings() -> [ChatOpening<'static>; 4] {
    [
        ChatOpening {
            opened_by: "user",
            ..ChatOpening::default()
        },
        ChatOpening {
            opened_by: "user",
            main: true,
            ..ChatOpening::default()
        },
        ChatOpening {
            opened_by: "routine:A1",
            task: Some("Check the store."),
            purpose: Some("routine"),
            ..ChatOpening::default()
        },
        ChatOpening {
            opened_by: "P1:G1",
            task: Some("Check the store."),
            from: Some("P1:G1"),
            standing: true,
            ..ChatOpening::default()
        },
    ]
}

#[test]
fn a_new_gbot_follows_the_computer_on_every_agent_and_from_every_start() {
    let home = Home::new(level("skip-permissions"));
    for agent in ["claude", "codex", "antigravity"] {
        let bot = home.add(agent, agent);
        assert_eq!(bot.approval, "follow", "{agent}");
        for opening in openings() {
            assert_eq!(home.native(&bot, &opening), "full-access", "{agent}");
            assert!(home.terminal_skips(&bot, &opening), "{agent}");
        }
    }
    // The level is read as each chat starts.
    home.settings(level("ask-everything"));
    for agent in ["claude", "codex", "antigravity"] {
        let bot = super::super::record::require_bot(&home.db, agent).unwrap();
        for opening in openings() {
            assert_eq!(home.native(&bot, &opening), "ask", "{agent}");
            assert!(!home.terminal_skips(&bot, &opening), "{agent}");
        }
    }
}

#[test]
fn a_gbot_follows_its_projects_own_level() {
    let home = Home::new(level("skip-permissions"));
    let bot = home.add("Nova", "claude");
    home.settings(json!({
        "agentPermissionLevel": "skip-permissions",
        "agentPermissionLevelConfirmedAt": "2026-12-25T09:00:00.000Z",
        "agentAcceptAllEnabled": true,
        "agentPermissionLevelProjects": { bot.project_id.clone(): "ask-everything" },
    }));
    assert_eq!(home.native(&bot, &openings()[0]), "ask");
    let shown = home
        .call(&owner(), json!({ "op": "show", "bot": bot.bot_id }))
        .unwrap();
    assert_eq!(shown["bot"]["followedLevel"], "ask-everything");
    // Older apps read one of the four words.
    assert_eq!(shown["bot"]["approval"], "ask");
    assert_eq!(shown["bot"]["followsLevel"], true);
}

#[test]
fn a_level_of_its_own_wins_over_the_computers() {
    let home = Home::new(level("skip-permissions"));
    let bot = home.add("Nova", "claude");
    for (approval, native, skips) in [
        ("ask", "ask", false),
        ("edits", "auto-edits", false),
        ("auto", "auto", false),
        ("full", "full-access", true),
    ] {
        let bot = home.set(&bot, approval);
        assert_eq!(bot.approval, approval);
        assert_eq!(home.native(&bot, &openings()[0]), native);
        assert_eq!(
            home.terminal_skips(&bot, &openings()[0]),
            skips,
            "{approval}"
        );
    }
    let bot = home.set(&bot, "follow");
    assert_eq!(home.native(&bot, &openings()[0]), "full-access");
}

#[test]
fn a_level_picked_in_a_chat_counts_and_a_followed_one_does_not() {
    use crate::acp::approval::saved_level_counts;
    let marks = |value: Value| value.as_object().cloned().unwrap();
    let follows = json!({ "botId": "b_1", "followsLevel": true });
    assert!(!saved_level_counts(&marks(json!({ "gbot": follows }))));
    assert!(saved_level_counts(&marks(
        json!({ "gbot": follows, "acpApprovalLevelPicked": true })
    )));
    assert!(saved_level_counts(&marks(
        json!({ "gbot": { "botId": "b_1" } })
    )));
    assert!(!saved_level_counts(&marks(
        json!({ "gbotHome": { "followsLevel": true } })
    )));
    assert!(saved_level_counts(&marks(
        json!({ "gbotHome": { "approval": "ask" } })
    )));
}

#[test]
fn a_chat_of_the_gbot_api_always_asks() {
    let home = Home::new(level("skip-permissions"));
    let bot = home.add("Nova", "claude");
    let opening = ChatOpening {
        opened_by: "api:k_1",
        task: Some("Hello"),
        purpose: Some("api"),
        approval: Some("ask"),
        ..ChatOpening::default()
    };
    assert_eq!(home.native(&bot, &opening), "ask");
    assert!(!home.terminal_skips(&bot, &opening));
}

#[test]
fn a_gbot_from_before_keeps_the_level_it_has() {
    let home = Home::new(level("skip-permissions"));
    let bot = home.add("Nova", "claude");
    // As the migration leaves a row it finds: the column's default.
    home.db
        .execute("UPDATE gbots_bots SET followsLevel = 0", [])
        .unwrap();
    let bot = home.bot(&bot.bot_id);
    assert_eq!(bot.approval, "ask");
    assert_eq!(home.native(&bot, &openings()[0]), "ask");
    // An older Ghostex that saves a level of its own over a followed one is believed.
    home.db
        .execute(
            "UPDATE gbots_bots SET followsLevel = 1, approval = 'edits'",
            [],
        )
        .unwrap();
    assert_eq!(home.bot(&bot.bot_id).approval, "edits");
}

#[test]
fn an_agent_never_raises_a_gbots_own_level() {
    let home = Home::new(level("skip-permissions"));
    let bot = home.add("Nova", "claude");
    let bot = home.set(&bot, "ask");
    for caller in [agent(SessionRole::Head), agent(SessionRole::Agent)] {
        for approval in ["follow", "edits", "auto", "full"] {
            assert!(home
                .call(
                    &caller,
                    json!({ "op": "edit", "bot": bot.bot_id, "approval": approval }),
                )
                .is_err());
        }
    }
    let chief = agent(SessionRole::Head);
    let move_to = |agent_id: &str| {
        home.call(
            &chief,
            json!({ "op": "edit", "bot": bot.bot_id, "agentId": agent_id }),
        )
        .unwrap();
        home.bot(&bot.bot_id).approval
    };
    // Moved to Codex it stays at Ask, and a level above Ask is not carried to another agent.
    assert_eq!(move_to("codex"), "ask");
    home.set(&bot, "full");
    assert_eq!(move_to("claude"), "ask");
    home.set(&bot, "follow");
    assert_eq!(move_to("codex"), "follow");
}

#[test]
fn a_command_check_an_agent_sets_waits_for_you_unless_the_computer_skips() {
    let home = Home::new(level("ask-risky"));
    let bot = home.add("Nova", "claude");
    let paused = |name: &str| {
        let answer = home
            .call(
                &agent(SessionRole::Head),
                json!({
                    "op": "routineAdd",
                    "bot": bot.bot_id,
                    "name": name,
                    "prompt": "Look",
                    "schedule": { "kind": "daily", "time": "09:00" },
                    "precheck": { "kind": "command", "command": "true" },
                }),
            )
            .unwrap();
        answer["routine"]["enabled"] == false || answer["routine"]["paused"] == true
    };
    assert!(paused("One"));
    home.settings(level("skip-permissions"));
    assert!(!paused("Two"));
}
