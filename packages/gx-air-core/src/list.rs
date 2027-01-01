//! The groups of Gx Air's sidebar ("Bots mode"), their projects and the chats that fold out under
//! each.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User, on what the sidebar lists: every project with its coordinator, "sub coordinators" and then a few sessions with Show more; worker threads are never in it, and a project nobody wrote to for three days goes under Archived by itself.
//!
//! CDXC:GxAir 2026-12-30 DECISION:
//! User: "i want each space to be a group in the sidebar on the bots mode please so I can collapse groups easily", "gbots threads needs to be the top of those groups always", "also Ghostex AI sessions need to be top one in gbots". So GBots come first whatever the order of the Spaces, with Ghostex AI as its first row, then every Space in the Spaces' own order, then Other. GBots never go under Archived. Ghostex AI is one row here too (CDXC:Chief 2026-12-28 in gx-core chief.rs); its older chats that are still open, which the normal sidebar puts in Chats, come right under it.

use std::cmp::Reverse;

use ghostex_gx_core::{CHIEF_TITLE, GroupCore, NeedsYou, SessionRow, SpacePlace};
use ghostex_gx_protocol::ProjectIconTile;
use ghostex_gx_protocol::presentation::PresentationGbotsBot;

/// How long after the user's last message a project goes under Archived, until they pick another time.
pub const ARCHIVE_AFTER_DAYS: i64 = 3;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How soon after it was left a project that is due goes under Archived.
const LEFT_AFTER_MS: i64 = 60 * 1000;

/// How many of a project's sessions show before Show more.
pub const SESSIONS_SHOWN: usize = 3;

/// The group of GBots and Ghostex AI, by its key.
pub const GBOTS_GROUP: &str = "gbots";
/// The group of the projects in no Space.
pub const OTHER_GROUP: &str = "other";
/// The one group of projects while Spaces are off.
pub const PROJECTS_GROUP: &str = "projects";

/// The key of the group of a Space, or of the projects in none. A Space can have any id, those
/// above included.
pub fn group_of_space(space_id: Option<&str>) -> String {
    match space_id {
        Some(id) => format!("space:{id}"),
        None => OTHER_GROUP.to_string(),
    }
}

/// One project as a computer's list has it: its group and every row of it, before any filter.
pub struct AirSource<'a> {
    pub group: &'a GroupCore,
    pub rows: Vec<&'a SessionRow>,
    pub place: SpacePlace,
}

/// The one dot of a row, the most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AirDot {
    /// It asks the user something, or waits for their approval.
    NeedsYou,
    /// It finished and the user has not looked yet.
    New,
    Working,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AirChat {
    /// The row id a click opens (`combined-session:<project>:<session>`).
    pub row_id: String,
    pub title: String,
    pub dot: Option<AirDot>,
    /// Epoch milliseconds, for the row's time.
    pub last_at_ms: Option<i64>,
    pub last_message: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AirProject {
    pub group_id: String,
    pub title: String,
    pub icon_tile: Option<ProjectIconTile>,
    /// The colour chosen for its ghost.
    pub ghost_color: Option<String>,
    pub icon_data_url: Option<String>,
    /// The coordinator a click on the project opens.
    pub main: Option<AirChat>,
    pub coordinators: Vec<AirChat>,
    /// Every session of the user's own, the newest first.
    pub sessions: Vec<AirChat>,
    /// The chats nobody wrote in yet, by row id.
    pub drafts: Vec<String>,
    pub dot: Option<AirDot>,
    pub last_at_ms: Option<i64>,
    /// The other computer it is on, by name.
    pub computer: Option<String>,
    /// That computer is not connected, so the row draws faded.
    pub out_of_reach: bool,
    /// The GBot this is. Its main chat is `main`, its others are `sessions`.
    pub bot: Option<Box<PresentationGbotsBot>>,
}

impl AirProject {
    /// What its computer's list says of it, with no chat yet.
    fn empty(source: &AirSource<'_>) -> Self {
        let project = source.group.project_context.as_ref();
        Self {
            group_id: source.group.group_id.clone(),
            title: source.group.title.clone(),
            icon_tile: project.and_then(|project| project.icon_tile.clone()),
            ghost_color: project.and_then(|project| project.ghost_color.clone()),
            icon_data_url: project.and_then(|project| {
                project
                    .icon_data_url
                    .as_deref()
                    .or(project.discovered_icon_data_url.as_deref())
                    .map(str::to_string)
            }),
            main: None,
            coordinators: Vec::new(),
            sessions: Vec::new(),
            drafts: Vec::new(),
            dot: None,
            last_at_ms: None,
            computer: source
                .group
                .remote_machine
                .as_ref()
                .map(|machine| machine.machine_name.clone()),
            out_of_reach: source.group.is_stale,
            bot: None,
        }
    }

    /// The chat a click on the project opens: its main coordinator, else its newest chat.
    pub fn opens(&self) -> Option<&AirChat> {
        self.main
            .as_ref()
            .or_else(|| self.coordinators.first())
            .or_else(|| self.sessions.first())
    }

    /// The line under its name: what its main coordinator said last, else what the chat a click
    /// opens is called, when that is not the project's name again.
    pub fn line(&self) -> Option<&str> {
        let opens = self.opens()?;
        let title = Some(opens.title.as_str()).filter(|title| *title != self.title);
        opens.last_message.as_deref().or(title)
    }

    /// The dot of its own row: with its chats folded out below, each of them shows its own.
    pub fn row_dot(&self, folded_out: bool) -> Option<AirDot> {
        match folded_out {
            true => self.main.as_ref()?.dot,
            false => self.dot,
        }
    }

    pub fn holds(&self, row_id: &str) -> bool {
        self.main.iter().any(|chat| chat.row_id == row_id)
            || self.coordinators.iter().any(|chat| chat.row_id == row_id)
            || self.sessions.iter().any(|chat| chat.row_id == row_id)
    }
}

/// The projects of one Space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AirGroup {
    pub key: String,
    /// The Space's name; empty for [`OTHER_GROUP`] and [`PROJECTS_GROUP`], which the app names.
    pub name: String,
    pub projects: Vec<AirProject>,
    /// How many more of its projects are under Archived.
    pub archived: usize,
}

impl AirGroup {
    /// The dot of the folded group.
    pub fn dot(&self) -> Option<AirDot> {
        self.projects.iter().filter_map(|project| project.dot).min()
    }

    pub fn holds(&self, row_id: &str) -> bool {
        self.projects.iter().any(|project| project.holds(row_id))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AirList {
    /// This computer's Ghostex AI, once it was opened, and its older chats, the newest first.
    pub ai: Option<AirChat>,
    pub ai_chats: Vec<AirChat>,
    pub bots: Vec<AirProject>,
    /// Every group of projects, in the sidebar's order.
    pub groups: Vec<AirGroup>,
    pub archived: Vec<AirProject>,
    /// When a project goes under Archived with nothing else changing.
    pub next_change_ms: Option<i64>,
}

impl AirList {
    /// The projects, those under Archived last.
    pub fn projects(&self) -> impl Iterator<Item = &AirProject> {
        let shown = self.groups.iter().flat_map(|group| &group.projects);
        shown.chain(&self.archived)
    }

    /// The projects, then the GBots.
    pub fn all(&self) -> impl Iterator<Item = &AirProject> {
        self.projects().chain(&self.bots)
    }

    /// Ghostex AI's chats, the one its row opens first.
    pub fn ai_chats(&self) -> impl Iterator<Item = &AirChat> {
        self.ai.iter().chain(&self.ai_chats)
    }

    /// The dot of GBots while it is folded.
    pub fn bots_dot(&self) -> Option<AirDot> {
        let ai = self.ai_chats().filter_map(|chat| chat.dot);
        ai.chain(self.bots.iter().filter_map(|bot| bot.dot)).min()
    }

    pub fn bots_hold(&self, row_id: &str) -> bool {
        self.ai_chats().any(|chat| chat.row_id == row_id)
            || self.bots.iter().any(|bot| bot.holds(row_id))
    }
}

fn dot(row: &SessionRow) -> Option<AirDot> {
    match row.needs_you() {
        Some(NeedsYou::Approval | NeedsYou::Question) => Some(AirDot::NeedsYou),
        Some(NeedsYou::Attention) => Some(AirDot::New),
        None if row.has_failed() => Some(AirDot::NeedsYou),
        None if row.activity == "working" => Some(AirDot::Working),
        None => None,
    }
}

fn chat(row: &SessionRow) -> AirChat {
    AirChat {
        row_id: row.sidebar_session_id.clone(),
        title: row.display_title.clone(),
        dot: dot(row),
        last_at_ms: row
            .last_message
            .as_ref()
            .and_then(|(_, at)| *at)
            .or(row.timing.last_interaction_ms)
            .or(row.timing.created_ms),
        last_message: row.last_message.as_ref().map(|(text, _)| text.clone()),
    }
}

/// Every coordinator counts, also one that another coordinator leads.
fn is_coordinator(row: &SessionRow) -> bool {
    row.is_coordinator && !row.is_borrowed_thread()
}

fn is_session(row: &SessionRow) -> bool {
    !row.is_coordinator && !row.is_browser && !row.is_draft && row.is_users_own()
}

fn newest_first(chats: &mut [AirChat]) {
    chats.sort_by_key(|chat| Reverse(chat.last_at_ms));
}

/// What a GBot's row and dot are drawn from: every chat of it but another computer's.
fn is_bots_chat(row: &SessionRow) -> bool {
    !row.is_browser && !row.is_draft && !row.is_borrowed_thread() && !row.is_worker()
}

/// A chat of a GBot, whose last message is kept apart from a coordinator's.
fn bots_chat(row: &SessionRow) -> AirChat {
    let mut chat = chat(row);
    if let Some((text, at)) = &row.gbots_last_message {
        chat.last_message = Some(text.clone());
        chat.last_at_ms = at.or(chat.last_at_ms);
    }
    chat
}

/// The GBots in the order of the GBots view: the pinned ones, those of no department, then each
/// department with its lead first, each by its latest message.
/// SEE-ALSO: packages/gx-core/src/sidebar_view/assemble.rs (`gbots_section`).
fn bots(sources: &[AirSource<'_>]) -> Vec<AirProject> {
    let mut bots: Vec<AirProject> = Vec::new();
    for source in sources {
        let Some(bot) = (source.group.project_context.as_ref()).and_then(|own| own.gbot.as_ref())
        else {
            continue;
        };
        let chats = || source.rows.iter().filter(|row| is_bots_chat(row));
        let main = chats()
            .find(|row| row.gbots_main)
            .or_else(|| chats().next());
        let main_id = main.map(|row| row.sidebar_session_id.as_str());
        let mut project = AirProject::empty(source);
        project.title = bot.name.clone();
        project.main = main.map(|row| bots_chat(row));
        project.sessions = chats()
            .filter(|row| Some(row.sidebar_session_id.as_str()) != main_id)
            .map(|row| bots_chat(row))
            .collect();
        newest_first(&mut project.sessions);
        project.dot = chats().filter_map(|row| dot(row)).min();
        project.last_at_ms = (project.main.iter().chain(&project.sessions))
            .filter_map(|chat| chat.last_at_ms)
            .max();
        project.bot = Some(Box::new(bot.clone()));
        bots.push(project);
    }
    bots.sort_by_cached_key(|project| {
        let bot = project.bot.as_deref();
        let department = bot
            .filter(|bot| !bot.pinned)
            .and_then(|bot| Some((bot, bot.department_id.as_ref().filter(|id| !id.is_empty())?)));
        let place = department.map(|(bot, id)| {
            let name = bot.department_name.as_deref().unwrap_or_default();
            (bot.department_order, name.to_lowercase(), id.clone())
        });
        let leads = department.is_some_and(|(bot, _)| bot.is_lead);
        let pinned = bot.is_some_and(|bot| bot.pinned);
        (!pinned, place, !leads, Reverse(project.last_at_ms))
    });
    bots
}

/// Ghostex AI's older chats that are still open. gx-core leaves its group the one row and puts
/// them with the chats without a project, where only their own project tells them apart.
fn ai_chats(sources: &[AirSource<'_>]) -> Vec<AirChat> {
    let mut chats: Vec<AirChat> = sources
        .iter()
        // Another computer's Ghostex AI has no row here, so its older chats have none either.
        .filter(|source| source.group.remote_machine.is_none())
        .filter_map(|source| Some((source, source.group.project_context.as_ref()?)))
        .filter(|(_, own)| own.is_home || own.is_no_project)
        .flat_map(|(source, own)| source.rows.iter().map(move |row| (own, row)))
        .filter(|(own, row)| {
            let project = row.key.as_ref().map(|key| &key.project_id);
            own.is_home || project.is_some_and(|project| *project != own.project_id)
        })
        .map(|(_, row)| row)
        .filter(|row| !row.is_chief && !row.is_autopilot_supervisor && !row.is_draft)
        .filter(|row| !row.is_browser && row.is_users_own())
        .map(|row| chat(row))
        .collect();
    newest_first(&mut chats);
    chats
}

/// Main Hub, the chats without a project, GBots and Hermes bots are no projects.
fn is_project(group: &GroupCore) -> bool {
    group.project_context.as_ref().is_some_and(|project| {
        !project.is_home
            && !project.is_no_project
            && project.gbot.is_none()
            && project.bot_profile.is_none()
    })
}

/// The project or worktree a group is of: a group the user made inside one has no folder, and comes
/// after it.
fn owner<'a, 'b>(index: usize, sources: &'b [AirSource<'a>]) -> &'b AirSource<'a> {
    let mut before = sources[..=index].iter().rev();
    before
        .find(|source| source.group.project_context.is_some())
        .unwrap_or(&sources[index])
}

/// The group a project's chats are listed under: a worktree's are its project's, and those of a
/// group the user made inside a project are too.
fn home_of(index: usize, sources: &[AirSource<'_>]) -> String {
    let group = owner(index, sources).group;
    let parent = group
        .project_context
        .as_ref()
        .and_then(|project| project.worktree.as_ref())
        .map(|worktree| worktree.parent_project_id.as_str());
    let same_computer = |other: &GroupCore| {
        other
            .remote_machine
            .as_ref()
            .map(|machine| &machine.machine_id)
            == group
                .remote_machine
                .as_ref()
                .map(|machine| &machine.machine_id)
    };
    parent
        .and_then(|parent| {
            sources.iter().find(|source| {
                let project = source.group.project_context.as_ref();
                project.is_some_and(|project| project.project_id == parent)
                    && same_computer(source.group)
            })
        })
        .map_or_else(
            || group.group_id.clone(),
            |source| source.group.group_id.clone(),
        )
}

/// The group a project is drawn in.
fn place_of(source: &AirSource<'_>, spaces: bool) -> String {
    match &source.place {
        _ if !spaces => PROJECTS_GROUP.to_string(),
        SpacePlace::Space(id) => group_of_space(Some(id)),
        SpacePlace::Other | SpacePlace::LeftOut => group_of_space(None),
    }
}

/// The groups that show without a project too: every Space, or the one of all projects. Other
/// shows once something is in it.
fn groups(spaces: Option<&[(String, String)]>) -> Vec<AirGroup> {
    let Some(spaces) = spaces else {
        return vec![AirGroup {
            key: PROJECTS_GROUP.to_string(),
            ..AirGroup::default()
        }];
    };
    let group = |(id, name): &(String, String)| AirGroup {
        key: group_of_space(Some(id)),
        name: name.clone(),
        ..AirGroup::default()
    };
    spaces.iter().map(group).collect()
}

/// `sources`: every project of every computer, in the sidebar's order.
/// `spaces`: the id and name of every Space that shows, in order; `None` while Spaces are off.
/// `gbots`: whether GBots are on here; another computer sends its own either way.
/// `reading` is the project on screen: it doesn't go under Archived until the user leaves it.
/// `archive_after_days`: `None` archives nothing.
pub fn build(
    sources: &[AirSource<'_>],
    spaces: Option<&[(String, String)]>,
    gbots: bool,
    now_ms: i64,
    reading: Option<&str>,
    archive_after_days: Option<i64>,
) -> AirList {
    let archive_after = archive_after_days.unwrap_or(ARCHIVE_AFTER_DAYS) * DAY_MS;
    let mut projects: Vec<(AirProject, String, Vec<&SessionRow>)> = Vec::new();
    // Projects first, so a worktree that comes before its project still finds it.
    let homes = |own: bool| {
        sources
            .iter()
            .enumerate()
            // A worktree the user hid by itself takes its chats along.
            .filter(|(index, _)| owner(*index, sources).place != SpacePlace::LeftOut)
            .map(|(index, source)| (home_of(index, sources), source))
            .filter(move |(home, source)| (*home == source.group.group_id) == own)
            .filter(move |(_, source)| !own || is_project(source.group))
    };
    for (_, source) in homes(true) {
        projects.push((
            AirProject::empty(source),
            place_of(source, spaces.is_some()),
            source.rows.clone(),
        ));
    }
    for (home, source) in homes(false) {
        if let Some((_, _, rows)) = projects
            .iter_mut()
            .find(|(known, _, _)| known.group_id == home)
        {
            rows.extend(source.rows.iter().copied());
        }
    }
    let ai = sources
        .iter()
        .filter(|source| source.group.remote_machine.is_none())
        .flat_map(|source| &source.rows)
        .find(|row| row.is_chief);
    let mut list = AirList {
        ai: ai.map(|row| AirChat {
            title: CHIEF_TITLE.to_string(),
            ..chat(row)
        }),
        ai_chats: ai_chats(sources),
        bots: match gbots {
            true => bots(sources),
            false => Vec::new(),
        },
        groups: groups(spaces),
        ..AirList::default()
    };
    for (mut project, key, rows) in projects {
        let main = rows
            .iter()
            // Each computer's copy of a project is a project of its own here.
            .find(|row| is_coordinator(row) && row.is_computers_main);
        let main_id = main.map(|row| row.sidebar_session_id.as_str());
        project.main = main.map(|row| chat(row));
        project.coordinators = rows
            .iter()
            .filter(|row| is_coordinator(row) && Some(row.sidebar_session_id.as_str()) != main_id)
            .map(|row| chat(row))
            .collect();
        project.sessions = rows
            .iter()
            .filter(|row| is_session(row))
            .map(|row| chat(row))
            .collect();
        project.drafts = rows
            .iter()
            .filter(|row| row.is_draft)
            .map(|row| row.sidebar_session_id.clone())
            .collect();
        newest_first(&mut project.coordinators);
        newest_first(&mut project.sessions);
        let own = || {
            rows.iter()
                .filter(|row| is_coordinator(row) || is_session(row))
        };
        project.dot = own().filter_map(|row| dot(row)).min();
        project.last_at_ms = project
            .main
            .iter()
            .chain(&project.coordinators)
            .chain(&project.sessions)
            .filter_map(|chat| chat.last_at_ms)
            .max();
        let held =
            project.dot.is_some() || own().any(|row| row.is_pinned || row.has_background_work);
        // An older chat may not know when the user wrote last; its last activity stands in.
        let wrote = own()
            .filter_map(|row| row.user_wrote_ms().or(row.timing.last_interaction_ms))
            .max();
        let index = match list.groups.iter().position(|group| group.key == key) {
            Some(index) => index,
            None => {
                list.groups.push(AirGroup {
                    key,
                    ..AirGroup::default()
                });
                list.groups.len() - 1
            }
        };
        let group = &mut list.groups[index];
        match wrote {
            _ if held || archive_after_days.is_none() => group.projects.push(project),
            Some(at) if at + archive_after > now_ms => {
                let ends = at + archive_after;
                list.next_change_ms = Some(list.next_change_ms.map_or(ends, |next| next.min(ends)));
                group.projects.push(project);
            }
            Some(_) if reading == Some(project.group_id.as_str()) => {
                let again = now_ms + LEFT_AFTER_MS;
                list.next_change_ms =
                    Some(list.next_change_ms.map_or(again, |next| next.min(again)));
                group.projects.push(project);
            }
            // A project without a chat is new or empty: it stays where the user put it.
            None => group.projects.push(project),
            Some(_) => {
                group.archived += 1;
                list.archived.push(project);
            }
        }
    }
    list.groups
        .retain(|group| group.key != OTHER_GROUP || !group.projects.is_empty());
    list.archived
        .sort_by_key(|project| Reverse(project.last_at_ms));
    list
}

#[cfg(test)]
#[path = "list_tests.rs"]
mod tests;
