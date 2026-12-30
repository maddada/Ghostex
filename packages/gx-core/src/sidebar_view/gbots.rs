//! The rail's GBots space: each GBot's project (`gbotsBot` on the project row) is drawn as the
//! bot's row, with its chats folding under it like a project's sessions, and never in Ghostex AI's
//! group or the Bots space.
//!
//! CDXC:GBots 2026-12-30 DECISION:
//! User: "i want grok bots to be placed anywhere in any space", "by default when created they should be placed in the home space", "if i chatted with 1 we show it in the favoritres" (the star), "this way we can take away gbots from the rail". Then, of how they look there (Q4034 C, Q4035 B): a bot is a heading like a project's with its face in the project's tile, and its last message is the row under it. So a bot's group is in the lists too: in the Space that names its project, in Home while none does ([`bot_stands_at_home`]), among the projects in the user's own order ([`among_projects`]), and under the star by [`super::active_projects::bot_keeps_active`]. This supersedes "never in the projects list, a Space" of 2026-12-10; the bots' own list stays as All GBots.
//!
//! The bot groups are ordinary project groups (built, focused, counted and walked like any), so a
//! bot chat's row, menu, status and next/previous order come for free; only where they are drawn
//! differs: alone, in `SidebarMode::Gbots`, pinned bots first, then the rest by their latest
//! message, then each department.
//!
//! CDXC:GBots 2026-12-10 DECISION:
//! User (Q1210 "Own space on the rail", Q1211 "Friendly rows", Q1214 departments kept): GBots leave Ghostex AI for their own space: the rail's GBots button puts the sidebar in [`SidebarMode::Gbots`], which lists only the bots, as friendly rows (face, name, last message, time, unread). Pinned bots come first, then the bots of no department by their latest message, then each department under a small heading with its lead first (a crown), the rest by latest message. Supersedes the 2026-11-09 Q2101 A placement "under Chief of Staff in Main Hub".
//! SEE-ALSO: server/src/gbots/look.rs (`face`, `pinned`, `main`, `lastMessage`), apps/desktop/src/app/native_sidebar/gbots_rows.rs (the renderer), apps/mobile/app/src/contract/gbots.ts (the phone's same space).

use ghostex_gx_protocol::presentation::{PresentationGbotsBot, PresentationProject};

use super::spaces::{space_claims_project, SpacesState};
use crate::keys::{MachineId, ProjectKey};
use crate::presentation_store::PresentationStore;

/// The GBots space's list: the bot groups, pinned first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GbotsSectionView {
    /// Empty: the space is drawn alone, in no home group (kept for the fold keys).
    pub home_group_id: String,
    /// The heading's fold key in `collapsedGroupsById` (`ToggleGroupCollapsed`).
    pub storage_id: String,
    pub collapsed: bool,
    /// Every bot group, in drawing order; their rows are drawn only while `collapsed` is off.
    pub group_ids: Vec<String>,
    /// The pinned bots, drawn first under a Pinned heading, by latest message.
    pub pinned_group_ids: Vec<String>,
    /// The bots of no department that are not pinned, by latest message.
    pub loose_group_ids: Vec<String>,
    /// The departments, each a sub-heading over its bots.
    pub departments: Vec<GbotsDepartmentView>,
}

/// One department's sub-heading under the GBots heading, and its bots.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GbotsDepartmentView {
    pub department_id: String,
    pub name: String,
    /// A Ghostex icon name, when the department has one.
    pub icon: Option<String>,
    /// Its fold key in `collapsedGroupsById` (`ToggleGroupCollapsed`).
    pub storage_id: String,
    pub collapsed: bool,
    /// Its bots that are not pinned, the lead first, then by latest message.
    pub group_ids: Vec<String>,
}

/// The fold key of a department's sub-heading under the GBots heading of `home_group_id`.
pub fn gbots_department_storage_id(home_group_id: &str, department_id: &str) -> String {
    format!("gbots-department:{home_group_id}:{department_id}")
}

/// The fold key of the GBots heading of `home_group_id`.
pub fn gbots_section_storage_id(home_group_id: &str) -> String {
    format!("gbots:{home_group_id}")
}

/// GBots' projects in drawing order, as `ghostex gbots list` orders them: the bots of no
/// department by name, then each department (its order, then its name) with its lead first.
pub(crate) fn order_gbot_projects(projects: Vec<&PresentationProject>) -> Vec<String> {
    let mut projects = projects;
    projects.sort_by_key(|project| {
        let bot = project.gbots_bot.as_ref();
        (bot.map(department_key), project.project_id.clone())
    });
    projects
        .into_iter()
        .map(|project| project.project_id.clone())
        .collect()
}

/// Where a bot stands in All GBots before its latest message is asked.
pub(crate) fn department_key(bot: &PresentationGbotsBot) -> impl Ord {
    let name = bot.department_name.as_deref().unwrap_or_default();
    (
        bot.department_id.is_some(),
        bot.department_order,
        name.to_lowercase(),
        bot.department_id.clone().unwrap_or_default(),
        !bot.is_lead,
        bot.name.to_lowercase(),
    )
}

/// The bots of a list put among its `projects` (in order, worktrees under theirs): each where the
/// user dropped it, by its place in the saved order. A bot nobody has dropped anywhere leads, the
/// pinned ones first and then the newest, so a new bot is at the top of Home and no message moves
/// one. `place` is a project's place in the saved order; `is_nested` says it is a worktree, which
/// nothing goes in front of.
pub(crate) fn among_projects(
    projects: &[String],
    bots: Vec<&PresentationProject>,
    place: impl Fn(&str) -> Option<usize>,
    is_nested: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut placed: Vec<(usize, &str)> = Vec::new();
    let mut new: Vec<&PresentationProject> = Vec::new();
    for bot in bots {
        match place(&bot.project_id) {
            Some(at) => placed.push((at, &bot.project_id)),
            None => new.push(bot),
        }
    }
    new.sort_by_key(|project| {
        let pinned = project.gbots_bot.as_ref().is_some_and(|bot| bot.pinned);
        let made = std::cmp::Reverse(project.created_at.clone().unwrap_or_default());
        (!pinned, made, project.project_id.clone())
    });
    placed.sort_unstable();
    let mut placed = placed.into_iter().peekable();
    let mut order: Vec<String> = new.iter().map(|bot| bot.project_id.clone()).collect();
    for project in projects {
        if !is_nested(project) {
            let at = place(project).unwrap_or(usize::MAX);
            while let Some((_, bot)) = placed.next_if(|(bot_at, _)| *bot_at < at) {
                order.push(bot.to_string());
            }
        }
        order.push(project.clone());
    }
    order.extend(placed.map(|(_, bot)| bot.to_string()));
    order
}

/// How the saved project order names a bot the user put somewhere: `gbot:` before the id a project
/// is named by. Until bots stood among the projects, every drag of a project saved the bots after
/// all of them, by their plain ids, which nobody had asked for; those say nothing. A version that
/// doesn't know the prefix finds no such project and passes over it.
const PLACED_BOT: &str = "gbot:";

/// How the saved order names a project.
pub(crate) fn place_name(is_gbot: bool, project_id: &str) -> String {
    match is_gbot {
        true => format!("{PLACED_BOT}{project_id}"),
        false => project_id.to_string(),
    }
}

/// Whether the user put a bot somewhere among the projects: its place is in the order of its own
/// computer, or in this one's by a drag in the list of all of them.
pub(crate) fn has_place(store: &PresentationStore, bot: &ProjectKey) -> bool {
    let placed = |machine: &MachineId, project_id: &str| {
        let entry = store.machine(machine);
        let groups = entry.and_then(|entry| entry.side_state().workspace_groups.as_ref());
        groups.is_some_and(|groups| groups.project_order.contains(&place_name(true, project_id)))
    };
    placed(&bot.machine, &bot.project_id)
        || placed(&MachineId::Local, &bot.to_workspace_project_id())
}

/// The project a name of the saved order stands for.
pub(crate) fn project_of_place(name: &str) -> &str {
    name.strip_prefix(PLACED_BOT).unwrap_or(name)
}

/// Whether a bot is at Home: no Space names its project or the collection it is in.
pub(crate) fn bot_stands_at_home(
    spaces: &SpacesState,
    project_id: &str,
    collection_id: Option<&str>,
) -> bool {
    !(spaces.ordered().into_iter())
        .any(|space| space_claims_project(space, project_id, collection_id, None))
}

/// When a bot group last heard from its bot: the newest `lastMessage` time of its chats, else
/// their latest activity.
pub(crate) fn latest_ms(group: &super::view::GroupView) -> i64 {
    group
        .core
        .sessions
        .iter()
        .filter_map(|session| {
            session
                .row
                .gbots_last_message
                .as_ref()
                .and_then(|(_, at)| *at)
                .or(session.row.timing.last_interaction_ms)
        })
        .max()
        .unwrap_or_default()
}
