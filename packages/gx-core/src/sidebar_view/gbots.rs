//! The rail's GBots space: each GBot's project (`gbotsBot` on the project row) is drawn as the
//! bot's row, with its chats folding under it like a project's sessions, and never in the
//! projects list, a Space, Ghostex AI's group or the Bots space.
//!
//! The bot groups are ordinary project groups (built, focused, counted and walked like any), so a
//! bot chat's row, menu, status and next/previous order come for free; only where they are drawn
//! differs: alone, in `SidebarMode::Gbots`, pinned bots first, then the rest by their latest
//! message, then each department.
//!
//! CDXC:GBots 2026-12-10 DECISION:
//! User (Q1210 "Own space on the rail", Q1211 "Friendly rows", Q1214 departments kept): GBots leave Ghostex AI for their own space: the rail's GBots button puts the sidebar in [`SidebarMode::Gbots`], which lists only the bots, as friendly rows (face, name, last message, time, unread). Pinned bots come first, then the bots of no department by their latest message, then each department under a small heading with its lead first (a crown), the rest by latest message. Supersedes the 2026-11-09 Q2101 A placement "under Chief of Staff in Main Hub".
//! SEE-ALSO: server/src/gbots/look.rs (`face`, `pinned`, `main`, `lastMessage`), apps/desktop/src/app/native_sidebar/gbots_rows.rs (the renderer), apps/mobile/app/src/contract/gbots.ts (the phone's same space).

use ghostex_gx_protocol::presentation::PresentationProject;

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
        let department = bot.and_then(|bot| bot.department_id.as_ref());
        (
            department.is_some(),
            bot.map(|bot| bot.department_order).unwrap_or_default(),
            bot.and_then(|bot| bot.department_name.as_ref())
                .map(|name| name.to_lowercase())
                .unwrap_or_default(),
            department.cloned().unwrap_or_default(),
            !bot.is_some_and(|bot| bot.is_lead),
            bot.map(|bot| bot.name.to_lowercase()).unwrap_or_default(),
            project.project_id.clone(),
        )
    });
    projects
        .into_iter()
        .map(|project| project.project_id.clone())
        .collect()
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
