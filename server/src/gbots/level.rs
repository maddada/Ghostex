//! How much a GBot may do without asking: its own approval level, or the permission level of the
//! computer (or of its project), which a new GBot follows.
//!
//! CDXC:GBots 2026-12-25 DECISION:
//! User, about a chat of their GBot on a computer set to Skip permissions: "why this session was started on Ask mode and not skip permissions mode?? I didn't pcik this!!" A new GBot, on any agent, follows this computer's (or its project's) permission level as every other chat does, until the user gives it a level of its own. Supersedes the start levels of 2026-11-09 (Codex at Full, the others at Ask). GBots from before keep the level they have, because the saved data does not say whether the user picked it; Settings > Agent Permissions lists every GBot with a level of its own, and picking This computer's level there makes it follow (since 2026-12-28 it lists only what differs: CDXC:Permissions in apps/desktop/src/app/window/settings_modal/tabs/permissions/exceptions.rs).
//! CDXC:GBots 2026-12-25 WHY:
//! Letting a GBot do more stays the user's alone. Following counts as more than Ask, so only the owner's devices turn it on for a GBot that has its own level; an agent that moves a GBot to another agent never raises it (endpoint.rs `edit`). Chats of the GBot API always run at Ask, and the Day Watcher, which reads mail from strangers on a schedule with nobody watching, keeps its start level from before (day_watch/ops.rs).
//! SEE-ALSO: server/src/agents/permission_level.rs (the level a launch falls back to), server/src/acp/approval/level.rs `saved_level_counts` (Native chats that follow it), server/src/agents/launch_plan.rs (both kinds of launch), apps/desktop/src/app/window/gbot_settings_modal/model.rs and apps/mobile/app/src/contract/gbots.ts (the choices).

use crate::agents::permission_level::{agent_level, AGENT_LEAST_LEVEL_KEY};
use ghostex_settings_catalog::permission_level::{project_override, PermissionLevel};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::record::{bot_summary, Bot};
use crate::domain::{DomainRepository, DomainStateError};

/// The approval of a GBot that follows the computer.
pub(crate) const FOLLOW: &str = "follow";

/// The key in a chat's `gbot` (or `gbotHome`) mark that says it follows the computer it runs on.
pub(crate) const FOLLOWS_KEY: &str = "followsLevel";

/// Whether `runtime_settings` are those of a GBot chat that follows the computer's level.
pub(crate) fn chat_follows(runtime_settings: &Map<String, Value>) -> bool {
    ["gbot", "gbotHome"].iter().any(|key| {
        runtime_settings
            .get(*key)
            .and_then(|mark| mark.get(FOLLOWS_KEY))
            .and_then(Value::as_bool)
            == Some(true)
    })
}

/// What a chat that follows starts at, and where that comes from.
struct Followed {
    level: PermissionLevel,
    from: FollowedFrom,
}

/// Where a followed level comes from, for the words beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FollowedFrom {
    /// The agent's own permission mode, or its command.
    Agent,
    Project,
    Computer,
}

impl FollowedFrom {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Project => "project",
            Self::Computer => "computer",
        }
    }
}

/// The text `key` of the agent of `rows` called `agent_id`.
fn agent_text<'a>(rows: &'a [Value], agent_id: &str, key: &str) -> &'a str {
    rows.iter()
        .find(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id))
        .and_then(|row| row.get(key))
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// The level a chat that follows the computer starts at on the agent of `rows` called `agent_id`:
/// the agent's own permission mode, a command that already runs without asking, else the level of
/// `project` or this computer, as for any chat.
fn followed_level(
    settings: &Map<String, Value>,
    project: &Value,
    rows: &[Value],
    agent_id: &str,
) -> Followed {
    if let Some(level) = agent_level(
        agent_text(rows, agent_id, "acceptAllMode"),
        agent_text(rows, agent_id, "command"),
    ) {
        return Followed {
            level,
            from: FollowedFrom::Agent,
        };
    }
    let own = [
        project
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::to_string),
        crate::autopilot::main_project_of(project),
    ]
    .into_iter()
    .flatten()
    .any(|id| project_override(settings, &id).is_some());
    Followed {
        level: crate::agents::permission_level::launch_level(settings, project),
        from: if own {
            FollowedFrom::Project
        } else {
            FollowedFrom::Computer
        },
    }
}

/// `followed` as the words name it: an agent's row can say that its new chats get at least a level
/// of its own (agents/permission_level.rs).
fn shown(rows: &[Value], agent_id: &str, followed: Followed) -> Followed {
    match PermissionLevel::parse(agent_text(rows, agent_id, AGENT_LEAST_LEVEL_KEY)) {
        Some(level) if followed.from != FollowedFrom::Agent && level > followed.level => Followed {
            level,
            from: FollowedFrom::Agent,
        },
        _ => followed,
    }
}

/// The four-word approval nearest to `level`, for what knows only those.
fn approval_word(level: PermissionLevel) -> &'static str {
    match level {
        PermissionLevel::AskEverything => "ask",
        PermissionLevel::AskRisky => "auto",
        PermissionLevel::SkipPermissions => "full",
    }
}

/// What a GBot that follows starts at now, with the agents it was read from.
fn read_followed(
    db: &Connection,
    repository: &DomainRepository<'_>,
    bot: &Bot,
) -> Result<(Followed, Vec<Value>), DomainStateError> {
    let settings = crate::agents::read_agent_settings(db)?;
    let project = super::project::bot_project(repository, bot)?.unwrap_or(Value::Null);
    let rows = super::session::bot_agent_rows(repository)?;
    let followed = followed_level(&settings, &project, &rows, &bot.agent_id);
    Ok((followed, rows))
}

/// What the computer (or the GBot's project) lets a GBot that follows it do now.
pub(crate) fn followed_now(
    db: &Connection,
    repository: &DomainRepository<'_>,
    bot: &Bot,
) -> Result<PermissionLevel, DomainStateError> {
    read_followed(db, repository, bot).map(|(followed, _)| followed.level)
}

/// [`bot_summary`] with the level its new chats run at. `approval` stays one of the four words
/// older apps know; `followsLevel` says it is the computer's, and `followedLevel` (its words in
/// `followedLevelLabel`) is what following means right now, also for a GBot with its own level.
/// `followedFrom` is `agent`, `project` or `computer`: whose level that is.
pub(crate) fn summary_with_level(
    db: &Connection,
    repository: &DomainRepository<'_>,
    bot: &Bot,
) -> Value {
    let mut summary = bot_summary(bot);
    if let Ok((followed, rows)) = read_followed(db, repository, bot) {
        let Followed { level, from } = shown(&rows, &bot.agent_id, followed);
        if bot.approval == FOLLOW {
            summary["approval"] = json!(approval_word(level));
        }
        summary["followedLevel"] = json!(level.as_str());
        summary["followedLevelLabel"] = json!(level.label());
        summary["followedFrom"] = json!(from.as_str());
    }
    summary
}
