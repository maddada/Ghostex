//! The projects of Gx Air's sidebar and the chats that fold out under each.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User, on what the sidebar lists: every project with its coordinator, "sub coordinators" and then a few sessions with Show more; worker threads are never in it, and a project nobody wrote to for three days goes under Archived by itself.

use ghostex_gx_core::{GroupCore, NeedsYou, SessionRow};
use ghostex_gx_protocol::ProjectIconTile;

/// How long after the user's last message a project goes under Archived, until they pick another time.
pub const ARCHIVE_AFTER_DAYS: i64 = 3;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How soon after it was left a project that is due goes under Archived.
const LEFT_AFTER_MS: i64 = 60 * 1000;

/// How many of a project's sessions show before Show more.
pub const SESSIONS_SHOWN: usize = 3;

/// One project as a computer's list has it: its group and every row of it, before any filter.
pub struct AirSource<'a> {
    pub group: &'a GroupCore,
    pub rows: Vec<&'a SessionRow>,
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
}

impl AirProject {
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AirList {
    pub projects: Vec<AirProject>,
    pub archived: Vec<AirProject>,
    /// When a project goes under Archived with nothing else changing.
    pub next_change_ms: Option<i64>,
}

impl AirList {
    pub fn all(&self) -> impl Iterator<Item = &AirProject> {
        self.projects.iter().chain(&self.archived)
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
    chats.sort_by_key(|chat| std::cmp::Reverse(chat.last_at_ms));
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

/// The group a project's chats are listed under: a worktree's are its project's, and those of a
/// group the user made inside a project (it has no folder, and comes after its project) are too.
fn home_of(index: usize, sources: &[AirSource<'_>]) -> String {
    let own = sources[index].group;
    let group = sources[..=index]
        .iter()
        .rev()
        .map(|source| source.group)
        .find(|group| group.project_context.is_some())
        .unwrap_or(own);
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

/// `sources`: every project of every computer, in the sidebar's order.
/// `reading` is the project on screen: it doesn't go under Archived until the user leaves it.
/// `archive_after_days`: `None` archives nothing.
pub fn build(
    sources: &[AirSource<'_>],
    now_ms: i64,
    reading: Option<&str>,
    archive_after_days: Option<i64>,
) -> AirList {
    let archive_after = archive_after_days.unwrap_or(ARCHIVE_AFTER_DAYS) * DAY_MS;
    let mut projects: Vec<(AirProject, Vec<&SessionRow>)> = Vec::new();
    // Projects first, so a worktree that comes before its project still finds it.
    let homes = |own: bool| {
        sources
            .iter()
            .enumerate()
            .map(|(index, source)| (home_of(index, sources), source))
            .filter(move |(home, source)| (*home == source.group.group_id) == own)
            .filter(move |(_, source)| !own || is_project(source.group))
    };
    for (home, source) in homes(true) {
        let project = source.group.project_context.as_ref();
        projects.push((
            AirProject {
                group_id: home,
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
            },
            source.rows.clone(),
        ));
    }
    for (home, source) in homes(false) {
        if let Some((_, rows)) = projects
            .iter_mut()
            .find(|(known, _)| known.group_id == home)
        {
            rows.extend(source.rows.iter().copied());
        }
    }
    let mut list = AirList::default();
    for (mut project, rows) in projects {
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
        match wrote {
            _ if held || archive_after_days.is_none() => list.projects.push(project),
            Some(at) if at + archive_after > now_ms => {
                let ends = at + archive_after;
                list.next_change_ms = Some(list.next_change_ms.map_or(ends, |next| next.min(ends)));
                list.projects.push(project);
            }
            Some(_) if reading == Some(project.group_id.as_str()) => {
                let again = now_ms + LEFT_AFTER_MS;
                list.next_change_ms =
                    Some(list.next_change_ms.map_or(again, |next| next.min(again)));
                list.projects.push(project);
            }
            // A project without a chat is new or empty: it stays where the user put it.
            None => list.projects.push(project),
            Some(_) => list.archived.push(project),
        }
    }
    list.archived
        .sort_by_key(|project| std::cmp::Reverse(project.last_at_ms));
    list
}
