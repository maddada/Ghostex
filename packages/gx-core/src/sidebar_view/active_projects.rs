//! Active projects: the star tile first in the Spaces row, a view that lists the projects being
//! worked on from every Space in one list.
//!
//! CDXC:Spaces 2026-11-12 DECISION:
//! User: "i wanna add a feature called 'active projects' and it should just show the projects that i'm actively working on from all spaces in 1 place so i can jump between them easily without switching spaces". Then, on the design page: a project is active while a session of it works, waits on the user or still runs something in the background, or was used in the last 8 hours (Q2651 B, no pins); the list is flat, in the Spaces row's order and each Space's own project order, with no Space headers (Q2652 D); a project row is the one its own Space draws, unfolded with every session (Q2653 A); a project leaves the list as soon as neither rule holds, with no fade (Q2654 A); and it works in the Project and the Unified sidebar, across every connected computer (Q2655 A). The project holding the session open now always stays, so opening a session from the list never makes it vanish under the pointer; in Ghostex Flow one the user only swiped to stays as its folded header alone, while they are there (CDXC:Islands 2026-12-28 in inputs.rs `OpenedLast`). Selecting it never moves another Space's selection, and opening a session from it keeps it selected.
//!
//! CDXC:Spaces 2026-12-28 DECISION:
//! User: "also please let's remove from "active" space old projects if possible even if they have pings/etc". A session that waits on the user keeps its project for 24 hours from when it began to wait or was last used, whichever is later, also while something it started (a dev server) still runs in the background; one that works, or waits for nothing and still runs something in the background, keeps it with no end. Only this list drops the project: the wait stays in the Inbox, on the project itself and on its own Space's tile. Supersedes the part of 2026-11-12 where a waiting session kept its project with no end.
//!
//! CDXC:Spaces 2026-12-30 DECISION:
//! User, of a phone screenshot with a parent folder without a chat, the agents' work folder twice and a folder of Ghostex's own data in it: "Why do i see all this crap here fam / These aren't active projects...". A project is listed only for a chat the list draws in it, so never with nothing to open. A chat an agent started (a coordinator's thread, a subworker) counts for the project of the coordinator it is drawn under; the project it works in it keeps only while it works, or like any chat once the user wrote in it, and never one with nothing else to open. Agents' work folders and Ghostex's own folders (`is_agents_folder`) count only for a chat the user wrote in (sent through Ghostex: what is typed into an agent's terminal is not recorded). What Ghostex AI started, on any computer, is the user's own request and counts like the user's chats, and so does an agent's chat that waits on the user with no coordinator in the list to show it. The project of the open session stays, as before. Narrows 2026-11-12, where any session kept its project.
//!
//! CDXC:Spaces 2026-12-31 DECISION:
//! User: "On Active Spaces, I want to show no project if there's a recent project there. Also, Gbots: if there is a Gbot that is recent, like the others we showed in active, okay? Last thing, Ghostex AI: if there is a recent conversation with it, it shows as active also. … on the phone and pc". So Chats and Ghostex AI's row stand here as in Home, by the times above, and a GBot by [`bot_keeps_active`]; they stay in Home too. Ghostex AI's one row is here for a recent chat with any computer's Ghostex AI, an earlier one included (`one_ghostex_ai_row` in chief.rs).
//! SEE-ALSO: apps/mobile/app/src/spaces/activeProjects.ts (the phone's twin), packages/settings-catalog/src/spaces.rs (`ACTIVE_PROJECTS_KEY`), assemble.rs (the list), unified_sidebar/build.rs (the Unified scope), apps/desktop/src/app/native_sidebar/active_projects.rs (the star tile).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ghostex_gx_protocol::presentation::PresentationGbotsBot;

use crate::keys::{ProjectKey, SessionKey};
use crate::presentation_store::PresentationStore;

use super::inputs::{SidebarInputs, LOCAL_MACHINE_ID};
use super::projects::normalize_worktree;
use super::text::parse_iso_ms;
use super::view::SessionRow;

/// The reserved Space id the Active projects tile selects. No saved Space can take it: a Space id
/// is made by the Space editor, never typed.
pub const ACTIVE_SPACE_ID: &str = "active";

/// What the tile and the Unified empty list call it.
pub const ACTIVE_SPACE_LABEL: &str = "Active projects";

/// The star the tile draws (`star-filled.svg`) and its colour, the menus' star yellow.
pub const ACTIVE_SPACE_ICON: &str = "starFilled";
pub const ACTIVE_SPACE_COLOR: &str = "#e8b931";

/// How long a project stays active after it was last used.
pub const ACTIVE_RECENT_MS: i64 = 8 * 60 * 60 * 1000;

/// How long a session that waits on the user keeps its project active.
pub const ACTIVE_WAITING_MS: i64 = 24 * 60 * 60 * 1000;

/// Whether `row` keeps its project in Active projects at `now_ms`, and when that ends because time
/// passes alone (`None` while it works, which only a store change ends).
pub(crate) fn row_keeps_active(row: &SessionRow, now_ms: u64) -> (bool, Option<u64>) {
    if row.is_browser {
        return (false, None);
    }
    if row.activity == "working" {
        return (true, None);
    }
    let ends = if row.needs_you().is_some() {
        [
            row.timing.waiting_since_ms,
            row.timing.last_interaction_ms,
            row.user_wrote_ms(),
        ]
        .into_iter()
        .flatten()
        .max()
        .map(|at| at + ACTIVE_WAITING_MS)
    } else if row.shows_background_work() {
        return (true, None);
    } else {
        row.timing
            .last_interaction_ms
            .map(|at| at + ACTIVE_RECENT_MS)
    };
    match ends {
        Some(ends) if ends > now_ms as i64 => (true, u64::try_from(ends).ok()),
        _ => (false, None),
    }
}

/// [`row_keeps_active`] for a chat of a GBot, which works for itself too: only what the user wrote
/// brings a bot here, never a routine of its own (Q4028, "if i chatted with 1 we show it"). The
/// times are a project's, counted from that message.
pub(crate) fn bot_keeps_active(
    bot: &PresentationGbotsBot,
    row: &SessionRow,
    now_ms: u64,
) -> Option<u64> {
    let busy =
        row.activity == "working" || row.needs_you().is_some() || row.shows_background_work();
    let room = match busy {
        true => ACTIVE_WAITING_MS,
        false => ACTIVE_RECENT_MS,
    };
    let left = bot.left_active_at.as_deref().and_then(parse_iso_ms);
    let wrote = row
        .user_wrote_ms()
        .filter(|at| left.is_none_or(|left| *at > left))?;
    let ends = wrote + room;
    u64::try_from(ends).ok().filter(|ends| *ends > now_ms)
}

/// The end of a project that no clock takes out of the list.
pub(crate) const NO_END: u64 = u64::MAX;

/// What the rule reads of every computer's store rather than of the rows a list draws: with
/// computers combined the other computers' Ghostex AI rows are left out (`one_ghostex_ai_row`), and
/// one entry can hold clones in several folders (`merged.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveFacts {
    /// Every computer's Ghostex AI.
    ghostex_ai: BTreeSet<SessionKey>,
    /// The chats a Ghostex AI has on another computer, whose rows name no `coordinator_parent`.
    asked_elsewhere: BTreeSet<SessionKey>,
    /// The projects in an agents' folder ([`is_agents_folder`]). A worktree counts as the project it
    /// belongs to, wherever agents put its folder.
    agents_folders: BTreeSet<ProjectKey>,
}

impl ActiveFacts {
    pub(crate) fn from_store(store: &PresentationStore) -> Self {
        let mut facts = Self::default();
        for (machine, presentation) in store.machines() {
            let Some(loaded) = presentation.loaded() else {
                continue;
            };
            for project in loaded.projects() {
                if project.is_home || project.is_help_home || project.is_no_project {
                    continue;
                }
                let worktree = normalize_worktree(project.worktree.as_ref()).or_else(|| {
                    let domain = presentation.domain_project(&project.project_id)?;
                    normalize_worktree(domain.get("worktree"))
                });
                let path = match &worktree {
                    Some(worktree) => Some(worktree.parent_project_path.as_str()),
                    None => project.path.as_deref(),
                };
                if path.is_some_and(is_agents_folder) {
                    facts.agents_folders.insert(ProjectKey {
                        machine: machine.clone(),
                        project_id: project.project_id.clone(),
                    });
                }
            }
            for session in loaded.server_sessions().filter(|session| session.is_chief) {
                facts.ghostex_ai.insert(SessionKey {
                    machine: machine.clone(),
                    project_id: session.project_id.clone(),
                    session_id: session.session_id.clone(),
                });
                for thread in session.coordinator_remote_threads.iter().flatten() {
                    let (project_id, session_id) = (&thread.project_id, &thread.session_id);
                    facts.asked_elsewhere.extend(
                        store
                            .machine_for_server_session(&thread.server_id, project_id, session_id)
                            .map(|machine| SessionKey {
                                machine,
                                project_id: project_id.clone(),
                                session_id: session_id.clone(),
                            }),
                    );
                }
            }
        }
        facts
    }

    /// What several views know together. The Unified sidebar works a computer's view out again only
    /// for that computer's own changes, so one alone can miss a computer that loaded after it.
    pub(crate) fn of_all<'a>(views: impl Iterator<Item = &'a Self>) -> Self {
        let mut all = Self::default();
        for facts in views {
            all.ghostex_ai.extend(facts.ghostex_ai.iter().cloned());
            all.asked_elsewhere
                .extend(facts.asked_elsewhere.iter().cloned());
            all.agents_folders
                .extend(facts.agents_folders.iter().cloned());
        }
        all
    }

    /// Ghostex AI's threads stay in the project they work in (CDXC:Chief 2026-12-28 in chief.rs).
    fn started_by_ghostex_ai(&self, row: &SessionRow) -> bool {
        let is = |keys: &BTreeSet<SessionKey>, key: &Option<SessionKey>| {
            key.as_ref().is_some_and(|key| keys.contains(key))
        };
        is(&self.ghostex_ai, &row.coordinator_parent) || is(&self.asked_elsewhere, &row.key)
    }

    /// Whether the project `row` works in is an agents' folder.
    fn in_agents_folder(&self, row: &SessionRow) -> bool {
        let project = row.key.as_ref().map(SessionKey::project_key);
        project.is_some_and(|project| self.agents_folders.contains(&project))
    }
}

/// One group of the list, as the rule reads it.
pub(crate) struct ActiveGroup<'a> {
    /// Its project's group: its own id, or the one a user-made session group belongs to.
    pub(crate) owner: String,
    pub(crate) rows: Vec<&'a SessionRow>,
    /// The GBot it is the project of. A pinned one stays here.
    pub(crate) gbot: Option<&'a PresentationGbotsBot>,
}

/// What [`active_projects`] found.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ActiveProjects {
    /// The groups of the active projects, each with when the clock alone ends it ([`NO_END`]).
    pub(crate) until: BTreeMap<String, u64>,
    /// The threads listed in another project than their coordinator's, with the coordinator's
    /// group. Only the Unified sidebar has any: the Project sidebar moved them (thread_fold.rs).
    pub(crate) led_from: HashMap<SessionKey, String>,
}

/// The longest chain of openers a thread follows to its coordinator (thread_fold.rs `MAX_CHAIN`).
const MAX_CHAIN: usize = 4;

/// The projects of `groups` that are active at `now_ms`. `group_of` names the group that lists a
/// project.
pub(crate) fn active_projects(
    groups: &[ActiveGroup<'_>],
    facts: &ActiveFacts,
    group_of: &dyn Fn(&ProjectKey) -> String,
    now_ms: u64,
) -> ActiveProjects {
    let rows = || {
        let projects = groups.iter().filter(|group| group.gbot.is_none());
        projects.flat_map(|group| {
            let rows = group.rows.iter().filter(|row| !row.is_browser);
            rows.map(move |row| (group.owner.as_str(), *row))
        })
    };
    let listed: HashMap<&SessionKey, (&str, &SessionRow)> = rows()
        .filter_map(|(owner, row)| Some((row.key.as_ref()?, (owner, row))))
        .collect();
    let mut found = ActiveProjects::default();
    for bot in groups {
        let Some(gbot) = bot.gbot else {
            continue;
        };
        let rows = bot.rows.iter();
        let ends = match gbot.pinned {
            true => Some(NO_END),
            false => rows
                .filter_map(|row| bot_keeps_active(gbot, row, now_ms))
                .max(),
        };
        if let Some(ends) = ends {
            keep(&mut found.until, &bot.owner, ends);
        }
    }
    let mut with_chats: BTreeSet<&str> = BTreeSet::new();
    // What a thread says of the project it works in, which must have a chat of its own to open.
    let mut worked_in: Vec<(String, u64)> = Vec::new();
    for (owner, row) in rows() {
        let leader = leader_of(row, &listed);
        let drawn_in = leader.map_or(owner, |(group, _)| group);
        with_chats.insert(drawn_in);
        if let (true, Some(key)) = (drawn_in != owner, &row.key) {
            found.led_from.insert(key.clone(), drawn_in.to_string());
        }
        let wrote = row.user_wrote_ms().is_some();
        let as_any = match row_keeps_active(row, now_ms) {
            (true, ends) => Some(ends.unwrap_or(NO_END)),
            (false, _) => None,
        };
        let as_agents = match wrote {
            true => as_any,
            false => (row.activity == "working").then_some(NO_END),
        };
        let own = row.is_users_own() || facts.started_by_ghostex_ai(row);
        // With no coordinator in the list to show the wait, only its own project can.
        let asks = row.needs_user_only || row.has_question();
        let ends = match own || leader.is_some() || asks {
            true => as_any,
            false => as_agents,
        };
        // Each chat by the folder it is in: one entry can hold the user's folder and agents' clones.
        let top = leader.map_or(row, |(_, top)| top);
        if let Some(ends) = ends.filter(|_| wrote || !facts.in_agents_folder(top)) {
            keep(&mut found.until, drawn_in, ends);
        }
        if let (Some(ends), Some(_), Some(key)) = (as_agents, leader, &row.key) {
            let works_in = group_of(&key.project_key());
            if works_in != drawn_in && (wrote || !facts.in_agents_folder(row)) {
                worked_in.push((works_in, ends));
            }
        }
    }
    for (group, ends) in worked_in {
        if with_chats.contains(group.as_str()) {
            keep(&mut found.until, &group, ends);
        }
    }
    found
}

fn keep(until: &mut BTreeMap<String, u64>, group: &str, ends: u64) {
    match until.get_mut(group) {
        Some(known) => *known = ends.max(*known),
        None => {
            until.insert(group.to_string(), ends);
        }
    }
}

/// The coordinator the list draws `row` under, at the top of its tree, and that one's group.
fn leader_of<'a>(
    row: &SessionRow,
    listed: &HashMap<&SessionKey, (&'a str, &'a SessionRow)>,
) -> Option<(&'a str, &'a SessionRow)> {
    let mut leader = None;
    let mut at = row;
    for _ in 0..MAX_CHAIN {
        let next = (!at.is_only_linked())
            .then_some(at.coordinator_parent.as_ref())
            .flatten()
            .and_then(|parent| listed.get(parent).copied())
            .filter(|(_, parent)| parent.folds_threads());
        let Some(next) = next else {
            break;
        };
        leader = Some(next);
        at = next.1;
    }
    leader
}

/// Whether `path` is a folder agents or Ghostex keep their own files in, which nobody works in by
/// hand: anything in an `agent-work` folder (where agents are told to work), an agent's scratchpad,
/// and Ghostex's own data, state, cache and settings folders.
pub(crate) fn is_agents_folder(path: &str) -> bool {
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    let scratchpad = || {
        let agent = parts.iter().position(|part| part.starts_with("claude-"));
        agent.is_some_and(|at| parts[at..].contains(&"scratchpad"))
    };
    let ghostex = || {
        parts
            .windows(3)
            .any(|at| at[2] == "ghostex" && at[0] == ".local" && matches!(at[1], "share" | "state"))
            || parts
                .windows(2)
                .any(|at| at[1] == "ghostex" && matches!(at[0], ".cache" | ".config"))
    };
    parts.contains(&"agent-work") || scratchpad() || ghostex()
}

/// Whether the Project sidebar's list takes every machine's projects (`merged.rs`): always unless
/// Separate by machine, and with it while this computer's Active projects is selected, so the list
/// still spans every connected computer (Q2655 A). The machine tabs stay (assemble.rs).
pub fn project_list_merges_machines(inputs: &SidebarInputs) -> bool {
    !inputs.settings.separate_by_machine || active_projects_selected_here(inputs)
}

fn active_projects_selected_here(inputs: &SidebarInputs) -> bool {
    inputs.settings.active_projects
        && inputs.settings.sidebar_spaces_enabled
        && inputs.ui.selected_machine_id == LOCAL_MACHINE_ID
        && inputs
            .ui
            .collapse
            .selected_space_by_section
            .get(&inputs.ui.section_key())
            .map(String::as_str)
            == Some(ACTIVE_SPACE_ID)
}
