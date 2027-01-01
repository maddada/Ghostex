//! Which permission level a GBot's new chat starts at: the computer's until the GBot has its own.
use super::*;
use crate::security::{Principal, SessionRole};
use crate::server::tests::helpers::test_app_state;
use ghostex_settings_catalog::permission_level::PermissionLevel;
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
        let asker = super::super::endpoint::Asker::of(caller, &self.state.security);
        super::super::endpoint::run(&self.state, caller, asker, params.as_object().unwrap())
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

    /// Saves the agents of Settings > Agents.
    fn agents(&self, agents: Value) {
        self.db
            .execute(
                "UPDATE projects SET customAgentsJson = ?1",
                [agents.to_string()],
            )
            .unwrap();
    }

    /// The level a GBot that follows is said to get, and whose it is.
    fn shown(&self, bot: &Bot) -> (PermissionLevel, String) {
        let answer = self
            .call(&owner(), json!({ "op": "show", "bot": bot.bot_id }))
            .unwrap();
        let text = |key: &str| answer["bot"][key].as_str().unwrap().to_string();
        (
            PermissionLevel::parse(&text("followedLevel")).unwrap(),
            text("followedFrom"),
        )
    }

    /// What the row of the GBot's agent names for the page's list, if its agent has a level.
    fn listed(&self, bot: &Bot, key: &str) -> Option<PermissionLevel> {
        let rows = bot_agent_rows(&self.repository()).unwrap();
        let row = rows.iter().find(|row| row["agentId"] == *bot.agent_id)?;
        PermissionLevel::parse(row[key].as_str()?)
    }

    /// The most a new chat may do, Native or Terminal.
    fn new_chat(&self, bot: &Bot) -> PermissionLevel {
        let opening = &openings()[0];
        let native = match self.native(bot, opening).as_str() {
            "ask" => PermissionLevel::AskEverything,
            "full-access" => PermissionLevel::SkipPermissions,
            _ => PermissionLevel::AskRisky,
        };
        let created = self.start(bot, opening, false);
        let command = created["launchSettings"]["agentLaunchPlan"]["command"]
            .as_str()
            .unwrap();
        let runs_with = |switches: &[&str]| switches.iter().any(|it| command.contains(it));
        let asks = !crate::agents::command_skips_asking(command) && !command.contains("never");
        let terminal = if asks {
            PermissionLevel::AskEverything
        } else if runs_with(&["--permission-mode auto", "--approve-for-me"])
            && !runs_with(&["--yolo", "--dangerously-"])
        {
            PermissionLevel::AskRisky
        } else {
            PermissionLevel::SkipPermissions
        };
        native.max(terminal)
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
fn the_level_shown_is_never_stricter_than_a_new_chats() {
    let home = Home::new(level("ask-risky"));
    let bots = [
        ("claude", home.add("Nova", "claude")),
        ("codex", home.add("Ledger", "codex")),
    ];
    let modes = [None, Some("disabled"), Some("auto"), Some("enabled")];
    for (family, bot) in &bots {
        let commands = [
            family.to_string(),
            crate::agents::apply_accept_all_spec(family, family, true, None, false),
        ];
        for computer in ["ask-everything", "ask-risky"] {
            for project in [None, Some("ask-everything")] {
                let mut settings = level(computer);
                if let Some(project) = project {
                    settings["agentPermissionLevelProjects"] =
                        json!({ bot.project_id.clone(): project });
                }
                home.settings(settings);
                for (command, mode) in commands
                    .iter()
                    .flat_map(|command| modes.iter().map(move |mode| (command, mode)))
                {
                    home.agents(json!([{
                        "agentId": family,
                        "name": family,
                        "command": command,
                        "acceptAllMode": mode,
                    }]));
                    let (shown, from) = home.shown(bot);
                    let gets = home.new_chat(bot);
                    // The page lists the agent with the same level, and only with one of its own.
                    let own = (from == "agent").then_some(shown);
                    assert_eq!(
                        home.listed(bot, "permissionLevel"),
                        own,
                        "{command}, {mode:?}"
                    );
                    assert!(
                        shown >= gets,
                        "{command}, {mode:?}, {project:?} on {computer}: shown {shown:?} ({from}), gets {gets:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn an_agent_that_skips_asking_is_named_over_the_projects_level() {
    use PermissionLevel::{AskEverything, AskRisky, SkipPermissions};
    let home = Home::new(level("ask-risky"));
    let bot = home.add("Nova", "codex");
    let shown = |command: &str, mode: &str| {
        home.agents(json!([
            { "agentId": "codex", "name": "Codex", "command": command, "acceptAllMode": mode }
        ]));
        home.shown(&bot)
    };
    let from = |level: PermissionLevel, from: &str| (level, from.to_string());
    assert_eq!(shown("codex", "inherit"), from(AskRisky, "computer"));
    let mut settings = level("ask-risky");
    settings["agentPermissionLevelProjects"] = json!({ bot.project_id.clone(): "ask-everything" });
    home.settings(settings);
    assert_eq!(shown("codex", "inherit"), from(AskEverything, "project"));
    assert_eq!(
        shown("codex --yolo", "inherit"),
        from(SkipPermissions, "agent")
    );
    // The agent's own mode comes before its command.
    assert_eq!(
        shown("codex --yolo", "disabled"),
        from(AskEverything, "agent")
    );
}

#[test]
fn antigravitys_own_auto_mode_counts_over_a_stricter_computer() {
    use PermissionLevel::{AskEverything, AskRisky, SkipPermissions};
    let home = Home::new(level("ask-everything"));
    let bot = home.add("Nova", "antigravity");
    let shown = |command: &str, mode: &str| {
        home.agents(json!([{
            "agentId": "antigravity", "name": "Antigravity", "command": command,
            "icon": "antigravity-cli", "acceptAllMode": mode,
        }]));
        home.shown(&bot)
    };
    let from = |level: PermissionLevel, from: &str| (level, from.to_string());
    assert_eq!(shown("agy", "inherit"), from(AskEverything, "computer"));
    assert_eq!(shown("agy --mode auto", "inherit"), from(AskRisky, "agent"));
    // An agent's command check still waits for the user.
    assert_eq!(
        super::super::level::followed_now(&home.db, &home.repository(), &bot).unwrap(),
        AskEverything
    );
    home.settings(level("skip-permissions"));
    assert_eq!(
        shown("agy --mode auto", "inherit"),
        from(SkipPermissions, "computer")
    );
    assert_eq!(home.listed(&bot, "permissionLevel"), None);
    assert_eq!(home.listed(&bot, "leastPermissionLevel"), Some(AskRisky));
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
