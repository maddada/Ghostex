//! Where a new session starts: the projects the New thread picker and the new chat's tray offer,
//! the machine each starts on, the project New session aims at, and the filter after it starts.

use std::collections::{BTreeMap, BTreeSet};

use crate::keys::MachineId;

use super::build::{machine_key, UnifiedFilter};
use super::repo::{
    merge_repo_identities, origin_keys_of, repo_identity, resolve_repo_identity, RepoIdentity,
};
use super::saved::RECENT_REPOS_MAX;

/// One project of one machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectChoiceInput {
    pub project_id: String,
    pub title: String,
    pub path: String,
    pub git_remote_origin_url: Option<String>,
    /// A worktree's parent checkout, which marks it as a worktree.
    pub worktree_parent_path: Option<String>,
    /// A worktree's branch, as gxserver recorded it (`worktree.branch`).
    pub worktree_branch: Option<String>,
    /// The project has an open session on this machine.
    pub has_sessions: bool,
    /// When a session of the project on this machine last came back to the user
    /// ([`session_activity_ms`]), the newest of them.
    pub last_activity_ms: Option<i64>,
}

/// When a session last did something that matters: its meaningful activity, else its last
/// activity, else its last update, as a sidebar row reads it.
pub fn session_activity_ms(session: &ghostex_gx_protocol::PresentationSession) -> Option<i64> {
    session
        .meaningful_activity_at
        .as_deref()
        .or(session.last_active_at.as_deref())
        .or(Some(session.updated_at.as_str()))
        .and_then(crate::sidebar_view::text::parse_iso_ms)
}

/// One machine and what it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnifiedChoiceMachineInput {
    pub machine: MachineId,
    pub label: String,
    /// A session can start there now. A machine that isn't connected keeps its chip, dimmed.
    pub connected: bool,
    pub projects: Vec<ProjectChoiceInput>,
}

/// One chip of a repository's row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedChoiceMachine {
    /// `local` for this computer.
    pub machine_id: String,
    pub label: String,
    pub connected: bool,
    pub project_id: String,
    /// The repository's other checkouts on this machine, its worktrees, A to Z: listed under the
    /// row in the project picker ([`project_picker_rows`]).
    pub worktrees: Vec<UnifiedChoiceWorktree>,
}

/// A worktree of a repository on one machine, as the project picker lists it under the
/// repository's row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedChoiceWorktree {
    /// Its own project, or empty for a worktree only the chat's worktree list knows (`key`).
    pub project_id: String,
    pub label: String,
    pub branch: Option<String>,
    /// gxserver's key for a worktree that is not a project yet (`/api/draftWorktree`'s
    /// `worktreeKey`): picking it picks it in the chat's Existing worktree list.
    pub key: Option<String>,
}

/// One row of the project list: a repository, with the machines that have it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedProjectChoice {
    pub repo_key: String,
    pub label: String,
    pub machines: Vec<UnifiedChoiceMachine>,
    /// Which machine the row starts on ([`default_machine`]).
    pub selected: usize,
    /// One of its machines has an open session; the list says "No sessions" otherwise.
    pub has_sessions: bool,
    /// One of the last projects a session was started in, listed first under Recent.
    pub recent: bool,
    /// What tells it from another row with the same name: `owner/repo`, or "no remote".
    pub detail: Option<String>,
}

impl UnifiedProjectChoice {
    pub fn selected_machine(&self) -> Option<&UnifiedChoiceMachine> {
        self.machines.get(self.selected)
    }

    /// The project `project_id` on `machine_id` is this repository there: the checkout its row
    /// points at or one of the worktrees listed under it.
    pub fn holds(&self, machine_id: &str, project_id: &str) -> bool {
        self.machines.iter().any(|machine| {
            machine.machine_id == machine_id
                && (machine.project_id == project_id
                    || machine
                        .worktrees
                        .iter()
                        .any(|worktree| worktree.project_id == project_id))
        })
    }
}

/// The project list's rows: recent projects first, newest first, then the rest A to Z.
///
/// CDXC:Sidebar 2026-11-03 DECISION:
/// User (Q1163 "we need A and also need C", Q1164, Q1165 "recent", Q1166 "listed", Q1167): "i want to go towards not separating projects by machines. i want to pick the project then pick which machine on the "New thread" page itself (default to the machine used last). right now we make the user pick the machine too much". So a repository on several machines is one row with no machine chips on it: the machine is picked afterwards, on the New thread picker's Run on row or the tray's machine chip. Recent projects (the last ones a session was started in) come first, then every other project A to Z, including projects with no open session, which say "No sessions" and are listed without touching the sidebar's filter. On each machine the row points at its main checkout: a worktree stands in only when that machine has nothing else of the repository. This supersedes Q848's machine chips on every row.
///
/// CDXC:Sidebar 2026-11-03 DECISION:
/// User, of the project list opening A to Z: "make the recent projects show up here at the top". Recent are the projects whose sessions came back to you most recently (`last_activity_ms`, newest first), so the list is useful before anything was started from the picker; the projects sessions were last started in from the picker (`recent_repos`) fill what is left, which keeps a project whose sessions were closed. At most [`RECENT_REPOS_MAX`].
pub fn unified_project_choices(
    machines: &[UnifiedChoiceMachineInput],
    last_machines: &BTreeMap<String, String>,
    recent_repos: &[String],
    current_machine: &str,
) -> Vec<UnifiedProjectChoice> {
    let mut by_repo: BTreeMap<String, UnifiedProjectChoice> = BTreeMap::new();
    // Each repository's newest session activity across its machines.
    let mut latest: BTreeMap<String, i64> = BTreeMap::new();
    // Every project's repository, merged across computers (`merge_repo_identities`).
    let identities: Vec<Vec<RepoIdentity>> = machines
        .iter()
        .map(|machine| {
            machine
                .projects
                .iter()
                .map(|project| {
                    repo_identity(
                        project.git_remote_origin_url.as_deref(),
                        &project.path,
                        project.worktree_parent_path.as_deref(),
                        &project.title,
                    )
                })
                .collect()
        })
        .collect();
    let merged = merge_repo_identities(identities.iter().flatten());
    for (machine, identities) in machines.iter().zip(&identities) {
        let machine_id = machine_key(&machine.machine);
        let origin_keys_here = origin_keys_of(identities, &merged);
        // Per repository: the first main checkout, else the first worktree, and whether any of
        // its projects on this machine has a session.
        let mut picks: BTreeMap<String, (&ProjectChoiceInput, String)> = BTreeMap::new();
        // Every worktree project of each repository here; the one the row points at is dropped.
        let mut worktrees: BTreeMap<String, Vec<&ProjectChoiceInput>> = BTreeMap::new();
        let mut with_sessions: BTreeSet<String> = BTreeSet::new();
        let mut activity: BTreeMap<String, i64> = BTreeMap::new();
        for (project, identity) in machine.projects.iter().zip(identities) {
            let repo = resolve_repo_identity(identity, &merged, &origin_keys_here);
            if project.has_sessions {
                with_sessions.insert(repo.key.clone());
            }
            if let Some(at) = project.last_activity_ms {
                let newest = activity.entry(repo.key.clone()).or_insert(at);
                *newest = (*newest).max(at);
            }
            if project.worktree_parent_path.is_some() {
                worktrees.entry(repo.key.clone()).or_default().push(project);
            }
            let replaces = picks.get(&repo.key).is_some_and(|(pick, _)| {
                pick.worktree_parent_path.is_some() && project.worktree_parent_path.is_none()
            });
            if replaces || !picks.contains_key(&repo.key) {
                picks.insert(repo.key, (project, repo.label));
            }
        }
        for (repo_key, (project, label)) in picks {
            let has_sessions = with_sessions.contains(&repo_key);
            let mut listed: Vec<UnifiedChoiceWorktree> = worktrees
                .remove(&repo_key)
                .unwrap_or_default()
                .into_iter()
                .filter(|worktree| worktree.project_id != project.project_id)
                .map(|worktree| UnifiedChoiceWorktree {
                    project_id: worktree.project_id.clone(),
                    label: worktree.title.clone(),
                    branch: worktree
                        .worktree_branch
                        .clone()
                        .filter(|branch| !branch.trim().is_empty()),
                    key: None,
                })
                .collect();
            listed.sort_by(|left, right| {
                left.label
                    .to_lowercase()
                    .cmp(&right.label.to_lowercase())
                    .then_with(|| left.project_id.cmp(&right.project_id))
            });
            if let Some(at) = activity.get(&repo_key).copied() {
                let newest = latest.entry(repo_key.clone()).or_insert(at);
                *newest = (*newest).max(at);
            }
            let choice = by_repo
                .entry(repo_key.clone())
                .or_insert_with(|| UnifiedProjectChoice {
                    repo_key,
                    label,
                    ..UnifiedProjectChoice::default()
                });
            choice.has_sessions |= has_sessions;
            choice.machines.push(UnifiedChoiceMachine {
                machine_id: machine_id.to_string(),
                label: machine.label.clone(),
                connected: machine.connected,
                project_id: project.project_id.clone(),
                worktrees: listed,
            });
        }
    }
    let recent = recent_order(&by_repo, &latest, recent_repos);
    let mut choices: Vec<UnifiedProjectChoice> = by_repo.into_values().collect();
    for choice in &mut choices {
        choice.selected = default_machine(choice, last_machines, current_machine);
        choice.recent = recent.contains(&choice.repo_key);
    }
    let recent_rank = |choice: &UnifiedProjectChoice| {
        recent
            .iter()
            .position(|repo| *repo == choice.repo_key)
            .unwrap_or(usize::MAX)
    };
    // Two different repositories with the same name say which is which, as the filter does.
    let names: Vec<String> = choices
        .iter()
        .map(|choice| choice.label.to_lowercase())
        .collect();
    for (index, choice) in choices.iter_mut().enumerate() {
        let shared = names
            .iter()
            .enumerate()
            .any(|(other, name)| other != index && *name == names[index]);
        if shared {
            choice.detail = Some(super::build::repo_disambiguator(&choice.repo_key));
        }
    }
    choices.sort_by(|left, right| {
        recent_rank(left)
            .cmp(&recent_rank(right))
            .then_with(|| left.label.to_lowercase().cmp(&right.label.to_lowercase()))
            .then_with(|| left.repo_key.cmp(&right.repo_key))
    });
    choices
}

/// Recent, in order: repositories by their newest session activity, then the picker's own starts
/// that are still listed, up to [`RECENT_REPOS_MAX`].
fn recent_order(
    listed: &BTreeMap<String, UnifiedProjectChoice>,
    latest: &BTreeMap<String, i64>,
    recent_repos: &[String],
) -> Vec<String> {
    let mut by_activity: Vec<(&String, i64)> =
        latest.iter().map(|(repo, at)| (repo, *at)).collect();
    by_activity.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
    let mut order: Vec<String> = Vec::new();
    for repo in by_activity
        .into_iter()
        .map(|(repo, _)| repo)
        .chain(recent_repos.iter())
    {
        if order.len() == RECENT_REPOS_MAX {
            break;
        }
        if listed.contains_key(repo) && !order.contains(repo) {
            order.push(repo.clone());
        }
    }
    order
}

/// The machine a project starts on: the last one used for it, else the one you are on, else this
/// computer, else its first machine, always skipping a machine that isn't connected while a
/// connected one has the project.
///
/// CDXC:Sidebar 2026-11-03 DECISION:
/// User (Q1181 "per-project", after "default to the machine used last"): the machine is the last one a session of this project was started on (`last_machines`, kept per repository), not the last one used for any session. A machine that isn't connected keeps its chip, dimmed, but is never the starting pick while another machine that has the project is connected.
pub fn default_machine(
    choice: &UnifiedProjectChoice,
    last_machines: &BTreeMap<String, String>,
    current_machine: &str,
) -> usize {
    let connected_chip = |machine_id: &str| {
        choice
            .machines
            .iter()
            .position(|machine| machine.machine_id == machine_id && machine.connected)
    };
    last_machines
        .get(&choice.repo_key)
        .and_then(|machine_id| connected_chip(machine_id))
        .or_else(|| connected_chip(current_machine))
        .or_else(|| connected_chip(crate::sidebar_view::LOCAL_MACHINE_ID))
        .or_else(|| choice.machines.iter().position(|machine| machine.connected))
        .unwrap_or(0)
}

/// The rows whose name (or `owner/repo`), or one of whose machines' names, holds every typed
/// word. A word only a machine's name holds picks that machine on the row, so "ghostex windows"
/// is Ghostex on Windows.
///
/// CDXC:Sidebar 2026-11-04 DECISION:
/// User (Q1224, randomsand's "use the search bar to find the project and the computer"): typing a computer's name next to the project's narrows to that project and moves its row onto that computer (a connected one when several match), wherever the list is searched: the New Thread picker, the project list and the tray, on desktop, web and phone.
pub fn filter_project_choices(
    choices: &[UnifiedProjectChoice],
    query: &str,
) -> Vec<UnifiedProjectChoice> {
    choices
        .iter()
        .filter_map(|choice| {
            let machines: Vec<(&str, bool)> = choice
                .machines
                .iter()
                .map(|machine| (machine.label.as_str(), machine.connected))
                .collect();
            let picked =
                project_query_match(&choice.label, choice.detail.as_deref(), &machines, query)?;
            let mut choice = choice.clone();
            if let Some(machine) = picked {
                choice.selected = machine;
            }
            Some(choice)
        })
        .collect()
}

/// One row of the project picker: a repository, or one of its worktrees listed under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectPickerRow {
    /// The repository, on the machine its row starts on (a typed machine name picks it).
    pub choice: UnifiedProjectChoice,
    /// The worktree, for a row under the repository's.
    pub worktree: Option<UnifiedChoiceWorktree>,
}

/// The project picker's rows for what was typed: each repository [`filter_project_choices`]
/// keeps with the worktrees of the machine it starts on under it, and a repository whose name
/// does not match but some of whose worktrees do (by name or branch, with the repository's name
/// counting too), with just those.
///
/// CDXC:Worktrees 2026-12-08 DECISION:
/// User (decision page "Worktrees: hard to find", picked "List worktrees under each project in
/// the picker"): someone looked for their worktree in the project picker and could not find it,
/// because the picker made one row per repository and folded its worktrees into it; reaching one
/// took Existing, then Pick a worktree. The picker now lists each repository's worktrees under it,
/// indented, with the branch at the right, and its search matches worktree names and branches.
/// Picking one runs the chat there; the chat's project part keeps the repository's name.
/// SEE-ALSO: apps/desktop/src/app/native_chat/draft_project_picker.rs,
/// apps/mobile/app/src/chat/native/composer/ProjectPickerSheet.tsx.
pub fn project_picker_rows(choices: &[UnifiedProjectChoice], query: &str) -> Vec<ProjectPickerRow> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut rows = Vec::new();
    for choice in choices {
        let machines: Vec<(&str, bool)> = choice
            .machines
            .iter()
            .map(|machine| (machine.label.as_str(), machine.connected))
            .collect();
        let named = project_query_match(&choice.label, choice.detail.as_deref(), &machines, query);
        let mut choice = choice.clone();
        if let Some(Some(machine)) = named {
            choice.selected = machine;
        }
        let worktrees = choice
            .selected_machine()
            .map(|machine| machine.worktrees.clone())
            .unwrap_or_default();
        let shown: Vec<UnifiedChoiceWorktree> = if named.is_some() {
            worktrees
        } else {
            worktrees
                .into_iter()
                .filter(|worktree| {
                    let text = format!(
                        "{}\n{}\n{}",
                        choice.label,
                        worktree.label,
                        worktree.branch.as_deref().unwrap_or_default()
                    )
                    .to_lowercase();
                    words.iter().all(|word| text.contains(word.as_str()))
                })
                .collect()
        };
        if named.is_none() && shown.is_empty() {
            continue;
        }
        rows.push(ProjectPickerRow {
            choice: choice.clone(),
            worktree: None,
        });
        rows.extend(shown.into_iter().map(|worktree| ProjectPickerRow {
            choice: choice.clone(),
            worktree: Some(worktree),
        }));
    }
    rows
}

/// Adds the chat's own worktree list under the repository of `project_id` on `machine_id`:
/// gxserver's `/api/draftWorktree` `worktrees`, which also has the worktrees that are no project
/// yet (each with its `key`). One already listed under the same name keeps its own project.
pub fn add_listed_worktrees(
    choices: &mut [UnifiedProjectChoice],
    machine_id: &str,
    project_id: &str,
    listed: Vec<UnifiedChoiceWorktree>,
) {
    let Some(machine) = choices
        .iter_mut()
        .filter(|choice| choice.holds(machine_id, project_id))
        .flat_map(|choice| choice.machines.iter_mut())
        .find(|machine| machine.machine_id == machine_id)
    else {
        return;
    };
    for worktree in listed {
        if !machine
            .worktrees
            .iter()
            .any(|known| known.label == worktree.label)
        {
            machine.worktrees.push(worktree);
        }
    }
    machine.worktrees.sort_by(|left, right| {
        left.label
            .to_lowercase()
            .cmp(&right.label.to_lowercase())
            .then_with(|| left.project_id.cmp(&right.project_id))
    });
}

/// The picker row the chat is on: the worktree picked in its Existing list (`worktree_key`), else
/// the worktree project it runs in, else its repository's row.
pub fn project_picker_row_of(
    rows: &[ProjectPickerRow],
    machine_id: &str,
    project_id: &str,
    worktree_key: Option<&str>,
) -> Option<usize> {
    let on_machine = |row: &ProjectPickerRow| {
        row.choice
            .selected_machine()
            .is_some_and(|machine| machine.machine_id == machine_id)
    };
    worktree_key
        .and_then(|key| {
            rows.iter().position(|row| {
                on_machine(row)
                    && row
                        .worktree
                        .as_ref()
                        .is_some_and(|worktree| worktree.key.as_deref() == Some(key))
            })
        })
        .or_else(|| {
            rows.iter().position(|row| {
                on_machine(row)
                    && row
                        .worktree
                        .as_ref()
                        .is_some_and(|worktree| worktree.project_id == project_id)
            })
        })
        .or_else(|| {
            rows.iter().position(|row| {
                row.worktree.is_none()
                    && row.choice.machines.iter().any(|machine| {
                        machine.machine_id == machine_id && machine.project_id == project_id
                    })
            })
        })
}

/// One project against a search ([`filter_project_choices`]'s rule): `None` when it doesn't match,
/// else the machine a word named (`machines` are `(label, connected)`), if any.
pub fn project_query_match(
    label: &str,
    detail: Option<&str>,
    machines: &[(&str, bool)],
    query: &str,
) -> Option<Option<usize>> {
    let name = format!(
        "{}\n{}",
        label.to_lowercase(),
        detail.unwrap_or_default().to_lowercase()
    );
    let mut picked: Option<usize> = None;
    for word in query.split_whitespace().map(str::to_lowercase) {
        if name.contains(word.as_str()) {
            continue;
        }
        let named: Vec<usize> = machines
            .iter()
            .enumerate()
            .filter(|(_, (machine, _))| machine.to_lowercase().contains(word.as_str()))
            .map(|(index, _)| index)
            .collect();
        let first = named
            .iter()
            .copied()
            .find(|index| machines[*index].1)
            .or_else(|| named.first().copied())?;
        picked.get_or_insert(first);
    }
    Some(picked)
}

/// The most "Start <agent> in" rows the New thread picker's search shows.
pub const NEW_THREAD_START_ROWS_MAX: usize = 5;

/// One "Start <agent> in" row: a project the search found, on the machine it starts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewThreadStartRow {
    /// Its index in the choices it was found in.
    pub choice: usize,
    /// The machine chip it starts on: the one a typed word named, else the project's own pick.
    pub machine: usize,
    /// What the row says beside the name: the machine while the project has a choice of machines
    /// or isn't on this computer, then what tells it from a same-named project.
    pub place: Option<String>,
}

/// The New thread picker's "Start <agent> in" rows for what was typed: nothing while the search is
/// empty, else the projects [`project_query_match`] finds, in list order, at most
/// [`NEW_THREAD_START_ROWS_MAX`].
///
/// CDXC:AgentLauncher 2026-11-04 DECISION:
/// User (Q1224, randomsand: use the picker's search bar to find the project and the computer, and give "what to run" a default so a search plus Enter starts a session): while something is typed, the agent list ends with "Start <agent> in", the projects the search finds (a computer's name in it picks that computer, `project_query_match`), each on the computer it starts on. The agent is the list's first, the one you used last; Enter on such a row starts it there at once. An agent the search finds still comes first, so typing an agent's name works as before, and the project row at the top still opens the full list.
/// SEE-ALSO: apps/desktop/src/app/window/new_thread_picker_place.rs (draws the rows and launches them).
pub fn new_thread_start_rows(
    choices: &[UnifiedProjectChoice],
    query: &str,
) -> Vec<NewThreadStartRow> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    choices
        .iter()
        .enumerate()
        .filter_map(|(index, choice)| {
            let machines: Vec<(&str, bool)> = choice
                .machines
                .iter()
                .map(|machine| (machine.label.as_str(), machine.connected))
                .collect();
            let named =
                project_query_match(&choice.label, choice.detail.as_deref(), &machines, query)?;
            let machine = named.unwrap_or(choice.selected);
            let machine_label = choice
                .machines
                .get(machine)
                .filter(|_| {
                    choice.machines.len() > 1
                        || choice.machines.iter().any(|machine| {
                            machine.machine_id != crate::sidebar_view::LOCAL_MACHINE_ID
                        })
                })
                .map(|machine| machine.label.clone());
            // Then what tells two same-named projects apart.
            let place = match (machine_label, choice.detail.clone()) {
                (Some(machine), Some(detail)) => Some(format!("{machine} · {detail}")),
                (machine, detail) => machine.or(detail),
            };
            Some(NewThreadStartRow {
                choice: index,
                machine,
                place,
            })
        })
        .take(NEW_THREAD_START_ROWS_MAX)
        .collect()
}

/// The heading over the "Start <agent> in" rows.
pub fn new_thread_start_heading(agent_name: &str) -> String {
    format!("Start {agent_name} in")
}

/// A left or right arrow on the machine chips: the next connected machine, stopping at the ends.
pub fn move_project_choice_machine(choice: &UnifiedProjectChoice, forward: bool) -> usize {
    let connected = |index: &usize| {
        choice
            .machines
            .get(*index)
            .is_some_and(|machine| machine.connected)
    };
    let next = if forward {
        (choice.selected + 1..choice.machines.len()).find(connected)
    } else {
        (0..choice.selected).rev().find(connected)
    };
    next.unwrap_or(choice.selected)
}

/// Where a new session starts: a project of a repository on one machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedNewSessionTarget {
    pub repo_key: String,
    pub machine_id: String,
    pub project_id: String,
}

/// The project you have open, on its machine, with its repository ([`repo_identity`]'s key). It
/// can be a worktree the repository's row doesn't point at, and it is still where "here" is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveProject<'a> {
    pub repo_key: &'a str,
    pub machine_id: &'a str,
    pub project_id: &'a str,
}

/// Where New session starts while no chat is open and the filter shows exactly one repository: the
/// machine the repository starts on ([`default_machine`]), or one the filter picks. `None` leaves
/// it to the caller's own start.
///
/// Only a pick of the filter's Projects counts. Machine and Space picks and the text search can
/// leave one project on screen too, but they name no project, so nothing is guessed from them. A
/// pick that names nothing here (its project is hidden, or its machine is away) is one the list
/// doesn't show either ([`UnifiedFilter::within`]), so it doesn't count.
///
/// CDXC:Sidebar 2026-12-24 DECISION:
/// User, asked what New session should do while the sidebar shows one project: "only when no chat is open". An open chat's project always wins; with no chat open and one project in the filter, New session starts there instead of in No project. With several projects picked it starts as it did. Supersedes the part of the 2026-11-03 decision (Q1182) by which one filtered repository won over the open chat's project.
/// SEE-ALSO: apps/desktop/src/app/gx_store/unified_new_session.rs (`new_session_group`, the desktop and the web build), apps/mobile/app/src/contract/unified/choices.ts (`filteredNewSessionTarget`, the phone's copy).
pub fn filtered_new_session_target(
    filter: &UnifiedFilter,
    choices: &[UnifiedProjectChoice],
) -> Option<UnifiedNewSessionTarget> {
    let mut picked = choices
        .iter()
        .filter(|choice| filter.repos.contains(&choice.repo_key));
    let choice = picked.next()?;
    if picked.next().is_some() {
        return None;
    }
    let machine_picks = choices
        .iter()
        .flat_map(|choice| &choice.machines)
        .any(|machine| filter.machines.contains(&machine.machine_id));
    let starts = |machine: &&UnifiedChoiceMachine| {
        machine.connected && (!machine_picks || filter.machines.contains(&machine.machine_id))
    };
    let machine = choice
        .selected_machine()
        .filter(starts)
        .or_else(|| choice.machines.iter().find(starts))?;
    Some(UnifiedNewSessionTarget {
        repo_key: choice.repo_key.clone(),
        machine_id: machine.machine_id.clone(),
        project_id: machine.project_id.clone(),
    })
}

/// The project a new session aims at among `choices`: the project you have open, on its machine,
/// else the one filtered repository ([`filtered_new_session_target`]), else the list's first
/// project.
///
/// CDXC:Sidebar 2026-11-03 DECISION:
/// User (Q1182 "open", Q1181 "per-project"): it starts on the project of the session you have open, on that session's machine, so another session here stays one press. What the filter does is 2026-12-24 above.
///
/// CDXC:Sidebar 2026-10-31 WHY:
/// User: "Fix the stray-session bug". The button used to activate the filtered project first, and activating a project with no sessions starts its default agent (gx_store_activate_project), so one press could leave a stray session in that project beside the one it then started.
pub fn unified_new_session_target(
    filter: &UnifiedFilter,
    choices: &[UnifiedProjectChoice],
    active: Option<ActiveProject<'_>>,
) -> Option<UnifiedNewSessionTarget> {
    // The open project, when its repository is listed on that machine.
    let here = active.and_then(|active| {
        let choice = choices
            .iter()
            .find(|choice| choice.repo_key == active.repo_key)?;
        choice
            .machines
            .iter()
            .any(|machine| machine.machine_id == active.machine_id)
            .then(|| UnifiedNewSessionTarget {
                repo_key: active.repo_key.to_string(),
                machine_id: active.machine_id.to_string(),
                project_id: active.project_id.to_string(),
            })
    });
    here.or_else(|| filtered_new_session_target(filter, choices))
        .or_else(|| {
            let first = choices.first()?;
            let machine = first.selected_machine()?;
            Some(UnifiedNewSessionTarget {
                repo_key: first.repo_key.clone(),
                machine_id: machine.machine_id.clone(),
                project_id: machine.project_id.clone(),
            })
        })
}

/// The filter once a session has started in `repo_key` on `machine_id` (in the Space
/// `space_key`, when that machine has Spaces on): every kind of pick that would hide it gains it,
/// and a kind with no pick stays empty, because adding one would narrow the list.
///
/// CDXC:Sidebar 2026-11-03 DECISION:
/// User (Q1187 "add-chip"): when a new session starts in a project the filter hides, its project joins the filter as a chip with its X, so you see where it went and one click undoes it; the filter is never cleared. A machine or Space pick that would still hide it gains that machine or Space the same way. The text search is left as it is.
pub fn widen_filter_for_new_session(
    filter: &UnifiedFilter,
    repo_key: &str,
    machine_id: &str,
    space_key: Option<&str>,
) -> UnifiedFilter {
    let mut widened = filter.clone();
    if !widened.repos.is_empty() {
        widened.repos.insert(repo_key.to_string());
    }
    if !widened.machines.is_empty() {
        widened.machines.insert(machine_id.to_string());
    }
    if let Some(space_key) = space_key.filter(|_| !widened.spaces.is_empty()) {
        widened.spaces.insert(space_key.to_string());
    }
    widened
}
