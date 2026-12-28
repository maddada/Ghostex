//! How much a GBot may do without asking: its own approval level, or the permission level of the
//! computer (or of its project), which a new GBot follows.
//!
//! CDXC:GBots 2026-12-25 DECISION:
//! User, about a chat of their GBot on a computer set to Skip permissions: "why this session was started on Ask mode and not skip permissions mode?? I didn't pcik this!!" A new GBot, on any agent, follows this computer's (or its project's) permission level as every other chat does, until the user gives it a level of its own. Supersedes the start levels of 2026-11-09 (Codex at Full, the others at Ask). GBots from before keep the level they have, because the saved data does not say whether the user picked it; Settings > Agent Permissions lists every GBot with a level of its own, and picking This computer's level there makes it follow (since 2026-12-28 it lists only what differs: CDXC:Permissions in apps/desktop/src/app/window/settings_modal/tabs/permissions/exceptions.rs).
//! CDXC:GBots 2026-12-25 WHY:
//! Letting a GBot do more stays the user's alone. Following counts as more than Ask, so only the owner's devices turn it on for a GBot that has its own level; an agent that moves a GBot to another agent never raises it (endpoint.rs `edit`). Chats of the GBot API always run at Ask, and the Day Watcher, which reads mail from strangers on a schedule with nobody watching, keeps its start level from before (day_watch/ops.rs).
//! SEE-ALSO: server/src/agents/permission_level.rs (the level a launch falls back to), server/src/acp/approval/level.rs `saved_level_counts` (Native chats that follow it), server/src/agents/launch_plan.rs (both kinds of launch), apps/desktop/src/app/window/gbot_settings_modal/model.rs and apps/mobile/app/src/contract/gbots.ts (the choices).

use ghostex_settings_catalog::permission_level::PermissionLevel;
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

/// The level a chat that follows the computer starts at on the agent of `rows` called `agent_id`:
/// the agent's own permission mode, a command that already runs without asking, else the level of
/// `project` or this computer, as for any chat.
fn followed_level(
    settings: &Map<String, Value>,
    project: &Value,
    rows: &[Value],
    agent_id: &str,
) -> PermissionLevel {
    let text = |key: &str| {
        rows.iter()
            .find(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id))
            .and_then(|row| row.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    if let Some(level) = PermissionLevel::of_accept_all_mode(text("acceptAllMode")) {
        return level;
    }
    if crate::agents::command_skips_asking(text("command")) {
        return PermissionLevel::SkipPermissions;
    }
    crate::agents::permission_level::launch_level(settings, project)
}

/// The four-word approval nearest to `level`, for what knows only those.
fn approval_word(level: PermissionLevel) -> &'static str {
    match level {
        PermissionLevel::AskEverything => "ask",
        PermissionLevel::AskRisky => "auto",
        PermissionLevel::SkipPermissions => "full",
    }
}

/// What the computer (or the GBot's project) lets a GBot that follows it do now.
pub(crate) fn followed_now(
    db: &Connection,
    repository: &DomainRepository<'_>,
    bot: &Bot,
) -> Result<PermissionLevel, DomainStateError> {
    let settings = crate::agents::read_agent_settings(db)?;
    let project = super::project::bot_project(repository, bot)?.unwrap_or(Value::Null);
    let rows = super::session::bot_agent_rows(repository)?;
    Ok(followed_level(&settings, &project, &rows, &bot.agent_id))
}

/// [`bot_summary`] with the level its new chats run at. `approval` stays one of the four words
/// older apps know; `followsLevel` says it is the computer's, and `followedLevel` (its words in
/// `followedLevelLabel`) is what following means right now, also for a GBot with its own level.
pub(crate) fn summary_with_level(
    db: &Connection,
    repository: &DomainRepository<'_>,
    bot: &Bot,
) -> Value {
    let mut summary = bot_summary(bot);
    if let Ok(level) = followed_now(db, repository, bot) {
        if bot.approval == FOLLOW {
            summary["approval"] = json!(approval_word(level));
        }
        summary["followedLevel"] = json!(level.as_str());
        summary["followedLevelLabel"] = json!(level.label());
    }
    summary
}
