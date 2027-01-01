//! Which level asked, what set it, and whether raising it would stop such cards.

use std::path::{Path, PathBuf};

use ghostex_settings_catalog::permission_level::{computer_level, PermissionLevel};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::acp::approval::{
    starting_level_and_source, stored_session_approval_level, AcpApprovalLevel, LevelSource,
};
use crate::paths::GxserverPaths;
use crate::session_chat::SessionChatInteractivePrompt;

/// What an approval card says about the level that asked, or about the user's own Claude rule that
/// did (`from: "claudeRule"`, never with a switch), or that the chat went to Skip permissions while
/// this request already waited (`from: "earlier"`, nothing left to switch).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalWhy {
    /// The chat's level (`ask`, `auto-edits`, `auto`; `full-access` only with `from: "earlier"`).
    pub level: &'static str,
    /// What set it: `chat`, `agent`, `project` or `computer`; `claudeRule` when a rule asked;
    /// `earlier` when the level that asked is no longer the chat's.
    pub from: &'static str,
    /// Whether the card may offer "Stop asking in this chat".
    pub can_stop: bool,
    /// Whether it may offer "In all chats" too: this computer still asks.
    pub can_stop_everywhere: bool,
    /// When the switch counts: `now`, `nextMessage` (Codex) or `afterReply` (Grok).
    pub counts: &'static str,
    /// Whether delete commands are still checked first on this computer in Skip permissions.
    pub deletes_checked: bool,
    /// The Claude settings file with the rule that asked, for "Open my Claude rules".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules_file: Option<String>,
}

/// Tools whose card asks something of its own at every level: a plan, and an app's request.
fn asks_for_itself(tool: &str) -> bool {
    tool == "ExitPlanMode" || tool.starts_with("MCP (")
}

/// Whether the chat's level alone made the agent ask, so Skip permissions would have let the
/// request through. A reason this does not know is another cause: the card then keeps that reason
/// and offers nothing.
///
/// CDXC:Permissions 2026-12-30 WHY: every Native host leaves the reason empty when the level alone asked, and gives each other cause (ask rules, hooks, Secure mode, flagged removals, the delete check, a Pi extension's own question) its own text. Two texts do go with the level: Claude's "outside the project folder", which Skip permissions passes, and Antigravity's own warning about always allowing, which it attaches to an ordinary request. Claude's safety check is not one: some of those ask in every mode, and the text does not tell them apart.
pub(super) fn level_asked(family: &str, tool: &str, reason: Option<&str>) -> bool {
    if asks_for_itself(tool) || family == "fx" {
        return false;
    }
    let Some(reason) = reason.map(str::trim).filter(|reason| !reason.is_empty()) else {
        return true;
    };
    match family {
        "claude" => reason == crate::acp::CLAUDE_OUTSIDE_FOLDER_NOTE,
        "antigravity" => crate::acp::is_agent_warning_alone(reason),
        _ => false,
    }
}

fn own_rule_asked(reason: Option<&str>) -> bool {
    reason.is_some_and(|reason| {
        reason
            .trim_end()
            .ends_with(crate::acp::CLAUDE_OWN_RULE_NOTE_END)
    })
}

/// The first of the Claude settings files this chat reads that has an ask rule: the project
/// folder's own two, then the login's. `None` when the login's folder isn't known.
fn rules_file(session: &Value, project: Option<&Value>) -> Option<String> {
    let folder = ["cwd", "worktreePath"]
        .iter()
        .find_map(|key| session.get(*key).and_then(Value::as_str))
        .or_else(|| project?.get("path").and_then(Value::as_str))
        .map(|folder| Path::new(folder).join(".claude"));
    let launch = session.get("launchSettings").and_then(Value::as_object);
    let command = project
        .map(|project| {
            let id = session.get("agentId").and_then(Value::as_str);
            crate::agents::resolve_project_agent_config(project, id.unwrap_or_default(), launch)
        })
        .and_then(|agent| Some(agent.get("command")?.as_str()?.to_string()))
        .or_else(|| Some(launch?.get("agentCommand")?.as_str()?.to_string()));
    let login = crate::acp::claude_config_dir::from_owner_command("claude", command.as_deref())
        .map(PathBuf::from)
        .or_else(|| {
            // Every saved account has a folder of its own.
            session
                .pointer("/runtimeSettings/accountId")
                .is_none_or(Value::is_null)
                .then(|| crate::resume_lookup::home_dir().join(".claude"))
        });
    let in_project = folder.into_iter().flat_map(|folder| {
        [
            folder.join("settings.local.json"),
            folder.join("settings.json"),
        ]
    });
    in_project
        .chain(login.map(|folder| folder.join("settings.json")))
        .find(|path| {
            std::fs::read_to_string(path)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|settings| Some(!settings["permissions"]["ask"].as_array()?.is_empty()))
                .unwrap_or(false)
        })
        .map(|path| path.to_string_lossy().into_owned())
}

/// Chats that keep asking whatever anyone presses: read-only threads, side chats and chats an app
/// reaches through a GBot's API.
fn keeps_asking(runtime: Option<&Map<String, Value>>, session: &Value) -> bool {
    crate::coordinators::is_read_only_thread(runtime)
        || crate::agents::is_gbot_api_chat(runtime)
        || crate::side_chats::parent_of(session).is_some()
}

/// [`keeps_asking`] for a stored session.
pub(super) fn asks_at_every_level(session: &Value) -> bool {
    keeps_asking(
        session.get("runtimeSettings").and_then(Value::as_object),
        session,
    )
}

/// The level this chat would start at now, and what names it.
fn level_and_source(
    family: &str,
    session: &Value,
    project: Option<&Value>,
    settings: &Map<String, Value>,
) -> (Option<AcpApprovalLevel>, LevelSource) {
    let empty = Map::new();
    let launch = session.get("launchSettings").and_then(Value::as_object);
    let agent = project
        .map(|project| {
            let id = session.get("agentId").and_then(Value::as_str);
            crate::agents::resolve_project_agent_config(project, id.unwrap_or_default(), launch)
        })
        .unwrap_or_default();
    starting_level_and_source(
        family,
        session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .unwrap_or(&empty),
        &agent,
        launch.unwrap_or(&empty),
        settings,
        project,
    )
}

/// Whether nothing but this computer's level says how much the chat may do: it has no level of its
/// own, nor has its agent, its project or its GBot.
pub(super) fn follows_computer(
    session: &Value,
    project: Option<&Value>,
    settings: &Map<String, Value>,
) -> bool {
    crate::acp::session_acp_family(session).is_some_and(|family| {
        level_and_source(&family, session, project, settings).1 == LevelSource::Computer
    })
}

/// What the chat's running host says about itself, from its last poll: free to ask.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct HostSays {
    /// Plan is on, which a raise would end: the card then offers none.
    pub(super) in_plan: bool,
    /// A raise from one card leaves the other waiting requests alone.
    pub(super) keeps_waiting: bool,
}

impl HostSays {
    fn of(session: &Value) -> Self {
        let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
        let has = |capability: &str| {
            crate::acp::channel::live(id("projectId"), id("sessionId"), capability).is_some()
        };
        Self {
            in_plan: has(crate::acp::IN_PLAN),
            keeps_waiting: has(crate::acp::KEEPS_WAITING),
        }
    }

    /// OpenCode alone lets waiting requests through on a raise, so its host has to say it won't.
    fn may_raise(self, family: &str) -> bool {
        !self.in_plan && (family != "opencode" || self.keeps_waiting)
    }
}

/// The card's "why" for a request `prompt` of `session`, or `None` when the level did not ask.
pub(super) fn why(
    session: &Value,
    project: Option<&Value>,
    settings: &Map<String, Value>,
    prompt: &SessionChatInteractivePrompt,
    host: HostSays,
) -> Option<ApprovalWhy> {
    let SessionChatInteractivePrompt::Approval {
        tool,
        reason,
        tool_use_id,
        ..
    } = prompt
    else {
        return None;
    };
    let family = crate::acp::session_acp_family(session)?;
    let level = stored_session_approval_level(session).unwrap_or_default();
    if family == "claude" && own_rule_asked(reason.as_deref()) {
        return Some(ApprovalWhy {
            level: level.as_str(),
            from: "claudeRule",
            can_stop: false,
            can_stop_everywhere: false,
            counts: "now",
            deletes_checked: false,
            rules_file: rules_file(session, project),
        });
    }
    if !level_asked(&family, tool, reason.as_deref()) {
        return None;
    }
    let runtime = session.get("runtimeSettings").and_then(Value::as_object);
    if keeps_asking(runtime, session) {
        return None;
    }
    // A raise from one card leaves the other waiting requests alone, and so does one that a request
    // came just before: without a word its card would look like the switch failed.
    if level == AcpApprovalLevel::FullAccess {
        return Some(ApprovalWhy {
            level: level.as_str(),
            from: "earlier",
            can_stop: false,
            can_stop_everywhere: false,
            counts: "now",
            deletes_checked: false,
            rules_file: None,
        });
    }
    let (named, source) = level_and_source(&family, session, project, settings);
    // The settings may have changed since the chat started; then only the chat itself is sure.
    let from = if named.unwrap_or_default() != level {
        "chat"
    } else {
        match source {
            LevelSource::Chat | LevelSource::Launch => "chat",
            LevelSource::Agent | LevelSource::AgentCommand => "agent",
            LevelSource::Project => "project",
            LevelSource::Computer => "computer",
        }
    };
    let can_stop = host.may_raise(&family)
        && tool_use_id
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty());
    Some(ApprovalWhy {
        level: level.as_str(),
        from,
        can_stop,
        can_stop_everywhere: can_stop
            && computer_level(settings) != PermissionLevel::SkipPermissions,
        counts: match family.as_str() {
            "codex" => "nextMessage",
            "grok" => "afterReply",
            _ => "now",
        },
        deletes_checked: ghostex_settings_catalog::permission_level::delete_check_on(settings),
        rules_file: None,
    })
}

/// The chat's project with the agents a start there takes: one without a list of its own has the
/// global one. BLOCKING.
pub(crate) fn project_of(paths: &GxserverPaths, session: &Value) -> Option<Value> {
    let id = session.get("projectId").and_then(Value::as_str)?;
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    let project = crate::domain::DomainRepository::new(&db, "")
        .get_project(id)
        .ok()
        .flatten()?;
    Some(crate::agents::project_with_global_agent_list(&db, &project).unwrap_or(project))
}

/// [`why`] with the chat's project and this computer's settings read from disk. BLOCKING.
pub(super) fn why_from_disk(
    paths: &GxserverPaths,
    session: &Value,
    prompt: &SessionChatInteractivePrompt,
) -> Option<ApprovalWhy> {
    let project = project_of(paths, session);
    let settings = crate::shared_settings_file::read_shared_settings(paths);
    let empty = Map::new();
    let settings = settings.as_ref().and_then(Value::as_object);
    why(
        session,
        project.as_ref(),
        settings.unwrap_or(&empty),
        prompt,
        HostSays::of(session),
    )
}

/// The [`ApprovalWhy`] of a session's stored card, `None` for anything but a Native chat's
/// approval the level asked for. Reads the disk only while such a card waits. BLOCKING.
pub(crate) fn why_of(
    paths: &GxserverPaths,
    session: &Value,
    prompt: &SessionChatInteractivePrompt,
) -> Option<Box<ApprovalWhy>> {
    (matches!(prompt, SessionChatInteractivePrompt::Approval { .. })
        && crate::acp::session_is_acp(session))
    .then(|| why_from_disk(paths, session, prompt))
    .flatten()
    .map(Box::new)
}

/// The stored card as a client gets it, with its [`why_of`]. BLOCKING.
pub(crate) fn with_why(
    paths: &GxserverPaths,
    session: &Value,
    prompt: SessionChatInteractivePrompt,
) -> SessionChatInteractivePrompt {
    let why = why_of(paths, session, &prompt);
    let plain = crate::server::plain_prompt(paths, session, &prompt);
    prompt.with_why(why).with_plain(plain)
}
